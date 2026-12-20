// SPDX-License-Identifier: AGPL-3.0-only
// Derived from warp-terminal `app/src/themes/theme_creator.rs` and `InMemoryThemeOptions` in
// `app/src/themes/theme.rs` @ 5bb7bcc6a — adapted for MatterLite.
// Original: Copyright (C) 2020-2026 Denver Technologies, Inc.

//! A theme from an image (M9 step 6, Warp's theme creator): the image's five main colours
//! (k-means in Lab space), one chosen as the background, the foreground black or white for
//! contrast, and the accent the remaining colour furthest from the nearer of the two
//! (CIEDE2000; Warp sums the distances). The image is the theme's background at 30% opacity.
//!
//! MatterLite scales the image down to at most [`SAMPLE_SIZE`] pixels a side first, so a
//! photo is analysed in a moment.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use deltae::{DE2000, DeltaE, LabValue, Round as _};
use kmeans_colors::{Sort, get_kmeans_hamerly};
use palette::{FromColor, IntoColor, Lab, Pixel, Srgb, Srgba};
use pathfinder_color::ColorU;
use warp_core::ui::color::pick_foreground_color;
use warp_core::ui::theme::{Details, Image, WarpTheme};
use warpui::assets::asset_cache::AssetSource;

use crate::default_themes::{dark_mode_colors, light_mode_colors};

/// Images are scaled down to fit this many pixels a side before their colours are found.
pub const SAMPLE_SIZE: u32 = 256;
/// How many colours an image gives.
pub const COLOR_COUNT: usize = 5;
/// The image's opacity over the background.
pub const IMAGE_OPACITY: u8 = 30;

/// Uses a k-means algorithm to identify the 5 most average colors in an image.
pub fn top_colors_for_image(image_path: &Path) -> Result<Vec<ColorU>> {
    let image = image::open(image_path).map_err(|error| anyhow!(error))?;
    let image = if image.width() > SAMPLE_SIZE || image.height() > SAMPLE_SIZE {
        image.thumbnail(SAMPLE_SIZE, SAMPLE_SIZE)
    } else {
        image
    };
    let image = image.into_rgba8();
    let lab: Vec<Lab> = Srgba::from_raw_slice(image.as_raw())
        .iter()
        .map(|x| x.into_format::<_, f32>().into_color())
        .collect();
    if lab.is_empty() {
        return Err(anyhow!("the image is empty"));
    }

    let result = get_kmeans_hamerly(COLOR_COUNT, 20, 5.0, false, &lab, 0_u64);
    let colors = Lab::sort_indexed_colors(&result.centroids, &result.indices);
    Ok(colors
        .iter()
        .map(|color| {
            let rgb: Srgb<u8> = Srgb::from_color(color.centroid).into_format();
            ColorU::new(rgb.red, rgb.green, rgb.blue, 255)
        })
        .collect())
}

pub fn pick_accent_color_from_options(
    known_colors: &[ColorU],
    accent_options: &[ColorU],
) -> ColorU {
    if let Some(max_accent) = accent_options.iter().max_by_key(|color| {
        let accent_lab = lab_from_coloru(**color);
        known_colors
            .iter()
            .map(|known_color| {
                let known_color_lab = lab_from_coloru(*known_color);
                // Convert DeltaE to i64 to avoid floating point comparison issues. 4 decimal places is enough,
                // per DeltaE lib code.
                DeltaE::new(accent_lab, known_color_lab, DE2000)
                    .round_to(4)
                    .value()
                    * 10000.0
            })
            .sum::<f32>() as i64
    }) {
        *max_accent
    } else {
        log::warn!("At least one accent color should be provided.");
        ColorU::white()
    }
}

/// MatterLite: the option furthest from the *nearest* known colour. MatterLite draws links and
/// mentions in the accent, so it has to stand out from the background as well as from the
/// text; Warp's sum of the distances can pick a colour next to the background (a near-black
/// accent on a near-black background).
pub fn pick_distinct_accent_color(known_colors: &[ColorU], accent_options: &[ColorU]) -> ColorU {
    accent_options
        .iter()
        .max_by_key(|color| {
            let accent_lab = lab_from_coloru(**color);
            known_colors
                .iter()
                .map(|known_color| {
                    let distance = DeltaE::new(accent_lab, lab_from_coloru(*known_color), DE2000)
                        .round_to(4)
                        .value()
                        * 10000.0;
                    distance as i64
                })
                .min()
                .unwrap_or_default()
        })
        .copied()
        .unwrap_or_else(|| {
            log::warn!("At least one accent color should be provided.");
            ColorU::white()
        })
}

fn lab_from_coloru(color: ColorU) -> LabValue {
    let palette = Lab::from_color(Srgb::from_components((
        color.r as f32 / 255.0,
        color.g as f32 / 255.0,
        color.b as f32 / 255.0,
    )));
    LabValue {
        l: palette.l,
        a: palette.a,
        b: palette.b,
    }
}

/// A theme being made from an image: its name, the image, the image's colours and the one
/// chosen as the background (Warp's `InMemoryThemeOptions`).
#[derive(Clone, Debug, PartialEq)]
pub struct ImageThemeOptions {
    name: String,
    path: PathBuf,
    possible_bg_colors: Vec<ColorU>,
    chosen_bg_color_index: usize,
}

impl ImageThemeOptions {
    /// Reads the image's colours (slow for a large image: call it off the main thread).
    pub fn new(name: String, path: PathBuf) -> Result<Self> {
        let colors = top_colors_for_image(&path)?;
        Ok(Self::with_colors(name, path, colors))
    }

    pub fn with_colors(name: String, path: PathBuf, possible_bg_colors: Vec<ColorU>) -> Self {
        Self {
            name,
            path,
            possible_bg_colors,
            chosen_bg_color_index: 0,
        }
    }

    pub fn chosen_bg_color(&self) -> ColorU {
        self.possible_bg_colors
            .get(self.chosen_bg_color_index)
            .copied()
            .unwrap_or(ColorU::black())
    }

    pub fn possible_bg_colors(&self) -> &[ColorU] {
        &self.possible_bg_colors
    }

    pub fn chosen_bg_color_index(&self) -> usize {
        self.chosen_bg_color_index
    }

    pub fn set_chosen_bg_color_index(&mut self, index: usize) {
        if index < self.possible_bg_colors.len() {
            self.chosen_bg_color_index = index;
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn set_name(&mut self, name: String) {
        self.name = name;
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn set_path(&mut self, path: PathBuf) {
        self.path = path;
    }

    pub fn theme(&self) -> WarpTheme {
        let bg_color = self.chosen_bg_color();
        let fg_color = pick_foreground_color(bg_color);
        let possible_accent_colors: Vec<ColorU> = self
            .possible_bg_colors
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != self.chosen_bg_color_index)
            .map(|(_, color)| *color)
            .collect();
        let accent_color =
            pick_distinct_accent_color(&[bg_color, fg_color], &possible_accent_colors[..]);

        let (details, terminal_colors) = if fg_color.eq(&ColorU::white()) {
            (Details::Darker, dark_mode_colors())
        } else {
            (Details::Lighter, light_mode_colors())
        };

        WarpTheme::new(
            bg_color.into(),
            fg_color,
            accent_color.into(),
            None,
            Some(details),
            terminal_colors,
            Some(Image {
                // Note that, as an invariant, in-memory themes come from local files.
                source: AssetSource::LocalFile {
                    path: self.path.to_string_lossy().into_owned(),
                    content_version: None,
                },
                opacity: IMAGE_OPACITY,
            }),
            Some(self.name.clone()),
        )
    }
}

#[cfg(test)]
#[path = "theme_creator_tests.rs"]
mod tests;
