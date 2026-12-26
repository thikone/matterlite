// SPDX-License-Identifier: AGPL-3.0-only
// Derived from the Mattermost webapp `webapp/channels/src/utils/markdown/apply_markdown.ts` @
// 5b9537164d (Apache-2.0), ported to Rust for MatterLite. Changed: a selection that starts
// with a line break no longer repeats the text before it when lines get a prefix; the
// results' offsets are kept within the text.

//! The message editors' formatting (ReportedIssues.md COMP-003): Bold, Italic, Strikethrough,
//! Heading, Link, Code, Quote and the two lists, applied to a text and its selection as the
//! webapp's formatting bar and keys do. Each mode adds its Markdown around the selection, or
//! on its lines, and takes it away again when it is there. Offsets are bytes; the delimiters
//! are ASCII, so they stay on character boundaries.

/// A formatting of the message editors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MarkdownMode {
    Bold,
    Italic,
    Strike,
    /// `### ` on the selected lines.
    Heading,
    /// `[text](url)`, the placeholder `url` selected.
    Link,
    /// `` ` `` around the selection, a fenced block around more than one line.
    Code,
    /// `> ` on the selected lines.
    Quote,
    /// `- ` on the selected lines.
    Bulleted,
    /// `1. `, `2. `, … on the selected lines.
    Numbered,
}

impl MarkdownMode {
    pub const ALL: [MarkdownMode; 9] = [
        MarkdownMode::Bold,
        MarkdownMode::Italic,
        MarkdownMode::Strike,
        MarkdownMode::Heading,
        MarkdownMode::Link,
        MarkdownMode::Code,
        MarkdownMode::Quote,
        MarkdownMode::Bulleted,
        MarkdownMode::Numbered,
    ];
}

/// A text after formatting, and the selection to show in it (byte offsets).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Formatted {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// The link's placeholder address, selected so it can be typed over (`DEFAULT_PLACEHOLDER_URL`).
const PLACEHOLDER_URL: &str = "url";

/// `mode` applied to `text` with the selection `start..end` (byte offsets, on character
/// boundaries).
pub fn apply(mode: MarkdownMode, text: &str, start: usize, end: usize) -> Formatted {
    let end = floor_boundary(text, end.min(text.len()));
    let start = floor_boundary(text, start.min(end));
    let formatted = match mode {
        MarkdownMode::Bold | MarkdownMode::Italic => bold_italic(mode, text, start, end),
        MarkdownMode::Link => link(text, start, end),
        MarkdownMode::Numbered => numbered(text, start, end),
        MarkdownMode::Bulleted => lines(text, start, end, "- "),
        MarkdownMode::Heading => lines(text, start, end, "### "),
        MarkdownMode::Quote => lines(text, start, end, "> "),
        MarkdownMode::Strike => around(text, start, end, "~~", "~~"),
        MarkdownMode::Code if text[start..end].contains('\n') => {
            around(text, start, end, "```\n", "\n```")
        }
        MarkdownMode::Code => around(text, start, end, "`", "`"),
    };
    let end = floor_boundary(&formatted.text, formatted.end.min(formatted.text.len()));
    let start = floor_boundary(&formatted.text, formatted.start.min(end));
    Formatted {
        start,
        end,
        ..formatted
    }
}

fn floor_boundary(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The suffix's part on the selection's last line (`getMultilineSuffix`).
fn multiline_suffix(suffix: &str) -> &str {
    if suffix.starts_with('\n') {
        return "";
    }
    match suffix.find('\n') {
        Some(at) => &suffix[..at],
        None => suffix,
    }
}

/// The suffix after the selection's last line (`getNewSuffix`).
fn new_suffix(suffix: &str) -> &str {
    if suffix.starts_with('\n') {
        return suffix;
    }
    match suffix.find('\n') {
        Some(at) => &suffix[at..],
        None => "",
    }
}

/// The selected lines, whole, and the text around them: the part before them, the lines (with
/// the line break before them when they don't start the text), the part after them, and
/// whether the first of them starts the text.
fn selected_lines(text: &str, start: usize, end: usize) -> (String, String, String, bool) {
    let (prefix, selection, suffix) = (&text[..start], &text[start..end], &text[end..]);
    let (mut new_prefix, line_prefix) = match prefix.rfind('\n') {
        Some(at) => (&prefix[..at], &prefix[at..]),
        None => ("", prefix),
    };
    let mut lines = format!("{line_prefix}{selection}{}", multiline_suffix(suffix));
    let first_line = !lines.starts_with('\n');
    if selection.starts_with('\n') {
        // MatterLite: the webapp takes the whole prefix here and keeps it before too
        lines = format!("{prefix}{selection}{}", multiline_suffix(suffix));
        new_prefix = "";
    }
    (
        new_prefix.to_owned(),
        lines,
        new_suffix(suffix).to_owned(),
        first_line,
    )
}

/// `delimiter` at the start of each selected line, or taken away when every line has it
/// (`applyMarkdownToSelectedLines`).
fn lines(text: &str, start: usize, end: usize, delimiter: &str) -> Formatted {
    let (new_prefix, mut lines, new_suffix, first_line) = selected_lines(text, start, end);
    let breaks = lines.matches('\n').count();
    let marked = lines.matches(&format!("\n{delimiter}")).count();
    let has = breaks == marked && (!first_line || lines.starts_with(delimiter));
    let size = delimiter.len();
    if has {
        if first_line {
            lines = lines[size..].to_owned();
        }
        let count = usize::from(first_line) + lines.matches('\n').count();
        let text = format!(
            "{new_prefix}{}{new_suffix}",
            lines.replace(&format!("\n{delimiter}"), "\n")
        );
        Formatted {
            text,
            start: start.saturating_sub(size),
            end: end.saturating_sub(size * count),
        }
    } else {
        let mut text = format!(
            "{new_prefix}{}{new_suffix}",
            lines.replace('\n', &format!("\n{delimiter}"))
        );
        if first_line {
            text = format!("{delimiter}{text}");
        }
        let count = usize::from(first_line) + breaks;
        Formatted {
            text,
            start: start + size,
            end: end + size * count,
        }
    }
}

/// Whether `text` at `at` reads a one-digit list number, `1. ` to `9. `.
fn numbered_at(text: &str, at: usize) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= at + 3
        && bytes[at].is_ascii_digit()
        && bytes[at + 1] == b'.'
        && bytes[at + 2] == b' '
}

/// `1. `, `2. `, … at the start of the selected lines, or taken away when every line has a
/// number (`applyOlMarkdown`; as there, a number counts three bytes in the selection's end).
fn numbered(text: &str, start: usize, end: usize) -> Formatted {
    const SIZE: usize = 3;
    let (new_prefix, mut lines, new_suffix, first_line) = selected_lines(text, start, end);
    let breaks = lines.matches('\n').count();
    let marked = lines
        .match_indices('\n')
        .filter(|(at, _)| numbered_at(&lines, at + 1))
        .count();
    let has = breaks == marked && (!first_line || numbered_at(&lines, 0));
    if has {
        if first_line {
            lines = lines[SIZE..].to_owned();
        }
        let count = usize::from(first_line) + lines.matches('\n').count();
        let mut cleared = String::with_capacity(lines.len());
        let mut rest = lines.as_str();
        while let Some(at) = rest.find('\n') {
            cleared.push_str(&rest[..=at]);
            rest = &rest[at + 1..];
            if numbered_at(rest, 0) {
                rest = &rest[SIZE..];
            }
        }
        cleared.push_str(rest);
        Formatted {
            text: format!("{new_prefix}{cleared}{new_suffix}"),
            start: start.saturating_sub(SIZE),
            end: end.saturating_sub(SIZE * count),
        }
    } else {
        let mut number = 1;
        let mut marked = String::with_capacity(lines.len() + 4 * (breaks + 1));
        if first_line {
            marked.push_str(&format!("{number}. "));
            number += 1;
        }
        for c in lines.chars() {
            marked.push(c);
            if c == '\n' {
                marked.push_str(&format!("{number}. "));
                number += 1;
            }
        }
        let count = usize::from(first_line) + breaks;
        Formatted {
            text: format!("{new_prefix}{marked}{new_suffix}"),
            start: start + SIZE,
            end: end + SIZE * count,
        }
    }
}

/// One space at either end of the selection stays outside the Markdown.
fn trim_one_space<'a>(
    prefix: &'a str,
    selection: &'a str,
    suffix: &'a str,
    start: &mut usize,
    end: &mut usize,
) -> (String, &'a str, String) {
    let mut selection = selection;
    let mut prefix = prefix.to_owned();
    let mut suffix = suffix.to_owned();
    if let Some(trimmed) = selection.strip_suffix(' ') {
        selection = trimmed;
        suffix.insert(0, ' ');
        *end -= 1;
    }
    if let Some(trimmed) = selection.strip_prefix(' ') {
        selection = trimmed;
        prefix.push(' ');
        *start += 1;
    }
    (prefix, selection, suffix)
}

/// `open` and `close` around the selection, or taken away when they are there
/// (`applyMarkdownToSelection`).
fn around(text: &str, start: usize, end: usize, open: &str, close: &str) -> Formatted {
    let (prefix, selection, suffix) = (&text[..start], &text[start..end], &text[end..]);
    let has = prefix.ends_with(open) && suffix.starts_with(close);
    let (mut new_start, mut new_end) = (start, end);
    let (prefix, selection, suffix) =
        trim_one_space(prefix, selection, suffix, &mut new_start, &mut new_end);
    if has {
        Formatted {
            text: format!(
                "{}{selection}{}",
                &prefix[..prefix.len() - open.len()],
                &suffix[close.len()..]
            ),
            start: new_start.saturating_sub(open.len()),
            end: new_end.saturating_sub(close.len()),
        }
    } else {
        Formatted {
            text: format!("{prefix}{open}{selection}{close}{suffix}"),
            start: new_start + open.len(),
            end: new_end + close.len(),
        }
    }
}

/// `**` or `*` around the selection, or taken away; italic on bold text adds its own `*`
/// (`applyBoldItalicMarkdown`).
fn bold_italic(mode: MarkdownMode, text: &str, start: usize, end: usize) -> Formatted {
    const BOLD: &str = "**";
    const ITALIC: &str = "*";
    let (mut new_start, mut new_end) = (start, end);
    let (prefix, selection, suffix) = trim_one_space(
        &text[..start],
        &text[start..end],
        &text[end..],
        &mut new_start,
        &mut new_end,
    );
    let italic = mode == MarkdownMode::Italic;
    let delimiter = if italic { ITALIC } else { BOLD };
    let italic_on_bold = italic && prefix.ends_with(BOLD) && suffix.starts_with(BOLD);
    let has = prefix.ends_with(delimiter) && suffix.starts_with(delimiter);
    let both = format!("{BOLD}{ITALIC}");
    let has_both = prefix.ends_with(&both) && suffix.starts_with(&both);
    if has_both || (has && !italic_on_bold) {
        Formatted {
            text: format!(
                "{}{selection}{}",
                &prefix[..prefix.len() - delimiter.len()],
                &suffix[delimiter.len()..]
            ),
            start: new_start.saturating_sub(delimiter.len()),
            end: new_end.saturating_sub(delimiter.len()),
        }
    } else {
        Formatted {
            text: format!("{prefix}{delimiter}{selection}{delimiter}{suffix}"),
            start: new_start + delimiter.len(),
            end: new_end + delimiter.len(),
        }
    }
}

/// The end of the word starting at `start` (`findWordEnd`).
fn word_end(text: &str, start: usize) -> usize {
    text[start..].find(' ').map_or(text.len(), |at| start + at)
}

/// The start of the word ending at `start` (`findWordStart`).
fn word_start(text: &str, start: usize) -> usize {
    text[..start].rfind(' ').map_or(0, |at| at + 1)
}

/// `[selection](url)` with the placeholder selected; with nothing selected, around the word at
/// the cursor; taken away when it is there (`applyLinkMarkdown`).
fn link(text: &str, start: usize, end: usize) -> Formatted {
    const OPEN: &str = "[";
    let close = format!("]({PLACEHOLDER_URL})");
    // from after the selection to the placeholder: "](" and the selection's "]"
    let url_shift = OPEN.len() + 2;
    let (prefix, selection, suffix) = (&text[..start], &text[start..end], &text[end..]);
    if prefix.ends_with(OPEN) && suffix.starts_with(&close) {
        return Formatted {
            text: format!(
                "{}{selection}{}",
                &prefix[..prefix.len() - OPEN.len()],
                &suffix[close.len()..]
            ),
            start: start - OPEN.len(),
            end: end - OPEN.len(),
        };
    }
    if text.is_empty() {
        return Formatted {
            text: format!("{OPEN}{close}"),
            start: OPEN.len(),
            end: OPEN.len(),
        };
    }
    if start < end {
        let new_start = end + url_shift;
        return Formatted {
            text: format!("{prefix}{OPEN}{selection}{close}{suffix}"),
            start: new_start,
            end: new_start + PLACEHOLDER_URL.len(),
        };
    }
    let space_before = prefix.ends_with(' ');
    let space_after = suffix.starts_with(' ');
    let before_word = (start != 0 && space_before && !space_after) || (start == 0 && !space_after);
    let after_word =
        (end != text.len() && space_after && !space_before) || (end == text.len() && !space_before);
    if before_word {
        let word = &text[start..word_end(text, start)];
        let new_start = start + word.len() + url_shift;
        Formatted {
            text: format!("{prefix}{OPEN}{word}{close}{}", &suffix[word.len()..]),
            start: new_start,
            end: new_start + url_shift,
        }
    } else if after_word {
        if end == text.len() {
            let new_start = end + 1 + OPEN.len();
            Formatted {
                text: format!("{text} {OPEN}{close}"),
                start: new_start,
                end: new_start,
            }
        } else {
            let word = &text[word_start(text, start)..start];
            let new_start = start + url_shift;
            Formatted {
                text: format!(
                    "{}{OPEN}{word}{close}{suffix}",
                    &prefix[..prefix.len() - word.len()]
                ),
                start: new_start,
                end: new_start + url_shift,
            }
        }
    } else {
        let (from, to) = (word_start(text, start), word_end(text, start));
        let word = &text[from..to];
        let new_start = to + url_shift;
        Formatted {
            text: format!("{}{OPEN}{word}{close}{}", &prefix[..from], &text[to..]),
            start: new_start,
            end: new_start + url_shift,
        }
    }
}

#[cfg(test)]
#[path = "markdown_format_tests.rs"]
mod tests;
