// SPDX-License-Identifier: AGPL-3.0-only

//! Links the OS hands to MatterLite (M8 step 3a): the `mmauth://` callback that ends an SSO
//! login in the browser (M8.md "Decisions").
//!
//! The OS starts a new process with the link as its argument. That process hands the link to
//! the instance already running on the same data folder and exits ([`forward`]). The running
//! instance listens on a loopback port ([`Listener`]) that it publishes with two random
//! secrets, in a file only its user can read. On a connection the instance shows the first
//! secret, so a process that took the port of an instance that stopped gets nothing; the
//! forwarding process then sends the second with the link, so nobody else can hand in links.
//! A link carries a session token, so it is never logged.

use std::ffi::OsString;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

/// The schemes the server redirects to after an SSO login: its default
/// `NativeAppSettings.AppCustomURLSchemes`.
pub const SCHEMES: [&str; 2] = ["mmauth", "mmauthbeta"];

/// The longest link accepted from another process.
const MAX_LINK: u64 = 16 * 1024;
/// How long a forwarding process waits for the running instance.
const TIMEOUT: Duration = Duration::from_secs(2);

/// Whether `text` is one of our links (`mmauth:…`, any case).
pub fn is_link(text: &str) -> bool {
    SCHEMES.iter().any(|scheme| {
        text.len() > scheme.len()
            && text[..scheme.len()].eq_ignore_ascii_case(scheme)
            && text.as_bytes()[scheme.len()] == b':'
    })
}

/// The link among the command-line arguments (without the program name), if any.
pub fn link_in_args(args: impl IntoIterator<Item = OsString>) -> Option<String> {
    args.into_iter()
        .filter_map(|arg| arg.into_string().ok())
        .find(|arg| is_link(arg))
}

/// The scheme and host of a link, for logs: never the query, which holds the token.
pub fn describe(link: &str) -> String {
    let end = link.find(['?', '#']).unwrap_or(link.len());
    link[..end].to_owned()
}

/// A link as it travels through the app: `Debug` shows only its scheme and host, so the
/// token in its query can't end up in a log by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Link(String);

impl Link {
    pub fn new(link: String) -> Self {
        Self(link)
    }

    /// The whole link, token included.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Link({}…)", describe(&self.0))
    }
}

/// A running instance's endpoint for links from later processes.
pub struct Listener {
    listener: TcpListener,
    /// Shown to every connection: proves this is the instance the file names.
    server_secret: String,
    /// Expected with each link.
    client_secret: String,
    file: PathBuf,
}

impl Listener {
    /// Listens on a loopback port and publishes it with new secrets in `file`.
    pub fn bind(file: &Path) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let (server_secret, client_secret) = (new_secret(), new_secret());
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_private(file, &format!("{port} {server_secret} {client_secret}\n"))?;
        Ok(Self {
            listener,
            server_secret,
            client_secret,
            file: file.to_owned(),
        })
    }

    /// Accepts connections on its own thread; each link that comes with the secret goes to
    /// `on_link`.
    pub fn run(
        self,
        on_link: impl Fn(String) + Send + 'static,
    ) -> std::io::Result<std::thread::JoinHandle<()>> {
        std::thread::Builder::new()
            .name("links".into())
            .spawn(move || {
                for stream in self.listener.incoming() {
                    match stream {
                        Ok(stream) => {
                            match receive(stream, &self.server_secret, &self.client_secret) {
                                Ok(Some(link)) => on_link(link),
                                Ok(None) => log::warn!("links: a connection without the secret"),
                                Err(error) => log::warn!("links: {error}"),
                            }
                        }
                        Err(error) => log::warn!("links: accepting: {error}"),
                    }
                }
                let _ = std::fs::remove_file(&self.file);
            })
    }
}

/// Shows the server secret, then reads `<client secret>\n<link>\n` and answers `ok` or `no`.
fn receive(
    stream: TcpStream,
    server_secret: &str,
    client_secret: &str,
) -> std::io::Result<Option<String>> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut writer = stream.try_clone()?;
    writer.write_all(format!("{server_secret}\n").as_bytes())?;
    let mut reader = BufReader::new(stream.take(MAX_LINK));
    let mut given = String::new();
    reader.read_line(&mut given)?;
    let mut link = String::new();
    reader.read_line(&mut link)?;
    let link = link.trim_end().to_owned();
    let accepted = same(given.trim_end(), client_secret) && is_link(&link);
    writer.write_all(if accepted { b"ok\n" } else { b"no\n" })?;
    Ok(accepted.then_some(link))
}

/// Hands `link` to the instance that published `file`. True when it took it; false when no
/// instance answers (start normally then and handle the link here).
pub fn forward(file: &Path, link: &str) -> bool {
    match try_forward(file, link) {
        Ok(taken) => taken,
        Err(error) => {
            log::debug!("links: no running instance ({error})");
            false
        }
    }
}

fn try_forward(file: &Path, link: &str) -> std::io::Result<bool> {
    let published = std::fs::read_to_string(file)?;
    let mut parts = published.split_whitespace();
    let port: u16 = parts
        .next()
        .and_then(|port| port.parse().ok())
        .ok_or_else(|| std::io::Error::other("no port"))?;
    let mut secret = || {
        parts
            .next()
            .ok_or_else(|| std::io::Error::other("no secret"))
    };
    let (server_secret, client_secret) = (secret()?, secret()?);
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let stream = TcpStream::connect_timeout(&address, TIMEOUT)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream.take(256));
    // Whoever holds the port now must show the instance's secret before it gets the link.
    let mut shown = String::new();
    reader.read_line(&mut shown)?;
    if !same(shown.trim_end(), server_secret) {
        return Err(std::io::Error::other(
            "the port isn't the instance's any more",
        ));
    }
    writer.write_all(format!("{client_secret}\n{link}\n").as_bytes())?;
    let mut answer = String::new();
    reader.read_line(&mut answer)?;
    Ok(answer.trim_end() == "ok")
}

/// Removes the published file (at quit), so no later process connects to a port this
/// instance no longer holds.
pub fn unpublish(file: &Path) {
    let _ = std::fs::remove_file(file);
}

/// 32 random hex digits.
fn new_secret() -> String {
    use rand::Rng as _;
    let bytes: [u8; 16] = rand::thread_rng().r#gen();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Compares without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |diff, (x, y)| diff | (x ^ y))
            == 0
}

/// Writes `file` readable by its owner only (on Unix; on Windows the user's folders already
/// are).
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(file)?.write_all(text.as_bytes())
}

/// Makes the OS open our links with `exe` (this executable): written each time, so a moved
/// portable folder takes the links over. Windows: `HKCU\Software\Classes\mmauth`. Linux: a
/// `.desktop` file in `~/.local/share/applications` made the default with `xdg-mime`. macOS
/// needs an app bundle (the portable build is a bare binary): the link is pasted instead.
pub fn register(exe: &Path) -> Result<(), String> {
    #[cfg(windows)]
    return windows::register(exe);
    #[cfg(target_os = "linux")]
    return linux::register(exe);
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = exe;
        Err("Opening mmauth:// links needs an app bundle on this system.".to_owned())
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
