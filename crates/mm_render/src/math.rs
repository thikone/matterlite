// SPDX-License-Identifier: AGPL-3.0-only

//! Inline LaTeX (M9 step 10b), found as the webapp's `marked` finds it
//! (`mattermost/marked`, rule `inlinelatex: /^\$([^\$\n]+)\$(?!\w)/`): a `$` after a non-word
//! character (or at the start), text without `$` or a line break, and a `$` that no word
//! character follows. Code spans and code blocks keep their `$`.
//!
//! comrak doesn't know the rule, so before parsing each formula is swapped for a placeholder
//! comrak leaves alone (two private-use characters around its number); the text spans give
//! them back as [`SpanKind::Math`](crate::SpanKind::Math).

use std::ops::Range;

const OPEN: char = '\u{E000}';
const CLOSE: char = '\u{E001}';

/// The message with each inline formula replaced by a placeholder, and the formulas (trimmed,
/// as `marked` keeps them). `code`: the byte ranges of code spans and blocks.
pub(crate) fn protect(message: &str, code: &[Range<usize>]) -> (String, Vec<String>) {
    let mut out = String::with_capacity(message.len());
    let mut formulas = Vec::new();
    let bytes = message.as_bytes();
    let mut at = 0;
    let mut copied = 0;
    while at < bytes.len() {
        if let Some(range) = code.iter().find(|range| range.contains(&at)) {
            at = range.end.max(at + 1);
            continue;
        }
        if bytes[at] == b'$'
            && (at == 0 || !is_word(bytes[at - 1]))
            && let Some(end) = formula_end(message, at, code)
        {
            out.push_str(&message[copied..at]);
            out.push(OPEN);
            out.push_str(&formulas.len().to_string());
            out.push(CLOSE);
            formulas.push(message[at + 1..end].trim().to_owned());
            at = end + 1;
            copied = at;
            continue;
        }
        at += 1;
    }
    out.push_str(&message[copied..]);
    (out, formulas)
}

/// The closing `$` of a formula opening at `start`.
fn formula_end(message: &str, start: usize, code: &[Range<usize>]) -> Option<usize> {
    let rest = &message[start + 1..];
    let length = rest.find(['$', '\n'])?;
    let end = start + 1 + length;
    if length == 0 || message.as_bytes()[end] != b'$' {
        return None;
    }
    // A code span inside belongs to the formula in `marked` too; one starting at the `$` is
    // code.
    if code
        .iter()
        .any(|range| range.contains(&end) && range.start > start)
    {
        return None;
    }
    let after = message.as_bytes().get(end + 1).copied();
    (!after.is_some_and(is_word)).then_some(end)
}

/// JavaScript's `\w`.
fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// A piece of text: plain, or a formula.
#[derive(Debug, PartialEq)]
pub(crate) enum Piece<'a> {
    Text(&'a str),
    Math(&'a str),
}

/// Text with placeholders in pieces.
pub(crate) fn split<'a>(text: &'a str, formulas: &'a [String]) -> Vec<Piece<'a>> {
    let mut pieces = Vec::new();
    if formulas.is_empty() {
        pieces.push(Piece::Text(text));
        return pieces;
    }
    let mut rest = text;
    while let Some(open) = rest.find(OPEN) {
        let after = &rest[open + OPEN.len_utf8()..];
        let formula = after.find(CLOSE).and_then(|close| {
            let index: usize = after[..close].parse().ok()?;
            Some((formulas.get(index)?, close))
        });
        let Some((formula, close)) = formula else {
            // Not ours (typed in the message): text.
            pieces.push(Piece::Text(&rest[..open + OPEN.len_utf8()]));
            rest = after;
            continue;
        };
        if open > 0 {
            pieces.push(Piece::Text(&rest[..open]));
        }
        pieces.push(Piece::Math(formula));
        rest = &after[close + CLOSE.len_utf8()..];
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest));
    }
    pieces
}

/// The byte offset of each line's start, for comrak's line and column positions.
pub(crate) fn line_starts(message: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(message.match_indices('\n').map(|(at, _)| at + 1))
        .collect()
}

#[cfg(test)]
#[path = "math_tests.rs"]
mod tests;
