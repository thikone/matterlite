// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn the_entry_starts_this_executable_with_the_flag() {
    let exe = Path::new("/opt/Matter Lite/matterlite");
    assert_eq!(
        command_line(exe),
        "\"/opt/Matter Lite/matterlite\" --autostart"
    );
    assert!(is_ours("\"/opt/Matter Lite/matterlite\" --autostart ", exe));
    assert!(!is_ours("\"/opt/other/matterlite\" --autostart", exe));
}

#[test]
fn desktop_entries_quote_the_path() {
    assert_eq!(quote_exec("/home/a b/ml"), "\"/home/a b/ml\"");
    assert_eq!(quote_exec("/x/$HOME\"q"), "\"/x/\\\\$HOME\\\\\"q\"");
    let entry = desktop_entry(Path::new("/home/a b/ml"));
    assert!(entry.starts_with("[Desktop Entry]\nType=Application\n"));
    assert_eq!(desktop_exec(&entry), Some("\"/home/a b/ml\" --autostart"));
}

#[test]
fn the_launch_agent_escapes_the_path() {
    let agent = launch_agent(Path::new("/Applications/A&B.app/Contents/MacOS/matterlite"));
    assert!(agent.contains("<string>/Applications/A&amp;B.app/Contents/MacOS/matterlite</string>"));
    assert!(agent.contains("<string>--autostart</string>"));
    assert!(agent.contains("<key>RunAtLoad</key>\n  <true/>"));
}

#[test]
fn turning_off_removes_only_this_copys_entry() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("autostart").join("matterlite.desktop");
    let ours = desktop_entry(Path::new("/a/matterlite"));
    sync_file(Some(file.clone()), true, &ours, |_| false).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), ours);

    // Another copy's entry stays.
    let theirs = desktop_entry(Path::new("/b/matterlite"));
    std::fs::write(&file, &theirs).unwrap();
    let is_ours = |current: &str| desktop_exec(current) == desktop_exec(&ours);
    sync_file(Some(file.clone()), false, "", is_ours).unwrap();
    assert!(file.exists());

    std::fs::write(&file, &ours).unwrap();
    sync_file(Some(file.clone()), false, "", is_ours).unwrap();
    assert!(!file.exists());
    // Nothing to remove: fine.
    sync_file(Some(file), false, "", is_ours).unwrap();
}
