//! 给 Windows 程序嵌入图标和版本信息。图标与托盘共用同一段绘制代码。

#[path = "src/icon.rs"]
#[allow(dead_code)]
mod icon;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let path = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("fish.ico");
    std::fs::write(&path, ico(&[16, 20, 24, 32, 40, 48, 64, 128, 256])).unwrap();
    winresource::WindowsResource::new()
        .set_icon(path.to_str().unwrap())
        .set_language(0x0804)
        // 使用新版控件样式，否则滑块是 Windows 95 的样子。
        .set_manifest(MANIFEST)
        .set("ProductName", "桌面鱼宠")
        .set(
            "LegalCopyright",
            "Copyright (c) 2026 TimesGo and contributors",
        )
        // 任务管理器和启动项列表显示的是这一项。
        .set("FileDescription", "桌面鱼宠")
        .set("InternalName", "Tabletop Fish")
        .set("OriginalFilename", "tabletop-fish.exe")
        .compile()
        .unwrap();
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
      processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
</assembly>"#;

/// 把多个尺寸打包成 ICO，每个尺寸是一张 32 位位图。
fn ico(sizes: &[u32]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes.iter().map(|&s| bitmap(s)).collect();
    let mut out = Vec::new();
    for v in [0u16, 1, sizes.len() as u16] {
        out.extend(v.to_le_bytes());
    }
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (&size, image) in sizes.iter().zip(&images) {
        // 256 按规定写作 0。
        out.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        out.extend((image.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += image.len() as u32;
    }
    out.extend(images.concat());
    out
}

fn bitmap(size: u32) -> Vec<u8> {
    let rgba = icon::rgba(size);
    // 透明度掩码每行按 4 字节对齐；32 位图标用自带的 alpha，掩码留空即可。
    let mask = size.div_ceil(32) * 4 * size;
    let mut out = Vec::new();
    // 高度写成两倍，包含掩码，这是 ICO 的约定。
    for v in [40, size, size * 2] {
        out.extend(v.to_le_bytes());
    }
    out.extend([1, 0, 32, 0]);
    out.extend([0; 24]);
    // 位图从最下面一行开始存放，通道顺序是 BGRA。
    for row in rgba.chunks(size as usize * 4).rev() {
        for p in row.chunks(4) {
            out.extend([p[2], p[1], p[0], p[3]]);
        }
    }
    out.resize(out.len() + mask as usize, 0);
    out
}
