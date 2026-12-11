// SPDX-License-Identifier: AGPL-3.0-only

//! The app's unread state for marks outside the window: the taskbar or dock badge (set by
//! `RootView`) and the tray icon (the app crate), M7 step 3.

use warpui::platform::UnreadBadge;
use warpui::{Entity, ModelContext, SingletonEntity};

/// The current mark: the mention count, a dot for other unread messages, or none (also when
/// signed out). Independent of `notifications.unread_badge`, which only hides the taskbar's.
#[derive(Default)]
pub struct UnreadMark {
    badge: UnreadBadge,
}

pub enum UnreadMarkEvent {
    Changed,
}

impl UnreadMark {
    pub fn badge(&self) -> UnreadBadge {
        self.badge
    }

    pub(crate) fn set(&mut self, badge: UnreadBadge, ctx: &mut ModelContext<Self>) {
        if badge != self.badge {
            self.badge = badge;
            ctx.emit(UnreadMarkEvent::Changed);
        }
    }
}

impl Entity for UnreadMark {
    type Event = UnreadMarkEvent;
}

impl SingletonEntity for UnreadMark {}
