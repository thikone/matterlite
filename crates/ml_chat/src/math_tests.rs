// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

const TEXT: ColorU = ColorU {
    r: 0x3f,
    g: 0x43,
    b: 0x50,
    a: 0xff,
};

#[test]
fn a_formula_is_an_svg_in_the_text_colour() {
    let (svg, width, height) = typeset("\\frac{a}{b} + \\sqrt{x^2}", true, TEXT).unwrap();
    let svg = String::from_utf8(svg).unwrap();
    assert!(svg.starts_with("<svg"), "{svg}");
    assert!(svg.contains("<path"), "glyphs as outlines");
    assert!(
        svg.contains("rgba(63,67,80"),
        "drawn in the text colour: {svg}"
    );
    assert!(width > 1. && height > 1., "{width} x {height}");
    // Inline is lower than display.
    let (_, _, inline) = typeset("\\frac{a}{b}", false, TEXT).unwrap();
    let (_, _, display) = typeset("\\frac{a}{b}", true, TEXT).unwrap();
    assert!(inline < display, "{inline} < {display}");
}

#[test]
fn tex_that_does_not_compile_is_none() {
    assert!(typeset("\\frac{a}{", true, TEXT).is_none());
    assert!(typeset("   ", false, TEXT).is_none());
    assert!(typeset(&"x".repeat(MAX_TEX + 1), false, TEXT).is_none());
}

#[test]
fn formulas_are_kept_by_tex_kind_and_colour() {
    let first = formula("e^{i\\pi}", false, TEXT).unwrap();
    let again = formula("e^{i\\pi}", false, TEXT).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    let other = formula("e^{i\\pi}", false, ColorU::white()).unwrap();
    assert!(!Arc::ptr_eq(&first, &other));
    assert_ne!(first.source, other.source, "another image");
    assert!(formula("\\frac{", false, TEXT).is_none());
}
