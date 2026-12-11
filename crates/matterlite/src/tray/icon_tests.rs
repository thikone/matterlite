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
