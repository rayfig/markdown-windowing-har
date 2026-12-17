use super::*;

fn index_markdown(markdown: &str) -> Option<Vec<Window>> {
    plan_markdown(markdown).map(|plan| plan.windows)
}

fn assert_partition(markdown: &str, windows: &[Window]) {
    let units: Vec<_> = markdown.encode_utf16().collect();
    let mut cursor = 0;
    let mut rebuilt = String::new();
    for window in windows {
        assert_eq!(window.start, cursor);
        assert!(window.end > cursor);
        assert!(window.weight > 0);
        rebuilt.push_str(&String::from_utf16(&units[cursor..window.end]).unwrap());
        cursor = window.end;
    }
    assert_eq!(cursor, units.len());
    assert_eq!(rebuilt, markdown);
}

#[test]
fn preserves_utf16_and_crlf_and_uses_complete_blocks() {
    let chapter = "  ## 你好🐈\r\n\r\n正文🧪与 **加粗**、_斜体_、`语法`。\r\n\r\n";
    let table = "| 列 1 | 列 2 |\r\n| ---: | --- |\r\n| 1 | ~~文字~~ |\r\n\r\n";
    let markdown = format!("\r\n{}{}  ", chapter.repeat(5), table.repeat(60));
    let windows = index_markdown(&markdown).unwrap();
    assert!(windows.len() > 2);
    assert_partition(&markdown, &windows);
    let units: Vec<_> = markdown.encode_utf16().collect();
    for window in windows.iter().skip(1) {
        let text = String::from_utf16(&units[window.start..window.end]).unwrap();
        assert!(text.starts_with("| 列 1 | 列 2 |") || text.starts_with("  ## "));
    }
}

#[test]
fn indexes_headings_with_utf16_offsets_in_their_final_windows() {
    let markdown = format!(
        "---\r\ntitle: 元数据🐈\r\n---\r\n\r\n# 首页\r\n\r\n{}\r\n\r\n**大纲** `code` &amp; 续行\r\n----\r\n\r\n> ### [链接](./文档.md) ~~划线~~\r\n\r\n####\r\n\r\n```markdown\r\n# 示例\r\n```\r\n",
        "字🧪".repeat(550),
    );
    let windows = index_markdown(&markdown).unwrap();
    assert!(windows.len() > 1);
    let plan = plan_json(&markdown);
    assert!(plan.contains("\"headingCount\":4"), "{plan}");
    for (syntax, level, nested, title) in [
        ("# 首页", 1, false, "首页"),
        ("**大纲**", 2, false, "大纲 code & 续行"),
        ("### [链接]", 3, true, "链接 划线"),
        ("####", 4, false, ""),
    ] {
        let start = markdown.find(syntax).unwrap();
        let offset = markdown[..start].encode_utf16().count();
        let window = windows.iter().position(|window| window.end > offset).unwrap();
        let item = format!(
            "{{\"window\":{window},\"offset\":{offset},\"level\":{level},\"nested\":{nested},\"text\":\"{title}\"}}",
        );
        assert!(plan.contains(&item), "missing {item} in {plan}");
    }
}

#[test]
fn indexes_headings_after_a_sized_image_in_original_order_and_coordinates() {
    let markdown = format!(
        "<img src=\"封面🐈.png\" alt=\"cover\" width=\"320\">\r\n# 中间标题🐈\r\n\r\n## 后续标题\r\n\r\n{}",
        "继续编辑原文，段落不变。\r\n\r\n".repeat(5_000),
    );
    assert!(markdown.len() > 128 * 1024);
    let plan = plan_markdown(&markdown).expect("sized image and headings retain a windowed plan");
    assert!(plan.windows.len() > 1);
    assert_partition(&markdown, &plan.windows);
    assert_eq!(plan.heading_count, 2);
    let [first, second] = plan.headings.as_slice() else { panic!("expected both headings") };
    for (heading, marker, level, text) in [
        (first, "# 中间标题", 1, "中间标题🐈"),
        (second, "## 后续标题", 2, "后续标题"),
    ] {
        let start = markdown.find(marker).unwrap();
        assert_eq!(heading.offset, markdown[..start].encode_utf16().count());
        assert_eq!(heading.window, 0);
        assert_eq!(heading.level, level);
        assert_eq!(heading.text, text);
        assert!(!heading.nested);
    }
}

#[test]
fn indexes_references_in_markdown_after_a_sized_image() {
    let filler = format!("{}\n\n", "字🐈".repeat(550)).repeat(3);
    let markdown = format!(
        "---\ntitle: 图🐈\n---\n\n{filler}<img src='a.png' alt='a' width='320'>\n![图][PIC] 与 [站点][] 和 [手册]\n\n{filler}末段\n\n[pic]: b.png\n[站点]: https://example.org/\n[手册]: guide.md\n",
    );
    let plan = plan_markdown(&markdown).expect("independent caption with document references");
    assert_partition(&markdown, &plan.windows);
    assert!(plan.images.contains("a.png") && plan.images.contains("b.png"));
    let offset = markdown[..markdown.find("![图]").unwrap()].encode_utf16().count();
    let window = plan.windows.iter().position(|w| w.end > offset).unwrap();
    assert!(window > 0);
    assert_eq!(plan.reference_definitions.len(), 3);
    for definition in &plan.reference_definitions {
        assert!(definition.window > window);
        assert_eq!(definition.reference_windows, [window]);
    }
}

#[test]
fn indexes_distant_footnotes_after_a_sized_image() {
    let filler = format!("{}\r\n\r\n", "字🐈".repeat(550)).repeat(5);
    let markdown = format!("<img src='a.png' alt='a' width='320'>\r\n正文[^n]\r\n\r\n{filler}[^N]: 注释\r\n");
    let plan = plan_markdown(&markdown).unwrap();
    assert_partition(&markdown, &plan.windows);
    let [note] = plan.footnotes.as_slice() else { panic!("expected one footnote") };
    assert_eq!(note.reference_windows, [0]);
    assert!(note.definition_window > 0);
    assert_eq!(note.label, "N");
}

#[test]
fn keeps_unresolved_footnotes_literal_after_a_sized_image() {
    let body = "测试大文档内容。\n\n".repeat(9000);
    for tail in ["", "[^N]: 有定义的脚注\n"] {
        let markdown = format!(
            "<img src='a.png' alt='a' width='320'>\n# 标题[^missing]\n正文[^missing] 与注释[^n]\n\n{body}{tail}",
        );
        let plan = plan_markdown(&markdown).expect("undefined footnote labels are literal text");
        assert!(plan.windows.len() > 1);
        assert_partition(&markdown, &plan.windows);
        assert_eq!(plan.headings[0].text, "标题[^missing]");
        if tail.is_empty() {
            assert!(plan.footnotes.is_empty());
        } else {
            let [note] = plan.footnotes.as_slice() else { panic!("expected only the defined footnote") };
            assert_eq!(note.label, "N");
            assert_eq!(note.reference_windows, [0]);
        }
    }
}

#[test]
fn rejects_hidden_definitions_and_invalid_image_paths_after_a_sized_image() {
    for text in ["[^n]: 注释\n\n正文[^n]", "[pic]: b.png\n\n![图][pic]", "![图][pic]\n\n[pic]: ../bad.png"] {
        let markdown = format!("<img src='a.png' alt='a' width='320'>\n{text}\n");
        assert!(plan_markdown(&markdown).is_none(), "{markdown}");
    }
}

#[test]
fn accepts_only_the_standalone_milkdown_empty_paragraph_spelling() {
    for markdown in [
        "<br />",
        "<br />\n",
        "\n<br />\n\n后文",
        "前文\r\n\r\n<br />\r\n\r\n# 标题",
        "前文\n\n<br />\n\n<br />\n\n后文",
    ] {
        let windows = index_markdown(markdown).unwrap_or_else(|| panic!("rejected {markdown:?}"));
        assert_partition(markdown, &windows);
    }

    let markdown = format!("{}\n\n<br />\n\n后文", "a".repeat(1_580));
    let windows = index_markdown(&markdown).unwrap();
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[0].end, 1_582);
    assert_partition(&markdown, &windows);
}

#[test]
fn rejects_html_that_cannot_represent_an_independent_empty_paragraph() {
    for markdown in [
        "<br>",
        "<br/>",
        "<BR />",
        "<br id=\"x\" />",
        "<br /> ",
        " <br />",
        "<br /><br />",
        "<br />\n<br />",
        "<br />\n# Still in the HTML block",
        "# Before without a blank line\n<br />",
        "inline <br /> tag",
        "<br />\n\n<script>text</script>",
    ] {
        assert!(index_markdown(markdown).is_none(), "admitted {markdown:?}");
    }
}

#[test]
fn admits_milkdown_empty_table_cells_without_allowing_arbitrary_inline_html() {
    let markdown = "## chapter\n\nbody\n\n| <br /> | <br /> |\n| :----- | :----- |\n| <br /> | <br /> |\n";
    let windows = index_markdown(markdown).unwrap();
    assert_partition(markdown, &windows);

    for cell in ["<br />内容", "<br /><br />", "<br id=\"x\" />", "<br/>", "<img src=\"x\">"] {
        let markdown = format!("| 字段 |\n| ---- |\n| {cell} |\n");
        assert!(index_markdown(&markdown).is_none(), "admitted {markdown:?}");
    }
}

#[test]
fn recognizes_milkdown_empty_list_items_and_quotes_without_allowing_other_nested_html() {
    for markdown in ["before\n\n* <br />\n", "before\n\n* [ ] <br />\n", "before\n\n> <br />\n"] {
        let windows = index_markdown(markdown).unwrap_or_else(|| panic!("rejected {markdown:?}"));
        assert_partition(markdown, &windows);
    }
    for markdown in [
        "> <br id=\"x\" />\n", "> <br /><br />\n", "> <br />\n> <em>raw</em>\n",
        "* <img src=\"./a.png\">\n", "* [ ] <br />夹带文字\n", "* [ ] <br/>\n",
    ] {
        assert!(index_markdown(markdown).is_none(), "admitted {markdown:?}");
    }
}

#[test]
fn rejects_documents_with_nonlocal_or_unsupported_constructs() {
    for markdown in [
        "[reference]\n\n[reference]: javascript:example\n",
        "Text only\n\n[unused]: javascript:example\n",
        "text \n\n<script>ordinary-text</script>\n",
        "paragraph <img src=\"./local.png\">\n",
        "[inline](javascript:example)\n",
        "Use a Wiki [[link]] here.\n",
        "+++\ntitle: Unsupported metadata delimiter\n+++\n\nSome text.\n",
        "    indented code without a fence\n",
    ] {
        assert!(index_markdown(markdown).is_none(), "admitted {markdown:?}");
    }
}

#[test]
fn preserves_text_and_gfm_bare_links_in_large_documents() {
    let prose = "Ordinary paragraph to exercise large-document windowing.\r\n\r\n".repeat(2_400);
    for line in [
        "Use release@2026 as the identifier.",
        "The literal prefix is www.",
        "Visit https://example.org for help.",
        "Visit www.example.org for help.",
        "Send mail to name@example.org.",
    ] {
        let markdown = format!("{prose}{line}\r\n");
        assert!(markdown.len() > MAX_ISOLATED_WINDOW_BYTES);
        let plan = plan_markdown(&markdown).expect(line);
        assert_partition(&markdown, &plan.windows);
        assert!(plan.windows.len() > 1);
        assert!(plan.reference_definitions.is_empty());
        assert!(plan.images.is_empty());
    }
}

#[test]
fn indexes_first_reference_definitions_and_effective_link_and_image_windows() {
    let middle = format!("{}\r\n\r\n", "汉🐈".repeat(550)).repeat(2);
    let first_definition = "[Site]: https://example.org/\r\n  \"站点\"";
    let image_definition = "[Pic]: ./images/本地.png";
    let markdown = format!(
        "[完整][SITE]、[site][]、[site]，![插图][pic]\r\n\r\n{middle}{first_definition}\r\n{image_definition}\r\n\r\n末段 [site]。\r\n\r\n[site]: https://example.net/\r\n",
    );
    let windows = index_markdown(&markdown).expect("reference definitions are admissible");
    assert_partition(&markdown, &windows);
    assert!(windows.len() >= 2);
    let plan = plan_json(&markdown);
    let reference_windows = format!("[0,{}]", windows.len() - 1);
    for (definition, references) in [(first_definition, reference_windows.as_str()), (image_definition, "[0]")] {
        let byte_start = markdown.find(definition).unwrap();
        let start = markdown[..byte_start].encode_utf16().count();
        let end = start + definition.encode_utf16().count();
        let window = windows.iter().position(|window| window.end > start).unwrap();
        assert!(plan.contains(&format!(
            "{{\"start\":{start},\"end\":{end},\"window\":{window},\"referenceWindows\":{references}}}",
        )), "{plan}");
    }
    assert!(plan.contains("\"images\":[\"./images/本地.png\"]"), "{plan}");
    let duplicated = markdown.rfind("[site]:").unwrap();
    assert!(!plan.contains(&format!("\"start\":{}", markdown[..duplicated].encode_utf16().count())), "{plan}");
    for markdown in [
        "![图][i]\n\n[i]: http://example.org/image.png\n",
        "![图][i]\n\n[i]: ../image.png\n",
        "[链接][site]\n\n[site]: java&#x73;cript:example\n",
    ] {
        assert!(index_markdown(markdown).is_none(), "admitted {markdown:?}");
    }
}

#[test]
fn supplies_standalone_context_for_a_multiline_definition_in_a_block_quote() {
    let label = r"a\]b";
    let raw = format!("[{label}]: <https://example.org/a?x=&amp;copy;>\r\n> \"标题 &quot;一&quot;\r\n> 下一行\"");
    let filler = format!("{}\r\n\r\n", "汉🐈".repeat(550)).repeat(40);
    let markdown = format!("开篇🐈\r\n\r\n> {raw}\r\n\r\n{filler}[末段][{label}]\r\n");
    let plan = plan_markdown(&markdown).unwrap();
    assert_partition(&markdown, &plan.windows);
    let [definition] = plan.reference_definitions.as_slice() else { panic!("expected one definition") };
    let start = markdown[..markdown.find(&raw).unwrap()].encode_utf16().count();
    assert_eq!((definition.start, definition.end), (start, start + raw.encode_utf16().count()));
    assert_eq!(definition.window, 0);
    assert_eq!(definition.reference_windows, [plan.windows.len() - 1]);

    let reference_parser = Parser::new(&markdown);
    let original = reference_parser.reference_definitions().get(label).unwrap();
    let context = definition.context_markdown.as_deref().expect("block quote continuation markers need standalone context");
    let mut standalone = Parser::new(context);
    let reconstructed = standalone.reference_definitions().get(label).unwrap();
    assert_eq!(reconstructed.dest, original.dest);
    assert_eq!(reconstructed.title, original.title);
    assert!(standalone.next().is_none());
    assert!(plan_json(&markdown).contains("\"contextMarkdown\":"));
}

#[test]
fn keeps_nested_bulleted_ordered_and_task_lists_in_one_window() {
    let list = "- 一层\n  1. 有序项\n  2. **有序项**\n- [x] 已完成\n- [ ] 待处理\n  - 嵌套项\n\n";
    let before = format!("{}\n\n", "字".repeat(1_580));
    let markdown = format!("{before}{list}# 后续标题\n");
    let windows = index_markdown(&markdown).unwrap();
    assert_partition(&markdown, &windows);
    let before_end = before.encode_utf16().count();
    let list_end = before_end + list.encode_utf16().count();
    assert_eq!(windows[0].end, before_end);
    assert!(!windows.iter().any(|window| (before_end + 1..list_end).contains(&window.end)));
}

#[test]
fn fenced_code_retains_language_and_does_not_treat_its_text_as_links_or_html() {
    let code = "````typescript\r\nlet url = \"https://example.invalid/路径\";\r\n<div>字面文本</div>\r\n- Markdown 示例\r\n```\r\n````\r\n";
    let before = format!("{}\r\n\r\n", "字".repeat(1_580));
    let markdown = format!("{before}{code}\r\n# 后续标题\r\n");
    let windows = index_markdown(&markdown).unwrap();
    assert_partition(&markdown, &windows);
    assert_eq!(windows[0].end, before.encode_utf16().count());

    let long = format!("```text\n{}\n```\n", "a".repeat(128 * 1024));
    assert!(index_markdown(&long).is_none());
}

#[test]
fn accepts_relative_bitmap_images_and_rejects_unsafe_or_unsupported_destinations() {
    for destination in ["pic.png", "./assets/图片.webp", "assets/%E4%B8%AD%20%E6%96%87.GIF"] {
        let markdown = format!("![替代文本]({destination})\n");
        let windows = index_markdown(&markdown).unwrap_or_else(|| panic!("rejected {markdown:?}"));
        assert_partition(&markdown, &windows);
    }

    for unsafe_destination in [
        "http://example.invalid/a.png", "//remote/a.png", "file:///a.png", "/a.png", "../a.png",
        "./assets/../a.png", "assets/%2e%2e/a.png", "assets/%252e%252e/a.png", "assets/%5ca.png",
        "assets/%00a.png", "a.png#fragment", "a.png?query", "assets//a.png", "a.svg", "a.png/",
    ] {
        let markdown = format!("![替代文本]({unsafe_destination})\n");
        assert!(index_markdown(&markdown).is_none(), "admitted {markdown:?}");
    }
}

#[test]
fn plan_returns_deduplicated_image_destinations_and_ignores_example_syntax_in_code() {
    let markdown = "![图](./assets/real.png)\n\n![重复](./assets/real.png)\n\n```markdown\n![示例](example.png)\n```\n";
    let plan = plan_json(markdown);
    assert!(plan.ends_with(r#""images":["./assets/real.png"]}"#), "{plan}");
}

#[test]
fn accepts_resized_local_images_and_never_admits_active_html() {
    let standalone = "<img src=\"./images/a&amp;b.png\" alt=\"查看图像\" width=\"640\">\n\n后面的文本\n";
    let plan = plan_markdown(standalone).unwrap();
    assert!(plan.images.contains("./images/a&b.png"));
    assert!(index_markdown("前 <img src='./photo.jpg' alt='相片' width='300' /> 后\n").is_some());
    assert!(index_markdown("| 图像 |\n| --- |\n| <img src='x.png' alt='&#124;' width='320'> |\n").is_some());
    let caption = plan_markdown("<img src='x.png' alt='例' width='320'> **简介** ![图](y.png)\n").unwrap();
    assert!(caption.images.contains("x.png") && caption.images.contains("y.png"));
    let oversized_group = "<img src='x.png' alt='例' width='320'>\n".repeat(18);
    assert!(index_markdown(&oversized_group).is_none());
    for html in [
        "<img src='x.png' alt='例' width='8193'>\n",
        "<img src='x.png' alt='例' width='30' onclick='x'>\n",
        "<img src='x.png' src='y.png' alt='例' width='30'>\n",
        "<img src='../x.png' alt='例' width='30'>\n",
        "<img src='x.png' alt='例' width='30'><script>x</script>\n",
    ] {
        assert!(index_markdown(html).is_none(), "{html}");
    }
}

#[test]
fn retains_https_remote_references_without_collecting_them_as_local_attachments() {
    let image = "![可选网络图](https://images.example.com/get?id=123&size=large)\n";
    assert!(plan_markdown(image).unwrap().images.is_empty());
    for source in [
        "http://images.example.com/a.png", "https://user:password@images.example.com/a.png",
        "https://images.example.com:0/a.png", "https://example..com/a.png",
    ] {
        assert!(index_markdown(&format!("![图片]({source})\n")).is_none(), "{source}");
    }
}

#[test]
fn keeps_blockquotes_together_and_admits_thematic_breaks() {
    let before = format!("{}\n\n", "字".repeat(1_580));
    let quote = "> 引用文本\n>\n> - 项目一\n> - 项目二\n>\n> ```text\n> 字面内容\n> ```\n\n";
    let markdown = format!("{before}{quote}***\n\n正文\n");
    let windows = index_markdown(&markdown).unwrap();
    assert_partition(&markdown, &windows);
    assert_eq!(windows[0].end, before.encode_utf16().count());
    assert_eq!(windows[1].end, markdown.encode_utf16().count());
    assert!(index_markdown("> <script>arbitrary HTML</script>\n").is_none());
}

#[test]
fn permits_document_links_and_rejects_navigation_schemes_outside_existing_policy() {
    for destination in ["https://example.invalid/path?one=1&two=2", "http://[::1]:8080/docs", "../同级.md", "#标题", "mailto:test@example.invalid"] {
        let markdown = format!("[查看]({destination})\n");
        let windows = index_markdown(&markdown).unwrap_or_else(|| panic!("rejected {markdown:?}"));
        assert_partition(&markdown, &windows);
    }
    for destination in [
        "javascript:alert%281%29", "javasc&#114;ipt:example", "https:///", "https://host:65536/", "https://:80/",
        "ftp://example.invalid/a.md", "//example.invalid/a.md", "file:///a.md", "data:text/html,bogus",
        "https://example.invalid&#10;", "https://host%0a/path", "https://host%5Cescape",
    ] {
        let markdown = format!("[查看]({destination})\n");
        assert!(index_markdown(&markdown).is_none(), "admitted {markdown:?}");
    }
}

#[test]
fn opening_yaml_and_math_preserve_source_for_the_window_renderer() {
    let markdown = "---\r\ntitle: 示例\r\nlink: https://example.invalid\r\n---\r\n\r\n行内 $x + 1$。\r\n\r\n$$\r\n\\frac{a}{b}\r\n$$\r\n";
    let windows = index_markdown(markdown).unwrap();
    assert_partition(markdown, &windows);
}

#[test]
fn later_window_does_not_start_at_a_thematic_break_that_looks_like_opening_yaml() {
    let before = format!("{}\n\n", "字".repeat(1_580));
    let markdown = format!("{before}---\ntitle: 中间的普通正文\n\n---\n\n后续段落\n");
    let windows = index_markdown(&markdown).unwrap();
    assert_partition(&markdown, &windows);
    assert_ne!(windows[0].end, before.encode_utf16().count());
}

#[test]
fn merges_adjacent_windows_to_keep_footnote_references_and_definition_together() {
    let before = format!("{}\n\n", "字".repeat(1_580));
    let body = format!("引用 [^wf-123]。\n\n{}\n\n", "文".repeat(1_580));
    let markdown = format!("{before}{body}[^wf-123]: 注释正文\n\n尾段再次引用 [^wf-123]。\n");
    let windows = index_markdown(&markdown).unwrap();
    assert_partition(&markdown, &windows);
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[0].end, before.encode_utf16().count());
    assert_eq!(windows[1].end, markdown.encode_utf16().count());
}

#[test]
fn rejects_duplicate_footnote_definitions_and_keeps_unresolved_references_literal() {
    let duplicate = "引用 [^a]。\n\n[^a]: 定义\n\n[^a]: 重复定义\n";
    assert!(index_markdown(duplicate).is_none());
    let literal = "孤立引用 [^missing]。\n";
    let plan = plan_markdown(literal).unwrap();
    assert_partition(literal, &plan.windows);
    assert!(plan.footnotes.is_empty());
}

#[test]
fn preserves_footnote_definition_after_removing_the_last_reference_in_a_large_document() {
    let filler = "跨窗正文🐈。\r\n\r\n".repeat(8_000);
    let definition = "[^note]: 原样保留的定义。\r\n";
    let before = format!("段落[^note]。\r\n\r\n{filler}{definition}");
    let after = before.replacen("段落[^note]。", "段落。", 1);
    assert!(after.len() > 128 * 1024);

    for (markdown, referenced) in [(before.as_str(), true), (after.as_str(), false)] {
        let plan = plan_markdown(markdown).expect("both the referencing and edited document are writable");
        assert_partition(markdown, &plan.windows);
        assert!(plan.windows.len() > 2);
        let [footnote] = plan.footnotes.as_slice() else { panic!("expected one definition") };
        assert_eq!(footnote.label, "note");
        assert_eq!(footnote.definition_window, plan.windows.len() - 1);
        assert_eq!(footnote.reference_windows, if referenced { vec![0] } else { vec![] });
        assert!(markdown.ends_with(definition));
    }
}

#[test]
fn indexes_distant_footnotes_without_expanding_windows() {
    let middle = format!("{}\r\n\r\n", "字🐈".repeat(550)).repeat(5);
    let markdown = format!("引用 [^far]。\r\n\r\n{middle}[^FaR]: 很远的定义\r\n\r\n又见 [^far]。\r\n");
    let windows = index_markdown(&markdown).expect("distant footnotes have a document-wide index");
    assert_partition(&markdown, &windows);
    assert!(windows.len() > 3);
    let definition_offset = markdown[..markdown.find("[^FaR]:").unwrap()].encode_utf16().count();
    let reference_offset = markdown[..markdown.rfind("[^far]").unwrap()].encode_utf16().count();
    let definition_window = windows.iter().position(|window| definition_offset < window.end).unwrap();
    let reference_window = windows.iter().position(|window| reference_offset < window.end).unwrap();
    let plan = plan_json(&markdown);
    assert!(plan.contains(&format!(
        "\"footnotes\":[{{\"label\":\"FaR\",\"definitionWindow\":{definition_window},\"referenceWindows\":[0,{reference_window}]}}]",
    )), "{plan}");
    let escaped = format!("引用 [^a\\]b]。\r\n\r\n{middle}[^a\\]b]: 转义标签\r\n");
    let escaped_plan = plan_json(&escaped);
    assert!(escaped_plan.contains(r#""label":"a\\]b""#), "{escaped_plan}");
}

#[test]
fn refuses_a_window_that_cannot_be_cut_at_a_real_separator() {
    let markdown = "# Heading\n".repeat(350);
    assert!(index_markdown(&markdown).is_none());
    let markdown = format!("{}\n# Heading\n", "a".repeat(12_500));
    assert!(index_markdown(&markdown).is_none());
}

#[test]
fn isolates_complete_oversized_blocks_and_leaves_ordinary_windows_small() {
    let before = "普通前段。\r\n\r\n另一普通前段。\r\n\r\n";
    let after = "普通后段。\r\n\r\n另一普通后段。\r\n";
    let blocks = [
        ("paragraph", "a".repeat(12_500)),
        (
            "list",
            "- 项目\r\n".repeat(120).trim_end().to_owned(),
        ),
        (
            "blockquote",
            "> 引用内容\r\n".repeat(180).trim_end().to_owned(),
        ),
        (
            "fenced code",
            format!("```text\r\n{}```", "code\r\n".repeat(130)),
        ),
        (
            "table rows",
            format!("| 表头 |\r\n| --- |\r\n{}", "| 单元格 |\r\n".repeat(110).trim_end()),
        ),
        (
            "table cell",
            format!("| 表头 |\r\n| --- |\r\n| {} |", "a".repeat(12_500)),
        ),
    ];
    for (kind, block) in blocks {
        let markdown = format!("{before}{block}\r\n\r\n{after}");
        let windows = index_markdown(&markdown).unwrap_or_else(|| panic!("rejected {kind}"));
        assert_partition(&markdown, &windows);
        assert_eq!(windows.len(), 3, "{kind}");
        assert_eq!(windows[0].byte_end, before.len(), "{kind}");
        assert_eq!(windows[1].byte_end, markdown.len() - after.len(), "{kind}");
        assert!(windows[0].weight < TARGET_WEIGHT && windows[2].weight < TARGET_WEIGHT, "{kind}");
    }
}

#[test]
fn estimates_rendered_nodes_for_short_prose_and_wide_tables() {
    let paragraph = format!("## Section\n\n{}\n\n", "Plain running text with spaces. ".repeat(10));
    let ordinary = paragraph.repeat(MAX_ISOLATED_WINDOW_BYTES / paragraph.len());
    let narrow = compact_table(3, 280);
    let wide = compact_table(31, 280);
    assert!((32 * 1024..80 * 1024).contains(&wide.len()));
    let ordinary = plan_markdown(&ordinary).unwrap();
    let narrow = plan_markdown(&narrow).unwrap();
    let wide_plan = plan_markdown(&wide).unwrap();
    assert!(ordinary.render_cost.unwrap() < 3_000);
    assert!(wide_plan.render_cost.unwrap() > 4 * narrow.render_cost.unwrap());
    assert!(wide_plan.render_cost.unwrap() > 3_000);
    assert!(plan_json(&wide).contains(&format!("\"renderCost\":{}", wide_plan.render_cost.unwrap())));
}

#[test]
fn partitions_a_compact_wide_table_without_splitting_the_logical_table() {
    let compact = compact_table(31, 280);
    let markdown = format!("# Heading\n\n{compact}\nLast paragraph.\n");
    let windows = index_markdown(&markdown).unwrap();
    assert_partition(&markdown, &windows);
    let tables: Vec<_> = windows.iter().filter_map(|window| window.table).collect();
    assert!(tables.len() > 4);
    assert_eq!(tables[0].row_start, 0);
    assert!(tables.windows(2).all(|pair| pair[0].start == pair[1].start
        && pair[0].header_end == pair[1].header_end && pair[0].row_start < pair[1].row_start));
    assert_eq!(Parser::new_ext(&markdown, Options::ENABLE_TABLES)
        .filter(|event| matches!(event, Event::Start(Tag::Table(_)))).count(), 1);
}

#[test]
fn partitions_a_thin_giant_table_by_render_cost_in_a_large_document() {
    let leading = "\r\n\r\n";
    let giant = compact_table(2, 6_000);
    let prose = "A short paragraph after the table.\n\n".repeat(1_450);
    let small = compact_table(2, 3);
    let markdown = format!("{leading}{giant}\n{prose}{small}\nEnd.\n");
    assert!(giant.len() < MAX_ISOLATED_WINDOW_BYTES);
    assert!(markdown.len() > MAX_ISOLATED_WINDOW_BYTES);
    let plan = plan_markdown(&markdown).unwrap();
    assert!(plan.render_cost.is_none());
    assert_partition(&markdown, &plan.windows);
    assert!(plan.windows[0].table.is_some());
    let mut rows = 0;
    let mut start = 0;
    for window in plan.windows.iter().take_while(|window| window.table.is_some()) {
        let part = window.table.unwrap();
        assert_eq!(part.start, leading.len());
        assert_eq!(part.row_start, rows);
        let window_rows = markdown[start..window.byte_end].lines().filter(|line| *line == "| val | val |").count();
        assert!((1..79).contains(&window_rows));
        rows += window_rows;
        start = window.byte_end;
    }
    assert_eq!(rows, 6_000);
    assert_eq!(start, leading.len() + giant.len());
    assert!(plan.windows.iter().filter_map(|window| window.table).all(|table| table.start == leading.len()));
}

#[test]
fn preserves_large_document_tables_with_one_row_too_wide_for_cost_based_windows() {
    let giant_row = format!("| {} | literal |\n", "a".repeat(MAX_WINDOW_UNITS));
    let table = format!("| a | b |\n| --- | --- |\n{}{giant_row}", "| a | b |\n".repeat(400));
    let prose = "An ordinary paragraph after the table.\n\n".repeat(3_200);
    let markdown = format!("{table}\n{prose}");
    assert!(markdown.len() > MAX_ISOLATED_WINDOW_BYTES);
    let plan = plan_markdown(&markdown).unwrap();
    assert_partition(&markdown, &plan.windows);
    assert!(plan.windows[0].table.is_none());
    assert_eq!(plan.windows[0].byte_end, table.len() + 1);
}

#[test]
fn keeps_reference_definition_preludes_outside_virtual_tables() {
    let leading = "\r\n";
    let definition = "[target]: https://example.org/ \"词条🐈\"";
    let prefix = format!("{leading}{definition}\r\n\r\n");
    for (columns, rows, oversized) in [(31, 280, false), (2, 10_000, true)] {
        let table = compact_table(columns, rows).replacen(" name |", " [表头][target] |", 1).replace('\n', "\r\n");
        assert_eq!(table.len() > MAX_ISOLATED_WINDOW_BYTES, oversized);
        let markdown = format!("{prefix}{table}\r\n## 后段\r\n");
        let plan = plan_markdown(&markdown).unwrap();
        assert_partition(&markdown, &plan.windows);

        let table_start = prefix.encode_utf16().count();
        let prelude = &plan.windows[0];
        assert_eq!(prelude.end, table_start);
        assert_eq!(prelude.byte_end, prefix.len());
        assert_eq!(prelude.weight, 1);
        assert!(prelude.table.is_none());
        let first_table = plan.windows[1].table.unwrap();
        assert_eq!(plan.windows[1].start, table_start);
        assert_eq!(first_table.start, table_start);
        assert_eq!(first_table.header_byte_start, prefix.len());
        assert_eq!(first_table.row_start, 0);
        assert!(plan.windows.last().unwrap().table.is_none());

        let table_windows: Vec<_> = (1..plan.windows.len() - 1).collect();
        assert!(table_windows.len() > 2);
        assert!(table_windows.iter().all(|&index| {
            let part = plan.windows[index].table.unwrap();
            part.start == table_start && part.header_end == first_table.header_end
        }));
        let [reference] = plan.reference_definitions.as_slice() else { panic!("one indexed definition expected") };
        assert_eq!(reference.window, 0);
        assert_eq!(reference.start, leading.len());
        assert_eq!(reference.end, leading.len() + definition.encode_utf16().count());
        assert_eq!(reference.reference_windows, table_windows);
    }
}

#[test]
fn indexes_links_and_footnotes_in_the_repeated_header_of_each_giant_table_window() {
    let row = "| data row | value here |\r\n";
    let markdown = format!(
        "| [表头][manual] [^note] | [另一处][manual] |\r\n| --- | --- |\r\n{}| [表身][body] | 中间 |\r\n{}\r\n[manual]: https://example.com/guide\r\n[body]: https://example.com/body\r\n\r\n[^note]: 一句脚注\r\n",
        row.repeat(2_500),
        row.repeat(3_000),
    );
    assert!(markdown.len() > 128 * 1024);
    let plan = plan_markdown(&markdown).expect("giant table and reference context retain a windowed plan");
    assert_partition(&markdown, &plan.windows);
    let table_windows: Vec<_> = plan.windows.iter().enumerate()
        .filter_map(|(index, window)| window.table.map(|_| index)).collect();
    assert!(table_windows.len() > 2);
    let body_window = source_window(&plan.windows, markdown.find("[表身][body]").unwrap());
    assert!(table_windows.contains(&body_window));
    assert_ne!(body_window, table_windows[0]);
    let [header_link, body_link] = plan.reference_definitions.as_slice() else { panic!("expected two definitions") };
    assert_eq!(header_link.reference_windows, table_windows);
    assert_eq!(body_link.reference_windows, vec![body_window]);
    let [footnote] = plan.footnotes.as_slice() else { panic!("expected one footnote") };
    assert_eq!(footnote.reference_windows, table_windows);
    assert!(!table_windows.contains(&footnote.definition_window));
}

fn repeated_reference_header(rows: usize) -> String {
    // A high-cost header is repeated for each row, even though the source is compact.
    let labels = (0..512).map(|i| format!("[x{i}]")).collect::<Vec<_>>().join(" ");
    let definitions = (0..512).map(|i| format!("[x{i}]: https://a.test\n")).collect::<String>();
    format!("| {labels} |\n| --- |\n{}\n{definitions}", "| x |\n".repeat(rows))
}

#[test]
fn bounds_repeated_table_references_before_serializing_the_plan() {
    let source = repeated_reference_header(1024);
    assert!(source.len() < 24 * 1024);
    assert!(plan_markdown(&source).is_none());
    assert_eq!(plan_json(&source), plan_json(""));
}

#[test]
fn counts_distinct_windows_per_definition_and_shares_the_limit_with_footnotes() {
    let source = repeated_reference_header(128).replacen("[x0]", "[x0] [x0]", 1);
    let plan = plan_markdown(&source).expect("exactly 65,536 distinct reference-window pairs");
    assert_partition(&source, &plan.windows);
    assert_eq!(plan.reference_definitions.len(), 512);
    let expected: Vec<_> = (0..128).collect();
    assert!(plan.reference_definitions.iter().all(|item| item.reference_windows == expected));

    let with_note = |text: &str| format!("{text}\nNote[^extra].\n\n[^extra]: Body\n");
    let below_limit = plan_markdown(&with_note(&repeated_reference_header(127))).unwrap();
    assert_eq!(below_limit.footnotes[0].reference_windows.len(), 1);
    assert!(plan_markdown(&with_note(&source)).is_none());
}

fn compact_table(columns: usize, body_rows: usize) -> String {
    let header = format!("|{}\n", " name |".repeat(columns));
    let divider = format!("|{}\n", " --- |".repeat(columns));
    let row = format!("|{}\n", " val |".repeat(columns));
    format!("{header}{divider}{}", row.repeat(body_rows))
}

#[test]
fn projects_giant_tables_as_contiguous_body_row_windows() {
    let before = "标题🐈\r\n\r\n";
    let header = format!("  |{}|\r\n  |{}|\r\n", " 列 |".repeat(30) + " 列 ", " --- |".repeat(30) + " --- ");
    let rows = (0..1_024).map(|index| {
        let cells = (0..31).map(|column| format!("r{index:04}c{column:02}汉")).collect::<Vec<_>>();
        format!("  | {} |\r\n", cells.join(" | "))
    }).collect::<Vec<_>>();
    let table = format!("{header}{}", rows.concat());
    let after = "\r\n## 后段\r\n";
    let markdown = format!("{before}{table}{after}");
    assert!(table.len() > 383_704 && table.len() < 512 * 1_024);
    let windows = index_markdown(&markdown).expect("giant table is supported as row windows");
    assert_partition(&markdown, &windows);
    let units = markdown.encode_utf16().collect::<Vec<_>>();
    let plan = plan_json(&markdown);
    let mut body_rows = 0;
    for window in windows.iter().filter(|window| window.start >= before.encode_utf16().count()
        && window.byte_end <= before.len() + table.len()) {
        let source = String::from_utf16(&units[window.start..window.end]).unwrap();
        let projected = if body_rows == 0 { source } else { format!("{header}{source}") };
        assert!(projected.encode_utf16().count() <= MAX_WINDOW_UNITS);
        assert!(window.weight <= MAX_WINDOW_WEIGHT);
        let mut table_count = 0;
        let mut rows_in_window = 0;
        for event in Parser::new_ext(&projected, Options::ENABLE_TABLES) {
            if matches!(event, Event::Start(Tag::Table(_))) { table_count += 1; }
            if matches!(event, Event::Start(Tag::TableRow)) { rows_in_window += 1; }
        }
        assert_eq!(table_count, 1);
        assert!((1..79).contains(&rows_in_window));
        let start = before.encode_utf16().count();
        let header_end = start + header.encode_utf16().count();
        assert!(plan.contains(&format!(
            "\"table\":{{\"start\":{start},\"headerEnd\":{header_end},\"rowStart\":{body_rows}}}",
        )));
        body_rows += rows_in_window;
    }
    assert_eq!(body_rows, rows.len());
    assert_eq!(Parser::new_ext(&markdown, Options::ENABLE_TABLES)
        .filter(|event| matches!(event, Event::Start(Tag::Table(_)))).count(), 1);
}

#[test]
fn enforces_the_isolated_window_limit_in_utf8_bytes() {
    for (character, width) in [("a", 1), ("😀", 4)] {
        let mut markdown = character.repeat(128 * 1024 / width);
        let windows = index_markdown(&markdown).expect("accepts exactly 128 KiB");
        assert_eq!(windows.len(), 1);
        assert_partition(&markdown, &windows);
        markdown.push('x');
        assert!(index_markdown(&markdown).is_none(), "accepted more than 128 KiB");
    }
}

#[test]
fn isolated_block_preserves_its_window_when_footnotes_cross_it() {
    let oversized = "a".repeat(12_500);
    let separate = format!("引用 [^a]。\n\n[^a]: 定义\n\n{oversized}\n");
    let windows = index_markdown(&separate).unwrap();
    assert_partition(&separate, &windows);
    assert_eq!(windows.len(), 2);
    let crossing = format!("引用 [^a]。\n\n{oversized}\n\n[^a]: 定义\n");
    let windows = index_markdown(&crossing).unwrap();
    assert_partition(&crossing, &windows);
    assert_eq!(windows.len(), 3);
    assert!(plan_json(&crossing).contains(
        "\"footnotes\":[{\"label\":\"a\",\"definitionWindow\":2,\"referenceWindows\":[0]}]",
    ));
}

#[test]
fn ffi_accepts_growth_after_five_mib_and_rejects_the_next_byte_at_the_ceiling() {
    let paragraph = format!("{}\n\n", "字".repeat(80));
    let mut markdown = paragraph.repeat((5 * 1024 * 1024) / paragraph.len());
    markdown.push_str(&"x".repeat(5 * 1024 * 1024 - markdown.len()));
    markdown.push_str("新增\n\n");
    while markdown.len() + paragraph.len() <= 5 * 1024 * 1024 + 128 * 1024 {
        markdown.push_str(&paragraph);
    }
    markdown.push_str(&"x".repeat(5 * 1024 * 1024 + 128 * 1024 - markdown.len()));
    let result = unsafe { wenfolio_plan_large_markdown(markdown.as_ptr(), markdown.len()) };
    assert!(!result.is_null());
    let json = unsafe { std::ffi::CStr::from_ptr(result) }.to_str().unwrap();
    assert!(json.starts_with("{\"windows\":[{"));
    assert!(!json.contains("\"renderCost\":"));
    unsafe { wenfolio_free_markdown_plan(result) };
    markdown.push('x');
    assert!(unsafe { wenfolio_plan_large_markdown(markdown.as_ptr(), markdown.len()) }.is_null());
}

#[test]
#[ignore = "requires the previous real-device benchmark files"]
fn partitions_both_previous_five_mib_device_fixtures() {
    let root = std::env::var_os("WENFOLIO_MARKDOWN_FIXTURES").unwrap();
    let root = std::path::Path::new(&root);
    for name in ["ordinary-5120.md", "table-5120.md"] {
        let mut markdown = std::fs::read_to_string(root.join(name)).unwrap();
        assert_eq!(markdown.len(), 5 * 1024 * 1024);
        let windows = index_markdown(&markdown).unwrap();
        assert!(windows.len() > 100);
        assert_partition(&markdown, &windows);
        markdown.insert_str(0, "真机续写。\n\n");
        let updated = unsafe { wenfolio_plan_large_markdown(markdown.as_ptr(), markdown.len()) };
        assert!(!updated.is_null());
        let json = unsafe { std::ffi::CStr::from_ptr(updated) }.to_str().unwrap();
        assert!(json.starts_with("{\"windows\":[{"));
        unsafe { wenfolio_free_markdown_plan(updated) };
        println!(
            "{name}: {} windows, first {} UTF-16 units, estimated weight {}",
            windows.len(),
            windows[0].end,
            windows[0].weight
        );
    }
}
