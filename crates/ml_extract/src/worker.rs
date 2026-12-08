// SPDX-License-Identifier: AGPL-3.0-only

//! The worker process (MatterLite.md §8.6, "a timeout and panic isolation"): parsers run in
//! a child process, one per file, so a panic, an endless loop or a stack overflow on a
//! malformed file costs that file only. The app runs itself as the worker
//! (`matterlite --ml-extract-worker <file> <name> <out>`); the child writes its result to
//! `<out>` (parsers may print to stdout, so it isn't used) and the parent kills it after
//! [`TIMEOUT`].
//!
//! Without a worker set ([`set_worker`]), as in tests, the parsers run on a blocking thread
//! with `catch_unwind`; a timed out thread is left to finish.

use std::ffi::OsString;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::{Extracted, Format, Kind, Status, extract_file, kind_of};

/// The first argument that makes the app a worker.
pub const WORKER_FLAG: &str = "--ml-extract-worker";

/// How long one file may take.
pub const TIMEOUT: Duration = Duration::from_secs(60);

/// Worker threads get a large stack: deeply nested PDFs and archives recurse.
const STACK: usize = 64 * 1024 * 1024;

/// The program run for each file: `<program> <args…> --ml-extract-worker <file> <name> <out>`.
#[derive(Clone, Debug)]
pub struct Worker {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub timeout: Duration,
}

impl Worker {
    /// This executable, which handles [`WORKER_FLAG`] in `main`.
    pub fn current_exe() -> Option<Self> {
        Some(Self {
            program: std::env::current_exe().ok()?,
            args: Vec::new(),
            timeout: TIMEOUT,
        })
    }
}

static WORKER: OnceLock<Worker> = OnceLock::new();

/// Sets the worker process for [`extract`] (once, at start-up).
pub fn set_worker(worker: Worker) {
    let _ = WORKER.set(worker);
}

fn known_format(name: &str) -> Option<Format> {
    match kind_of(name) {
        Kind::Known(format) => Some(format),
        _ => None,
    }
}

fn crashed(format: Option<Format>, panic: &(dyn std::any::Any + Send)) -> Extracted {
    let detail = panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned());
    Extracted::failed(
        format,
        match detail {
            Some(detail) => format!("The extractor crashed: {detail}"),
            None => "The extractor crashed".to_owned(),
        },
    )
}

/// The worker's side: extracts `<file>` (named `<name>`) and writes the result to `<out>`.
/// `args` are the ones after [`WORKER_FLAG`]. Returns the exit code.
pub fn worker_main(args: impl IntoIterator<Item = OsString>) -> i32 {
    let args: Vec<OsString> = args.into_iter().collect();
    let [file, name, out] = args.as_slice() else {
        return 2;
    };
    let (file, name) = (PathBuf::from(file), name.to_string_lossy().into_owned());
    let format = known_format(&name);
    let thread = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || catch_unwind(AssertUnwindSafe(|| extract_file(&file, &name))));
    let extracted = match thread.map(std::thread::JoinHandle::join) {
        Ok(Ok(Ok(extracted))) => extracted,
        Ok(Ok(Err(panic)) | Err(panic)) => crashed(format, panic.as_ref()),
        Err(error) => Extracted::failed(format, error.to_string()),
    };
    match write_result(Path::new(out), &extracted) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// The result file: the JSON header on the first line, then the text.
fn write_result(path: &Path, extracted: &Extracted) -> std::io::Result<()> {
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    serde_json::to_writer(&mut file, extracted)?;
    file.write_all(b"\n")?;
    file.write_all(extracted.text.as_bytes())?;
    file.flush()
}

fn read_result(path: &Path) -> Option<Extracted> {
    let bytes = std::fs::read(path).ok()?;
    let split = bytes.iter().position(|&b| b == b'\n')?;
    let mut extracted: Extracted = serde_json::from_slice(&bytes[..split]).ok()?;
    extracted.text = String::from_utf8_lossy(&bytes[split + 1..]).into_owned();
    Some(extracted)
}

/// Extracts a file's text off the caller's thread: plain text in this process, formats that
/// need a parser in the worker process. `scratch` holds the worker's result file meanwhile.
pub async fn extract(path: PathBuf, name: String, scratch: &Path) -> Extracted {
    let format = match kind_of(&name) {
        Kind::Binary => {
            return Extracted {
                status: Status::Unsupported,
                extractor: String::new(),
                truncated: false,
                error: None,
                text: String::new(),
            };
        }
        Kind::Known(format) => Some(format),
        Kind::Unknown => None,
    };
    match (format, WORKER.get()) {
        (Some(format), Some(worker)) if format.needs_parser() => {
            run_worker(worker, &path, &name, scratch).await
        }
        _ => in_process(path, name, TIMEOUT).await,
    }
}

/// Extracts on a blocking thread, catching panics.
pub async fn in_process(path: PathBuf, name: String, timeout: Duration) -> Extracted {
    let format = known_format(&name);
    let task = tokio::task::spawn_blocking(move || {
        catch_unwind(AssertUnwindSafe(|| extract_file(&path, &name)))
    });
    match tokio::time::timeout(timeout, task).await {
        Ok(Ok(Ok(extracted))) => extracted,
        Ok(Ok(Err(panic))) => crashed(format, panic.as_ref()),
        Ok(Err(error)) => Extracted::failed(format, error.to_string()),
        Err(_) => Extracted::failed(format, took_too_long(timeout)),
    }
}

fn took_too_long(timeout: Duration) -> String {
    format!("Took longer than {} s", timeout.as_secs())
}

/// Extracts in a child process, killed after the worker's timeout.
pub async fn run_worker(worker: &Worker, path: &Path, name: &str, scratch: &Path) -> Extracted {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let format = known_format(name);
    let out = scratch.join(format!(
        "extract-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut command = tokio::process::Command::new(&worker.program);
    command
        .args(&worker.args)
        .arg(WORKER_FLAG)
        .arg(path)
        .arg(name)
        .arg(&out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: no console flashes up.
        command.creation_flags(0x0800_0000);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Extracted::failed(format, format!("The extractor didn't start: {error}"));
        }
    };
    let status = match tokio::time::timeout(worker.timeout, child.wait()).await {
        Ok(Ok(status)) => status,
        Ok(Err(error)) => {
            let _ = std::fs::remove_file(&out);
            return Extracted::failed(format, error.to_string());
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = std::fs::remove_file(&out);
            return Extracted::failed(format, took_too_long(worker.timeout));
        }
    };
    let result = read_result(&out);
    let _ = std::fs::remove_file(&out);
    result.unwrap_or_else(|| Extracted::failed(format, format!("The extractor stopped ({status})")))
}
