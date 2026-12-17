// SPDX-License-Identifier: AGPL-3.0-only

//! `mmauth://` links from the OS (M8 step 3a, `ml_links`): a link given to a second process
//! is forwarded here and that process exits; a link this process started with is handled
//! once the app is up. Each link brings the window to the front and goes to the session.

use futures::channel::mpsc;
use warpui::{AppContext, Entity, ModelContext, SingletonEntity};

/// Where the running instance publishes its port and secret: one per data folder, so two
/// portable copies don't take each other's links.
pub fn file() -> std::path::PathBuf {
    warp_core::paths::state_dir().join("links")
}

/// Hands the link among the arguments to the running instance. True when it took it (this
/// process has nothing more to do); otherwise the link, to handle here.
pub fn forward_from_args() -> Result<(), Option<String>> {
    let Some(link) = ml_links::link_in_args(std::env::args_os().skip(1)) else {
        return Err(None);
    };
    if ml_links::forward(&file(), &link) {
        Ok(())
    } else {
        Err(Some(link))
    }
}

/// Listens for links from later processes.
pub struct Links;

impl Links {
    fn new(ctx: &mut ModelContext<Self>) -> Self {
        let (sender, receiver) = mpsc::unbounded();
        let listening = ml_links::Listener::bind(&file()).and_then(|listener| {
            listener.run(move |link| {
                let _ = sender.unbounded_send(link);
            })
        });
        match listening {
            Ok(_) => {
                ctx.spawn_stream_local(receiver, |_, link, ctx| received(link, ctx), |_, _| {});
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
