// SPDX-License-Identifier: AGPL-3.0-only

//! Archives (ZIP, TAR, gzip): every entry's name is indexed; entries with text are
//! extracted too, archives inside archives up to [`MAX_DEPTH`] deep, within a budget of
//! unpacked bytes (like the server's `ArchiveRecursion`).

use std::io::{Cursor, Read};

use flate2::read::GzDecoder;

use crate::{Format, Kind, MAX_DEPTH, MAX_INPUT, Sink, extract_into, kind_of, read_limited};

/// At most this many entries are listed.
const MAX_ENTRIES: usize = 10_000;

/// Unpacked bytes left to read in one archive (with the archives inside it).
struct Budget(u64);

/// Whether an entry is worth unpacking: a format with text, or an unknown one (sniffed after
/// reading). Archives only above the depth limit.
fn wanted(name: &str, depth: usize) -> bool {
    match kind_of(name) {
        Kind::Binary => false,
        Kind::Known(Format::Zip | Format::Tar | Format::TarGz | Format::Gzip) => {
            depth + 1 < MAX_DEPTH
        }
        Kind::Known(_) | Kind::Unknown => true,
    }
}

/// Extracts an unpacked entry's text after its name.
fn entry_text(name: &str, bytes: &[u8], sink: &mut Sink, depth: usize) {
    let Some(format) = crate::format_for(name, &bytes[..bytes.len().min(8192)]) else {
        return;
    };
    // A broken entry doesn't fail the archive.
    let _ = extract_into(format, bytes, sink, depth + 1);
}

fn list_name(name: &str, sink: &mut Sink) {
    sink.newline();
    sink.push(name);
    sink.newline();
}

pub(crate) fn zip(bytes: &[u8], sink: &mut Sink, depth: usize) -> Result<(), String> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|error| error.to_string())?;
    let mut budget = Budget(MAX_INPUT);
    for index in 0..archive.len().min(MAX_ENTRIES) {
        let Ok(mut file) = archive.by_index(index) else {
            continue;
        };
        let name = file
            .name()
            .map(|name| name.into_owned())
            .unwrap_or_default();
        list_name(&name, sink);
        if !file.is_file() || !wanted(&name, depth) || file.size() > budget.0 {
            continue;
        }
        let Ok(content) = read_limited(&mut file, budget.0) else {
            continue;
        };
        budget.0 -= content.len() as u64;
        entry_text(&name, &content, sink, depth);
        if sink.full() {
            break;
        }
    }
    Ok(())
}

fn tar_entries(reader: impl Read, sink: &mut Sink, depth: usize) -> Result<(), String> {
    let mut archive = tar::Archive::new(reader);
    let mut budget = Budget(MAX_INPUT);
    let entries = archive.entries().map_err(|error| error.to_string())?;
    for (count, entry) in entries.enumerate() {
        if count >= MAX_ENTRIES || sink.full() {
            break;
        }
        // A damaged tar ends the listing, keeping what was read.
        let Ok(mut entry) = entry else { break };
        let name = entry
            .path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        list_name(&name, sink);
        if !entry.header().entry_type().is_file()
            || !wanted(&name, depth)
            || entry.size() > budget.0
        {
            continue;
        }
        let Ok(content) = read_limited(&mut entry, budget.0) else {
            continue;
        };
        budget.0 -= content.len() as u64;
        entry_text(&name, &content, sink, depth);
    }
    Ok(())
}

pub(crate) fn tar(bytes: &[u8], sink: &mut Sink, depth: usize) -> Result<(), String> {
    tar_entries(Cursor::new(bytes), sink, depth)
}

pub(crate) fn tar_gz(bytes: &[u8], sink: &mut Sink, depth: usize) -> Result<(), String> {
    tar_entries(GzDecoder::new(bytes).take(MAX_INPUT * 2), sink, depth)
}

/// A gzip file: a tar inside (`ustar` at 257), else text.
pub(crate) fn gzip(bytes: &[u8], sink: &mut Sink, depth: usize) -> Result<(), String> {
    let content = read_limited(GzDecoder::new(bytes), MAX_INPUT)?;
    if content.get(257..262) == Some(b"ustar") {
        return tar(&content, sink, depth);
    }
    if crate::text::looks_like_text(&content[..content.len().min(8192)]) {
        return extract_into(Format::Text, &content, sink, depth + 1);
    }
    Ok(())
}
