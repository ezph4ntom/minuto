//! Packs assets/minuto.ico into a .res file, which the MSVC linker puts in the exe as its icon.

use std::{env, fs, path::Path};

const ICON: &str = "assets/minuto.ico";

fn main() {
    println!("cargo:rerun-if-changed={ICON}");
    let ico = fs::read(ICON).expect(ICON);
    let number = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;

    let mut res = Vec::new();
    add(&mut res, 0, 0, &[]); // every .res file starts with an empty resource
    let mut group = ico[..6].to_vec(); // the directory of icon sizes
    for i in 0..u16::from_le_bytes([ico[4], ico[5]]) {
        let entry = 6 + 16 * i as usize;
        let (size, offset) = (number(entry + 8), number(entry + 12));
        add(&mut res, 3, i + 1, &ico[offset..offset + size]); // RT_ICON
        group.extend(&ico[entry..entry + 12]);
        group.extend((i + 1).to_le_bytes());
    }
    add(&mut res, 14, 1, &group); // RT_GROUP_ICON

    let path = Path::new(&env::var("OUT_DIR").unwrap()).join("icon.res");
    fs::write(&path, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
    // The weather library is loaded the first time a forecast is fetched, not at start.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:winhttp.dll");
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
}

fn add(res: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    res.extend((data.len() as u32).to_le_bytes());
    res.extend(32u32.to_le_bytes()); // header size
    for number in [0xffff, kind, 0xffff, id] {
        res.extend(number.to_le_bytes());
    }
    res.extend([0; 16]); // version, flags and language
    res.extend(data);
    res.resize(res.len().next_multiple_of(4), 0);
}
