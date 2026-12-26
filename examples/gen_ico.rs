//! Generates `assets/icon.ico` from the exact same supersampled procedural
//! YouTube Music bitmap used for runtime taskbar & tray icons.

#[path = "../src/icon_bitmap.rs"]
mod icon_bitmap;

use std::fs;
use std::path::PathBuf;

fn main() {
    let out_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("assets/icon.ico"));

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).expect("failed to create assets directory");
    }

    let ico_bytes = icon_bitmap::encode_ico(&[16, 24, 32, 48, 64, 128, 256]);
    fs::write(&out_path, &ico_bytes).expect("failed to write icon.ico");
    println!(
        "Generated {} ({} bytes)",
        out_path.display(),
        ico_bytes.len()
    );
}
