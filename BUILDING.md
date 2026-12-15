# 构建和发布

本目录是完整的 DevEco 工程。所有构建路径均以本目录为起点。对外发布的 OHPM 包为 `@wenfolio/markdown-windowing@1.0.0`，内部 Rust 静态库沿用独立版本 `0.1.0`，无需发布到 crates.io。

## 构建 HAR

已验证的环境为 Windows x64、DevEco CLI、DevEco Studio 自带的 Native SDK 26.0.0.105 和 Rust 1.100.1。先安装 Rustup，并保证能在终端使用 `cargo`、`ohpm` 与 `devecocli`。

```powershell
rustup toolchain install 1.100.1
rustup target add --toolchain 1.100.1 aarch64-unknown-linux-ohos x86_64-unknown-linux-ohos
$env:RUSTUP_TOOLCHAIN = '1.100.1'
cargo test --locked --manifest-path engine/Cargo.toml
devecocli build --product default --modules markdown@default --build-mode release
```

首次构建需要获取 `engine/Cargo.lock` 中锁定的依赖。有完整缓存时可设置 `$env:CARGO_NET_OFFLINE = 'true'`。自定义工具链可在启动 DevEco 前设置 `WENFOLIO_CARGO_EXECUTABLE`、`CARGO_HOME` 与 `RUSTUP_HOME`。宿主测试默认跳过一项外部样本测试，如有各 5 MiB 的 `ordinary-5120.md` 和 `table-5120.md`，把 `WENFOLIO_MARKDOWN_FIXTURES` 指向其所在目录并在测试命令末尾加 `-- --include-ignored`。

Hvigor 调用 CMake 和 Cargo，将每种 ABI 的 Rust 静态库与 Node-API 桥链接为 `libwenfolio_markdown_windowing.so`。产物为 `markdown/build/default/outputs/default/markdown.har`。应用仅需此 HAR。库内不包含示例工程、Rust 编译器、签名信息或外部应用资源。

## 验证本地包

```powershell
$har = 'markdown/build/default/outputs/default/markdown.har'
tar -tf $har
tar -xOf $har package/oh-package.json5 package/obfuscation.txt
Get-FileHash $har -Algorithm SHA256
Push-Location example
ohpm install
devecocli device list
devecocli run --product default --module entry@default --build-mode release --device '<设备序列号>'
Pop-Location
```

检查 HAR 中两种 ABI、类型声明、混淆保留规则、README、CHANGELOG、LICENSE 和 THIRD_PARTY_NOTICES.txt。示例从构建输出直接安装本地 HAR。页面应显示「验证通过」，日志标签 `MarkdownWindowingExample` 下应出现 `PASS`。真机运行时请在本地配置示例自身的调试签名，不要提交签名材料。

## 开源与 OHPM

1. 确认发布主体、MPL-2.0 许可与包名。只将本独立工程的源码、锁文件、示例和声明提交到公开仓库。核对 [第三方声明](markdown/THIRD_PARTY_NOTICES.txt) 与本次 Cargo 锁文件、Rust 标准库和 Native SDK 版本一致。
2. 确认 [GitHub 源码仓库](https://github.com/rayfig/markdown-windowing-har)可访问，核对 `markdown/oh-package.json5` 的仓库地址、版本号与更新记录。为发布源码创建对应版本标签，构建并安装验证最终 HAR，记录其 SHA-256。
3. 使用具有 `@wenfolio` 组织权限的账号，在本机按[OHPM 中心仓说明](https://developer.huawei.com/consumer/cn/doc/harmonyOS-guides/ide-ohpm-publish/)配置发布凭据。以下命令会对外发布，仅在准备正式提交时运行。

```powershell
ohpm publish markdown/build/default/outputs/default/markdown.har --source_type open --publish_registry https://ohpm.openharmony.cn/ohpm/
```

审核通过后，可在干净的应用模块中运行 `ohpm install @wenfolio/markdown-windowing@1.0.0`，用中心仓版本复验示例。
