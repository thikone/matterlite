// SPDX-License-Identifier: AGPL-3.0-only

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;

use super::*;

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn text_of(name: &str, bytes: &[u8]) -> String {
    let extracted = extract_bytes(name, bytes);
    assert_eq!(
        extracted.status,
        Status::Indexed,
        "{name}: {:?}",
        extracted.error
    );
    extracted.text
}

/// A one-page PDF saying `text` in Helvetica, with a correct cross-reference table.
fn pdf_of(text: &str) -> Vec<u8> {
    let content = format!("BT /F1 24 Tf 72 700 Td ({text}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_owned(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
    }
    let xref = pdf.len();
    pdf.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    pdf
}

#[test]
fn files_are_judged_by_name() {
    assert_eq!(kind_of("main.RS"), Kind::Known(Format::Text));
    assert_eq!(kind_of("Makefile"), Kind::Known(Format::Text));
    assert_eq!(kind_of("logs.tar.gz"), Kind::Known(Format::TarGz));
    assert_eq!(kind_of("report.docx"), Kind::Known(Format::Word));
    assert_eq!(kind_of("budget.xls"), Kind::Known(Format::Sheet));
    assert_eq!(kind_of("photo.JPG"), Kind::Binary);
    assert_eq!(kind_of("old.doc"), Kind::Binary);
    assert_eq!(kind_of("notes"), Kind::Unknown);
    assert_eq!(kind_of("data.weird"), Kind::Unknown);
}

#[test]
fn unknown_extensions_are_sniffed() {
    assert_eq!(text_of("NOTES", b"plain words"), "plain words");
    let binary = extract_bytes("blob.weird", &[0, 1, 2, 3, 0, 255]);
    assert_eq!(binary.status, Status::Unsupported);
    assert_eq!(
        extract_bytes("a.png", b"\x89PNG").status,
        Status::Unsupported
    );
}

#[test]
fn text_is_decoded() {
    assert_eq!(text_of("a.txt", "naïve ✓".as_bytes()), "naïve ✓");
    // Windows-1252 without a BOM.
    assert_eq!(
        text_of("a.txt", b"caf\xe9 cr\xe8me br\xfbl\xe9e"),
        "café crème brûlée"
    );
    // UTF-16 with a BOM.
    let utf16: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain("héllo".encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    assert_eq!(text_of("a.txt", &utf16), "héllo");
}

#[test]
fn text_is_cut_at_the_limit() {
    let mut sink = Sink::new(5);
    sink.push("ab");
    sink.push("cd€f");
    assert!(sink.full());
    // `€` is 3 bytes and doesn't fit: cut before it.
    assert_eq!(sink.text, "abcd");
    sink.push("more");
    assert_eq!(sink.text, "abcd");
}

#[test]
fn html_text_without_scripts_or_styles() {
    let html = b"<html><head><title>Page</title><style>p { color: red }</style>\
        <script>if (a < b) { alert('x') }</script></head><body><p>Hello &amp; welcome</p>\
        <table><tr><td>a</td><td>b</td></tr></table></body></html>";
    let text = text_of("page.html", html);
    assert!(text.contains("Page"), "{text}");
    assert!(text.contains("Hello & welcome"), "{text}");
    assert!(text.contains("a\tb"), "{text}");
    assert!(!text.contains("color"), "{text}");
    assert!(!text.contains("alert"), "{text}");
}

#[test]
fn pdf_text() {
    let text = text_of("doc.pdf", &pdf_of("Hello PDF world"));
    assert!(text.contains("Hello PDF world"), "{text:?}");
    let broken = extract_bytes("doc.pdf", b"%PDF-1.4 not really");
    assert_eq!(broken.status, Status::Failed);
    assert_eq!(broken.extractor, "pdf");
}

#[test]
fn word_text() {
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:tab/><w:t xml:space="preserve">Word &amp; more</w:t></w:r></w:p><w:p><w:r><w:t>Second &#8364;</w:t></w:r></w:p></w:body></w:document>"#;
    let docx = zip_of(&[("word/document.xml", document)]);
    assert_eq!(text_of("a.docx", &docx), "Hello\tWord & more\nSecond €\n");
    let not_word = extract_bytes("a.docx", &zip_of(&[("other.xml", b"<a/>")]));
    assert_eq!(not_word.status, Status::Failed);
}

#[test]
fn slides_in_number_order_then_notes() {
    let slide = |text: &str| {
        format!(r#"<p:sld xmlns:a="a" xmlns:p="p"><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:sld>"#)
    };
    let (one, two, ten, note) = (slide("one"), slide("two"), slide("ten"), slide("note"));
    let pptx = zip_of(&[
        ("ppt/slides/slide10.xml", ten.as_bytes()),
        ("ppt/slides/slide2.xml", two.as_bytes()),
        ("ppt/slides/slide1.xml", one.as_bytes()),
        ("ppt/slides/_rels/slide1.xml.rels", b"<x/>"),
        ("ppt/notesSlides/notesSlide1.xml", note.as_bytes()),
    ]);
    assert_eq!(text_of("deck.pptx", &pptx), "one\ntwo\nten\nnote\n");
}

#[test]
fn open_document_text() {
    let content = br#"<office:document-content xmlns:office="o" xmlns:text="t"><office:body><office:text><text:h>Title</text:h><text:p>One<text:s/>two<text:tab/>three</text:p></office:text></office:body></office:document-content>"#;
    let odt = zip_of(&[("content.xml", content)]);
    assert_eq!(text_of("a.odt", &odt), "Title\nOne two\tthree\n");
}

#[test]
fn spreadsheet_cells() {
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const DOC: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{DOC}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
    );
    let workbook = format!(
        r#"<workbook xmlns="{MAIN}" xmlns:r="{DOC}"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/></sheets></workbook>"#
    );
    let workbook_rels = format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{DOC}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#
    );
    let sheet = format!(
        r#"<worksheet xmlns="{MAIN}"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Item</t></is></c><c r="B1" t="inlineStr"><is><t>Cost</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Paper</t></is></c><c r="B2"><v>42</v></c></row></sheetData></worksheet>"#
    );
    let xlsx = zip_of(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", rels.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", workbook_rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ]);
    assert_eq!(
        text_of("budget.xlsx", &xlsx),
        "Budget\nItem\tCost\nPaper\t42"
    );
}

#[test]
fn rtf_text() {
    let rtf = br"{\rtf1\ansi{\fonttbl{\f0 Arial;}}{\*\generator Word;}Hello \b bold\b0  caf\'e9\par Line \u8364? euro \{x\}}";
    assert_eq!(text_of("a.rtf", rtf), "Hello bold café\nLine € euro {x}");
}

#[test]
fn notebook_sources_and_outputs() {
    let notebook = br##"{"cells": [
        {"cell_type": "markdown", "source": ["# Title\n", "Some prose"]},
        {"cell_type": "code", "source": "print(1 + 1)",
         "outputs": [{"output_type": "stream", "text": ["2\n"]},
                     {"output_type": "execute_result", "data": {"text/plain": "'done'"}}]}
    ], "nbformat": 4}"##;
    assert_eq!(
        text_of("a.ipynb", notebook),
        "# Title\nSome prose\nprint(1 + 1)\n2\n'done'"
    );
    assert_eq!(extract_bytes("a.ipynb", b"{}").status, Status::Failed);
}

#[test]
fn archives_list_names_and_open_text_entries() {
    let deepest = zip_of(&[("deepest.txt", b"too deep")]);
    let inner = zip_of(&[("deep.txt", b"inner words"), ("deepest.zip", &deepest)]);
    let outer = zip_of(&[
        ("notes.txt", b"outer words"),
        ("photo.png", b"\x89PNG not text"),
        ("inner.zip", &inner),
    ]);
    let text = text_of("bundle.zip", &outer);
    for expected in [
        "notes.txt",
        "outer words",
        "photo.png",
        "inner.zip",
        "deep.txt",
        "inner words",
        "deepest.zip",
    ] {
        assert!(text.contains(expected), "{expected} in {text:?}");
    }
    assert!(!text.contains("PNG"), "{text:?}");
    // Two archives deep: only names.
    assert!(!text.contains("deepest.txt"), "{text:?}");
}

#[test]
fn tar_gz_and_gzip() {
    let mut builder = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    let body = b"log line one";
    header.set_size(body.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder
        .append_data(&mut header, "logs/app.log", &body[..])
        .unwrap();
    let tar = builder.into_inner().unwrap();
    let gzip = |bytes: &[u8]| {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    };
    assert_eq!(
        text_of("logs.tar.gz", &gzip(&tar)),
        "logs/app.log\nlog line one"
    );
    assert_eq!(text_of("logs.tar", &tar), "logs/app.log\nlog line one");
    // A tar in a plain `.gz` is found by its header.
    assert_eq!(
        text_of("logs.gz", &gzip(&tar)),
        "logs/app.log\nlog line one"
    );
    assert_eq!(text_of("app.log.gz", &gzip(b"plain log")), "plain log");
}

#[test]
fn large_files_are_skipped_without_reading() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.pdf");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(MAX_INPUT + 1).unwrap();
    let extracted = extract_file(&path, "big.pdf");
    assert_eq!(extracted.status, Status::TooLarge);
    assert_eq!(extracted.extractor, "pdf");
    let missing = extract_file(&dir.path().join("gone.txt"), "gone.txt");
    assert_eq!(missing.status, Status::Failed);
}
