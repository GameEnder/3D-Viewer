use winreg::{RegKey, enums::HKEY_CURRENT_USER};

#[path = "../../thumbnail_settings.rs"]
mod settings;

pub fn enabled() -> bool {
    settings::enabled(settings::setting())
}

pub fn set_enabled(enabled: bool) -> std::io::Result<()> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(settings::KEY)?;
    key.set_value(settings::VALUE, &u32::from(enabled))?;
    crate::file_assoc::imp::notify_explorer();
    Ok(())
}
