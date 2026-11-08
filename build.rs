//! Embeds the application manifest (Per-Monitor V2 DPI, Common Controls v6, Windows 10/11
//! compatibility) and the app icon into `drift.exe` using the MSVC linker; no extra build
//! dependencies.
//!
//! The icon (`assets/icons/drift.ico`, drawn by `scripts/make-icon.ps1`) goes in as a compiled
//! resource file written here: `link.exe` accepts `.res` files directly, so no `rc.exe` is needed.
//! Resource ids: group icon 1 (the one Explorer shows; `platform::window` loads it for the window).

use std::{error::Error, fs, path::Path};

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
/// `MOVEABLE | PURE | DISCARDABLE` for the group, `MOVEABLE | DISCARDABLE` for the images (as rc.exe).
const FLAGS_GROUP: u16 = 0x1030;
const FLAGS_IMAGE: u16 = 0x1010;
const LANG_NEUTRAL: u16 = 0;

fn main() -> Result<(), Box<dyn Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = root.join("assets/manifest/drift.exe.manifest");
    let icon = root.join("assets/icons/drift.ico");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rerun-if-changed={}", icon.display());
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return Ok(());
    }
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );

    let res = Path::new(&std::env::var("OUT_DIR")?).join("drift-icon.res");
    fs::write(&res, icon_res(&fs::read(&icon)?)?)?;
    println!("cargo:rustc-link-arg-bins={}", res.display());
    Ok(())
}

/// Converts an `.ico` file into a `.res` file holding one `RT_GROUP_ICON` (id 1) and one
/// `RT_ICON` per image (ids 1..n).
fn icon_res(ico: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let u16_at = |at: usize| -> Result<u16, Box<dyn Error>> {
        let b = ico.get(at..at + 2).ok_or("drift.ico is truncated")?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    };
    let u32_at = |at: usize| -> Result<u32, Box<dyn Error>> {
        let b = ico.get(at..at + 4).ok_or("drift.ico is truncated")?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if u16_at(0)? != 0 || u16_at(2)? != 1 {
        return Err("drift.ico is not an icon file".into());
    }
    let count = u16_at(4)?;

    let mut out = Vec::new();
    // A .res file starts with an empty entry.
    push_resource(&mut out, 0, 0, 0, &[]);
    // GRPICONDIR: the ICONDIR header, then each ICONDIRENTRY with the file offset (u32)
    // replaced by the image's resource id (u16).
    let mut group = Vec::new();
    group.extend_from_slice(&ico[0..6]);
    for i in 0..count {
        let entry = 6 + 16 * usize::from(i);
        let size = u32_at(entry + 8)? as usize;
        let offset = u32_at(entry + 12)? as usize;
        let image = ico
            .get(offset..offset + size)
            .ok_or("drift.ico: image outside the file")?;
        push_resource(&mut out, RT_ICON, i + 1, FLAGS_IMAGE, image);
        group.extend_from_slice(&ico[entry..entry + 12]);
        group.extend_from_slice(&(i + 1).to_le_bytes());
    }
    push_resource(&mut out, RT_GROUP_ICON, 1, FLAGS_GROUP, &group);
    Ok(out)
}

/// One RESOURCEHEADER (numeric type and name: always 32 bytes) followed by the data, padded to 4.
fn push_resource(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    let le32 = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    let le16 = |out: &mut Vec<u8>, v: u16| out.extend_from_slice(&v.to_le_bytes());
    le32(out, data.len() as u32); // DataSize
    le32(out, 32); // HeaderSize
    le16(out, 0xFFFF); // TYPE: numeric
    le16(out, kind);
    le16(out, 0xFFFF); // NAME: numeric
    le16(out, id);
    le32(out, 0); // DataVersion
    le16(out, flags); // MemoryFlags
    le16(out, LANG_NEUTRAL); // LanguageId
    le32(out, 0); // Version
    le32(out, 0); // Characteristics
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}
