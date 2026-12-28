# 参与开发

请使用 Windows x64、Rust 1.92+ MSVC、Visual Studio C++ 生成工具和 Windows SDK。提交时只包含相关改动，说明如何复现原问题、验证修复。改动贴图或生成数据时请同时说明来源和授权。贡献内容使用本项目的 [MIT 许可](LICENSE)。

## 基本检查

```powershell
cargo fmt --all -- --check
cargo test --release --locked -- --test-threads=1
.\tools\package.ps1
Get-FileHash .\dist\TabletopFish-0.12.2-windows-x64.zip -Algorithm SHA256
```

打包脚本指定 x64 MSVC 目标，检查 EXE 架构和本机路径，收集本次 Cargo 构建依赖的许可与附加声明，生成 ZIP 和同名 `.sha256`。同版本重打包会替换 ZIP 和校验文件。发布前请在干净提交上运行，核对版本、标签、校验值和包内四个文件。普通编译目录中的 EXE 不适合直接分发。

## 实机检查

实机脚本请用 Windows PowerShell 5.1 分别运行。先执行 `cargo build --release --locked`。默认使用 `target\release\tabletop-fish.exe`，可用 `-Exe` 指定其他 0.12.2 或更新的程序。传入 `--settings` 的实例只使用指定配置，禁用开机启动开关，也不会修复或清除真实启动项。

**下列两项会读取真实桌面。** 请在独立测试桌面操作，先关闭含个人信息的窗口，等待检查结束后再使用鼠标和键盘。只有加上 `-AllowDesktop` 才会启动。

```powershell
.\tools\tray-check.ps1 -AllowDesktop
.\tools\overlay-check.ps1 -AllowDesktop
```

- 托盘检查会切换文字避让、模拟 Ctrl+Alt+H、短暂显示全屏窗口，并对临时配置执行清理。可用 `-Shot` 指定已建好的截图目录。
- 覆盖窗口检查会采样主屏中央的像素。可用 `-Shot` 指定截图文件名。截图可能包含遮挡测试区域的其他窗口，分享前请检查。
- `tools/dwm-cost.ps1` 会启动测试程序并比较桌面合成器开销。`tools/update.ps1` 会关闭并尝试重新打开本地开发版，超时会强制结束该进程。
- `cargo test --release --locked shots -- --ignored` 需要显卡，生成设置窗口图片供人工检查。默认测试不会执行这些检查。

## 提交问题

请注明 Windows 版本、显卡、缩放比例、程序版本和复现步骤。不要上传未经检查的桌面截图、个人配置、昵称、文件路径或账户信息。

## English

Run the basic checks above on Windows x64. Interactive tests require explicit consent via `-AllowDesktop`. They read the real desktop and the tray check sends Ctrl+Alt+H. Close sensitive windows and inspect any captures before sharing them. Include reproducible steps and test results in pull requests. Contributions are under the MIT license.
