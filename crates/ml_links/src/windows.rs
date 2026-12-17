// SPDX-License-Identifier: AGPL-3.0-only

//! The `mmauth:` handler on Windows: a URL protocol under `HKCU\Software\Classes`, for this
//! user only (no administrator rights).

use std::path::Path;

use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

pub(crate) fn register(exe: &Path) -> Result<(), String> {
    let classes = RegKey::predef(HKEY_CURRENT_USER);
    let command = format!("\"{}\" \"%1\"", exe.display());
    for scheme in crate::SCHEMES {
        let write = || -> std::io::Result<()> {
            let (key, _) = classes.create_subkey(format!(r"Software\Classes\{scheme}"))?;
            key.set_value("", &format!("URL:{scheme} (MatterLite)"))?;
            key.set_value("URL Protocol", &"")?;
            let (open, _) = key.create_subkey(r"shell\open\command")?;
            open.set_value("", &command)
        };
        write().map_err(|error| format!("Couldn't register {scheme}:// links: {error}"))?;
    }
    Ok(())
}
