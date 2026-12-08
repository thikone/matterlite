// SPDX-License-Identifier: AGPL-3.0-only

//! `ml-extract <file> [name]`: prints what the content index would get from a file, for
//! checking extractors by hand. Also a worker (`--ml-extract-worker`), as the app is, for
//! the worker tests; `--test-crash` and `--test-hang` before it make a worker that aborts or
//! never ends.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|arg| arg.to_str()) {
        Some("--test-crash") => std::process::abort(),
        Some("--test-hang") => loop {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        },
        Some(ml_extract::WORKER_FLAG) => {
            return ExitCode::from(ml_extract::worker_main(args.drain(1..)) as u8);
        }
        _ => {}
    }
    let Some(file) = args.first().map(PathBuf::from) else {
        eprintln!("usage: ml-extract <file> [name]");
        return ExitCode::from(2);
    };
    let name = args.get(1).map_or_else(
        || {
            file.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        },
        |name| name.to_string_lossy().into_owned(),
    );
    let extracted = ml_extract::extract_file(&file, &name);
    eprintln!(
        "{:?} by {:?}{}{}",
        extracted.status,
        extracted.extractor,
        if extracted.truncated {
            ", truncated"
        } else {
            ""
        },
        extracted
            .error
            .as_deref()
            .map(|error| format!(": {error}"))
            .unwrap_or_default()
    );
    println!("{}", extracted.text);
    ExitCode::SUCCESS
}
