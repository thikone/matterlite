// SPDX-License-Identifier: AGPL-3.0-only

//! Bytes to text: a byte order mark, else UTF-8, else the encoding `chardetng` guesses.

use std::borrow::Cow;

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::Encoding;

pub(crate) fn decode(bytes: &[u8]) -> Cow<'_, str> {
    if let Some((encoding, bom)) = Encoding::for_bom(bytes) {
        let (text, _) = encoding.decode_without_bom_handling(&bytes[bom..]);
        return text;
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Cow::Borrowed(text);
    }
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    // Invalid UTF-8 that still looks most like UTF-8 keeps what decodes.
    let (text, _, _) = detector.guess(None, Utf8Detection::Allow).decode(bytes);
    text
}

/// Whether the start of a file looks like text: no NUL bytes, and few control characters
/// other than whitespace.
pub(crate) fn looks_like_text(start: &[u8]) -> bool {
    if start.contains(&0) {
        return false;
    }
    let control = start
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t' | 0x0c | 0x1b))
        .count();
    control * 20 <= start.len()
}
