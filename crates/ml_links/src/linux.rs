// SPDX-License-Identifier: AGPL-3.0-only

//! The `mmauth:` handler on Linux: a hidden `.desktop` file for this user, made the default
//! for `x-scheme-handler/mmauth` with `xdg-mime` (freedesktop.org MIME applications).

use std::path::{Path, PathBuf};

use command::blocking::Command;

const DESKTOP_FILE: &str = "matterlite-mmauth.desktop";

pub(crate) fn register(exe: &Path) -> Result<(), String> {
    let dir = applications_dir().ok_or("No home folder for the desktop file.")?;
    std::fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let file = dir.join(DESKTOP_FILE);
    std::fs::write(&file, desktop_entry(exe))
        .map_err(|error| format!("{}: {error}", file.display()))?;
    for scheme in crate::SCHEMES {
        let status = Command::new("xdg-mime")
            .args([
                "default",
                DESKTOP_FILE,
                &format!("x-scheme-handler/{scheme}"),
            ])
            .status()
            .map_err(|error| format!("xdg-mime: {error}"))?;
        if !status.success() {
            return Err(format!("xdg-mime failed for {scheme}: {status}"));
        }
    }
    // Some desktops read the cache rather than the files; it's fine if the tool is missing.
    let _ = Command::new("update-desktop-database").arg(&dir).status();
    Ok(())
}

/// `$XDG_DATA_HOME/applications`, else `~/.local/share/applications`.
fn applications_dir() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/share")))?;
    Some(data.join("applications"))
}

pub(crate) fn desktop_entry(exe: &Path) -> String {
    let mimes: String = crate::SCHEMES
        .iter()
        .map(|scheme| format!("x-scheme-handler/{scheme};"))
        .collect();
    format!(
        "[Desktop Entry]\nType=Application\nName=MatterLite\nNoDisplay=true\nExec={} %u\nMimeType={mimes}\n",
        quote_exec(&exe.to_string_lossy())
    )
}

/// A path quoted for `Exec=`: in double quotes, with `"`, `` ` ``, `$` and `\` escaped by a
/// backslash, and that backslash doubled again for the key's own escapes (Desktop Entry
/// Specification, "The Exec key").
pub(crate) fn quote_exec(path: &str) -> String {
    let mut quoted = String::from("\"");
    for c in path.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push_str("\\\\");
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}
