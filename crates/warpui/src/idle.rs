// SPDX-License-Identifier: MIT
// MatterLite: new code (no Warp counterpart) — how long the user has left the computer alone.

//! How long since the user's last input (ReportedIssues.md CHAT-001), for reporting the user
//! active to the Mattermost server as the Desktop App does (`powerMonitor.getSystemIdleTime`
//! in its `UserActivityMonitor`).
//!
//! The system's idle time is read where it can be:
//! - Windows: `GetLastInputInfo`;
//! - macOS: `CGEventSourceSecondsSinceLastEventType`;
//! - Linux on X11: the XScreenSaver extension (`libXss`, loaded at run time);
//! - Linux on Wayland under GNOME: Mutter's `org.gnome.Mutter.IdleMonitor` over D-Bus.
//!
//! Elsewhere (KDE on Wayland answers `GetSessionIdleTime` with NotSupported) it is the time
//! since the last input in this app's windows, which the event loop notes ([`note_input`]).

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// When the app's clock started, for [`LAST_INPUT_MS`].
static START: OnceLock<Instant> = OnceLock::new();
/// Milliseconds after [`START`] of the last input in this app's windows.
static LAST_INPUT_MS: AtomicU64 = AtomicU64::new(0);

fn start() -> Instant {
    *START.get_or_init(Instant::now)
}

/// The user pressed a key, moved the pointer or scrolled in one of this app's windows.
pub fn note_input() {
    let since = start().elapsed().as_millis() as u64;
    LAST_INPUT_MS.store(since, Ordering::Relaxed);
}

/// The time since the last input in this app's windows (since the start before any).
pub fn app_idle_time() -> Duration {
    let now = start().elapsed();
    now.saturating_sub(Duration::from_millis(LAST_INPUT_MS.load(Ordering::Relaxed)))
}

/// The time since the user's last input: the system's where it can be read, else this app's.
/// It may block for a D-Bus call on Linux, so call it off the main thread.
pub fn idle_time() -> Duration {
    system_idle_time().unwrap_or_else(app_idle_time)
}

/// The system's idle time, or `None` where it can't be read.
#[cfg(target_os = "windows")]
pub fn system_idle_time() -> Option<Duration> {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a LASTINPUTINFO with its size set, as GetLastInputInfo requires.
    if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        return None;
    }
    // both tick counts wrap after 49.7 days, so their difference is taken wrapping
    // SAFETY: GetTickCount has no preconditions.
    let now = unsafe { GetTickCount() };
    Some(Duration::from_millis(u64::from(
        now.wrapping_sub(info.dwTime),
    )))
}

/// The system's idle time, or `None` where it can't be read.
#[cfg(target_os = "macos")]
pub fn system_idle_time() -> Option<Duration> {
    /// `kCGEventSourceStateCombinedSessionState`: input from every source in the session.
    const COMBINED_SESSION_STATE: i32 = 0;
    /// `kCGAnyInputEventType`.
    const ANY_INPUT_EVENT: u32 = !0;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    }

    // SAFETY: a plain query with constant arguments.
    let seconds =
        unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION_STATE, ANY_INPUT_EVENT) };
    (seconds.is_finite() && seconds >= 0.).then(|| Duration::from_secs_f64(seconds))
}

/// The system's idle time, or `None` where it can't be read.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub fn system_idle_time() -> Option<Duration> {
    linux::idle_time()
}

/// The system's idle time, or `None` where it can't be read.
#[cfg(not(any(
    target_os = "windows",
    target_os = "macos",
    target_os = "linux",
    target_os = "freebsd"
)))]
pub fn system_idle_time() -> Option<Duration> {
    None
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux {
    use std::sync::Mutex;
    use std::time::Duration;

    use x11_dl::xlib::{Display, Xlib};
    use x11_dl::xss::{XScreenSaverInfo, Xss};

    /// Where the idle time comes from, picked on the first call.
    enum Source {
        /// Boxed: the loaded Xlib and Xss function tables are large.
        X11(Box<X11>),
        Mutter(zbus::blocking::Connection),
        None,
    }

    /// An open display and the XScreenSaver info it fills.
    struct X11 {
        xlib: Xlib,
        xss: Xss,
        display: *mut Display,
        info: *mut XScreenSaverInfo,
    }

    // SAFETY: the display and info are only used under `SOURCE`'s lock, one thread at a time,
    // as Xlib allows for a display without XInitThreads.
    unsafe impl Send for X11 {}

    static SOURCE: Mutex<Option<Source>> = Mutex::new(None);

    pub(super) fn idle_time() -> Option<Duration> {
        let mut source = SOURCE.lock().ok()?;
        let source = source.get_or_insert_with(open);
        match source {
            Source::X11(x11) => {
                // SAFETY: the display and info stay open for the process (see `open_x11`).
                unsafe {
                    let root = (x11.xlib.XDefaultRootWindow)(x11.display);
                    ((x11.xss.XScreenSaverQueryInfo)(x11.display, root, x11.info) != 0)
                        .then(|| Duration::from_millis((*x11.info).idle))
                }
            }
            Source::Mutter(connection) => mutter_idle_time(connection),
            Source::None => None,
        }
    }

    /// Wayland: GNOME's Mutter, when it answers (an X11 idle time there would see only the
    /// apps running under XWayland). X11: the XScreenSaver extension.
    fn open() -> Source {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return zbus::blocking::Connection::session()
                .ok()
                .filter(|connection| mutter_idle_time(connection).is_some())
                .map_or(Source::None, Source::Mutter);
        }
        open_x11().map_or(Source::None, |x11| Source::X11(Box::new(x11)))
    }

    /// `GetIdletime` of Mutter's core idle monitor, in milliseconds.
    fn mutter_idle_time(connection: &zbus::blocking::Connection) -> Option<Duration> {
        let reply = connection
            .call_method(
                Some("org.gnome.Mutter.IdleMonitor"),
                "/org/gnome/Mutter/IdleMonitor/Core",
                Some("org.gnome.Mutter.IdleMonitor"),
                "GetIdletime",
                &(),
            )
            .ok()?;
        let millis: u64 = reply.body().deserialize().ok()?;
        Some(Duration::from_millis(millis))
    }

    /// Opens the display for good and checks it has the XScreenSaver extension.
    fn open_x11() -> Option<X11> {
        let xlib = Xlib::open().ok()?;
        let xss = Xss::open().ok()?;
        // SAFETY: XOpenDisplay with null opens $DISPLAY; the checks below only read it.
        unsafe {
            let display = (xlib.XOpenDisplay)(std::ptr::null());
            if display.is_null() {
                return None;
            }
            let (mut event_base, mut error_base) = (0, 0);
            if (xss.XScreenSaverQueryExtension)(display, &mut event_base, &mut error_base) == 0 {
                (xlib.XCloseDisplay)(display);
                return None;
            }
            let info = (xss.XScreenSaverAllocInfo)();
            if info.is_null() {
                (xlib.XCloseDisplay)(display);
                return None;
            }
            Some(X11 {
                xlib,
                xss,
                display,
                info,
            })
        }
    }
}

#[cfg(test)]
#[path = "idle_tests.rs"]
mod tests;
