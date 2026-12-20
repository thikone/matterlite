// SPDX-License-Identifier: AGPL-3.0-only

//! Start at login (`window.start_at_login`, M9 step 7b), as the Mattermost desktop app's
//! "Start app on login":
//!
//! - Windows: the `MatterLite` value of `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
//! - Linux: `matterlite.desktop` in `$XDG_CONFIG_HOME/autostart` (freedesktop.org Desktop
//!   Application Autostart Specification).
//! - macOS: a LaunchAgent, `~/Library/LaunchAgents/app.matterlite.MatterLite.plist`.
//!
//! The entry starts this executable with [`AUTOSTART_FLAG`], so the app can stay in the tray
//! (`window.start_in_tray`). Several copies (a portable one, a test copy) share the entry:
//! turning the setting on makes it this copy's, and turning it off removes it only when it is
//! this copy's, so a copy with the setting off never removes another one's.

use std::path::{Path, PathBuf};

use ml_chat::settings::ChatSettings;
use warpui::{AppContext, SingletonEntity as _};

/// The argument the login entry passes.
pub const AUTOSTART_FLAG: &str = "--autostart";

/// Whether this process was started by the login entry.
pub fn started_at_login() -> bool {
    std::env::args_os().skip(1).any(|arg| arg == AUTOSTART_FLAG)
}

/// Puts the entry in line with the setting now and whenever it changes.
pub fn init(ctx: &mut AppContext) {
    sync(ctx);
    ctx.subscribe_to_model(&ChatSettings::handle(ctx), |_, _, ctx| sync(ctx));
}

fn sync(ctx: &AppContext) {
    let enabled = *ChatSettings::as_ref(ctx).start_at_login;
    let exe = match std::env::current_exe().map(|exe| dunce::simplified(&exe).to_path_buf()) {
        Ok(exe) => exe,
        Err(err) => {
            log::warn!("Start at login: no executable path: {err}");
            return;
        }
    };
    let result = if enabled {
        platform::register(&exe)
    } else {
        platform::unregister(&exe)
    };
    if let Err(err) = result {
        log::warn!(
            "Start at login ({}): {err}",
            if enabled { "on" } else { "off" }
        );
    }
}

/// The command line of the entry: the executable, quoted, and [`AUTOSTART_FLAG`].
pub fn command_line(exe: &Path) -> String {
    format!("\"{}\" {AUTOSTART_FLAG}", exe.display())
}

/// Whether an entry's command line starts this executable (compared without case on
/// Windows, where paths are case-insensitive).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_ours(command: &str, exe: &Path) -> bool {
    let ours = command_line(exe);
    if cfg!(windows) {
        command.trim().eq_ignore_ascii_case(&ours)
    } else {
        command.trim() == ours
    }
}

/// A path quoted for a desktop entry's `Exec=` key (Desktop Entry Specification, "The Exec
/// key"): in double quotes, with `"`, `` ` ``, `$` and `\` escaped by a backslash, and that
/// backslash doubled again for the key's own escapes.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn quote_exec(path: &str) -> String {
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

/// The autostart desktop entry for `exe`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=MatterLite\nComment=Mattermost client\nExec={} {AUTOSTART_FLAG}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        quote_exec(&exe.to_string_lossy())
    )
}

/// The `Exec=` line of a desktop entry, if any.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn desktop_exec(entry: &str) -> Option<&str> {
    entry
        .lines()
        .find_map(|line| line.trim().strip_prefix("Exec="))
        .map(str::trim)
}

/// The LaunchAgent for `exe`: run once when the user logs in.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn launch_agent(exe: &Path) -> String {
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n\
  <key>Label</key>\n  <string>{LAUNCH_AGENT}</string>\n\
  <key>ProgramArguments</key>\n  <array>\n    <string>{}</string>\n    <string>{AUTOSTART_FLAG}</string>\n  </array>\n\
  <key>RunAtLoad</key>\n  <true/>\n\
</dict>\n</plist>\n",
        escape(&exe.to_string_lossy())
    )
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const LAUNCH_AGENT: &str = "app.matterlite.MatterLite";

/// A file entry (Linux, macOS): written when on; removed when off and `ours` says it is this
/// executable's.
#[cfg_attr(windows, allow(dead_code))]
fn sync_file(
    file: Option<PathBuf>,
    enabled: bool,
    contents: &str,
    ours: impl Fn(&str) -> bool,
) -> Result<(), String> {
    let file = file.ok_or("no home folder")?;
    if enabled {
        if std::fs::read_to_string(&file).is_ok_and(|current| current == contents) {
            return Ok(());
        }
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        }
        std::fs::write(&file, contents).map_err(|err| format!("{}: {err}", file.display()))?;
        log::info!("Start at login: wrote {}", file.display());
    } else if std::fs::read_to_string(&file).is_ok_and(|current| ours(&current)) {
        std::fs::remove_file(&file).map_err(|err| format!("{}: {err}", file.display()))?;
        log::info!("Start at login: removed {}", file.display());
    }
    Ok(())
}

#[cfg(windows)]
mod platform {
    use std::path::Path;

    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE: &str = "MatterLite";

    pub fn register(exe: &Path) -> Result<(), String> {
        let command = super::command_line(exe);
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(RUN_KEY)
            .map_err(|err| err.to_string())?;
        if key
            .get_value::<String, _>(VALUE)
            .is_ok_and(|current| current == command)
        {
            return Ok(());
        }
        key.set_value(VALUE, &command)
            .map_err(|err| err.to_string())?;
        log::info!("Start at login: registered {command}");
        Ok(())
    }

    pub fn unregister(exe: &Path) -> Result<(), String> {
        let Ok(key) = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN_KEY, KEY_READ | KEY_SET_VALUE)
        else {
            return Ok(());
        };
        match key.get_value::<String, _>(VALUE) {
            Ok(current) if super::is_ours(&current, exe) => {
                key.delete_value(VALUE).map_err(|err| err.to_string())?;
                log::info!("Start at login: removed the Run entry");
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::path::{Path, PathBuf};

    fn file() -> Option<PathBuf> {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".config")))?;
        Some(config.join("autostart").join("matterlite.desktop"))
    }

    pub fn register(exe: &Path) -> Result<(), String> {
        super::sync_file(file(), true, &super::desktop_entry(exe), |_| false)
    }

    pub fn unregister(exe: &Path) -> Result<(), String> {
        let ours = super::desktop_entry(exe);
        let exec = super::desktop_exec(&ours).map(str::to_owned);
        super::sync_file(file(), false, "", |current| {
            super::desktop_exec(current).map(str::to_owned) == exec
        })
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::path::{Path, PathBuf};

    fn file() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(
            Path::new(&home)
                .join("Library/LaunchAgents")
                .join(format!("{}.plist", super::LAUNCH_AGENT)),
        )
    }

    pub fn register(exe: &Path) -> Result<(), String> {
        super::sync_file(file(), true, &super::launch_agent(exe), |_| false)
    }

    pub fn unregister(exe: &Path) -> Result<(), String> {
        let ours = super::launch_agent(exe);
        super::sync_file(file(), false, "", |current| current == ours)
    }
}

#[cfg(test)]
#[path = "autostart_tests.rs"]
mod tests;
