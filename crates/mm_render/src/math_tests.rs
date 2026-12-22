// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn formulas(message: &str) -> Vec<String> {
    protect(message, &[]).1
}

#[test]
fn formulas_follow_the_webapps_rule() {
    assert_eq!(
        formulas("Euler: $e^{i\\pi} + 1 = 0$."),
        ["e^{i\\pi} + 1 = 0"]
    );
    assert_eq!(formulas("$a$ and $b$"), ["a", "b"]);
    // Trimmed, as `marked` keeps them.
    assert_eq!(formulas("$ x^2 $"), ["x^2"]);
    // A word character right after the closing `$`, or right before the opening one: text.
    assert!(formulas("costs $5 and $10").is_empty());
    assert!(formulas("$a$b").is_empty());
    assert!(formulas("a$x$").is_empty());
    // No line break inside, nothing empty, `$$` isn't display math.
    assert!(formulas("$a\nb$").is_empty());
    assert!(formulas("$$").is_empty());
    // `$$x$$` is `$`, the formula `x` and `$`, as in `marked`.
    assert_eq!(formulas("$$x$$"), ["x"]);
    // A backslash doesn't escape the `$` in `marked`.
    assert_eq!(formulas("\\$x$"), ["x"]);
}

#[test]
fn code_keeps_its_dollars() {
    let message = "`$x$` and $y$";
    let code = std::slice::from_ref(&(0..5));
    let (protected, found) = protect(message, code);
    assert_eq!(found, ["y"]);
    assert!(protected.starts_with("`$x$` and "));
    // A formula can't end inside code that starts after it.
    assert!(
        protect("$a `b$` c", std::slice::from_ref(&(3..7)))
            .1
            .is_empty()
    );
}

#[test]
fn placeholders_come_back_as_formulas() {
    let (protected, found) = protect("so $a$, then $b$!", &[]);
    assert_eq!(
        split(&protected, &found),
        [
            Piece::Text("so "),
            Piece::Math("a"),
            Piece::Text(", then "),
            Piece::Math("b"),
            Piece::Text("!"),
        ]
    );
    // Private-use characters typed in a message stay text.
    let typed = format!("x{OPEN}9{CLOSE}y");
    assert_eq!(
        split(&typed, &found)
            .iter()
            .map(|piece| match piece {
                Piece::Text(text) => *text,
                Piece::Math(_) => "MATH",
            })
            .collect::<String>(),
        typed
    );
}

#[test]
fn lines_start_after_each_newline() {
    assert_eq!(line_starts("ab\ncd\n"), [0, 3, 6]);
}
