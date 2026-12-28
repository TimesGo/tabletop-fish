# Tabletop Fish

[中文](README.md) · [Windows x64 download](../../releases/latest) · [16-second demo](docs/media/interaction.mp4)

A small 3D fish swims above your windows. Tap it to startle it, drag it across the desktop, or let clicks pass through. Press **Ctrl+Alt+H** to hide it and bring it back. The interface is in Chinese.

![The settings window showing a Kohaku koi and all 23 varieties](docs/media/settings.png)

## Getting started

1. Use Windows 10 or 11 x64 with a DirectX 12 GPU. Download `TabletopFish-0.12.2-windows-x64.zip` from Releases. The executable is unsigned. Check the download source and compare the ZIP's SHA-256 with the accompanying checksum.
2. Extract the archive and run `tabletop-fish.exe`. Left-click the koi in the notification area for settings, or right-click for quick controls. Running the app again brings back a hidden fish or opens settings.
3. Choose a fish and a side or top view under **外观**. Use **我的鱼** to name, feed and save a fish before switching species. Feeding is optional.

![Side views of all 23 fish, rendered in version 0.12.0](docs/media/species.png)

The gallery is from 0.12.0 and the interaction demo from 0.12.1. Scale highlights have since been updated.

## Privacy

The app works offline without accounts or telemetry. Settings and favorites are stored in `%APPDATA%\TabletopFish`. Text avoidance (**避开文字**) is off by default. When enabled and visible, the fish samples its screen area about every 1.5 seconds to detect contrast in memory. It does not recognize text or save images. Dragging starts on the fish and checks for release of the primary mouse button. You can disable mouse interaction in **互动**. Startup at login is optional.

## Build

Install Rust 1.92 or later with the MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK.

```powershell
cargo build --release --locked
cargo test --release --locked -- --test-threads=1
.\tools\package.ps1
```

Distribute the ZIP from `dist`. The regular build may contain local paths. See [contributing](CONTRIBUTING.md) before running interactive desktop checks.

## License

The [MIT license](LICENSE) covers the code, documentation, shaders, 23 fish textures and generated geometry data. See [asset provenance](ASSETS.md). Third-party notices ship with the ZIP.
