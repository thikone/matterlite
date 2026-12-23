// SPDX-License-Identifier: AGPL-3.0-only

//! Screen-reader announcements for the winit windows (MatterLite, M9 step 10c).
//!
//! WarpUI announces what it has to say through [`AccessibilityContent`]: the focused view's
//! contents, an action's, and announcements made on demand. Warp hands them to VoiceOver on
//! macOS only; here they go through AccessKit, which speaks UI Automation on Windows and AT-SPI
//! on Linux. Each window gets a small tree: the window, named by its title, and one polite live
//! region whose text is the latest announcement, so the screen reader reads each new one out.
//! It isn't a tree of the UI's elements: WarpUI draws those itself.
//!
//! The adapter is made before the window is first shown, as AccessKit requires. The tree is
//! only built while a screen reader (or another assistive tool) asks for it; that is also what
//! [`is_active`] reports, so views only compute announcements when someone listens.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use accesskit::{
    ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, Live, Node, NodeId, Role,
    TreeId, TreeInfo, TreeUpdate,
};
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use crate::accessibility::AccessibilityContent;

const WINDOW: NodeId = NodeId(0);
const LIVE: NodeId = NodeId(1);

/// Windows whose tree an assistive tool asked for.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// A screen reader (or another assistive tool) is reading one of the windows.
pub(crate) fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed) > 0
}

/// What an announcement says: the value, then the help when there is one.
pub(crate) fn spoken(content: &AccessibilityContent) -> String {
    match content.help.as_deref().filter(|help| !help.is_empty()) {
        Some(help) if !content.value.is_empty() => format!("{}. {help}", content.value),
        Some(help) => help.to_owned(),
        None => content.value.clone(),
    }
}

#[derive(Default)]
struct State {
    title: String,
    /// The live region's text.
    text: String,
    /// The last announcement as given.
    last: String,
    active: bool,
}

impl State {
    /// The whole tree (AccessKit's adapters for winit take whole trees).
    fn tree(&self) -> TreeUpdate {
        let mut window = Node::new(Role::Window);
        window.set_label(self.title.clone());
        window.set_children(vec![LIVE]);
        let mut live = Node::new(Role::Label);
        live.set_value(self.text.clone());
        live.set_live(Live::Polite);
        TreeUpdate {
            nodes: vec![(WINDOW, window), (LIVE, live)],
            tree: Some(TreeInfo::new(WINDOW)),
            tree_id: TreeId::ROOT,
            focus: WINDOW,
        }
    }

    fn set_active(&mut self, active: bool) {
        if self.active != active {
            self.active = active;
            if active {
                ACTIVE.fetch_add(1, Ordering::Relaxed);
            } else {
                ACTIVE.fetch_sub(1, Ordering::Relaxed);
            }
        }
    }
}

struct Activation(Arc<Mutex<State>>);

impl ActivationHandler for Activation {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.set_active(true);
        Some(state.tree())
    }
}

/// The tree has no controls to act on.
struct NoActions;

impl ActionHandler for NoActions {
    fn do_action(&mut self, _request: ActionRequest) {}
}

struct Deactivation(Arc<Mutex<State>>);

impl DeactivationHandler for Deactivation {
    fn deactivate_accessibility(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .set_active(false);
    }
}

/// One window's accessibility: AccessKit's adapter and the announcement shown in its tree.
pub(crate) struct Accessibility {
    adapter: accesskit_winit::Adapter,
    window: Option<Arc<Window>>,
    state: Arc<Mutex<State>>,
    /// Announcements waiting for [`Accessibility::flush`].
    pending: Vec<String>,
}

/// How long announcements are held so that the ones made together are read together: a live
/// region read out once its text has changed twice would lose the first (switching chats
/// names the chat, then the message field that takes the keyboard).
pub(crate) const HOLD: std::time::Duration = std::time::Duration::from_millis(150);

/// The announcements made together, as one text: in order, a repeat once, empty ones left out.
pub(crate) fn joined(pending: &[String]) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for text in pending {
        let text = text.trim().trim_end_matches('.');
        if !text.is_empty() && parts.last() != Some(&text) {
            parts.push(text);
        }
    }
    (!parts.is_empty()).then(|| parts.join(". "))
}

impl Accessibility {
    /// For a window not shown yet.
    pub(crate) fn new(event_loop: &ActiveEventLoop, window: &Window) -> Self {
        let state = Arc::new(Mutex::new(State {
            title: window.title(),
            ..State::default()
        }));
        let adapter = accesskit_winit::Adapter::with_direct_handlers(
            event_loop,
            window,
            Activation(state.clone()),
            NoActions,
            Deactivation(state.clone()),
        );
        Self {
            adapter,
            window: None,
            state,
            pending: Vec::new(),
        }
    }

    /// The window, once it is shared (the adapter reads it with each event).
    pub(crate) fn set_window(&mut self, window: Arc<Window>) {
        self.window = Some(window);
    }

    /// Every window event goes here first, as AccessKit asks.
    pub(crate) fn process_event(&mut self, event: &WindowEvent) {
        if let Some(window) = &self.window {
            self.adapter.process_event(window, event);
        }
    }

    /// Holds `text` until the next [`Accessibility::flush`]; true when it is the first held, so
    /// the caller schedules the flush [`HOLD`] later.
    pub(crate) fn queue(&mut self, text: String) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        self.pending.push(text);
        self.pending.len() == 1
    }

    /// Reads out what was held, as one text.
    pub(crate) fn flush(&mut self) {
        if let Some(text) = joined(&std::mem::take(&mut self.pending)) {
            self.announce(text);
        }
    }

    /// Reads `text` out. The same text twice in a row is read twice too.
    fn announce(&mut self, text: String) {
        let tree = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(window) = &self.window {
                state.title = window.title();
            }
            // A live region is read when its text changes: a no-break space makes a repeat a
            // change without being read.
            state.text = if state.last == text && !state.text.ends_with('\u{a0}') {
                format!("{text}\u{a0}")
            } else {
                text.clone()
            };
            state.last = text;
            state.tree()
        };
        self.adapter.update_if_active(|| tree);
    }
}

impl Drop for Accessibility {
    fn drop(&mut self) {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .set_active(false);
    }
}

#[cfg(test)]
#[path = "accessibility_tests.rs"]
mod tests;
