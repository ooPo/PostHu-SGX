//! Gives the Windows .exe its icon. The MSVC linker accepts a compiled
//! resource (.res) file as input, so this writes one holding the images of
//! assets/posthu-sgx.ico, without needing rc.exe or any crate.

use std::path::{Path, PathBuf};

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const LANGUAGE: u16 = 0x0409; // US English, as rc.exe writes by default

fn main() {
    let ico = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/posthu-sgx.ico");
    println!("cargo::rerun-if-changed={}", ico.display());
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "msvc" {
        return;
    }
    let ico = std::fs::read(&ico).expect("assets/posthu-sgx.ico");
    let res = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("icon.res");
    std::fs::write(&res, res_file(&ico)).expect("writing icon.res");
    println!("cargo::rustc-link-arg-bins={}", res.display());
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Appends one resource, with a numeric type and name, to a .res file.
fn resource(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes()); // data size
    out.extend(32u32.to_le_bytes()); // header size
    out.extend([0xFF, 0xFF]);
    out.extend(kind.to_le_bytes());
    out.extend([0xFF, 0xFF]);
    out.extend(name.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // data version
    out.extend(flags.to_le_bytes());
    out.extend(LANGUAGE.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // version
    out.extend(0u32.to_le_bytes()); // characteristics
    out.extend(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// A .res file with each image of `ico` as an icon, and the group that
/// lists them as icon 1, which Windows shows for the .exe.
fn res_file(ico: &[u8]) -> Vec<u8> {
    assert_eq!(u16_at(ico, 2), 1, "not an .ico file");
    let count = usize::from(u16_at(ico, 4));
    let mut out = Vec::new();
    // A .res file starts with an empty resource.
    out.extend(0u32.to_le_bytes());
    out.extend(32u32.to_le_bytes());
    out.extend([0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
    out.extend([0; 16]);
    let mut group = Vec::new();
    group.extend(0u16.to_le_bytes());
    group.extend(1u16.to_le_bytes()); // icons
    group.extend((count as u16).to_le_bytes());
    for i in 0..count {
        let entry = &ico[6 + 16 * i..6 + 16 * (i + 1)];
        let size = u32_at(entry, 8) as usize;
        let offset = u32_at(entry, 12) as usize;
        let id = i as u16 + 1;
        resource(&mut out, RT_ICON, id, 0x1010, &ico[offset..offset + size]);
        // The group's entry is the .ico entry with the offset replaced by
        // the icon's resource number.
        group.extend(&entry[..12]);
        group.extend(id.to_le_bytes());
    }
    resource(&mut out, RT_GROUP_ICON, 1, 0x1030, &group);
    out
}
