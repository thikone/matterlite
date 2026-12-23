// SPDX-License-Identifier: AGPL-3.0-only

//! MatterLite's mark, drawn in code (the app has no icon artwork yet): a rounded square in
//! Mattermost's denim with a white "M". The tray icon draws it with the unread mark; on
//! Windows `build.rs` puts it in the executable as its icon ([`ico`]), which the window and
//! the taskbar take too; on Linux the window gets it at start.
//!
//! No dependencies: `build.rs` includes this file as it is.

// Each includer uses part of it.
#![allow(dead_code)]

const DENIM: [u8; 3] = [0x1e, 0x32, 0x5c];
const RED: [u8; 3] = [210, 75, 78];
const WHITE: [u8; 3] = [255, 255, 255];

/// 7×7 "M", rows top to bottom, bit 6 is the left column.
const LETTER_M: [u8; 7] = [
    0b1000001, 0b1100011, 0b1010101, 0b1001001, 0b1000001, 0b1000001, 0b1000001,
];

/// The unread mark in the top-right corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    None,
    /// A red disc.
    Mention,
    /// A white dot.
    Unread,
}

/// The sizes the executable's icon holds: Windows picks the one for each place and scale.
pub const ICON_SIZES: [usize; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

/// An `.ico` file with the plain mark at each of `sizes` (32-bit, the alpha channel used; the
/// AND mask left clear).
pub fn ico(sizes: &[usize]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes.iter().map(|size| dib(*size)).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len();
    for (size, image) in sizes.iter().zip(&images) {
        // 256 is written as 0.
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(image.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += image.len();
    }
    for image in images {
        out.extend_from_slice(&image);
    }
    out
}

/// One icon image: a BITMAPINFOHEADER (the height doubled, for the mask), BGRA rows bottom to
/// top, then the 1-bit AND mask, all clear.
fn dib(size: usize) -> Vec<u8> {
    let rgba = pixels(Badge::None, size);
    let mask_row = size.div_ceil(32) * 4;
    let mut out = Vec::with_capacity(40 + size * size * 4 + mask_row * size);
    for value in [40u32, size as u32, 2 * size as u32] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    for _ in 0..6 {
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    for y in (0..size).rev() {
        for x in 0..size {
            let at = (y * size + x) * 4;
            out.extend_from_slice(&[rgba[at + 2], rgba[at + 1], rgba[at], rgba[at + 3]]);
        }
    }
    out.resize(out.len() + mask_row * size, 0);
    out
}

/// `size`×`size` RGBA pixels, rows top to bottom.
pub fn pixels(badge: Badge, size: usize) -> Vec<u8> {
    let mut pixels = vec![0u8; size * size * 4];
    let side = size as f32;
    paint(&mut pixels, size, DENIM, |x, y| {
        rounded_square_coverage(x, y, side, side * 0.22)
    });
    // The letter at a whole-pixel scale, centred. Up to the tray's sizes it fills the square;
    // larger (the executable's icon), it is as large as fits with its corners inside the
    // rounded square.
    let radius = side * 0.22;
    let largest = ((size - 2) / 7).max(1);
    let scale = if size <= 36 {
        largest
    } else {
        (1..=largest)
            .rev()
            .find(|scale| {
                let at = ((size - 7 * scale) / 2) as f32 + 0.5;
                rounded_square_coverage(at, at, side, radius) >= 1.0
            })
            .unwrap_or(1)
    };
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
        Badge::None => return pixels,
        Badge::Mention => (side * 0.2, RED),
        Badge::Unread => (side * 0.15, WHITE),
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
