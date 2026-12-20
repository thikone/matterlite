// SPDX-License-Identifier: AGPL-3.0-only
// Derived from warp-terminal `app/src/themes/theme_creator_tests.rs` @ 5bb7bcc6a — adapted for MatterLite.
// Original: Copyright (C) 2020-2026 Denver Technologies, Inc.

use super::*;

const OPAQUE: u8 = 255;

/// A PNG of two halves: `left` and `right`.
fn two_colour_image(dir: &Path, width: u32, left: [u8; 3], right: [u8; 3]) -> PathBuf {
    let image = image::RgbaImage::from_fn(width, width / 2, |x, _| {
        let [r, g, b] = if x < width / 2 { left } else { right };
        image::Rgba([r, g, b, 255])
    });
    let path = dir.join("two.png");
    image.save(&path).unwrap();
    path
}

#[test]
fn top_colors_include_the_image_colours() {
    let dir = tempfile::tempdir().unwrap();
    // Larger than the sample size, so it is scaled down first.
    let path = two_colour_image(dir.path(), 600, [200, 30, 40], [20, 40, 120]);
    let colors = top_colors_for_image(&path).expect("colours of a PNG");
    // Up to five: clusters left empty (two colours here) are dropped.
    assert!((2..=COLOR_COUNT).contains(&colors.len()), "{colors:?}");
    let near = |target: ColorU| {
        colors.iter().any(|color| {
            (color.r as i16 - target.r as i16).abs() <= 3
                && (color.g as i16 - target.g as i16).abs() <= 3
                && (color.b as i16 - target.b as i16).abs() <= 3
        })
    };
    assert!(near(ColorU::new(200, 30, 40, OPAQUE)), "{colors:?}");
    assert!(near(ColorU::new(20, 40, 120, OPAQUE)), "{colors:?}");
}

#[test]
fn top_colors_invalid_image_test() {
    let dir = tempfile::tempdir().unwrap();
    assert!(top_colors_for_image(&dir.path().join("this_doesnt_exist.jpg")).is_err());
    let not_an_image = dir.path().join("text.png");
    std::fs::write(&not_an_image, "hello").unwrap();
    assert!(top_colors_for_image(&not_an_image).is_err());
}

#[test]
fn accent_colors_contrast_test() {
    let foreground = ColorU::white();
    let background = ColorU::black();
    let accent_options = [
        ColorU::new(255, 0, 0, OPAQUE),
        ColorU::new(100, 0, 0, OPAQUE),
        ColorU::new(10, 0, 0, OPAQUE),
    ];
    assert_eq!(
        accent_options[1],
        pick_accent_color_from_options(&[background, foreground], &accent_options)
    );
}

#[test]
fn the_theme_follows_the_chosen_background() {
    let colors = vec![
        ColorU::new(10, 10, 30, OPAQUE),
        ColorU::new(240, 240, 230, OPAQUE),
        ColorU::new(200, 40, 40, OPAQUE),
    ];
    let mut options =
        ImageThemeOptions::with_colors("Dusk".to_owned(), PathBuf::from("dusk.png"), colors);
    let dark = options.theme();
    assert_eq!(dark.name().as_deref(), Some("Dusk"));
    assert_eq!(
        dark.background().into_solid(),
        ColorU::new(10, 10, 30, OPAQUE)
    );
    assert_eq!(dark.foreground().into_solid(), ColorU::white());
    assert_eq!(dark.background_image().unwrap().opacity, IMAGE_OPACITY);

    options.set_chosen_bg_color_index(1);
    let light = options.theme();
    assert_eq!(light.foreground().into_solid(), ColorU::black());
    assert!(matches!(light.details_kind(), Details::Lighter));
    // An index past the colours is ignored.
    options.set_chosen_bg_color_index(9);
    assert_eq!(options.chosen_bg_color_index(), 1);
}

#[test]
fn the_accent_stands_out_from_the_background_and_the_text() {
    // The jellyfish's colours with the darkest as the background: Warp's sum picks the other
    // near-black (far from the white text), MatterLite the pink.
    let background = ColorU::new(14, 13, 30, OPAQUE);
    let options = [
        ColorU::new(23, 22, 55, OPAQUE),
        ColorU::new(94, 38, 70, OPAQUE),
        ColorU::new(200, 50, 110, OPAQUE),
        ColorU::new(112, 118, 129, OPAQUE),
    ];
    let known = [background, ColorU::white()];
    assert_eq!(pick_accent_color_from_options(&known, &options), options[0]);
    assert_eq!(pick_distinct_accent_color(&known, &options), options[2]);
}
