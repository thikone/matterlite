// SPDX-License-Identifier: AGPL-3.0-only
// Modelled on warp-terminal `app/build.rs` @ 5bb7bcc6a (`embed_resource_file`: an `.rc` file
// with the icon as `IDI_ICON` and the version, compiled with `embed-resource`); the script is
// new.

//! Windows: the executable's icon, MatterLite's mark (`src/tray/mark.rs`, drawn at each size
//! Windows asks for), and its version information. WarpUI takes the window's and the
//! taskbar's icon from the same resource.

#[path = "src/tray/mark.rs"]
mod mark;

fn main() {
    println!("cargo:rerun-if-changed=src/tray/mark.rs");
    println!("cargo:rerun-if-env-changed=GIT_RELEASE_TAG");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources();
    }
}

/// WarpUI's `IDI_ICON` (`windowing/winit/window.rs`).
#[cfg(windows)]
const IDI_ICON: u16 = 0x101;

#[cfg(windows)]
fn windows_resources() {
    use std::env;
    use std::path::PathBuf;

    let out = PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    let icon = out.join("matterlite.ico");
    std::fs::write(&icon, mark::ico(&mark::ICON_SIZES)).expect("writing the icon");

    let number = |part: &str| env::var(format!("CARGO_PKG_VERSION_{part}")).unwrap_or_default();
    let (major, minor, patch) = (number("MAJOR"), number("MINOR"), number("PATCH"));
    // As `main.rs` names the release.
    let version = env::var("GIT_RELEASE_TAG")
        .unwrap_or_else(|_| format!("v{}-dev", env::var("CARGO_PKG_VERSION").unwrap_or_default()));
    // A quoted path in an `.rc` file takes its backslashes doubled.
    let icon_path = icon.display().to_string().replace('\\', "\\\\");
    let rc = format!(
        r#"#pragma code_page(65001)
{IDI_ICON} ICON "{icon_path}"
1 VERSIONINFO
FILEVERSION     {major},{minor},{patch},0
PRODUCTVERSION  {major},{minor},{patch},0
FILEFLAGSMASK   0x3F
FILEFLAGS       0
FILEOS          0x40004
FILETYPE        0x1
FILESUBTYPE     0
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "FileDescription",  "MatterLite\0"
            VALUE "FileVersion",      "{version}\0"
            VALUE "OriginalFilename", "matterlite.exe\0"
            VALUE "ProductName",      "MatterLite\0"
            VALUE "ProductVersion",   "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
    );
    let rc_path = out.join("matterlite.rc");
    std::fs::write(&rc_path, rc).expect("writing the resource script");
    embed_resource::compile(&rc_path, embed_resource::NONE)
        .manifest_required()
        .expect("compiling the icon and version resource (rc.exe, from the Windows SDK)");
}
