// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn pixel(pixels: &[u8], size: usize, x: usize, y: usize) -> [u8; 4] {
    let at = (y * size + x) * 4;
    pixels[at..at + 4].try_into().unwrap()
}

const DENIM_PIXEL: [u8; 4] = [0x1e, 0x32, 0x5c, 255];
const WHITE_PIXEL: [u8; 4] = [255, 255, 255, 255];

#[test]
fn the_plain_icon_is_a_denim_square_with_a_white_m() {
    // 20 px (Windows at 125%): the letter at 2× is 14 px from (3, 3).
    let pixels = pixels(UnreadBadge::None, 20);
    assert_eq!(pixels.len(), 20 * 20 * 4);
    assert_eq!(
        pixel(&pixels, 20, 0, 0)[3],
        0,
        "rounded corners are transparent"
    );
    assert_eq!(pixel(&pixels, 20, 10, 1), DENIM_PIXEL);
    // The left stroke, the bottom of the V (column 3, row 3), and below it.
    assert_eq!(pixel(&pixels, 20, 3, 15), WHITE_PIXEL);
    assert_eq!(pixel(&pixels, 20, 9, 9), WHITE_PIXEL);
    assert_eq!(pixel(&pixels, 20, 9, 12), DENIM_PIXEL);
}

#[test]
fn the_letter_scales_in_whole_pixels() {
    for (size, scale) in [(16, 2), (20, 2), (24, 3), (32, 4), (36, 4)] {
        let pixels = pixels(UnreadBadge::None, size);
        let white: Vec<usize> = (0..size)
            .filter(|x| (0..size).any(|y| pixel(&pixels, size, *x, y) == WHITE_PIXEL))
            .collect();
        assert_eq!(white.len(), 7 * scale, "{size} px");
    }
}

#[test]
fn mentions_add_a_red_disc_and_unread_a_white_dot() {
    let size = 20;
    let mentions = pixels(UnreadBadge::Count(3), size);
    assert_eq!(pixel(&mentions, size, 15, 4), [210, 75, 78, 255]);
    let unread = pixels(UnreadBadge::Dot, size);
    assert_eq!(pixel(&unread, size, 16, 3), WHITE_PIXEL);
    assert_ne!(mentions, unread);
    // Every count draws the same icon (the tooltip carries the number).
    assert_eq!(mentions, pixels(UnreadBadge::Count(40), size));
    // The letter's left half stays clear of the mark.
    assert_eq!(
        pixel(&mentions, size, 3, 5),
        pixel(&pixels(UnreadBadge::None, size), size, 3, 5)
    );
}

#[test]
fn the_executables_icon_holds_each_size() {
    let file = mark::ico(&mark::ICON_SIZES);
    let u16_at = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]) as usize;
    let u32_at = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(
        (u16_at(0), u16_at(2), u16_at(4)),
        (0, 1, mark::ICON_SIZES.len())
    );
    for (index, size) in mark::ICON_SIZES.iter().copied().enumerate() {
        let entry = 6 + 16 * index;
        let side = if size == 256 { 0 } else { size };
        assert_eq!(
            (file[entry] as usize, file[entry + 1] as usize),
            (side, side)
        );
        assert_eq!(
            (u16_at(entry + 4), u16_at(entry + 6)),
            (1, 32),
            "planes, bits"
        );
        let (bytes, offset) = (u32_at(entry + 8), u32_at(entry + 12));
        assert_eq!(bytes, 40 + size * size * 4 + size.div_ceil(32) * 4 * size);
        assert!(offset + bytes <= file.len());
        // The header: its size, the width, and the height doubled for the mask.
        assert_eq!(
            (u32_at(offset), u32_at(offset + 4), u32_at(offset + 8)),
            (40, size, 2 * size)
        );
        // The top-left pixel is the last row's first: a transparent corner.
        let last_row = offset + 40 + (size - 1) * size * 4;
        assert_eq!(file[last_row + 3], 0, "{size} px corner");
    }
}

#[test]
fn a_large_mark_keeps_the_letter_inside_the_square() {
    for size in [48, 64, 256] {
        let pixels = mark::pixels(mark::Badge::None, size);
        let white = |x: usize, y: usize| pixel(&pixels, size, x, y) == WHITE_PIXEL;
        let left = (0..size).find(|x| (0..size).any(|y| white(*x, y))).unwrap();
        let top = (0..size).find(|y| (0..size).any(|x| white(x, *y))).unwrap();
        assert!(white(left, top), "{size} px: the M's top-left corner");
        // The rounded corner cuts in by about 0.29 of its radius along the diagonal: the
        // letter's corner lies further in.
        let inset = size as f32 * 0.22 * (1. - std::f32::consts::FRAC_1_SQRT_2);
        assert!(
            left.min(top) as f32 + 1. >= inset,
            "{size} px: {left}, {top}"
        );
        assert_eq!(pixel(&pixels, size, 0, 0)[3], 0);
    }
}
