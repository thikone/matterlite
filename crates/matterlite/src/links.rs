// SPDX-License-Identifier: AGPL-3.0-only

//! `mmauth://` links from the OS (M8 step 3a, `ml_links`): a link given to a second process
//! is forwarded here and that process exits; a link this process started with is handled
//! once the app is up. Each link brings the window to the front and goes to the session.
//!
//! One instance per data folder (M9): a process started while another runs on the folder
//! brings that one's window to the front (or hands it its link) and exits.

use futures::channel::mpsc;
use warpui::{AppContext, Entity, ModelContext, SingletonEntity};

/// Where the running instance publishes its port and secret: one per data folder, so two
/// portable copies don't take each other's links.
pub fn file() -> std::path::PathBuf {
    warp_core::paths::state_dir().join("links")
}

/// The lock the folder's running instance holds.
fn lock_file() -> std::path::PathBuf {
    warp_core::paths::state_dir().join("instance.lock")
}

/// How often, and how far apart, a later process tries to reach the running instance: it may
/// still be starting, not listening yet.
const HAND_OVER_TRIES: u32 = 20;
const HAND_OVER_PAUSE: std::time::Duration = std::time::Duration::from_millis(250);

/// How this process starts.
pub enum Start {
    /// It is the folder's instance: it keeps the lock while it runs, and handles the link it
    /// was started with, if any.
    Here {
        lock: Option<ml_links::InstanceLock>,
        link: Option<String>,
    },
    /// Another instance runs on the folder: it took the link or came to the front (or was left
    /// alone, for a start at login). Nothing more to do here.
    Elsewhere,
}

/// Takes the instance lock, or hands over to the instance holding it. Runs before logging: a
/// link holds a token.
pub fn start() -> Start {
    let link = ml_links::link_in_args(std::env::args_os().skip(1));
    match ml_links::lock_instance(&lock_file()) {
        Ok(Some(lock)) => Start::Here {
            lock: Some(lock),
            link,
        },
        Ok(None) => hand_over(link),
        // A folder that can't be locked (read-only, say): start as before.
        Err(error) => {
            eprintln!("MatterLite: can't take the instance lock ({error})");
            Start::Here { lock: None, link }
        }
    }
}

fn hand_over(link: Option<String>) -> Start {
    // Started at login while running already: nothing to show.
    if link.is_none() && crate::autostart::started_at_login() {
        return Start::Elsewhere;
    }
    for _ in 0..HAND_OVER_TRIES {
        let taken = match &link {
            Some(link) => ml_links::forward(&file(), link),
            None => ml_links::show(&file()),
        };
        if taken {
            return Start::Elsewhere;
        }
        std::thread::sleep(HAND_OVER_PAUSE);
    }
    // It holds the lock but doesn't answer: still no second instance on the same data.
    eprintln!("MatterLite is already running on this data folder, and didn't answer.");
    Start::Elsewhere
}

/// Listens for links from later processes.
pub struct Links;

impl Links {
    fn new(ctx: &mut ModelContext<Self>) -> Self {
        let (sender, receiver) = mpsc::unbounded();
        let listening = ml_links::Listener::bind(&file()).and_then(|listener| {
            listener.run(move |message| {
                let _ = sender.unbounded_send(message);
            })
        });
        match listening {
            Ok(_) => {
                ctx.spawn_stream_local(
                    receiver,
                    |_, message, ctx| match message {
                        ml_links::Message::Link(link) => received(link, ctx),
                        ml_links::Message::Show => {
                            log::info!("Started again: showing the window");
                            crate::tray::bring_to_front(ctx);
                        }
                    },
                    |_, _| {},
                );
            }
            Err(error) => log::warn!("links: can't listen for links ({error})"),
        }
        Self
    }
}

impl Entity for Links {
    type Event = ();
}

impl SingletonEntity for Links {}

/// Starts listening; `startup` is the link this process was started with, if any.
pub fn init(startup: Option<String>, ctx: &mut AppContext) {
    ctx.add_singleton_model(Links::new);
    if let Some(link) = startup {
        received(link, ctx);
    }
}

/// `AppCallbacks::on_open_urls` (macOS, from a bundle): our links among them.
pub fn open_urls(urls: Vec<String>, ctx: &mut AppContext) {
    for url in urls.into_iter().filter(|url| ml_links::is_link(url)) {
        received(url, ctx);
    }
}

fn received(link: String, ctx: &mut AppContext) {
    log::info!("links: received {}", ml_links::describe(&link));
    crate::tray::bring_to_front(ctx);
    ml_chat::link_received(ml_links::Link::new(link), ctx);
}
