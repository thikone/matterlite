// SPDX-License-Identifier: MIT
// MatterLite: new code (no Warp counterpart) — the unread mark on the taskbar button.

//! The taskbar button's overlay icon (`ITaskbarList3::SetOverlayIcon`): a red circle with the
//! mention count, or a smaller one for unread messages without mentions.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HGDIOBJ};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, HICON, ICONINFO};
use windows::core::{HSTRING, PCWSTR};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::platform::UnreadBadge;

/// The icon's side in pixels; the taskbar scales it to its overlay size.
pub(crate) const SIZE: usize = 32;
/// Mattermost's mention red.
const RED: [u8; 3] = [210, 75, 78];

/// Sets or clears the overlay of the window's taskbar button.
pub(crate) fn set_overlay(window: &Window, badge: UnreadBadge) -> windows::core::Result<()> {
    let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else {
        return Ok(());
    };
    let hwnd = HWND(handle.hwnd.get() as _);
    unsafe {
        // The taskbar list is a COM object: the UI thread is usually initialised already
        // (drag and drop); a second call is harmless.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let list: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
        list.HrInit()?;
        let Some(pixels) = render(badge) else {
            return list.SetOverlayIcon(hwnd, HICON::default(), PCWSTR::null());
        };
        let icon = create_icon(&pixels)?;
        let description = HSTRING::from(match badge {
            UnreadBadge::Count(1) => "1 mention".to_owned(),
            UnreadBadge::Count(count) => format!("{count} mentions"),
            _ => "Unread messages".to_owned(),
        });
        let result = list.SetOverlayIcon(hwnd, icon, &description);
        let _ = DestroyIcon(icon);
        result
    }
}

/// An icon from `SIZE`×`SIZE` BGRA pixels with straight alpha.
unsafe fn create_icon(pixels: &[u8]) -> windows::core::Result<HICON> {
    unsafe {
        let color = CreateBitmap(
            SIZE as i32,
            SIZE as i32,
            1,
            32,
            Some(pixels.as_ptr().cast()),
        );
        // A 32-bit color bitmap carries the transparency; the mask is all zeros (rows are
        // padded to 16 bits).
        let mask_bits = vec![0u8; SIZE.div_ceil(16) * 2 * SIZE];
        let mask = CreateBitmap(
            SIZE as i32,
            SIZE as i32,
            1,
            1,
            Some(mask_bits.as_ptr().cast()),
        );
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        let _ = DeleteObject(HGDIOBJ(color.0));
        let _ = DeleteObject(HGDIOBJ(mask.0));
        icon
    }
}

/// 3×5 glyphs for the count: rows top to bottom, bit 2 is the left column.
const GLYPHS: [(char, [u8; 5]); 11] = [
    ('0', [0b111, 0b101, 0b101, 0b101, 0b111]),
    ('1', [0b010, 0b110, 0b010, 0b010, 0b111]),
    ('2', [0b111, 0b001, 0b111, 0b100, 0b111]),
    ('3', [0b111, 0b001, 0b111, 0b001, 0b111]),
    ('4', [0b101, 0b101, 0b111, 0b001, 0b001]),
    ('5', [0b111, 0b100, 0b111, 0b001, 0b111]),
    ('6', [0b111, 0b100, 0b111, 0b101, 0b111]),
    ('7', [0b111, 0b001, 0b001, 0b010, 0b010]),
    ('8', [0b111, 0b101, 0b111, 0b101, 0b111]),
    ('9', [0b111, 0b101, 0b111, 0b001, 0b111]),
    ('+', [0b000, 0b010, 0b111, 0b010, 0b000]),
];

/// The badge as `SIZE`×`SIZE` BGRA pixels (rows top to bottom), or none for no badge: a red
/// disc with the count in white ("99+" above 99), or a smaller disc for unread messages.
pub(crate) fn render(badge: UnreadBadge) -> Option<Vec<u8>> {
    let (radius, text) = match badge {
        UnreadBadge::None => return None,
        UnreadBadge::Dot => (SIZE as f32 * 0.32, String::new()),
        UnreadBadge::Count(count) => (
            SIZE as f32 / 2.0 - 0.5,
            if count > 99 {
                "99+".to_owned()
            } else {
                count.to_string()
            },
        ),
    };
    let mut pixels = vec![0u8; SIZE * SIZE * 4];
    let center = SIZE as f32 / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 + 0.5 - center;
            let dy = y as f32 + 0.5 - center;
            // Anti-aliased edge: the pixel's share inside the circle.
            let coverage = (radius - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            if coverage > 0.0 {
                let at = (y * SIZE + x) * 4;
                pixels[at..at + 4].copy_from_slice(&[
                    RED[2],
                    RED[1],
                    RED[0],
                    (coverage * 255.0).round() as u8,
                ]);
            }
        }
    }
    let glyphs: Vec<[u8; 5]> = text
        .chars()
        .filter_map(|c| GLYPHS.iter().find(|(g, _)| *g == c).map(|(_, rows)| *rows))
        .collect();
    if glyphs.is_empty() {
        return Some(pixels);
    }
    let scale = match glyphs.len() {
        1 => 4,
        2 => 3,
        _ => 2,
    };
    let gap = scale;
    let width = glyphs.len() * 3 * scale + (glyphs.len() - 1) * gap;
    let height = 5 * scale;
    let left = (SIZE - width) / 2;
    let top = (SIZE - height) / 2;
    for (index, rows) in glyphs.iter().enumerate() {
        let glyph_left = left + index * (3 * scale + gap);
        for (row, bits) in rows.iter().enumerate() {
            for column in 0..3 {
                if bits & (0b100 >> column) == 0 {
                    continue;
                }
                for y in 0..scale {
                    for x in 0..scale {
                        let px = glyph_left + column * scale + x;
                        let py = top + row * scale + y;
                        let at = (py * SIZE + px) * 4;
                        pixels[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
                    }
                }
            }
        }
    }
    Some(pixels)
}

#[cfg(test)]
#[path = "taskbar_badge_tests.rs"]
mod tests;
