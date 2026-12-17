use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, c_char};
use std::fmt::Write;
use std::net::Ipv6Addr;
use std::ops::Range;
use std::{ptr, slice, str};

use pulldown_cmark::{BrokenLink, CodeBlockKind, Event, LinkType, Options, Parser, RefDefs, Tag, TagEnd};

const TARGET_WEIGHT: usize = 1_120;
const MAX_WINDOW_WEIGHT: usize = 3_500;
const MAX_WINDOW_UNITS: usize = 12_288;
const MAX_ISOLATED_WINDOW_BYTES: usize = 128 * 1024;
const MAX_COMPACT_TABLE_WINDOW_RENDER_COST: usize = 1_200;
const MAX_VIRTUAL_TABLE_BYTES: usize = 512 * 1024;
const MAX_TABLE_COLUMNS: usize = 32;
// Repeated headers can expand a small source into a very large index. Bound the
// combined link and footnote window IDs (512 KiB of usize values on 64-bit).
const MAX_REFERENCE_WINDOW_ENTRIES: usize = 65_536;
const MAX_NESTING_DEPTH: usize = 64;
const MAX_MARKDOWN_BYTES: usize = 5 * 1024 * 1024 + 128 * 1024;
// Match the editor outline projection limits.
const MAX_OUTLINE_HEADINGS: usize = 65_536;
const MAX_OUTLINE_TITLE_UNITS: usize = 512;

#[derive(Clone, Copy)]
struct Window {
    start: usize,
    end: usize,
    weight: usize,
    byte_end: usize,
    table: Option<TableWindow>,
}

#[derive(Clone, Copy)]
struct TableWindow {
    start: usize,
    header_end: usize,
    row_start: usize,
    header_byte_start: usize,
    header_byte_end: usize,
}

struct GiantTable {
    byte_start: usize,
    rows: Vec<TableRow>,
    compact_cost_start: Option<usize>,
}

struct TableRow {
    byte_start: usize,
    preceding_extra_weight: usize,
    preceding_render_cost: usize,
}

struct MarkdownPlan {
    windows: Vec<Window>,
    render_cost: Option<usize>,
    images: BTreeSet<String>,
    headings: Vec<IndexedHeading>,
    heading_count: usize,
    reference_definitions: Vec<IndexedReferenceDefinition>,
    footnotes: Vec<IndexedFootnote>,
}

struct ScannedReferenceDefinition {
    span: Range<usize>,
    references: Vec<usize>,
    context_markdown: Option<String>,
}

struct IndexedReferenceDefinition {
    start: usize,
    end: usize,
    window: usize,
    reference_windows: Vec<usize>,
    context_markdown: Option<String>,
}

struct IndexedHeading {
    window: usize,
    offset: usize,
    byte_offset: usize,
    level: u8,
    nested: bool,
    text: String,
}

struct ScannedHeading {
    byte_offset: usize,
    level: u8,
    nested: bool,
    text: String,
}

#[derive(Default)]
struct HeadingText {
    value: String,
    units: usize,
    pending_space: bool,
}

impl HeadingText {
    fn append(&mut self, text: &str) {
        for character in text.chars() {
            if self.units == MAX_OUTLINE_TITLE_UNITS {
                break;
            }
            if (character.is_whitespace() && character != '\u{85}') || character == '\u{feff}' {
                self.pending_space = !self.value.is_empty();
                continue;
            }
            let units = character.len_utf16() + usize::from(self.pending_space);
            if self.units + units > MAX_OUTLINE_TITLE_UNITS {
                self.units = MAX_OUTLINE_TITLE_UNITS;
                break;
            }
            if self.pending_space {
                self.value.push(' ');
                self.pending_space = false;
            }
            self.value.push(character);
            self.units += units;
        }
    }
}

struct HeadingDraft {
    byte_offset: usize,
    level: u8,
    nested: bool,
    text: HeadingText,
    image_alt: HeadingText,
}

impl HeadingDraft {
    fn append(&mut self, value: &str, in_image: bool) {
        if in_image {
            self.image_alt.append(value);
        } else {
            self.text.append(value);
        }
    }

    fn finish(self) -> ScannedHeading {
        ScannedHeading {
            byte_offset: self.byte_offset,
            level: self.level,
            nested: self.nested,
            text: if self.text.value.is_empty() { self.image_alt.value } else { self.text.value },
        }
    }
}

struct FootnoteExtent {
    span: Range<usize>,
    definition: Option<FootnoteDefinition>,
    references: Vec<usize>,
}

struct FootnoteDefinition {
    label: String,
    byte_offset: usize,
}

struct IndexedFootnote {
    label: String,
    definition_window: usize,
    reference_windows: Vec<usize>,
}

enum Block {
    Heading,
    Paragraph,
    SizedImageGroup,
    EmptyParagraph,
    Table { rows: usize },
    Container { items: usize, rows: usize },
    CodeBlock,
}

impl Block {
    fn weight(self, markdown: &str) -> usize {
        match self {
            Self::Heading => 48,
            Self::Paragraph | Self::SizedImageGroup => {
                40.max(markdown.encode_utf16().count().div_ceil(36) * 26 + 14)
            }
            Self::EmptyParagraph => 40,
            Self::Table { rows } => 128.max(rows * 44),
            Self::Container { items, rows } => (items * 44 + rows * 44)
                .max(markdown.encode_utf16().count().div_ceil(36) * 26)
                .max(markdown.lines().count() * 20),
            Self::CodeBlock => 40.max(markdown.lines().count() * 32)
                .max(markdown.encode_utf16().count().div_ceil(72) * 26),
        }
    }
}

// Approximate rendered nodes, independently of the window weight and text length.
fn render_event_cost(event: &Event<'_>, in_fence: bool, in_image: bool) -> usize {
    match event {
        Event::Start(Tag::Table(_) | Tag::TableHead | Tag::TableCell | Tag::CodeBlock(_) | Tag::Item) => 2,
        Event::Start(_) => 1,
        Event::Text(text) if in_fence => text.lines().count(),
        Event::Text(_) if in_image => 0,
        Event::Code(_) => 2,
        Event::InlineMath(_) | Event::DisplayMath(_) => 8,
        Event::FootnoteReference(_) => 3,
        Event::End(_) | Event::SoftBreak => 0,
        _ => 1,
    }
}

fn is_fence_language(info: &str) -> bool {
    info.len() <= 40 && info.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'+' | b'#' | b'.' | b'-')
    })
}

fn starts_with_yaml_marker(source: &str) -> bool {
    source.starts_with("---\n") || source.starts_with("---\r\n")
}

fn opening_front_matter_len(source: &str) -> usize {
    // Like the editor's extractOpeningFrontMatter, YAML is metadata only at the actual start of the file.
    if !starts_with_yaml_marker(source) {
        return 0;
    }
    let mut end = if source.starts_with("---\r\n") { 5 } else { 4 };
    for line in source[end..].split_inclusive('\n') {
        end += line.len();
        if matches!(line, "---" | "---\n" | "---\r\n") {
            return end;
        }
    }
    0
}

fn is_line_break(byte: u8) -> bool {
    matches!(byte, b'\r' | b'\n')
}

fn physical_line_start(bytes: &[u8], offset: usize) -> usize {
    bytes[..offset].iter().rposition(|&byte| is_line_break(byte)).map_or(0, |line_break| line_break + 1)
}

// A complete blank line separates accepted top-level blocks without changing their parse.
fn blank_separator_before(bytes: &[u8], block_start: usize) -> Option<usize> {
    let line_start = bytes[..block_start].iter().rposition(|&byte| is_line_break(byte))? + 1;
    if !bytes[line_start..block_start].iter().all(|&byte| matches!(byte, b' ' | b'\t')) {
        return None;
    }

    let mut previous_end = line_start - 1;
    if bytes[previous_end] == b'\n' && previous_end > 0 && bytes[previous_end - 1] == b'\r' {
        previous_end -= 1;
    }
    let previous_line_break = bytes[..previous_end]
        .iter()
        .rev()
        .find(|&&byte| !matches!(byte, b' ' | b'\t'));
    previous_line_break
        .is_some_and(|&byte| is_line_break(byte))
        .then_some(line_start)
}

fn is_empty_paragraph(markdown: &str, range: &Range<usize>) -> bool {
    // Milkdown serializes an empty paragraph as exactly this standalone marker.
    let Some(ending) = markdown[range.clone()].strip_prefix("<br />") else {
        return false;
    };
    if !matches!(ending, "" | "\n" | "\r\n" | "\r")
        || (ending.is_empty() && range.end != markdown.len())
    {
        return false;
    }
    let blank = |line: &str| line.bytes().all(|byte| matches!(byte, b' ' | b'\t'));
    let before = &markdown[..range.start];
    let after = &markdown[range.end..];
    (before.is_empty()
        || before
            .strip_suffix("\r\n")
            .or_else(|| before.strip_suffix(['\r', '\n']))
            .and_then(|prefix| prefix.rsplit(['\r', '\n']).next())
            .is_some_and(blank))
        && after.split(['\r', '\n']).next().is_some_and(blank)
}

fn decode_percent(value: &str) -> Option<Cow<'_, str>> {
    if !value.contains('%') {
        return Some(Cow::Borrowed(value));
    }
    let mut source = value.bytes();
    let mut decoded = Vec::with_capacity(value.len());
    while let Some(byte) = source.next() {
        if byte == b'%' {
            let hi = char::from(source.next()?).to_digit(16)?;
            let lo = char::from(source.next()?).to_digit(16)?;
            decoded.push((hi << 4 | lo) as u8);
        } else {
            decoded.push(byte);
        }
    }
    Some(Cow::Owned(String::from_utf8(decoded).ok()?))
}

fn is_local_bitmap_path(value: &str) -> bool {
    // The native image authority repeats this check with DocumentImageDomain.normalizeImageRelativePath.
    if value.is_empty() || value.encode_utf16().count() > 2_048 {
        return false;
    }
    let Some(decoded) = decode_percent(value) else { return false; };
    let path = decoded.strip_prefix("./").unwrap_or(&decoded);
    if path.bytes().any(|byte| matches!(byte, 0..=31 | 127 | b'\\' | b'%' | b':' | b'?' | b'#'))
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return false;
    }
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        ["png", "jpg", "jpeg", "webp", "gif"].iter().any(|wanted| extension.eq_ignore_ascii_case(wanted))
    })
}

fn is_remote_image(value: &str) -> bool {
    if value.encode_utf16().count() > 2_048 ||
        value.bytes().any(|byte| matches!(byte, 0..=32 | 127 | b'\\')) ||
        !value.get(..8).is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://")) {
        return false;
    }
    let authority = value[8..].split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains("..") || authority.contains('@') || !is_document_link(value) {
        return false;
    }
    let port = |value: &str| !value.is_empty() && value.len() <= 5 &&
        value.parse::<u16>().is_ok_and(|number| number > 0);
    if let Some(ip) = authority.strip_prefix('[') {
        return ip.split_once(']').is_some_and(|(host, tail)| {
            host.parse::<Ipv6Addr>().is_ok() && (tail.is_empty() || tail.strip_prefix(':').is_some_and(port))
        });
    }
    let host = if let Some((host, number)) = authority.split_once(':') {
        if !port(number) { return false; }
        host
    } else { authority };
    host.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric) &&
        host.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric) &&
        host.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
}

// Use the Markdown parser's CommonMark character reference table. Attribute quotes and raw
// text stay outside the constructed destination grammar, so only character references decode.
fn decode_image_attribute(source: &str) -> Option<String> {
    if source.contains('<') || source.chars().any(char::is_control) {
        return None;
    }
    if !source.contains('&') {
        return Some(source.to_owned());
    }
    let encoded = source.replace('\\', "&#92;").replace('>', "&gt;");
    let link = format!("[](<{encoded}>)");
    Parser::new(&link).find_map(|event| match event {
        Event::Start(Tag::Link { dest_url, .. }) if !dest_url.chars().any(char::is_control) =>
            Some(dest_url.into_string()),
        _ => None,
    })
}

fn parse_sized_image_tag(mut source: &str) -> Option<(String, &str)> {
    if !source.get(..4).is_some_and(|tag| tag.eq_ignore_ascii_case("<img")) {
        return None;
    }
    source = &source[4..];
    if !source.starts_with(|character: char| character.is_ascii_whitespace() || matches!(character, '>' | '/')) {
        return None;
    }
    let mut path = None;
    let mut alt = false;
    let mut title = false;
    let mut width = false;
    loop {
        source = source.trim_start_matches(|character: char| character.is_ascii_whitespace());
        if let Some(after) = source.strip_prefix('>').or_else(|| source.strip_prefix("/>")) {
            return if alt && width { Some((path?, after)) } else { None };
        }
        let name_end = source.bytes().position(|byte| !byte.is_ascii_alphabetic())?;
        let name = source.get(..name_end)?;
        let rest = source[name_end..].trim_start_matches(|character: char| character.is_ascii_whitespace());
        source = rest.strip_prefix('=')?.trim_start_matches(|character: char| character.is_ascii_whitespace());
        let quote = source.chars().next().filter(|character| matches!(character, '\'' | '"'))?;
        let rest = &source[1..];
        let value_end = rest.find(quote)?;
        let value = decode_image_attribute(&rest[..value_end])?;
        source = &rest[value_end + 1..];
        if name.eq_ignore_ascii_case("src") && path.is_none() && is_local_bitmap_path(&value) {
            path = Some(value);
        } else if name.eq_ignore_ascii_case("alt") && !alt {
            alt = true;
        } else if name.eq_ignore_ascii_case("title") && !title {
            title = true;
        } else if name.eq_ignore_ascii_case("width") && !width && value.bytes().all(|byte| byte.is_ascii_digit()) &&
            value.parse::<u16>().is_ok_and(|number| (1..=8_192).contains(&number)) {
            width = true;
        } else {
            return None;
        }
    }
}

struct DocumentReferences<'a> {
    refdefs: &'a RefDefs<'a>,
    has_footnote: &'a dyn Fn(&str) -> bool,
    definitions: &'a mut BTreeMap<usize, ScannedReferenceDefinition>,
    footnotes: &'a mut BTreeMap<String, FootnoteExtent>,
    metadata_len: usize,
    offset: usize,
    in_footnote: bool,
}

fn parse_sized_image_block(markdown: &str, range: Range<usize>, nested: bool,
    headings: &mut Vec<ScannedHeading>, heading_count: &mut usize,
    mut references: DocumentReferences<'_>) -> Option<(BTreeSet<String>, usize)> {
    let mut source = &markdown[range.clone()];
    let mut paths = Vec::new();
    let mut weight = 0;
    loop {
        source = source.trim_start_matches(|character: char| character.is_ascii_whitespace());
        if source.is_empty() {
            return (!paths.is_empty()).then(|| (paths.into_iter().collect(), weight));
        }
        if let Some((path, after)) = parse_sized_image_tag(source) {
            if weight + 200 > MAX_WINDOW_WEIGHT { return None; }
            weight += 200;
            paths.push(path);
            source = after;
        } else {
            if paths.is_empty() { return None; }
            // CommonMark includes prose after an opening image tag in its HTML block.
            // The editor restores normal Markdown parsing after that tag. Recheck the
            // remainder as ordinary Markdown and allow no nested HTML-block reparsing.
            let remainder_start = range.end - source.len();
            references.offset = remainder_start;
            let remainder = plan_markdown_impl(
                source.trim_end_matches(|character: char| character.is_ascii_whitespace()), Some(references))?;
            weight += remainder.windows.iter().map(|window| window.weight).sum::<usize>();
            if weight > MAX_WINDOW_WEIGHT { return None; }
            *heading_count += remainder.heading_count;
            let remaining_headings = MAX_OUTLINE_HEADINGS.saturating_sub(headings.len());
            headings.extend(remainder.headings.into_iter().take(remaining_headings).map(|heading| ScannedHeading {
                byte_offset: remainder_start + heading.byte_offset,
                level: heading.level,
                nested: nested || heading.nested,
                text: heading.text,
            }));
            return Some((paths.into_iter().chain(remainder.images).collect(), weight));
        }
    }
}

// As with the regular editor, accepting a Markdown destination is independent of navigation authority.
fn is_document_link(value: &str) -> bool {
    if value.encode_utf16().count() > 2_048 || value.bytes().any(|byte| matches!(byte, 0..=31 | 127 | b'\\')) {
        return false;
    }
    let value = value.trim();
    if value.starts_with("//") {
        return false;
    }
    let Some((scheme, destination)) = value.split_once(':').filter(|(scheme, _)| {
        scheme.starts_with(|ch: char| ch.is_ascii_alphabetic()) && scheme.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.')
        })
    }) else { return true; };
    if scheme.eq_ignore_ascii_case("mailto") {
        return true;
    }
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let Some(authority) = destination.strip_prefix("//").and_then(|rest| rest.split(['/', '?', '#']).next()) else {
        return false;
    };
    if authority.chars().any(char::is_whitespace) {
        return false;
    }
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let is_port = |port: &str| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()) && port.parse::<u16>().is_ok();
    if let Some(bracketed) = host_port.strip_prefix('[') {
        return bracketed.split_once(']').is_some_and(|(host, tail)| {
            host.parse::<Ipv6Addr>().is_ok() && (tail.is_empty() || tail.strip_prefix(':').is_some_and(is_port))
        });
    }
    let host = if let Some((host, port)) = host_port.rsplit_once(':') {
        if !is_port(port) { return false; }
        host
    } else {
        host_port
    };
    decode_percent(host).is_some_and(|host| !host.is_empty() && !host.chars().any(|character| {
        character.is_control() || character.is_whitespace() || "#%/:<>?@[\\]^|".contains(character)
    }))
}

fn exceeds_regular_window_units(source: &str) -> bool {
    source.len() > MAX_WINDOW_UNITS && source.encode_utf16().count() > MAX_WINDOW_UNITS
}

fn append_window(windows: &mut Vec<Window>, source: &str, weight: usize, isolated: bool) -> Option<()> {
    if source.len() > MAX_ISOLATED_WINDOW_BYTES || weight == 0 {
        return None;
    }
    let units = source.encode_utf16().count();
    if !isolated && (units > MAX_WINDOW_UNITS || weight > MAX_WINDOW_WEIGHT) {
        return None;
    }
    let start = windows.last().map_or(0, |window| window.end);
    let byte_end = windows.last().map_or(0, |window| window.byte_end) + source.len();
    windows.push(Window { start, end: start + units, weight, byte_end, table: None });
    Some(())
}

fn table_window_weight(body_rows: usize, extra_weight: usize) -> usize {
    // Each rendering has a header, including the continuation windows.
    128.max((body_rows + 1) * 44) + extra_weight
}

fn append_giant_table(windows: &mut Vec<Window>, markdown: &str, table: GiantTable,
    window_start: usize, table_end: usize, total_extra_weight: usize, total_render_cost: Option<usize>) -> Option<()> {
    let first_row = table.rows.first()?;
    let header_units = markdown[table.byte_start..first_row.byte_start].encode_utf16().count();
    let leading_units = markdown[window_start..table.byte_start].encode_utf16().count();
    let table_start = windows.last().map_or(0, |window| window.end) + leading_units;
    let header_end = table_start + header_units;
    let header_extra_weight = first_row.preceding_extra_weight;
    let header_render_cost = table.compact_cost_start.map_or(0, |start| first_row.preceding_render_cost - start);
    let mut part_byte_start = window_start;
    let mut part_row_start = 0;
    let mut units = header_units + leading_units;
    let mut weight = header_extra_weight;
    let mut render_cost = header_render_cost;
    let mut append_part = |end: usize, body_rows: usize, extra_weight: usize, part_start: usize, row_start: usize| {
        append_window(windows, &markdown[part_start..end], table_window_weight(body_rows, extra_weight), false)?;
        windows.last_mut()?.table = Some(TableWindow {
            start: table_start,
            header_end,
            row_start,
            header_byte_start: table.byte_start,
            header_byte_end: first_row.byte_start,
        });
        Some(())
    };
    for (index, row) in table.rows.iter().enumerate() {
        let next_row = table.rows.get(index + 1);
        let row_end = next_row.map_or(table_end, |next| next.byte_start);
        let row_units = markdown[row.byte_start..row_end].encode_utf16().count();
        let row_weight = next_row.map_or(total_extra_weight, |next| next.preceding_extra_weight)
            - row.preceding_extra_weight;
        let row_render_cost = total_render_cost.map_or(0, |total| {
            next_row.map_or(total, |next| next.preceding_render_cost) - row.preceding_render_cost
        });
        let fits = |units, extra_weight, existing_render_cost, body_rows| {
            units + row_units <= MAX_WINDOW_UNITS &&
                table_window_weight(body_rows + 1, extra_weight + row_weight) <= MAX_WINDOW_WEIGHT &&
                // A single physical row may be more expensive than the target.
                (body_rows == 0 || existing_render_cost + row_render_cost <= MAX_COMPACT_TABLE_WINDOW_RENDER_COST)
        };
        if !fits(units, weight, render_cost, index - part_row_start) {
            if index == part_row_start || !fits(header_units, header_extra_weight, header_render_cost, 0) {
                return None;
            }
            append_part(row.byte_start, index - part_row_start, weight, part_byte_start, part_row_start)?;
            part_byte_start = row.byte_start;
            part_row_start = index;
            units = header_units;
            weight = header_extra_weight;
            render_cost = header_render_cost;
        }
        units += row_units;
        weight += row_weight;
        render_cost += row_render_cost;
    }
    append_part(table_end, table.rows.len() - part_row_start, weight, part_byte_start, part_row_start)
}

fn raw_footnote_definition_label(source: &str) -> Option<&str> {
    let source = source.strip_prefix("[^")?;
    let mut characters = source.char_indices();
    while let Some((index, character)) = characters.next() {
        if character == '\\' {
            characters.next();
        } else if character == ']' {
            return source[index..].starts_with("]:").then_some(&source[..index]);
        }
    }
    None
}

fn footnote_key(label: &str) -> String {
    label.split_ascii_whitespace().collect::<Vec<_>>().join(" ").to_lowercase().to_uppercase()
}

fn track_footnote(footnotes: &mut BTreeMap<String, FootnoteExtent>, label: &str,
    range: Range<usize>, definition_label: Option<&str>) -> Option<()> {
    let extent = footnotes.entry(footnote_key(label)).or_insert_with(|| FootnoteExtent {
        span: range.clone(), definition: None, references: Vec::new(),
    });
    if let Some(label) = definition_label {
        if extent.definition.is_some() { return None; }
        extent.definition = Some(FootnoteDefinition { label: label.to_owned(), byte_offset: range.start });
    } else {
        extent.references.push(range.start);
    }
    extent.span.start = extent.span.start.min(range.start);
    extent.span.end = extent.span.end.max(range.end);
    Some(())
}

fn preserve_footnote_groups(windows: &[Window], footnotes: &BTreeMap<String, FootnoteExtent>) -> Option<Vec<Window>> {
    let mut spans: Vec<_> = footnotes.values().map(|footnote| footnote.span.clone()).collect();
    spans.sort_unstable_by_key(|span| span.start);
    let mut spans = spans.into_iter().peekable();
    let mut result = Vec::new();
    let mut pending: Option<Window> = None;
    let mut protected_until = 0;
    for mut window in windows.iter().copied() {
        while let Some(span) = spans.next_if(|span| span.start < window.byte_end) {
            protected_until = protected_until.max(span.end);
        }
        let merging = pending.is_some() || protected_until > window.byte_end;
        if merging && (window.table.is_some() || pending.as_ref().is_some_and(|part| part.table.is_some())) {
            return None;
        }
        if let Some(previous) = pending.take() {
            window.start = previous.start;
            window.weight += previous.weight;
        }
        if merging && (window.end - window.start > MAX_WINDOW_UNITS || window.weight > MAX_WINDOW_WEIGHT) {
            return None;
        }
        if protected_until > window.byte_end {
            pending = Some(window);
        } else {
            result.push(window);
        }
    }
    pending.is_none().then_some(result)
}

fn index_headings(markdown: &str, windows: &[Window], headings: Vec<ScannedHeading>) -> Vec<IndexedHeading> {
    let mut result = Vec::with_capacity(headings.len());
    let mut headings = headings.into_iter().peekable();
    let mut byte_start = 0;
    for (index, window) in windows.iter().enumerate() {
        let mut previous_byte = byte_start;
        let mut offset = window.start;
        while let Some(heading) = headings.next_if(|heading| heading.byte_offset < window.byte_end) {
            offset += markdown[previous_byte..heading.byte_offset].encode_utf16().count();
            previous_byte = heading.byte_offset;
            result.push(IndexedHeading { window: index, offset, byte_offset: heading.byte_offset, level: heading.level,
                nested: heading.nested, text: heading.text });
        }
        if headings.peek().is_none() {
            break;
        }
        byte_start = window.byte_end;
    }
    result
}

fn source_window(windows: &[Window], byte_offset: usize) -> usize {
    windows.partition_point(|window| window.byte_end <= byte_offset)
}

fn reference_windows(windows: &[Window], mut references: Vec<usize>,
    remaining: &mut usize) -> Option<Vec<usize>> {
    references.sort_unstable();
    let mut result = Vec::new();
    for offset in references {
        let first = source_window(windows, offset);
        let mut end = first + 1;
        let next_unindexed = result.last().map_or(first, |index| first.max(index + 1));
        if next_unindexed > end { continue; }
        if let Some(table) = windows.get(first).and_then(|window| window.table).filter(|table| {
            table.row_start == 0 && (table.header_byte_start..table.header_byte_end).contains(&offset)
        }) {
            // Continuations display the first window's header, including its references.
            end += windows[end..].partition_point(|window| window.table.is_some_and(|part| part.start == table.start));
        }
        // Charge only new IDs, before expanding a header across its continuations.
        *remaining = remaining.checked_sub(end - next_unindexed)?;
        result.extend(next_unindexed..end);
    }
    Some(result)
}

fn index_footnotes(windows: &[Window], footnotes: BTreeMap<String, FootnoteExtent>,
    remaining: &mut usize) -> Option<Vec<IndexedFootnote>> {
    let mut indexed = Vec::with_capacity(footnotes.len());
    for extent in footnotes.into_values() {
        let definition = extent.definition?;
        indexed.push(IndexedFootnote {
            label: definition.label,
            definition_window: source_window(windows, definition.byte_offset),
            reference_windows: reference_windows(windows, extent.references, remaining)?,
        });
    }
    Some(indexed)
}

fn index_reference_definitions(markdown: &str, windows: &[Window],
    definitions: BTreeMap<usize, ScannedReferenceDefinition>, remaining: &mut usize) -> Option<Vec<IndexedReferenceDefinition>> {
    let mut indexed = Vec::with_capacity(definitions.len());
    let mut window = 0;
    let mut previous_byte = 0;
    let mut previous_end = 0;
    for definition in definitions.into_values() {
        let span = definition.span;
        let owner = source_window(windows, span.start);
        let descriptor = windows.get(owner)?;
        if span.end > descriptor.byte_end { return None; }
        if owner != window {
            window = owner;
            previous_byte = windows[owner - 1].byte_end;
            previous_end = descriptor.start;
        }
        let start = previous_end + markdown[previous_byte..span.start].encode_utf16().count();
        let end = start + markdown[span.clone()].encode_utf16().count();
        indexed.push(IndexedReferenceDefinition {
            start, end, window,
            reference_windows: reference_windows(windows, definition.references, remaining)?,
            context_markdown: definition.context_markdown,
        });
        previous_byte = span.end;
        previous_end = end;
    }
    Some(indexed)
}

fn reference_definition_context(source: &str, label: &str, destination: &str, title: Option<&str>) -> Option<String> {
    if !source.contains(['\r', '\n']) {
        return None;
    }
    let mut standalone = Parser::new(source);
    let matches = standalone.reference_definitions().get(label).is_some_and(|candidate| {
        candidate.dest.as_ref() == destination && candidate.title.as_deref() == title
    });
    if matches && standalone.next().is_none() {
        return None;
    }

    // Pulldown's source span can retain continuation markers from its original container.
    // Keep that span for source ownership and pass a standalone definition for cross-window parsing.
    fn append_value(markdown: &mut String, value: &str) {
        for ch in value.chars() {
            match ch {
                '&' => markdown.push_str("&amp;"),
                '<' => markdown.push_str("&lt;"),
                '>' => markdown.push_str("&gt;"),
                '"' => markdown.push_str("&quot;"),
                '\\' => markdown.push_str("&#92;"),
                '\r' => markdown.push_str("&#13;"),
                '\n' => markdown.push_str("&#10;"),
                '\t' => markdown.push_str("&#9;"),
                _ => markdown.push(ch),
            }
        }
    }
    let mut context = format!("[{label}]: <");
    append_value(&mut context, destination);
    context.push('>');
    if let Some(title) = title {
        context.push_str(" \"");
        append_value(&mut context, title);
        context.push('"');
    }
    Some(context)
}

impl DocumentReferences<'_> {
    fn record(&mut self, link_type: LinkType, id: &str, offset: usize) -> Option<()> {
        match link_type {
            LinkType::Inline | LinkType::Autolink | LinkType::Email => return Some(()),
            LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut |
            LinkType::ReferenceUnknown | LinkType::CollapsedUnknown | LinkType::ShortcutUnknown => {}
            _ => return None,
        }
        let definition = self.refdefs.get(id)?;
        self.definitions.get_mut(&(definition.span.start + self.metadata_len))?
            .references.push(self.offset + offset);
        Some(())
    }
}

fn plan_markdown(markdown: &str) -> Option<MarkdownPlan> {
    plan_markdown_impl(markdown, None)
}

fn plan_markdown_impl(markdown: &str, mut caption: Option<DocumentReferences<'_>>) -> Option<MarkdownPlan> {
    if markdown.bytes().any(|byte| matches!(byte, 0..=8 | 11 | 12 | 14..=31 | 127)) {
        return None;
    }

    let allow_sized_image_blocks = caption.is_none();
    let metadata_len = if allow_sized_image_blocks { opening_front_matter_len(markdown) } else { 0 };
    // The caption parser only sees a slice. Resolve its links against the whole
    // document and emit footnote uses even when the definition is outside it.
    let resolve = caption.as_ref().map(|context| {
        let refdefs = context.refdefs;
        move |link: BrokenLink<'_>| {
            let definition = refdefs.get(&link.reference)?;
            Some((definition.dest.clone(), "".into()))
        }
    });
    let footnote_mode = if caption.is_some() { Options::ENABLE_OLD_FOOTNOTES } else { Options::ENABLE_FOOTNOTES };
    let body = &markdown[metadata_len..];
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | footnote_mode
        | Options::ENABLE_GFM
        | Options::ENABLE_MATH
        | Options::ENABLE_WIKILINKS
        | Options::ENABLE_PLUSES_DELIMITED_METADATA_BLOCKS
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_DEFINITION_LIST;
    let parser = Parser::new_with_broken_link_callback(body, options, resolve);
    // Only the caption parser emits unresolved labels as footnotes. Look up
    // definitions lazily, once per document, including ones after the caption.
    let defined_footnotes = OnceCell::new();
    let has_footnote = |label: &str| {
        let labels = defined_footnotes.get_or_init(|| {
            if !body.contains("]:") { return BTreeSet::new(); }
            Parser::new_ext(body, options).filter_map(|event| match event {
                Event::Start(Tag::FootnoteDefinition(name)) => Some(footnote_key(&name)),
                _ => None,
            }).collect()
        });
        labels.contains(&footnote_key(label))
    };
    // The parser keeps the first definition under CommonMark label matching.
    let mut events = parser.into_offset_iter();
    let mut reference_definitions = BTreeMap::new();
    for (label, definition) in events.reference_definitions().iter() {
        if !allow_sized_image_blocks || !is_document_link(&definition.dest) { return None; }
        let span = metadata_len + definition.span.start..metadata_len + definition.span.end;
        let context_markdown = reference_definition_context(
            &markdown[span.clone()], label, &definition.dest, definition.title.as_deref());
        reference_definitions.insert(span.start, ScannedReferenceDefinition { span, references: Vec::new(), context_markdown });
    }

    let mut windows = Vec::new();
    let mut images = BTreeSet::new();
    let mut footnotes = BTreeMap::new();
    let mut headings = Vec::new();
    let mut heading_count = 0;
    let mut heading: Option<HeadingDraft> = None;
    let mut window_start = 0;
    let mut weight = if metadata_len > 0 {
        128.max(markdown[..metadata_len].encode_utf16().count().div_ceil(28) * 26)
    } else { 0 };
    let mut depth = 0usize;
    let mut block = None;
    let mut block_boundary = None;
    let mut isolated = false;
    let mut block_extra_weight = 0;
    let mut giant_table: Option<GiantTable> = None;
    let mut in_fence = false;
    let mut in_image = false;
    let mut in_link = false;
    let mut in_footnote = false;
    let mut empty_table_cell = false;
    let mut nested_empty_paragraph = false;
    let mut sized_image_block = false;
    let mut task_marker_end: Option<usize> = None;
    let report_render_cost = allow_sized_image_blocks && markdown.len() <= MAX_ISOLATED_WINDOW_BYTES;
    let mut render_cost = 0;
    while let Some((event, relative_range)) = events.next() {
        let range = metadata_len + relative_range.start..metadata_len + relative_range.end;
        let render_cost_before = render_cost;
        let starts_costed_table = depth == 0 && allow_sized_image_blocks
            && matches!(&event, Event::Start(Tag::Table(_))) && range.len() <= MAX_ISOLATED_WINDOW_BYTES;
        if report_render_cost || starts_costed_table
            || giant_table.as_ref().is_some_and(|table| table.compact_cost_start.is_some())
        {
            render_cost += render_event_cost(&event, in_fence, in_image);
        }
        if depth == 0 && matches!(&event, Event::Start(_) | Event::Rule | Event::DisplayMath(_)) {
            block_boundary = (weight > 0)
                .then(|| blank_separator_before(markdown.as_bytes(), range.start))
                .flatten()
                .filter(|&boundary| !starts_with_yaml_marker(&markdown[boundary..]));
            block_extra_weight = 0;
            // An isolated block must end at a real boundary before the next block.
            if isolated || (weight >= TARGET_WEIGHT && block_boundary.is_some()) {
                let boundary = block_boundary.take()?;
                append_window(&mut windows, &markdown[window_start..boundary], weight, isolated)?;
                window_start = boundary;
                weight = 0;
                isolated = false;
            }
        }
        match event {
            Event::Start(tag) => {
                if depth >= MAX_NESTING_DEPTH {
                    return None;
                }
                match &tag {
                    Tag::Heading { level, .. } => {
                        heading_count += 1;
                        if headings.len() < MAX_OUTLINE_HEADINGS {
                            heading = Some(HeadingDraft { byte_offset: range.start, level: *level as u8,
                                nested: depth > 0, text: HeadingText::default(), image_alt: HeadingText::default() });
                        }
                    }
                    Tag::Image { .. } => {
                        if let Some(heading) = &mut heading { heading.image_alt.append(" "); }
                    }
                    _ => {}
                }
                let mut references = DocumentReferences {
                    refdefs: events.reference_definitions(), has_footnote: &has_footnote, definitions: &mut reference_definitions,
                    footnotes: &mut footnotes, metadata_len, offset: 0, in_footnote,
                };
                if depth == 0 {
                    block = Some(match tag {
                        Tag::Paragraph => Block::Paragraph,
                        Tag::HtmlBlock if is_empty_paragraph(markdown, &range) => {
                            Block::EmptyParagraph
                        }
                        Tag::HtmlBlock if allow_sized_image_blocks => {
                            let (paths, extra_weight) = parse_sized_image_block(
                                markdown, range, false, &mut headings, &mut heading_count, references)?;
                            block_extra_weight += extra_weight;
                            images.extend(paths);
                            sized_image_block = true;
                            Block::SizedImageGroup
                        }
                        Tag::Heading { id: None, classes, attrs, .. }
                            if classes.is_empty() && attrs.is_empty() => Block::Heading,
                        Tag::Table(alignments) if alignments.len() <= MAX_TABLE_COLUMNS => {
                            let oversized = range.len() > MAX_ISOLATED_WINDOW_BYTES;
                            if allow_sized_image_blocks {
                                let byte_start = physical_line_start(markdown.as_bytes(), range.start);
                                if range.end - byte_start > MAX_VIRTUAL_TABLE_BYTES { return None; }
                                giant_table = Some(GiantTable { byte_start, rows: Vec::new(),
                                    compact_cost_start: (!oversized).then_some(render_cost_before) });
                            }
                            Block::Table { rows: 0 }
                        }
                        Tag::List(_) | Tag::BlockQuote(None) => Block::Container { items: 0, rows: 0 },
                        Tag::FootnoteDefinition(label) if allow_sized_image_blocks => {
                            let source_label = raw_footnote_definition_label(&markdown[range.clone()])?;
                            track_footnote(&mut footnotes, &label, range.clone(), Some(source_label))?;
                            in_footnote = true;
                            Block::Container { items: 0, rows: 0 }
                        }
                        Tag::CodeBlock(CodeBlockKind::Fenced(info)) if is_fence_language(&info) => {
                            in_fence = true;
                            Block::CodeBlock
                        }
                        _ => return None,
                    });
                } else {
                    let mut record_reference = |link_type, id: &str| match caption.as_mut() {
                        Some(document) => document.record(link_type, id, range.start),
                        None => references.record(link_type, id, range.start),
                    };
                    match tag {
                        Tag::TableHead | Tag::TableRow => {
                            if let Some(Block::Table { rows } | Block::Container { rows, .. }) = &mut block {
                                *rows += 1;
                            }
                            if matches!(tag, Tag::TableRow) {
                                if let Some(table) = &mut giant_table {
                                    table.rows.push(TableRow {
                                        byte_start: physical_line_start(markdown.as_bytes(), range.start),
                                        preceding_extra_weight: block_extra_weight,
                                        preceding_render_cost: render_cost_before,
                                    });
                                }
                            }
                        }
                        Tag::TableCell => {
                            // Milkdown also uses this marker as the entire content of an empty cell.
                            empty_table_cell = markdown[range].trim_matches([' ', '\t']) == "<br />";
                        }
                        Tag::List(_) | Tag::Paragraph | Tag::BlockQuote(None)
                            if matches!(block, Some(Block::Container { .. })) => {}
                        Tag::Heading { id: None, classes, attrs, .. }
                            if matches!(block, Some(Block::Container { .. })) && classes.is_empty() && attrs.is_empty() => {}
                        Tag::Table(alignments)
                            if matches!(block, Some(Block::Container { .. })) && alignments.len() <= MAX_TABLE_COLUMNS => {}
                        Tag::Item => {
                            let Some(Block::Container { items, .. }) = &mut block else { return None; };
                            *items += 1;
                            task_marker_end = None;
                        }
                        Tag::HtmlBlock if matches!(block, Some(Block::Container { .. })) &&
                            matches!(&markdown[range.clone()], "<br />" | "<br />\n" | "<br />\r\n" | "<br />\r") => {
                                nested_empty_paragraph = true;
                            }
                        Tag::HtmlBlock if allow_sized_image_blocks && matches!(block, Some(Block::Container { .. })) => {
                            let (paths, extra_weight) = parse_sized_image_block(
                                markdown, range, true, &mut headings, &mut heading_count, references)?;
                            block_extra_weight += extra_weight;
                            images.extend(paths);
                            sized_image_block = true;
                        }
                        Tag::CodeBlock(CodeBlockKind::Fenced(info))
                            if matches!(block, Some(Block::Container { .. })) && is_fence_language(&info) => {
                                in_fence = true;
                            }
                        Tag::Image { link_type, dest_url, id, .. }
                            if !in_image && !matches!(link_type, LinkType::Autolink | LinkType::Email)
                                && (is_local_bitmap_path(&dest_url) || is_remote_image(&dest_url)) => {
                                record_reference(link_type, &id)?;
                                if is_local_bitmap_path(&dest_url) { images.insert(dest_url.into_string()); }
                                block_extra_weight += 200;
                                in_image = true;
                            }
                        Tag::Link { link_type, dest_url, id, .. }
                            if !in_link && is_document_link(&dest_url) => {
                                record_reference(link_type, &id)?;
                                in_link = true;
                            }
                        Tag::Emphasis | Tag::Strong | Tag::Strikethrough => {}
                        _ => return None,
                    }
                }
                depth += 1;
            }
            Event::End(tag) => {
                match tag {
                    TagEnd::TableCell => empty_table_cell = false,
                    TagEnd::CodeBlock => in_fence = false,
                    TagEnd::Image => in_image = false,
                    TagEnd::Link => in_link = false,
                    TagEnd::Heading(_) => {
                        if let Some(heading) = heading.take() { headings.push(heading.finish()); }
                    }
                    TagEnd::FootnoteDefinition => in_footnote = false,
                    TagEnd::HtmlBlock => {
                        nested_empty_paragraph = false;
                        sized_image_block = false;
                    }
                    TagEnd::Item => task_marker_end = None,
                    _ => {}
                }
                depth -= 1;
                if depth == 0 {
                    let completed = block.take()?;
                    let virtual_table = giant_table.take().filter(|table| table.compact_cost_start.is_none_or(|start| {
                        table.rows.len() > 1 && render_cost - start > MAX_COMPACT_TABLE_WINDOW_RENDER_COST
                    }));
                    if let Some(table) = virtual_table {
                        let previous_window_count = windows.len();
                        let table_render_cost = table.compact_cost_start.map(|_| render_cost);
                        let prelude = &markdown[window_start..table.byte_start];
                        // Keep independent blocks outside every row window. Reference definitions
                        // own source bytes even when they contribute no render weight.
                        let definition_prelude = weight == 0
                            && prelude.bytes().any(|byte| !byte.is_ascii_whitespace());
                        let table_window_start = if weight > 0 || definition_prelude {
                            append_window(&mut windows, prelude, weight.max(1), definition_prelude)?;
                            table.byte_start
                        } else {
                            window_start
                        };
                        // Keep any remaining whitespace at EOF attached to the last table window.
                        let table_end = if markdown[range.end..].bytes().all(|byte| byte.is_ascii_whitespace()) {
                            markdown.len()
                        } else {
                            range.end
                        };
                        if append_giant_table(&mut windows, markdown, table, table_window_start, table_end,
                            block_extra_weight, table_render_cost).is_some()
                        {
                            window_start = table_end;
                            weight = 0;
                            isolated = false;
                            continue;
                        }
                        if table_render_cost.is_none() || report_render_cost { return None; }
                        // A large cell can exceed the row-window budget. Keep the existing isolated-table admission.
                        windows.truncate(previous_window_count);
                    }
                    // A sized HTML image group, including its reparsed caption, keeps the ordinary limits.
                    let allow_isolated = allow_sized_image_blocks && !matches!(completed, Block::SizedImageGroup);
                    let added = completed.weight(&markdown[range.clone()]) + block_extra_weight;
                    if weight > 0 && (weight + added > MAX_WINDOW_WEIGHT
                        || exceeds_regular_window_units(&markdown[window_start..range.end]))
                    {
                        let boundary = block_boundary?;
                        append_window(&mut windows, &markdown[window_start..boundary], weight, false)?;
                        window_start = boundary;
                        weight = 0;
                    }
                    weight += added;
                    isolated = weight > MAX_WINDOW_WEIGHT
                        || exceeds_regular_window_units(&markdown[window_start..range.end]);
                    if isolated && !allow_isolated {
                        return None;
                    }
                }
            }
            // GFM literal autolinks are text here. The Web parser classifies them and gates link actions.
            Event::Text(value) => {
                if let Some(heading) = &mut heading { heading.append(&value, in_image); }
            }
            Event::FootnoteReference(label) if !in_footnote && depth > 0 => {
                if let Some(context) = caption.as_mut() {
                    if !(context.has_footnote)(&label) {
                        if let Some(heading) = &mut heading { heading.append(&markdown[range], in_image); }
                        continue;
                    }
                    if context.in_footnote { return None; }
                    track_footnote(context.footnotes, &label, context.offset + range.start..context.offset + range.end, None)?;
                } else {
                    track_footnote(&mut footnotes, &label, range, None)?;
                }
                block_extra_weight += 12;
            }
            Event::TaskListMarker(_) if matches!(block, Some(Block::Container { .. })) => {
                task_marker_end = Some(range.end);
            }
            Event::Rule if depth == 0 => {
                weight += 48;
                if weight > MAX_WINDOW_WEIGHT { return None; }
            }
            Event::Rule if matches!(block, Some(Block::Container { .. })) => {}
            Event::DisplayMath(value) => {
                let added = 72 + value.lines().count() * 32;
                if depth == 0 {
                    weight += added;
                    if weight > MAX_WINDOW_WEIGHT { return None; }
                } else {
                    block_extra_weight += added;
                }
            }
            Event::InlineMath(_) if depth > 0 => { block_extra_weight += 18; }
            Event::Html(_) if nested_empty_paragraph || sized_image_block || (depth == 1 && matches!(block, Some(Block::EmptyParagraph))) => {}
            Event::InlineHtml(value) if value.as_ref() == "<br />" && (empty_table_cell ||
                task_marker_end.is_some_and(|marker| marker <= range.start &&
                    markdown[marker..range.start].bytes().all(|byte| matches!(byte, b' ' | b'\t')) &&
                    markdown.as_bytes().get(range.end).is_none_or(|&byte| is_line_break(byte)))) => {}
            Event::InlineHtml(value) if depth > 0 => {
                let (path, after) = parse_sized_image_tag(&value)?;
                if !after.is_empty() { return None; }
                images.insert(path);
                block_extra_weight += 200;
            }
            Event::Code(value) => {
                if let Some(heading) = &mut heading { heading.append(&value, in_image); }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(heading) = &mut heading { heading.append(" ", in_image); }
            }
            _ => return None,
        }
    }

    if weight == 0 && !reference_definitions.is_empty() && window_start != markdown.len() {
        // A window containing only definitions still owns source bytes.
        weight = 1;
    }
    if window_start != markdown.len() || windows.is_empty() {
        append_window(&mut windows, &markdown[window_start..], weight, isolated)?;
    }
    if footnotes.values().any(|extent| extent.definition.is_none()) {
        return None;
    }
    let windows = if footnotes.is_empty() {
        windows
    } else {
        // Keep close definitions local when possible. Distant definitions are
        // resolved by the editor through the index without growing a window.
        preserve_footnote_groups(&windows, &footnotes)
            .or_else(|| allow_sized_image_blocks.then_some(windows))?
    };
    let headings = index_headings(markdown, &windows, headings);
    let mut remaining = MAX_REFERENCE_WINDOW_ENTRIES;
    let reference_definitions = index_reference_definitions(markdown, &windows, reference_definitions, &mut remaining)?;
    let footnotes = index_footnotes(&windows, footnotes, &mut remaining)?;
    Some(MarkdownPlan { windows, render_cost: report_render_cost.then_some(render_cost), images,
        headings, heading_count, reference_definitions, footnotes })
}

fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\0'..='\u{1f}' | '\u{2028}' | '\u{2029}' => {
                write!(out, "\\u{:04x}", character as u32).unwrap();
            }
            _ => out.push(character),
        }
    }
    out.push('"');
}

fn push_json_numbers(out: &mut String, values: &[usize]) {
    out.push('[');
    for (index, value) in values.iter().enumerate() {
        if index > 0 { out.push(','); }
        write!(out, "{value}").unwrap();
    }
    out.push(']');
}

fn plan_json(markdown: &str) -> String {
    let mut out = String::from("{\"windows\":[");
    let plan = plan_markdown(markdown);
    if let Some(plan) = &plan {
        for (index, window) in plan.windows.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            write!(
                out,
                "{{\"start\":{},\"end\":{},\"weight\":{}",
                window.start, window.end, window.weight,
            )
            .unwrap();
            if let Some(table) = &window.table {
                write!(out, ",\"table\":{{\"start\":{},\"headerEnd\":{},\"rowStart\":{}}}",
                    table.start, table.header_end, table.row_start).unwrap();
            }
            out.push('}');
        }
    }
    out.push_str("],\"headings\":[");
    if let Some(plan) = &plan {
        for (index, heading) in plan.headings.iter().enumerate() {
            if index > 0 { out.push(','); }
            write!(out, "{{\"window\":{},\"offset\":{},\"level\":{},\"nested\":{},\"text\":",
                heading.window, heading.offset, heading.level, heading.nested).unwrap();
            push_json_string(&mut out, &heading.text);
            out.push('}');
        }
    }
    write!(out, "],\"headingCount\":{},\"referenceDefinitions\":[",
        plan.as_ref().map_or(0, |plan| plan.heading_count)).unwrap();
    if let Some(plan) = &plan {
        for (index, definition) in plan.reference_definitions.iter().enumerate() {
            if index > 0 { out.push(','); }
            write!(out, "{{\"start\":{},\"end\":{},\"window\":{},\"referenceWindows\":",
                definition.start, definition.end, definition.window).unwrap();
            push_json_numbers(&mut out, &definition.reference_windows);
            if let Some(context) = &definition.context_markdown {
                out.push_str(",\"contextMarkdown\":");
                push_json_string(&mut out, context);
            }
            out.push('}');
        }
    }
    out.push_str("],\"footnotes\":[");
    if let Some(plan) = &plan {
        for (index, footnote) in plan.footnotes.iter().enumerate() {
            if index > 0 { out.push(','); }
            out.push_str("{\"label\":");
            push_json_string(&mut out, &footnote.label);
            write!(out, ",\"definitionWindow\":{},\"referenceWindows\":", footnote.definition_window).unwrap();
            push_json_numbers(&mut out, &footnote.reference_windows);
            out.push('}');
        }
    }
    out.push(']');
    if let Some(cost) = plan.as_ref().and_then(|plan| plan.render_cost) {
        write!(out, ",\"renderCost\":{cost}").unwrap();
    }
    out.push_str(",\"images\":[");
    if let Some(plan) = plan {
        for (index, image) in plan.images.iter().enumerate() {
            if index > 0 { out.push(','); }
            push_json_string(&mut out, image);
        }
    }
    out.push_str("]}");
    out
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wenfolio_plan_large_markdown(bytes: *const u8, size: usize) -> *mut c_char {
    if bytes.is_null() || size > MAX_MARKDOWN_BYTES {
        return ptr::null_mut();
    }
    let bytes = unsafe { slice::from_raw_parts(bytes, size) };
    let Ok(markdown) = str::from_utf8(bytes) else {
        return ptr::null_mut();
    };
    CString::new(plan_json(markdown)).unwrap().into_raw()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wenfolio_free_markdown_plan(value: *mut c_char) {
    if !value.is_null() {
        drop(unsafe { CString::from_raw(value) });
    }
}

#[cfg(test)]
mod tests;
