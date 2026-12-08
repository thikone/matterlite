// SPDX-License-Identifier: AGPL-3.0-only

//! Word, PowerPoint and OpenDocument files: zip archives of XML. The text is in runs
//! (`w:t` in Word, `a:t` in PowerPoint, inside `text:p` and `text:h` in OpenDocument), and
//! paragraphs end lines.

use std::io::{Cursor, Read};

use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use crate::{MAX_INPUT, Sink, read_limited};

/// Where a format keeps its text.
struct Markup {
    /// Text is collected inside these elements.
    text: &'static [&'static [u8]],
    /// A line ends after these.
    paragraph: &'static [&'static [u8]],
    tab: &'static [&'static [u8]],
    line_break: &'static [&'static [u8]],
    /// `text:s`: spaces.
    space: &'static [&'static [u8]],
}

const WORD: Markup = Markup {
    text: &[b"w:t"],
    paragraph: &[b"w:p"],
    tab: &[b"w:tab"],
    line_break: &[b"w:br", b"w:cr"],
    space: &[],
};

const SLIDES: Markup = Markup {
    text: &[b"a:t"],
    paragraph: &[b"a:p"],
    tab: &[],
    line_break: &[b"a:br"],
    space: &[],
};

const OPEN_DOCUMENT: Markup = Markup {
    text: &[b"text:p", b"text:h"],
    paragraph: &[b"text:p", b"text:h"],
    tab: &[b"text:tab"],
    line_break: &[b"text:line-break"],
    space: &[b"text:s"],
};

fn xml_text(xml: &[u8], markup: &Markup, sink: &mut Sink) -> Result<(), String> {
    let mut reader = Reader::from_reader(xml);
    let mut inside = 0usize;
    let mut buf = Vec::new();
    loop {
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|error| error.to_string())?;
        match event {
            Event::Start(start) => {
                if markup.text.contains(&start.name().as_ref()) {
                    inside += 1;
                }
            }
            Event::End(end) => {
                let name = end.name();
                if markup.text.contains(&name.as_ref()) {
                    inside = inside.saturating_sub(1);
                }
                if markup.paragraph.contains(&name.as_ref()) {
                    sink.newline();
                }
            }
            Event::Empty(empty) => {
                let name = empty.name();
                let name = name.as_ref();
                if markup.tab.contains(&name) {
                    sink.push("\t");
                } else if markup.line_break.contains(&name) {
                    sink.push("\n");
                } else if markup.space.contains(&name) {
                    sink.push(" ");
                } else if markup.paragraph.contains(&name) {
                    sink.newline();
                }
            }
            Event::Text(text) if inside > 0 => {
                sink.push(&text.decode().map_err(|error| error.to_string())?);
            }
            Event::CData(data) if inside > 0 => {
                sink.push(&String::from_utf8_lossy(&data));
            }
            Event::GeneralRef(reference) if inside > 0 => {
                let resolved = match reference.resolve_char_ref() {
                    Ok(Some(c)) => Some(c),
                    _ => match &*reference {
                        b"amp" => Some('&'),
                        b"lt" => Some('<'),
                        b"gt" => Some('>'),
                        b"quot" => Some('"'),
                        b"apos" => Some('\''),
                        _ => None,
                    },
                };
                if let Some(c) = resolved {
                    sink.push_char(c);
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
        if sink.full() {
            return Ok(());
        }
        buf.clear();
    }
}

fn open(bytes: &[u8]) -> Result<ZipArchive<Cursor<&[u8]>>, String> {
    ZipArchive::new(Cursor::new(bytes)).map_err(|error| error.to_string())
}

/// An entry's bytes, unpacked up to the input limit.
fn entry(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<Vec<u8>, String> {
    let file = archive.by_name(name).map_err(|error| error.to_string())?;
    read_limited(file.take(MAX_INPUT * 2), MAX_INPUT * 2)
}

/// The entries under `prefix` ending in `.xml`, in number order (`slide2` before `slide10`).
fn numbered(archive: &ZipArchive<Cursor<&[u8]>>, prefix: &str) -> Vec<String> {
    let mut names: Vec<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .filter(|name| {
            name.starts_with(prefix)
                && name.ends_with(".xml")
                && !name[prefix.len()..].contains('/')
        })
        .map(|name| name.into_owned())
        .collect();
    let number = |name: &str| -> u64 {
        name.chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap_or(0)
    };
    names.sort_by_key(|name| number(name));
    names
}

pub(crate) fn word(bytes: &[u8], sink: &mut Sink) -> Result<(), String> {
    let mut archive = open(bytes)?;
    xml_text(&entry(&mut archive, "word/document.xml")?, &WORD, sink)?;
    // Footnotes, endnotes and comments when there are any.
    for part in [
        "word/footnotes.xml",
        "word/endnotes.xml",
        "word/comments.xml",
    ] {
        if let Ok(xml) = entry(&mut archive, part) {
            sink.newline();
            xml_text(&xml, &WORD, sink)?;
        }
    }
    Ok(())
}

pub(crate) fn slides(bytes: &[u8], sink: &mut Sink) -> Result<(), String> {
    let mut archive = open(bytes)?;
    let slides = numbered(&archive, "ppt/slides/slide");
    if slides.is_empty() {
        return Err("No slides".to_owned());
    }
    for name in slides
        .iter()
        .chain(&numbered(&archive, "ppt/notesSlides/notesSlide"))
    {
        let xml = entry(&mut archive, name)?;
        sink.newline();
        xml_text(&xml, &SLIDES, sink)?;
        if sink.full() {
            break;
        }
    }
    Ok(())
}

pub(crate) fn open_document(bytes: &[u8], sink: &mut Sink) -> Result<(), String> {
    let mut archive = open(bytes)?;
    xml_text(&entry(&mut archive, "content.xml")?, &OPEN_DOCUMENT, sink)
}
