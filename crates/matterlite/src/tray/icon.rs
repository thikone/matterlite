// SPDX-License-Identifier: AGPL-3.0-only

//! The tray icon: MatterLite's mark ([`mark`]) at the size the tray shows, so the letter's
//! strokes stay whole pixels, with the unread mark in its top-right corner (a red disc for
//! mentions, a white dot for other unread messages).

use warpui::platform::UnreadBadge;

// The drawing, shared with `build.rs` (the executable's icon on Windows).
#[path = "mark.rs"]
pub mod mark;

pub fn tray_icon(badge: UnreadBadge) -> tray_icon::Icon {
    let size = icon_size();
    tray_icon::Icon::from_rgba(pixels(badge, size), size as u32, size as u32)
        .expect("the pixel buffer matches the icon size")
}

/// The tray's icon size in pixels: the system's small icon on Windows (20 at 125%), a
/// Retina menu bar icon on macOS, and a common StatusNotifierItem size on Linux.
fn icon_size() -> usize {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
        // SAFETY: a plain query without pointers.
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
        usize::try_from(size).unwrap_or(16).clamp(16, 64)
    }
    #[cfg(target_os = "macos")]
    {
        36
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        32
    }
}

/// `size`×`size` RGBA pixels, rows top to bottom.
pub fn pixels(badge: UnreadBadge, size: usize) -> Vec<u8> {
    mark::pixels(
        match badge {
            UnreadBadge::None => mark::Badge::None,
            UnreadBadge::Count(_) => mark::Badge::Mention,
            UnreadBadge::Dot => mark::Badge::Unread,
        },
        size,
    )
}

#[cfg(test)]
#[path = "icon_tests.rs"]
mod tests;
