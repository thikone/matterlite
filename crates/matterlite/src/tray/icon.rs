// SPDX-License-Identifier: AGPL-3.0-only

//! The tray icon's pixels, drawn in code (the app has no icon artwork yet): a rounded
//! square in Mattermost's denim with a white "M", and the unread mark in its top-right
//! corner (a red disc for mentions, a white dot for other unread messages). It is drawn at
//! the size the tray shows, so the letter's strokes stay whole pixels.

use warpui::platform::UnreadBadge;

const DENIM: [u8; 3] = [0x1e, 0x32, 0x5c];
const RED: [u8; 3] = [210, 75, 78];
const WHITE: [u8; 3] = [255, 255, 255];

/// 7×7 "M", rows top to bottom, bit 6 is the left column.
const LETTER_M: [u8; 7] = [
    0b1000001, 0b1100011, 0b1010101, 0b1001001, 0b1000001, 0b1000001, 0b1000001,
];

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
    let mut pixels = vec![0u8; size * size * 4];
    let side = size as f32;
    paint(&mut pixels, size, DENIM, |x, y| {
        rounded_square_coverage(x, y, side, side * 0.22)
    });
    // The letter at a whole-pixel scale, centred.
    let scale = ((size - 2) / 7).max(1);
    let left = (size - 7 * scale) / 2;
    let top = (size - 7 * scale).div_ceil(2);
    for (row, bits) in LETTER_M.iter().enumerate() {
        for column in 0..7 {
            if bits & (0b1000000 >> column) == 0 {
                continue;
            }
            for dy in 0..scale {
                for dx in 0..scale {
                    let x = left + column * scale + dx;
                    let y = top + row * scale + dy;
                    blend(&mut pixels, size, x, y, WHITE, 1.0);
                }
            }
        }
    }
    // The mark in the top-right corner, with a denim ring so it stands off the letter.
    let (radius, color) = match badge {
        UnreadBadge::None => return pixels,
        UnreadBadge::Count(_) => (side * 0.2, RED),
        UnreadBadge::Dot => (side * 0.15, WHITE),
    };
    let ring = (side / 20.0).max(1.0);
    let center = (side - radius - ring * 0.5, radius + ring * 0.5);
    paint(&mut pixels, size, DENIM, |x, y| {
        disc_coverage(x, y, center, radius + ring)
    });
    paint(&mut pixels, size, color, |x, y| {
        disc_coverage(x, y, center, radius)
    });
    pixels
}

fn paint(pixels: &mut [u8], size: usize, color: [u8; 3], coverage: impl Fn(f32, f32) -> f32) {
    for y in 0..size {
        for x in 0..size {
            let amount = coverage(x as f32 + 0.5, y as f32 + 0.5);
            if amount > 0.0 {
                blend(pixels, size, x, y, color, amount);
            }
        }
    }
}

/// Blends `color` over the pixel by `amount` (straight alpha).
fn blend(pixels: &mut [u8], size: usize, x: usize, y: usize, color: [u8; 3], amount: f32) {
    let at = (y * size + x) * 4;
    let below = &mut pixels[at..at + 4];
    let below_alpha = below[3] as f32 / 255.0;
    let alpha = amount + below_alpha * (1.0 - amount);
    for channel in 0..3 {
        let mixed = if alpha > 0.0 {
            (color[channel] as f32 * amount + below[channel] as f32 * below_alpha * (1.0 - amount))
                / alpha
        } else {
            0.0
        };
        below[channel] = mixed.round() as u8;
    }
    below[3] = (alpha * 255.0).round() as u8;
}

fn disc_coverage(x: f32, y: f32, (cx, cy): (f32, f32), radius: f32) -> f32 {
    let distance = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
    (radius - distance + 0.5).clamp(0.0, 1.0)
}

fn rounded_square_coverage(x: f32, y: f32, side: f32, radius: f32) -> f32 {
    // The distance outside the square shrunk by the radius, then the rounded edge.
    let dx = (radius - x).max(x - (side - radius)).max(0.0);
    let dy = (radius - y).max(y - (side - radius)).max(0.0);
    let outside = (dx * dx + dy * dy).sqrt();
    (radius - outside + 0.5).clamp(0.0, 1.0)
}

#[cfg(test)]
#[path = "icon_tests.rs"]
mod tests;
