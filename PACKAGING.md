# Clipline 桌面版构建与打包

桌面应用由 Rust 编写，使用 egui 和 eframe 直接绘制界面。解压后的应用可以独立运行，无需安装 Rust。

## 使用已打包的应用

| 平台 | 选择的 ZIP 文件 | 打开方式 |
| --- | --- | --- |
| Windows 10 / 11，x64 | `Clipline-1.11.4-win32-x64.zip` | 完整解压，进入 `Clipline` 文件夹，双击 `Clipline.exe`。 |
| macOS 11 及以上，Apple 芯片 | `Clipline-1.11.4-darwin-arm64.zip` | 用访达解压，把 `Clipline.app` 拖入「应用程序」。 |
| macOS 11 及以上，Intel 芯片 | `Clipline-1.11.4-darwin-x64.zip` | 用访达解压，把 `Clipline.app` 拖入「应用程序」。 |

Windows 测试包没有发布者签名，macOS 测试包使用临时签名，未经 Apple Developer ID 签名和公证。系统可能提示无法验证开发者或阻止启动。请先核实来源。如果系统策略不允许打开，可以从源码在本机编译。

macOS 首次截图时，请在「系统设置 → 隐私与安全性 → 屏幕与系统音频录制」中允许应用录制屏幕，并按系统提示重新打开应用。较早版本的 macOS 将此选项称为「屏幕录制」。

## 在本机运行或编译

安装 [Rust 稳定版](https://rustup.rs/)。Windows 使用 MSVC 工具链时需要 Visual Studio Build Tools 的「使用 C++ 的桌面开发」工作负载。macOS 需要安装 Xcode 命令行工具。

在包含 `Cargo.toml` 的项目目录中，运行以下命令即可编译并启动。

```sh
cargo run --locked --release
```

只需要可执行文件时，运行 `cargo build --locked --release`。默认输出路径是 Windows 上的 `target/release/clipline.exe` 或 macOS 上的 `target/release/clipline`。下方的打包脚本会另外嵌入 Windows 文件图标，或将 macOS 可执行文件封装成应用程序包。

## 生成 ZIP 文件

脚本使用 Bash、zip、unzip 和 shasum，支持环境变量 `CARGO_TARGET_DIR`。生成的 ZIP 和 SHA-256 校验文件保存在项目的 `release/` 目录。脚本会检查 ZIP 是否完整，并附带素材来源、构建所用依赖的版本和许可信息。

### 在 Mac 上打包两种 Mac 架构

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
bash scripts/package.sh macos
```

脚本使用系统的 `codesign` 做临时签名并执行校验。

### 在 Linux 或 Mac 上交叉打包 Windows x64

将 [LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw/releases) 的 UCRT 版工具目录加入 PATH，确认 `x86_64-w64-mingw32-clang` 和 `x86_64-w64-mingw32-windres` 可用。

```sh
rustup target add x86_64-pc-windows-gnullvm
bash scripts/package.sh windows
```

### 在 Linux 上同时构建所有测试包

除上述 Windows 工具外，还需准备 macOS SDK 和 [rcodesign](https://github.com/indygreg/apple-platform-rs/releases)。将环境变量 `SDKROOT` 设置为本机 macOS SDK 目录的绝对路径，并将 `rcodesign` 放进 PATH 或用 `RCODESIGN` 指定其路径。

```sh
rustup target add x86_64-pc-windows-gnullvm aarch64-apple-darwin x86_64-apple-darwin
bash scripts/package.sh all
```

此方式使用 Rust 工具链的 `rust-lld` 链接 Mac 应用，并检查临时签名和应用标识。交叉打包后仍需在目标系统上检验启动、剪贴板权限、截图和快捷键。正式分发请使用相应平台的发布者证书，macOS 还需完成公证。

### 校验下载

macOS 或 Linux 用户可在 ZIP 与对应的 `.sha256` 文件所在目录运行 `shasum -a 256 -c *.sha256`。Windows 用户可在 PowerShell 中运行 `Get-FileHash *.zip -Algorithm SHA256`，与对应文件中的值核对。
