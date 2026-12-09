// SPDX-License-Identifier: AGPL-3.0-only

use pathfinder_geometry::vector::vec2f;

use super::*;

#[test]
fn the_reserved_space_is_the_larger_size_within_the_constraint() {
    let loose = SizeConstraint::new(vec2f(0., 0.), vec2f(1000., 1000.));
    // Bold is wider: its width; the taller of the two.
    assert_eq!(
        reserved_size(vec2f(40., 16.), vec2f(46., 17.), &loose),
        vec2f(46., 17.)
    );
    // Never past the constraint, never under its minimum.
    let tight = SizeConstraint::new(vec2f(50., 0.), vec2f(60., 12.));
    assert_eq!(
        reserved_size(vec2f(40., 16.), vec2f(70., 17.), &tight),
        vec2f(60., 12.)
    );
    assert_eq!(
        reserved_size(vec2f(40., 10.), vec2f(44., 10.), &tight),
        vec2f(50., 10.)
    );
}

#[test]
fn the_shown_text_is_centred() {
    assert_eq!(
        centred(vec2f(100., 20.), vec2f(46., 17.), vec2f(40., 16.)),
        vec2f(103., 20.5)
    );
    // Same size: where it was.
    assert_eq!(
        centred(vec2f(100., 20.), vec2f(46., 17.), vec2f(46., 17.)),
        vec2f(100., 20.)
    );
}
