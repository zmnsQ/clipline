# Clipline 桌面版构建与打包

桌面应用由 Rust 编写，使用 egui 和 eframe 绘制界面。打开网页时，macOS 使用系统 WebKit，Windows 使用 Microsoft Edge WebView2。运行打包版无需安装 Rust。

## 使用已打包的应用

| 平台 | 选择的文件 | 打开方式 |
| --- | --- | --- |
| Windows 10 / 11，x64 | `Clipline-1.16.1-win32-x64.exe` | 双击运行，可改名为 `Clipline.exe`。 |
| macOS 11 及以上，Apple 芯片 | `Clipline-1.16.1-darwin-arm64.zip` | 用访达解压，把 `Clipline.app` 拖入「应用程序」。 |
| macOS 11 及以上，Intel 芯片 | `Clipline-1.16.1-darwin-x64.zip` | 用访达解压，把 `Clipline.app` 拖入「应用程序」。 |

Windows 测试包没有发布者签名，macOS 测试包使用临时签名，未经 Apple Developer ID 签名和公证。系统可能提示无法验证开发者或阻止启动。请先核实来源。如果系统策略不允许打开，可以从源码在本机编译。

Windows 便携版只分发单个 EXE。首次打开网页贴时，程序将内置的微软加载器放到本机用户缓存中并核对内容，不从 EXE 旁加载 DLL。若系统缺少运行时，可从 [Microsoft 官方页面](https://developer.microsoft.com/microsoft-edge/webview2/#download) 安装 Evergreen Runtime x64。

USB 检测由同一可执行文件以独立子进程运行，不需要另装扫描服务。macOS 的 NTFS 写入助手需要 macOS 12 或更新版本，组件按需另装，发行包不包含驱动。详见 [USB 存储和 NTFS 写入](README.md#usb-存储和-ntfs-写入)。

macOS 首次截图时，请在「系统设置 → 隐私与安全性 → 屏幕与系统音频录制」中允许应用录制屏幕，并按系统提示重新打开应用。较早版本的 macOS 将此选项称为「屏幕录制」。

## 在本机运行或编译

安装 [Rust 稳定版](https://rustup.rs/)。Windows 使用 MSVC 工具链时需要 Visual Studio Build Tools 的「使用 C++ 的桌面开发」工作负载。macOS 需要安装 Xcode 命令行工具。

在包含 `Cargo.toml` 的项目目录中，运行以下命令即可编译并启动。

```sh
cargo run --locked --release
```

只需要可执行文件时，运行 `cargo build --locked --release`。默认输出路径是 Windows 上的 `target/release/clipline.exe` 或 macOS 上的 `target/release/clipline`。Windows MSVC 构建静态链接 WebView2 加载器，直接用 GNU Cargo 构建仍需同架构的加载器 DLL。下方的打包脚本会把加载器、许可和图标一并嵌入单个 EXE，或将 macOS 可执行文件封装成应用程序包。

## 生成单文件 EXE 和 Mac ZIP

脚本使用 Bash、zip、unzip 和 shasum，支持环境变量 `CARGO_TARGET_DIR`。生成的 EXE、ZIP 和 SHA-256 校验文件保存在项目的 `release/` 目录。脚本会检查 ZIP 是否完整，并附带素材来源、构建所用依赖的版本和许可信息。

### 在 Mac 上打包两种 Mac 架构

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
bash scripts/package.sh macos
```

脚本使用系统的 `codesign` 做临时签名并执行校验。

### 在 Linux 或 Mac 上交叉打包 Windows x64

将 [LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw/releases) 的 UCRT 版工具目录加入 PATH，确认 `x86_64-w64-mingw32-clang`、`x86_64-w64-mingw32-ar` 和 `x86_64-w64-mingw32-windres` 可用。

```sh
rustup target add x86_64-pc-windows-gnullvm
bash scripts/package.sh windows
```

脚本按 `Cargo.lock` 查找本地 Cargo 注册表缓存中的 `webview2-com-sys`，校验并嵌入 `x64/WebView2Loader.dll`，同时附带 [WebView2 许可与声明](assets/WEBVIEW2-LICENSE.txt)。该文件来自 [Microsoft.Web.WebView2 1.0.3650.58](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3650.58)。更新 SDK 时，请对照官方 NuGet 包里的 `build/native/x64/WebView2Loader.dll` 核实 SHA-256，同步更新脚本与许可文件。

### 在 Linux 上同时构建所有测试包

除上述 Windows 工具外，还需要支持 Apple 目标的 `clang` 和 `llvm-ar` 来构建 TLS 依赖，以及 macOS SDK 和 [rcodesign](https://github.com/indygreg/apple-platform-rs/releases)。将环境变量 `SDKROOT` 设置为本机 macOS SDK 目录的绝对路径，并将 `rcodesign` 放进 PATH 或用 `RCODESIGN` 指定其路径。

```sh
rustup target add x86_64-pc-windows-gnullvm aarch64-apple-darwin x86_64-apple-darwin
bash scripts/package.sh all
```

此方式使用 Rust 工具链的 `rust-lld` 链接 Mac 应用，并检查临时签名和应用标识。交叉打包后仍需在目标系统上检验启动、剪贴板权限、截图和快捷键。正式分发请使用相应平台的发布者证书，macOS 还需完成公证。

### 可选的本地媒体引擎

安装包不携带第三方音视频程序。静态图片转换使用 Rust 库。音视频任务先查找系统已安装的 FFmpeg / ffprobe，再按需加载 `src/media_engine.rs` 固定的工具和版本。Mac 使用单独的二进制压缩包，Windows 使用 Essentials ZIP。更换来源时须同步核对上游 SHA-256、归档长度、指定成员名、解压后长度和摘要。不要指向自动漂移的 latest 下载链接。应用不需要用户输入校验值，也不会将待转换文件发送给提供方。

### 发布更新

从待发布的同一提交在云端运行打包脚本。确认 Cargo 版本、图标、签名和依赖检查通过后，将两个 Mac ZIP 和一个 Windows EXE 作为同一条 GitHub Release 的附件，标签为 `v` 加三段式版本号（如 `v1.16.1`）。不要改附件名，不将安装文件提交到源码分支。三个文件齐备后再将草稿发布为正式版，更新客户端使用 GitHub 给出的附件摘要，缺失时拒绝安装。无需 GitHub Actions。

### 开发者手动复核（可选）

macOS 或 Linux 用户可在 ZIP 与对应的 `.sha256` 文件所在目录运行 `shasum -a 256 -c *.sha256`。Windows 用户可在 PowerShell 中运行 `Get-FileHash *.exe -Algorithm SHA256`，与对应文件中的值核对。
