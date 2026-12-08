// SPDX-License-Identifier: AGPL-3.0-only

//! RTF to text: a control-word stripper. Keeps the text, `\par` and `\line` as line breaks,
//! `\tab`, `\'hh` (Windows-1252) and `\uN` characters; skips the font, colour and style
//! tables, pictures and other destinations.

use encoding_rs::WINDOWS_1252;

use crate::Sink;

/// Destinations whose text isn't the document's.
const SKIPPED: &[&str] = &[
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "pict",
    "object",
    "themedata",
    "colorschememapping",
    "latentstyles",
    "datastore",
    "xmlnstbl",
    "listtable",
    "listoverridetable",
    "rsidtbl",
    "generator",
    "header",
    "footer",
    "headerl",
    "headerr",
    "footerl",
    "footerr",
    "filetbl",
    "revtbl",
    "pgdsctbl",
    "bkmkstart",
    "bkmkend",
    "fldinst",
];

struct Group {
    skip: bool,
    /// Characters to skip after a `\uN` (`\ucN`).
    uc: usize,
}

pub(crate) fn extract(bytes: &[u8], sink: &mut Sink) {
    let mut stack = vec![Group { skip: false, uc: 1 }];
    let mut to_skip = 0usize;
    let mut i = 0;
    let mut pending = Vec::<u8>::new();
    let flush = |pending: &mut Vec<u8>, sink: &mut Sink| {
        if !pending.is_empty() {
            let (text, _, _) = WINDOWS_1252.decode(pending);
            sink.push(&text);
            pending.clear();
        }
    };
    while i < bytes.len() && !sink.full() {
        let skip = stack.last().is_some_and(|group| group.skip);
        let byte = bytes[i];
        match byte {
            b'{' => {
                let uc = stack.last().map_or(1, |group| group.uc);
                stack.push(Group { skip, uc });
                i += 1;
            }
            b'}' => {
                if stack.len() > 1 {
                    stack.pop();
                }
                i += 1;
            }
            b'\\' => {
                i += 1;
                let Some(&next) = bytes.get(i) else { break };
                if next == b'\'' {
                    // `\'hh`: a byte in the document's code page.
                    let hex = bytes.get(i + 1..i + 3).and_then(|hex| {
                        u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
                    });
                    i += 3;
                    if let Some(value) = hex
                        && !skip
                    {
                        if to_skip > 0 {
                            to_skip -= 1;
                        } else {
                            pending.push(value);
                        }
                    }
                    continue;
                }
                if !next.is_ascii_alphabetic() {
                    // A control symbol: `\\`, `\{`, `\}`, `\~` (no-break space), `\*`.
                    i += 1;
                    match next {
                        b'*' => {
                            if let Some(group) = stack.last_mut() {
                                group.skip = true;
                            }
                        }
                        b'\\' | b'{' | b'}' if !skip => pending.push(next),
                        b'~' if !skip => pending.push(b' '),
                        b'\n' | b'\r' if !skip => {
                            flush(&mut pending, sink);
                            sink.newline();
                        }
                        _ => {}
                    }
                    continue;
                }
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let word = std::str::from_utf8(&bytes[start..i]).unwrap_or("");
                let number_start = i;
                if i < bytes.len() && bytes[i] == b'-' {
                    i += 1;
                }
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                let number: Option<i32> = std::str::from_utf8(&bytes[number_start..i])
                    .ok()
                    .and_then(|digits| digits.parse().ok());
                // One space after a control word belongs to it.
                if i < bytes.len() && bytes[i] == b' ' {
                    i += 1;
                }
                if SKIPPED.contains(&word) {
                    if let Some(group) = stack.last_mut() {
                        group.skip = true;
                    }
                    continue;
                }
                if skip {
                    continue;
                }
                match word {
                    "par" | "line" | "row" | "sect" | "page" => {
                        flush(&mut pending, sink);
                        sink.newline();
                    }
                    "tab" | "cell" => pending.push(b'\t'),
                    "uc" => {
                        if let Some(group) = stack.last_mut() {
                            group.uc = number.unwrap_or(1).max(0) as usize;
                        }
                    }
                    "u" => {
                        flush(&mut pending, sink);
                        if let Some(code) = number {
                            // Negative values are code units above 32767.
                            let code = if code < 0 { code + 65536 } else { code } as u32;
                            if let Some(c) = char::from_u32(code) {
                                sink.push_char(c);
                            }
                        }
                        to_skip = stack.last().map_or(1, |group| group.uc);
                    }
                    "emdash" => pending.push(0x97),
                    "endash" => pending.push(0x96),
                    "bullet" => pending.push(0x95),
                    "lquote" => pending.push(0x91),
                    "rquote" => pending.push(0x92),
                    "ldblquote" => pending.push(0x93),
                    "rdblquote" => pending.push(0x94),
                    _ => {}
                }
            }
            b'\r' | b'\n' => i += 1,
            _ => {
                if !skip {
                    if to_skip > 0 {
                        to_skip -= 1;
                    } else {
                        pending.push(byte);
                    }
                }
                i += 1;
            }
        }
    }
    flush(&mut pending, sink);
}
