// SPDX-License-Identifier: MIT
// MatterLite: new code (no Warp counterpart) — tests for the idle time.

use super::*;

#[test]
fn input_in_the_app_resets_its_idle_time() {
    note_input();
    assert!(app_idle_time() < Duration::from_secs(5));
    // without a system idle time the app's is used
    assert!(idle_time() < Duration::from_secs(60 * 60 * 24 * 365));
}

#[test]
fn the_system_idle_time_can_be_read() {
    // ReportedIssues.md CHAT-001; on Linux only in a desktop session it reads: X11, or GNOME
    // on Wayland (with its session bus)
    if cfg!(any(target_os = "linux", target_os = "freebsd")) {
        let var = |name| std::env::var(name).unwrap_or_default();
        let readable = if var("WAYLAND_DISPLAY").is_empty() {
            !var("DISPLAY").is_empty()
        } else {
            var("XDG_CURRENT_DESKTOP").contains("GNOME")
        };
        if !readable {
            return;
        }
    }
    assert!(system_idle_time().is_some());
}
