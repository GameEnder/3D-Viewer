//! The viewer and the isolated Shell host must read the same per-user value.
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

pub const KEY: &str = r"Software\3DViewer.Rust";
pub const VALUE: &str = "ThumbnailsEnabled";

pub fn setting() -> Option<u32> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(KEY)
        .ok()?
        .get_value(VALUE)
        .ok()
}

pub fn enabled(value: Option<u32>) -> bool {
    value.unwrap_or(1) != 0
}
