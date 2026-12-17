"""离线核对源码与发布 HAR，使用 Python 3.10+ 标准库。"""

import argparse
import json
import tarfile
from pathlib import Path

MODULE = Path(__file__).resolve().parents[1] / "markdown"
EXPECTED = {
    "name": "@wenfolio/markdown-windowing",
    "version": "1.0.0",
    "author": {"name": "Wenfolio", "email": "contact@wenfolio.com"},
    "repository": "https://github.com/rayfig/markdown-windowing-har",
    "license": "MPL-2.0",
    "main": "Index.ets",
}
LIB = "libwenfolio_markdown_windowing"


def check_manifest(data: bytes, source: str) -> dict:
    manifest = json.loads(data)
    for key, expected in EXPECTED.items():
        if not isinstance(manifest, dict) or manifest.get(key) != expected:
            raise ValueError(f"{source} 的 {key} 应为 {expected!r}")
    return manifest


def check_release(path: Path) -> None:
    check_manifest((MODULE / "oh-package.json5").read_bytes(), "markdown/oh-package.json5")
    with tarfile.open(path) as har:
        def read(name: str, size: int = -1) -> bytes:
            member = har.getmember("package/" + name)
            if not member.isfile() or not member.size:
                raise ValueError(f"无效或空的文件 package/{name}")
            with har.extractfile(member) as stream:
                return stream.read(size)

        manifest = check_manifest(read("oh-package.json5"), "HAR 内的 oh-package.json5")
        app = json.loads(read("src/main/module.json"))["app"]
        if manifest["metadata"]["debug"] is not False or app["buildMode"] != "release":
            raise ValueError("HAR 必须使用 release 模式构建")
        for abi, machine in (("arm64-v8a", 183), ("x86_64", 62)):
            header = read(f"libs/{abi}/{LIB}.so", 20)
            # ELF64 小端，共享对象类型 ET_DYN，机器类型分别为 AArch64 和 x86-64。
            if header[:6] != b"\x7fELF\x02\x01" or header[16:20] != bytes((3, 0, machine, 0)):
                raise ValueError(f"{abi} 原生库的 ELF 类型或架构不符")
        for name in ("Index.ets", "src/main/ets/MarkdownPlanner.ets", "LICENSE", "THIRD_PARTY_NOTICES.txt", "README.md", "CHANGELOG.md",
                     f"src/main/cpp/types/{LIB}/Index.d.ts"):
            if read(name) != (MODULE / name).read_bytes():
                raise ValueError(f"HAR 中的 {name} 与源码不一致")
        required = set((MODULE / "consumer-rules.txt").read_bytes().split())
        missing = required.difference(read("obfuscation.txt").split())
        if missing:
            raise ValueError(f"HAR 缺少混淆保留规则 {sorted(missing)!r}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("har", nargs="?", type=Path,
                        default=MODULE / "build/default/outputs/default/markdown.har")
    args = parser.parse_args()
    try:
        check_release(args.har)
    except (OSError, EOFError, tarfile.TarError, ValueError, KeyError, TypeError) as error:
        raise SystemExit(f"发布检查失败（{args.har}）{error}") from None
    print(f"发布检查通过（{args.har}）")
