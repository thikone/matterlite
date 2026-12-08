// SPDX-License-Identifier: AGPL-3.0-only

//! The text of attachments, for the local content index (MatterLite.md §8.6): plain text and
//! code, HTML, PDF, Word, PowerPoint and OpenDocument files, spreadsheets, RTF, Jupyter
//! notebooks, and the entry names and text entries of archives.
//!
//! Files from chat are untrusted input, and a malformed PDF can make a parser panic, loop or
//! overflow its stack. So the parsers run in a worker process ([`worker`]) that is killed
//! after a timeout; only plain text is read in the app's own process.

mod archive;
mod html;
mod notebook;
mod office;
mod pdf;
mod rtf;
mod sheets;
mod text;
pub mod worker;

use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub use worker::{WORKER_FLAG, Worker, extract, set_worker, worker_main};

/// Bumped when extraction gets better, so files extracted before are done again.
pub const VERSION: i32 = 1;

/// Larger files aren't extracted (`too_large`).
pub const MAX_INPUT: u64 = 50 * 1024 * 1024;

/// At most this much text is kept per file; the rest is cut (`truncated`).
pub const MAX_TEXT: usize = 5 * 1024 * 1024;

/// How deep archives inside archives are opened.
const MAX_DEPTH: usize = 2;

/// What can be got out of a file, judged by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Text,
    Html,
    Pdf,
    /// DOCX.
    Word,
    /// PPTX.
    Slides,
    /// ODT, ODP.
    OpenDocument,
    /// XLSX, XLS, ODS.
    Sheet,
    Rtf,
    /// Jupyter `.ipynb`.
    Notebook,
    Zip,
    Tar,
    TarGz,
    Gzip,
}

impl Format {
    /// Its extractor's name, as stored with the text.
    pub fn extractor(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Html => "html",
            Self::Pdf => "pdf",
            Self::Word => "docx",
            Self::Slides => "pptx",
            Self::OpenDocument => "odf",
            Self::Sheet => "sheet",
            Self::Rtf => "rtf",
            Self::Notebook => "ipynb",
            Self::Zip => "zip",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::Gzip => "gzip",
        }
    }

    /// Plain text is read in the app's process; everything else needs a parser, which runs
    /// in the worker.
    pub fn needs_parser(self) -> bool {
        self != Self::Text
    }
}

/// How a file is treated, from its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Known(Format),
    /// Images, media, executables and other formats without text (§8.6: name only).
    Binary,
    /// An unknown extension: text if its first bytes look like text.
    Unknown,
}

const TEXT: &[&str] = &[
    "txt",
    "text",
    "md",
    "markdown",
    "mdx",
    "rst",
    "adoc",
    "asciidoc",
    "org",
    "tex",
    "log",
    "out",
    "csv",
    "tsv",
    "json",
    "jsonl",
    "ndjson",
    "geojson",
    "yaml",
    "yml",
    "xml",
    "xsd",
    "xsl",
    "plist",
    "toml",
    "ini",
    "cfg",
    "conf",
    "config",
    "properties",
    "env",
    "svg",
    "sql",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ps1",
    "psm1",
    "bat",
    "cmd",
    "py",
    "pyi",
    "rs",
    "go",
    "js",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "jsx",
    "java",
    "kt",
    "kts",
    "groovy",
    "gradle",
    "scala",
    "c",
    "h",
    "cc",
    "cpp",
    "cxx",
    "hh",
    "hpp",
    "hxx",
    "m",
    "mm",
    "cs",
    "fs",
    "vb",
    "rb",
    "php",
    "swift",
    "dart",
    "lua",
    "pl",
    "pm",
    "r",
    "jl",
    "ex",
    "exs",
    "erl",
    "hrl",
    "hs",
    "elm",
    "clj",
    "cljs",
    "edn",
    "nim",
    "zig",
    "v",
    "sv",
    "vhd",
    "asm",
    "s",
    "css",
    "scss",
    "sass",
    "less",
    "vue",
    "svelte",
    "astro",
    "diff",
    "patch",
    "proto",
    "graphql",
    "gql",
    "tf",
    "tfvars",
    "hcl",
    "nix",
    "cmake",
    "mk",
    "make",
    "dockerfile",
    "containerfile",
    "srt",
    "vtt",
    "ics",
    "vcf",
    "eml",
    "gitignore",
    "gitattributes",
    "editorconfig",
    "lock",
    "pem",
    "crt",
    "csr",
    "pub",
    "url",
    "reg",
    "inf",
    "rc",
    "manifest",
    "bib",
    "sty",
    "cls",
];

const BINARY: &[&str] = &[
    "png",
    "jpg",
    "jpeg",
    "gif",
    "bmp",
    "webp",
    "tif",
    "tiff",
    "ico",
    "icns",
    "heic",
    "heif",
    "avif",
    "psd",
    "ai",
    "eps",
    "raw",
    "cr2",
    "nef",
    "dng",
    "xcf",
    "sketch",
    "fig",
    "mp3",
    "wav",
    "flac",
    "ogg",
    "oga",
    "opus",
    "m4a",
    "aac",
    "wma",
    "aiff",
    "mid",
    "midi",
    "mp4",
    "m4v",
    "mov",
    "avi",
    "mkv",
    "webm",
    "wmv",
    "flv",
    "mpg",
    "mpeg",
    "3gp",
    "exe",
    "dll",
    "so",
    "dylib",
    "bin",
    "iso",
    "img",
    "dmg",
    "msi",
    "msix",
    "appx",
    "deb",
    "rpm",
    "apk",
    "ipa",
    "class",
    "jar",
    "war",
    "o",
    "obj",
    "a",
    "lib",
    "pdb",
    "wasm",
    "pyc",
    "woff",
    "woff2",
    "ttf",
    "otf",
    "eot",
    "7z",
    "rar",
    "xz",
    "bz2",
    "zst",
    "lz4",
    "lzma",
    "cab",
    "db",
    "sqlite",
    "sqlite3",
    "mdb",
    "accdb",
    "doc",
    "ppt",
    "pps",
    "vsd",
    "vsdx",
    "one",
    "dwg",
    "dxf",
    "stl",
    "blend",
    "fbx",
    "glb",
    "gltf",
    "parquet",
    "npy",
    "npz",
    "pkl",
    "h5",
    "onnx",
    "safetensors",
    "gguf",
    "keychain",
    "p12",
    "pfx",
    "kdbx",
];

/// How a file named `name` is treated.
pub fn kind_of(name: &str) -> Kind {
    let lower = name.to_lowercase();
    if lower.ends_with(".tar.gz") {
        return Kind::Known(Format::TarGz);
    }
    let base = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
    if matches!(
        base,
        "makefile" | "dockerfile" | "readme" | "license" | "changelog"
    ) {
        return Kind::Known(Format::Text);
    }
    let Some((_, extension)) = base.rsplit_once('.') else {
        return Kind::Unknown;
    };
    let format = match extension {
        "html" | "htm" | "xhtml" => Format::Html,
        "pdf" => Format::Pdf,
        "docx" | "docm" | "dotx" => Format::Word,
        "pptx" | "pptm" | "ppsx" | "potx" => Format::Slides,
        "odt" | "odp" | "ott" | "otp" => Format::OpenDocument,
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => Format::Sheet,
        "rtf" => Format::Rtf,
        "ipynb" => Format::Notebook,
        "zip" => Format::Zip,
        "tar" => Format::Tar,
        "tgz" => Format::TarGz,
        "gz" => Format::Gzip,
        _ if TEXT.contains(&extension) => Format::Text,
        _ if BINARY.contains(&extension) => return Kind::Binary,
        _ => return Kind::Unknown,
    };
    Kind::Known(format)
}

/// How an extraction ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The text (maybe empty: a scanned PDF has none) is in [`Extracted::text`].
    Indexed,
    /// No extractor for the format: only the name is searchable.
    Unsupported,
    /// Over [`MAX_INPUT`].
    TooLarge,
    /// The file couldn't be read or parsed, the parser crashed or it took too long.
    Failed,
}

/// A file's text, or why there is none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extracted {
    pub status: Status,
    /// The extractor used ([`Format::extractor`]); empty when there was none.
    pub extractor: String,
    /// Cut at [`MAX_TEXT`].
    pub truncated: bool,
    pub error: Option<String>,
    #[serde(skip)]
    pub text: String,
}

impl Extracted {
    fn new(status: Status, format: Option<Format>) -> Self {
        Self {
            status,
            extractor: format.map(Format::extractor).unwrap_or_default().to_owned(),
            truncated: false,
            error: None,
            text: String::new(),
        }
    }

    pub fn failed(format: Option<Format>, error: impl Into<String>) -> Self {
        Self {
            error: Some(error.into()),
            ..Self::new(Status::Failed, format)
        }
    }
}

/// Collects text up to a limit; extractors stop once it is full.
pub(crate) struct Sink {
    text: String,
    limit: usize,
    truncated: bool,
}

impl Sink {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            text: String::new(),
            limit,
            truncated: false,
        }
    }

    pub(crate) fn push(&mut self, part: &str) {
        if self.truncated || part.is_empty() {
            return;
        }
        let room = self.limit.saturating_sub(self.text.len());
        if part.len() <= room {
            self.text.push_str(part);
            return;
        }
        let mut end = room;
        while !part.is_char_boundary(end) {
            end -= 1;
        }
        self.text.push_str(&part[..end]);
        self.truncated = true;
    }

    pub(crate) fn push_char(&mut self, c: char) {
        self.push(c.encode_utf8(&mut [0; 4]));
    }

    /// Ends the line, unless it is already ended (or nothing was written).
    pub(crate) fn newline(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.push("\n");
        }
    }

    pub(crate) fn full(&self) -> bool {
        self.truncated
    }
}

/// Reads at most `limit` bytes of `reader`; an error past it (a zip bomb).
pub(crate) fn read_limited(reader: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("Too large when unpacked".to_owned());
    }
    Ok(bytes)
}

/// Extracts `bytes` as `format` into `sink`. `depth` counts the archives around it.
pub(crate) fn extract_into(
    format: Format,
    bytes: &[u8],
    sink: &mut Sink,
    depth: usize,
) -> Result<(), String> {
    match format {
        Format::Text => {
            sink.push(&text::decode(bytes));
            Ok(())
        }
        Format::Html => html::extract(&text::decode(bytes), sink),
        Format::Pdf => pdf::extract(bytes, sink),
        Format::Word => office::word(bytes, sink),
        Format::Slides => office::slides(bytes, sink),
        Format::OpenDocument => office::open_document(bytes, sink),
        Format::Sheet => sheets::extract(bytes, sink),
        Format::Rtf => {
            rtf::extract(bytes, sink);
            Ok(())
        }
        Format::Notebook => notebook::extract(bytes, sink),
        Format::Zip => archive::zip(bytes, sink, depth),
        Format::Tar => archive::tar(bytes, sink, depth),
        Format::TarGz => archive::tar_gz(bytes, sink, depth),
        Format::Gzip => archive::gzip(bytes, sink, depth),
    }
}

/// What `name`'s bytes are, sniffing unknown extensions: text when the start has no NUL
/// bytes and isn't mostly control characters.
pub(crate) fn format_for(name: &str, start: &[u8]) -> Option<Format> {
    match kind_of(name) {
        Kind::Known(format) => Some(format),
        Kind::Binary => None,
        Kind::Unknown => text::looks_like_text(start).then_some(Format::Text),
    }
}

/// Extracts a file's text in this process. Parsers can panic on malformed input: the app
/// calls this through [`extract`], which runs it in the worker.
pub fn extract_file(path: &Path, name: &str) -> Extracted {
    let kind = kind_of(name);
    if kind == Kind::Binary {
        return Extracted::new(Status::Unsupported, None);
    }
    let known = match kind {
        Kind::Known(format) => Some(format),
        _ => None,
    };
    let size = match std::fs::metadata(path) {
        Ok(metadata) => metadata.len(),
        Err(error) => return Extracted::failed(known, error.to_string()),
    };
    if size > MAX_INPUT {
        return Extracted::new(Status::TooLarge, known);
    }
    match std::fs::read(path) {
        Ok(bytes) => extract_bytes(name, &bytes),
        Err(error) => Extracted::failed(known, error.to_string()),
    }
}

/// Extracts the text of `bytes`, a file named `name`.
pub fn extract_bytes(name: &str, bytes: &[u8]) -> Extracted {
    if bytes.len() as u64 > MAX_INPUT {
        return Extracted::new(Status::TooLarge, format_for(name, &[]));
    }
    let Some(format) = format_for(name, &bytes[..bytes.len().min(8192)]) else {
        return Extracted::new(Status::Unsupported, None);
    };
    let mut sink = Sink::new(MAX_TEXT);
    match extract_into(format, bytes, &mut sink, 0) {
        Ok(()) => Extracted {
            truncated: sink.truncated,
            text: sink.text,
            ..Extracted::new(Status::Indexed, Some(format))
        },
        Err(error) => Extracted::failed(Some(format), error),
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
