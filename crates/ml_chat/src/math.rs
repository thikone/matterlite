// SPDX-License-Identifier: AGPL-3.0-only

//! LaTeX formulas in messages (M9 step 10b), drawn with RaTeX: KaTeX's syntax, as the webapp
//! draws them with KaTeX. A formula becomes an SVG in the text colour, with the glyphs as
//! outlines (KaTeX's fonts, embedded), so it scales with the UI zoom. Formulas are kept by
//! their TeX, kind and colour; the image is made again when the image cache evicted it.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, LazyLock, Mutex};

use bytes::Bytes;
use ratex_layout::{LayoutOptions, layout, to_display_list, validate_layout};
use ratex_svg::{SvgOptions, render_to_svg};
use ratex_types::color::Color;
use ratex_types::math_style::MathStyle;
use warpui::assets::asset_cache::{AssetSource, AsyncAssetId, AsyncAssetType};
use warpui::color::ColorU;

/// The webapp's text for TeX that doesn't compile (`katex.error`).
pub const ERROR: &str = "Couldn't compile your LaTeX code. Please review the syntax and try again.";

/// SVG units per em; the image is scaled to the text size when drawn.
const EM: f64 = 40.;
/// Room around the ink, in SVG units, so antialiased edges aren't cut.
const PADDING: f64 = 2.;
/// Longer TeX isn't typeset (the webapp's KaTeX has `maxSize` and `maxExpand` limits; RaTeX
/// checks its own layout limits too).
const MAX_TEX: usize = 4000;
/// Formulas kept; the cache starts over past this.
const KEPT: usize = 512;

/// A typeset formula: its image, and its size in ems of the text it sits in.
#[derive(Clone, Debug)]
pub struct Formula {
    pub source: AssetSource,
    pub width: f32,
    pub height: f32,
}

struct MathAsset;
impl AsyncAssetType for MathAsset {}

type Key = (String, bool, ColorU);

static FORMULAS: LazyLock<Mutex<HashMap<Key, Option<Arc<Formula>>>>> =
    LazyLock::new(Default::default);

/// `tex` typeset in `color`: a block (`display`) or inline. `None` when it doesn't compile.
pub fn formula(tex: &str, display: bool, color: ColorU) -> Option<Arc<Formula>> {
    let key = (tex.to_owned(), display, color);
    let mut formulas = FORMULAS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(formula) = formulas.get(&key) {
        return formula.clone();
    }
    if formulas.len() >= KEPT {
        formulas.clear();
    }
    let typeset = typeset(tex, display, color).map(|(svg, width, height)| {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let svg = Bytes::from(svg);
        Arc::new(Formula {
            source: AssetSource::Async {
                id: AsyncAssetId::new::<MathAsset>(format!("{:x}", hasher.finish())),
                fetch: Arc::new(move || {
                    let svg = svg.clone();
                    Box::pin(async move { Ok(svg) })
                }),
            },
            width,
            height,
        })
    });
    formulas.insert(key, typeset.clone());
    typeset
}

/// The SVG, and its width and height in ems.
fn typeset(tex: &str, display: bool, color: ColorU) -> Option<(Vec<u8>, f32, f32)> {
    if tex.trim().is_empty() || tex.len() > MAX_TEX {
        return None;
    }
    let color = Color::new(
        f32::from(color.r) / 255.,
        f32::from(color.g) / 255.,
        f32::from(color.b) / 255.,
        f32::from(color.a) / 255.,
    );
    let options = LayoutOptions::default()
        .with_style(if display {
            MathStyle::Display
        } else {
            MathStyle::Text
        })
        .with_color(color);
    // Messages are anyone's input: a panic in the typesetter is a formula that doesn't
    // compile, not a crash.
    let list = catch_unwind(AssertUnwindSafe(|| {
        let nodes = ratex_parser::parser::parse(tex).ok()?;
        let root = layout(&nodes, &options);
        validate_layout(&root).ok()?;
        Some(to_display_list(&root))
    }))
    .ok()??;
    if list.width <= 0. || list.height + list.depth <= 0. {
        return None;
    }
    let svg = render_to_svg(
        &list,
        &SvgOptions {
            font_size: EM,
            padding: PADDING,
            embed_glyphs: true,
            ..SvgOptions::default()
        },
    );
    let width = (list.width * EM + 2. * PADDING) / EM;
    let height = ((list.height + list.depth) * EM + 2. * PADDING) / EM;
    Some((svg.into_bytes(), width as f32, height as f32))
}

#[cfg(test)]
#[path = "math_tests.rs"]
mod tests;
