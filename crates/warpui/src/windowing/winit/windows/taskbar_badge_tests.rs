// SPDX-License-Identifier: MIT
// MatterLite: new code (no Warp counterpart).

use super::*;

fn pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
    let at = (y * SIZE + x) * 4;
    pixels[at..at + 4].try_into().unwrap()
}

fn white_columns(pixels: &[u8]) -> Vec<usize> {
    (0..SIZE)
        .filter(|x| (0..SIZE).any(|y| pixel(pixels, *x, y) == [255, 255, 255, 255]))
        .collect()
}

#[test]
fn no_badge_has_no_icon() {
    assert_eq!(render(UnreadBadge::None), None);
}

#[test]
fn a_dot_is_a_smaller_red_disc_without_text() {
    let pixels = render(UnreadBadge::Dot).unwrap();
    assert_eq!(pixel(&pixels, 16, 16), [RED[2], RED[1], RED[0], 255]);
    assert_eq!(pixel(&pixels, 0, 16)[3], 0, "transparent outside the disc");
    assert!(white_columns(&pixels).is_empty());
}

#[test]
fn counts_are_white_on_red_and_centred() {
    let pixels = render(UnreadBadge::Count(7)).unwrap();
    assert_eq!(pixel(&pixels, 0, 0)[3], 0, "corners stay transparent");
    assert_eq!(pixel(&pixels, 16, 2)[3], 255, "the disc fills the icon");
    let columns = white_columns(&pixels);
    assert_eq!(columns.len(), 12, "one glyph, 3 columns at scale 4");
    assert_eq!(columns.first(), Some(&10));

    let two = white_columns(&render(UnreadBadge::Count(42)).unwrap());
    assert_eq!((two[0], *two.last().unwrap()), (5, 25));
    let many = render(UnreadBadge::Count(250)).unwrap();
    assert_eq!(
        many,
        render(UnreadBadge::Count(100)).unwrap(),
        "both read 99+"
    );
}
