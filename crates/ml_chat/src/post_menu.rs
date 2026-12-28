// SPDX-License-Identifier: AGPL-3.0-only

//! The post toolbar, shown at a post's top right while the pointer is over it, and the post
//! menu it opens (More, or a right-click on the post): the webapp's post hover menu and dot
//! menu (`components/post/post_options.tsx`, `components/dot_menu/dot_menu.tsx`). The entries
//! follow [`PostActions`]; the view showing the posts handles what they do. React in the
//! toolbar and the `+` chip after a post's reactions open the emoji picker
//! ([`crate::emoji_picker`]) next to them.

use std::rc::Rc;

use mm_model::{Post, PostId};
use mm_store::PostActions;
use pathfinder_geometry::vector::{Vector2F, vec2f};
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warp_core::ui::menu::{MenuItem, render_menu};
use warpui::elements::{
    Border, Container, CornerRadius, CrossAxisAlignment, Dismiss, Flex, MouseStateHandle,
    ParentElement, Radius, SavePosition,
};
use warpui::platform::Cursor;
use warpui::ui_components::components::UiComponent as _;
use warpui::{Action, Element, EventContext};

use ml_workspace::icon_button_with_color;
use ml_workspace::tooltips::{button_tooltip, tooltip_button};
use warpui::ui_components::button::ButtonTooltipPosition;

const MENU_WIDTH: f32 = 220.;

/// What the toolbar and the menu dispatch, wrapped in the hosting view's action.
#[derive(Clone, Debug, PartialEq)]
pub enum PostAction {
    /// Opens the menu of a post, under the toolbar's More button (`at` = `None`) or at a
    /// point of the host (a right-click), relative to its [`PostMenuHost::root_position`].
    OpenMenu {
        post: PostId,
        at: Option<Vector2F>,
        /// Opens upwards (the post is in the lower half of the host).
        up: bool,
    },
    CloseMenu,
    Choose(PostMenuItem),
    /// A right-click on a row of the selected messages (ReportedIssues.md CHAT-004): their
    /// menu opens at that point of the host.
    OpenSelectionMenu {
        at: Vector2F,
        up: bool,
    },
    ChooseSelected(SelectionMenuItem),
    /// Opens the emoji picker for a post, next to the toolbar's React button or the post's
    /// `+` chip.
    OpenPicker {
        post: PostId,
        anchor: PickerAnchor,
        up: bool,
    },
    ClosePicker,
    /// Reply in the toolbar or the menu, or the reply count: open the post's thread (or, in
    /// a thread, go to its composer).
    Reply {
        post: PostId,
    },
    /// "(edited)" on my post: its edit history in the right panel.
    EditHistory {
        post: PostId,
    },
    /// A click on a reaction chip: add or remove mine.
    ToggleReaction {
        post: PostId,
        emoji: String,
    },
}

/// What the emoji picker opens next to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PickerAnchor {
    /// React in the toolbar (the picker's right edge at the button's).
    Toolbar,
    /// The `+` chip after the reactions (left edges aligned).
    Chip,
    /// "Add reaction" in the post menu: where the menu was, at the right-click point (relative
    /// to the host's area) or under the More button.
    Menu { at: Option<Vector2F> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostMenuItem {
    Reply,
    React,
    Follow,
    MarkUnread,
    Save,
    Pin,
    CopyLink,
    CopyText,
    /// The message, or its selected text, as HTML and as Markdown (ReportedIssues.md CHAT-002).
    CopyHtml,
    CopyMarkdown,
    /// The message, or its selected text, into a file, in the format picked in the save dialog.
    SaveAs,
    /// Selects the message's text (ReportedIssues.md CHAT-002).
    SelectAll,
    Edit,
    Delete,
    /// "Start topic here" (MatterLite-Sense.md §5.2).
    StartTopic,
    /// "Merge with previous topic", on a topic's first post.
    MergeTopic,
}

/// Where a view shows posts with actions: names its saved positions and wraps
/// [`PostAction`]s in its own action type.
pub struct PostMenuHost<A: Action + Clone> {
    /// A prefix for the saved positions, unique per view.
    pub prefix: &'static str,
    pub wrap: fn(PostAction) -> A,
}

// Not derived: that would ask `A: Copy`.
impl<A: Action + Clone> Clone for PostMenuHost<A> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<A: Action + Clone> Copy for PostMenuHost<A> {}

impl<A: Action + Clone> PostMenuHost<A> {
    /// The saved position of the host's whole area (right-click points are relative to it).
    pub fn root_position(&self) -> String {
        format!("{}:posts", self.prefix)
    }

    /// A point of the window as a menu's place in the host's area, and whether the menu opens
    /// upwards from it (it is in the area's lower half).
    fn point(&self, ctx: &EventContext, position: Vector2F) -> (Vector2F, bool) {
        let root = ctx.element_position_by_id(self.root_position());
        let origin = root.map(|rect| rect.origin()).unwrap_or_default();
        (
            position - origin,
            root.is_some_and(|rect| position.y() > rect.center().y()),
        )
    }

    /// The action of a right-click at `position` (window coordinates) on a post.
    pub fn open_at(&self, ctx: &EventContext, post: PostId, position: Vector2F) -> A {
        let (at, up) = self.point(ctx, position);
        (self.wrap)(PostAction::OpenMenu {
            post,
            at: Some(at),
            up,
        })
    }

    /// The action of a right-click at `position` on a selected row that has no menu of its
    /// own (system messages, messages not loaded): the selected messages' menu.
    pub fn open_selection_at(&self, ctx: &EventContext, position: Vector2F) -> A {
        let (at, up) = self.point(ctx, position);
        (self.wrap)(PostAction::OpenSelectionMenu { at, up })
    }

    /// Where a menu opened at a point of the host's area goes.
    fn at_point(&self, at: Vector2F, up: bool) -> warpui::elements::OffsetPositioning {
        use warpui::elements::{
            ChildAnchor, OffsetPositioning, PositionedElementAnchor, PositionedElementOffsetBounds,
        };
        OffsetPositioning::offset_from_save_position_element(
            self.root_position(),
            at,
            PositionedElementOffsetBounds::WindowByPosition,
            PositionedElementAnchor::TopLeft,
            if up {
                ChildAnchor::BottomLeft
            } else {
                ChildAnchor::TopLeft
            },
        )
    }

    /// The action of the toolbar's More button.
    fn open_below_more(&self, ctx: &EventContext, post: PostId) -> A {
        let root = ctx.element_position_by_id(self.root_position());
        let more = ctx.element_position_by_id(self.more_position());
        let up = match (root, more) {
            (Some(root), Some(more)) => more.center().y() > root.center().y(),
            _ => false,
        };
        (self.wrap)(PostAction::OpenMenu { post, at: None, up })
    }

    /// The saved position of the one selected message's row (ReportedIssues.md CHAT-004): where
    /// the shortcuts of a message's buttons open its menu and picker from.
    pub fn selected_position(&self) -> String {
        format!("{}:selected_post", self.prefix)
    }

    /// The saved position of the shown toolbar's More button.
    pub fn more_position(&self) -> String {
        format!("{}:post_more", self.prefix)
    }

    fn react_position(&self) -> String {
        format!("{}:post_react", self.prefix)
    }

    /// The saved position of a post's `+` chip (one per post on screen).
    pub fn add_reaction_position(&self, post: &PostId) -> String {
        format!("{}:add_reaction:{post}", self.prefix)
    }

    fn anchor_position(&self, post: &PostId, anchor: PickerAnchor) -> String {
        match anchor {
            PickerAnchor::Toolbar => self.react_position(),
            PickerAnchor::Chip => self.add_reaction_position(post),
            PickerAnchor::Menu { at: Some(_) } => self.root_position(),
            PickerAnchor::Menu { at: None } => self.more_position(),
        }
    }

    /// The button the picker opened from, by its saved position: React or the `+` chip. A
    /// click on it while the picker is open only closes the picker.
    pub fn picker_button_position(&self, post: &PostId, anchor: PickerAnchor) -> Option<String> {
        match anchor {
            PickerAnchor::Toolbar | PickerAnchor::Chip => Some(self.anchor_position(post, anchor)),
            PickerAnchor::Menu { .. } => None,
        }
    }

    /// The action of React or the `+` chip: the picker opens upwards from the lower half.
    pub fn open_picker(&self, ctx: &EventContext, post: PostId, anchor: PickerAnchor) -> A {
        let root = ctx.element_position_by_id(self.root_position());
        let button = ctx.element_position_by_id(self.anchor_position(&post, anchor));
        let up = match (root, button) {
            (Some(root), Some(button)) => button.center().y() > root.center().y(),
            _ => false,
        };
        (self.wrap)(PostAction::OpenPicker { post, anchor, up })
    }

    /// Where the picker goes: under or over its button, aligned with it.
    pub fn picker_positioning(
        &self,
        post: &PostId,
        anchor: PickerAnchor,
        up: bool,
    ) -> warpui::elements::OffsetPositioning {
        use warpui::elements::{
            ChildAnchor, OffsetPositioning, PositionedElementAnchor, PositionedElementOffsetBounds,
        };
        let (button, child, offset) = match (anchor, up) {
            // At the right-click point, as the menu was.
            (PickerAnchor::Menu { at: Some(at) }, up) => {
                return OffsetPositioning::offset_from_save_position_element(
                    self.root_position(),
                    at,
                    PositionedElementOffsetBounds::WindowByPosition,
                    PositionedElementAnchor::TopLeft,
                    if up {
                        ChildAnchor::BottomLeft
                    } else {
                        ChildAnchor::TopLeft
                    },
                );
            }
            // Under (or over) the More button, as the menu was.
            (PickerAnchor::Toolbar | PickerAnchor::Menu { at: None }, false) => (
                PositionedElementAnchor::BottomRight,
                ChildAnchor::TopRight,
                4.,
            ),
            (PickerAnchor::Toolbar | PickerAnchor::Menu { at: None }, true) => (
                PositionedElementAnchor::TopRight,
                ChildAnchor::BottomRight,
                -4.,
            ),
            (PickerAnchor::Chip, false) => (
                PositionedElementAnchor::BottomLeft,
                ChildAnchor::TopLeft,
                4.,
            ),
            (PickerAnchor::Chip, true) => (
                PositionedElementAnchor::TopLeft,
                ChildAnchor::BottomLeft,
                -4.,
            ),
        };
        OffsetPositioning::offset_from_save_position_element(
            self.anchor_position(post, anchor),
            vec2f(0., offset),
            PositionedElementOffsetBounds::WindowByPosition,
            button,
            child,
        )
    }
}

/// The open post menu.
pub struct PostMenu {
    pub post: PostId,
    pub at: Option<Vector2F>,
    pub up: bool,
    pub actions: PostActions,
    /// Replies of the post's thread ("Follow thread" or "Follow message").
    pub replies: i64,
    /// A topic correction the post offers.
    pub topic: Option<PostMenuItem>,
    /// The save shortcut's keys, shown at "Save as…" when the key would save the same thing.
    pub save_keys: Option<String>,
    mouse_states: Vec<MouseStateHandle>,
}

impl PostMenu {
    pub fn new(
        post: &Post,
        at: Option<Vector2F>,
        up: bool,
        actions: PostActions,
        replies: i64,
    ) -> Self {
        let mut menu = Self {
            post: post.id.clone(),
            at,
            up,
            actions,
            replies,
            topic: None,
            save_keys: None,
            mouse_states: Vec::new(),
        };
        menu.mouse_states = menu
            .items()
            .iter()
            .flatten()
            .map(|_| MouseStateHandle::default())
            .collect();
        menu
    }

    /// With a topic correction (`StartTopic` or `MergeTopic`) in a group of its own.
    pub fn with_topic(mut self, topic: Option<PostMenuItem>) -> Self {
        self.topic = topic;
        self.mouse_states = self
            .items()
            .iter()
            .flatten()
            .map(|_| MouseStateHandle::default())
            .collect();
        self
    }

    /// With the save shortcut's keys shown at "Save as…".
    pub fn with_save_keys(mut self, keys: Option<String>) -> Self {
        self.save_keys = keys;
        self
    }

    /// Whether it has entries.
    pub fn any(&self) -> bool {
        self.items().iter().any(|group| !group.is_empty())
    }

    /// The entries in groups, as the webapp orders them, with their labels.
    pub fn items(&self) -> Vec<Vec<(PostMenuItem, &'static str)>> {
        let a = &self.actions;
        let mut first = Vec::new();
        if a.reply {
            first.push((PostMenuItem::Reply, "Reply"));
        }
        // As React in the toolbar, so the menu offers all the toolbar does.
        if a.emoji_picker {
            first.push((PostMenuItem::React, "Add reaction"));
        }
        if a.follow {
            let label = match (a.following, self.replies > 0) {
                (true, true) => "Unfollow thread",
                (true, false) => "Unfollow message",
                (false, true) => "Follow thread",
                (false, false) => "Follow message",
            };
            first.push((PostMenuItem::Follow, label));
        }
        if a.mark_unread {
            first.push((PostMenuItem::MarkUnread, "Mark as unread"));
        }
        if a.save {
            let label = if a.saved { "Remove from saved" } else { "Save" };
            first.push((PostMenuItem::Save, label));
        }
        if a.pin {
            let label = if a.pinned {
                "Unpin from channel"
            } else {
                "Pin to channel"
            };
            first.push((PostMenuItem::Pin, label));
        }
        let mut copy = Vec::new();
        if a.copy {
            copy.push((PostMenuItem::CopyLink, "Copy link"));
            copy.push((PostMenuItem::CopyText, "Copy text"));
            copy.push((PostMenuItem::CopyHtml, "Copy HTML"));
            copy.push((PostMenuItem::CopyMarkdown, "Copy Markdown"));
            copy.push((PostMenuItem::SaveAs, "Save as…"));
            copy.push((PostMenuItem::SelectAll, "Select all"));
        }
        let mut change = Vec::new();
        if a.edit {
            change.push((PostMenuItem::Edit, "Edit"));
        }
        if a.delete {
            change.push((PostMenuItem::Delete, "Delete"));
        }
        let topic = match self.topic {
            Some(PostMenuItem::StartTopic) => vec![(PostMenuItem::StartTopic, "Start topic here")],
            Some(PostMenuItem::MergeTopic) => {
                vec![(PostMenuItem::MergeTopic, "Merge with previous topic")]
            }
            _ => Vec::new(),
        };
        [first, copy, topic, change]
            .into_iter()
            .filter(|group| !group.is_empty())
            .collect()
    }

    /// The menu, to add to the host's stack with [`Self::positioning`].
    pub fn render<A: Action + Clone>(
        &self,
        host: PostMenuHost<A>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let wrap = host.wrap;
        let groups = self
            .items()
            .into_iter()
            .map(|group| {
                group
                    .into_iter()
                    .map(|(item, label)| {
                        let entry = MenuItem::new(label, wrap(PostAction::Choose(item)));
                        match item {
                            PostMenuItem::Delete => entry.danger().into(),
                            PostMenuItem::SaveAs => {
                                entry.with_shortcut(self.save_keys.clone()).into()
                            }
                            _ => entry.into(),
                        }
                    })
                    .collect()
            })
            .collect();
        let menu = render_menu(groups, &self.mouse_states, MENU_WIDTH, appearance);
        let wrap = host.wrap;
        let menu = Dismiss::new(menu)
            .on_dismiss(move |ctx, _| ctx.dispatch_typed_action(wrap(PostAction::CloseMenu)));
        // Opened by More: a click on More only closes it.
        match self.at {
            None => menu.with_anchor_position(host.more_position()).finish(),
            Some(_) => menu.finish(),
        }
    }

    /// Under (or over) the More button, its right edges aligned; or at the right-click
    /// point.
    pub fn positioning<A: Action + Clone>(
        &self,
        host: PostMenuHost<A>,
    ) -> warpui::elements::OffsetPositioning {
        use warpui::elements::{
            ChildAnchor, OffsetPositioning, PositionedElementAnchor, PositionedElementOffsetBounds,
        };
        let bounds = PositionedElementOffsetBounds::WindowByPosition;
        match (self.at, self.up) {
            (Some(at), up) => host.at_point(at, up),
            (None, false) => OffsetPositioning::offset_from_save_position_element(
                host.more_position(),
                vec2f(0., 4.),
                bounds,
                PositionedElementAnchor::BottomRight,
                ChildAnchor::TopRight,
            ),
            (None, true) => OffsetPositioning::offset_from_save_position_element(
                host.more_position(),
                vec2f(0., -4.),
                bounds,
                PositionedElementAnchor::TopRight,
                ChildAnchor::BottomRight,
            ),
        }
    }
}

/// An entry of the selected messages' menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMenuItem {
    Copy,
    CopyHtml,
    CopyMarkdown,
    SaveAs,
}

/// The open menu of the selected messages (ReportedIssues.md CHAT-004): only what copies and
/// saves them, at the right-click's point.
pub struct SelectionMenu {
    pub at: Vector2F,
    pub up: bool,
    /// The copy and the save shortcuts' keys, shown at Copy and at "Save as…".
    pub copy_keys: Option<String>,
    pub save_keys: Option<String>,
    mouse_states: Vec<MouseStateHandle>,
}

impl SelectionMenu {
    pub fn new(
        at: Vector2F,
        up: bool,
        copy_keys: Option<String>,
        save_keys: Option<String>,
    ) -> Self {
        Self {
            at,
            up,
            copy_keys,
            save_keys,
            mouse_states: Self::items()
                .iter()
                .map(|_| MouseStateHandle::default())
                .collect(),
        }
    }

    /// The entries with their labels.
    pub fn items() -> [(SelectionMenuItem, &'static str); 4] {
        [
            (SelectionMenuItem::Copy, "Copy"),
            (SelectionMenuItem::CopyHtml, "Copy as HTML"),
            (SelectionMenuItem::CopyMarkdown, "Copy as Markdown"),
            (SelectionMenuItem::SaveAs, "Save as…"),
        ]
    }

    /// The menu, to add to the host's stack with [`Self::positioning`].
    pub fn render<A: Action + Clone>(
        &self,
        host: PostMenuHost<A>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let wrap = host.wrap;
        let group = Self::items()
            .into_iter()
            .map(|(item, label)| {
                let keys = match item {
                    SelectionMenuItem::Copy => self.copy_keys.clone(),
                    SelectionMenuItem::SaveAs => self.save_keys.clone(),
                    _ => None,
                };
                MenuItem::new(label, wrap(PostAction::ChooseSelected(item)))
                    .with_shortcut(keys)
                    .into()
            })
            .collect();
        let menu = render_menu(vec![group], &self.mouse_states, MENU_WIDTH, appearance);
        Dismiss::new(menu)
            .on_dismiss(move |ctx, _| ctx.dispatch_typed_action(wrap(PostAction::CloseMenu)))
            .finish()
    }

    pub fn positioning<A: Action + Clone>(
        &self,
        host: PostMenuHost<A>,
    ) -> warpui::elements::OffsetPositioning {
        host.at_point(self.at, self.up)
    }
}

/// The toolbar's buttons' hover states; one set per view (one post is hovered at a time).
#[derive(Default)]
pub struct ToolbarStates {
    react: MouseStateHandle,
    reply: MouseStateHandle,
    more: MouseStateHandle,
    /// The quick reactions' buttons.
    quick: [MouseStateHandle; MAX_QUICK_REACTIONS],
}

/// At most this many quick reactions (the webapp's three, one in a narrow panel).
pub const MAX_QUICK_REACTIONS: usize = 3;

/// The keys of the shortcuts of a message's buttons as bound now (ReportedIssues.md UI-002,
/// CHAT-004), for the buttons' tooltips.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ButtonKeys {
    pub react: Option<String>,
    pub reply: Option<String>,
    pub more: Option<String>,
    /// The quick reactions', by their place in the toolbar.
    pub quick: [Option<String>; MAX_QUICK_REACTIONS],
}

/// What the toolbar of a post shows.
pub struct ToolbarState {
    /// The buttons' shortcuts' keys.
    pub keys: ButtonKeys,
    /// React (the emoji picker is on and I may react).
    pub react: bool,
    /// Reply (in a channel; a thread has its composer).
    pub reply: bool,
    pub menu_open: bool,
    pub picker_open: bool,
    /// Quick reactions (`one_click_reactions_enabled`, M9 step 3c): my recent emoji, by
    /// name, with their images; a click adds or removes mine.
    pub quick: Vec<(String, Box<dyn Element>)>,
}

/// Whether a post shows its toolbar and hover background: its own menu or emoji picker is
/// open, or it is hovered while no other post's is (ReportedIssues.md CHAT-003: every toolbar
/// saves its More and React buttons under one position, so another post's toolbar moved the
/// open menu or picker to its own buttons).
pub fn shows_actions(
    post: &PostId,
    hovered: bool,
    menu: Option<&PostId>,
    picker: Option<&PostId>,
) -> bool {
    if menu.is_none() && picker.is_none() {
        return hovered;
    }
    menu == Some(post) || picker == Some(post)
}

/// The toolbar of a post: icon buttons in a small card.
pub fn render_toolbar<A: Action + Clone>(
    host: PostMenuHost<A>,
    states: &Rc<ToolbarStates>,
    post: &PostId,
    toolbar: ToolbarState,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let color = theme.sub_text_color(theme.surface_1());
    let tooltip = |label: &str, keys: &Option<String>| {
        let tooltip = button_tooltip(appearance, label, keys.clone());
        move || tooltip
    };
    let keys = toolbar.keys;
    let mut row = Flex::row()
        .with_spacing(2.)
        .with_cross_axis_alignment(CrossAxisAlignment::Center);
    let hover = theme.surface_3();
    let quick = toolbar
        .quick
        .into_iter()
        .zip(&states.quick)
        .zip(&keys.quick);
    for (((name, image), state), quick_keys) in quick {
        let post = post.clone();
        let wrap = host.wrap;
        let tip = button_tooltip(
            appearance,
            &format!("React with :{name}:"),
            quick_keys.clone(),
        );
        let emoji = name;
        let button = tooltip_button(
            state.clone(),
            tip,
            ButtonTooltipPosition::Above,
            move |over| {
                let mut button = Container::new(image)
                    .with_uniform_padding(4.)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
                if over {
                    button = button.with_background(hover);
                }
                button.finish()
            },
        )
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(wrap(PostAction::ToggleReaction {
                post: post.clone(),
                emoji: emoji.clone(),
            }))
        })
        .with_cursor(Cursor::PointingHand)
        .finish();
        row.add_child(button);
    }
    if toolbar.react {
        let post = post.clone();
        let mut react = icon_button_with_color(
            appearance,
            Icon::FaceSmile,
            toolbar.picker_open,
            states.react.clone(),
            color,
        );
        // Not over the open picker.
        if !toolbar.picker_open {
            react = react.with_tooltip(tooltip("Add a reaction", &keys.react));
        }
        let react = react
            .build()
            .on_click(move |ctx, _, _| {
                let action = host.open_picker(ctx, post.clone(), PickerAnchor::Toolbar);
                ctx.dispatch_typed_action(action)
            })
            .with_cursor(Cursor::PointingHand)
            .finish();
        row.add_child(SavePosition::new(react, &host.react_position()).finish());
    }
    if toolbar.reply {
        let post = post.clone();
        let wrap = host.wrap;
        let reply =
            icon_button_with_color(appearance, Icon::Reply, false, states.reply.clone(), color)
                .with_tooltip(tooltip("Reply in the thread", &keys.reply))
                .build()
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(wrap(PostAction::Reply { post: post.clone() }))
                })
                .with_cursor(Cursor::PointingHand)
                .finish();
        row.add_child(reply);
    }
    let post = post.clone();
    let more = icon_button_with_color(
        appearance,
        Icon::DotsHorizontal,
        toolbar.menu_open,
        states.more.clone(),
        color,
    )
    .with_tooltip(tooltip("More actions", &keys.more))
    .build()
    .on_click(move |ctx, _, _| {
        let action = host.open_below_more(ctx, post.clone());
        ctx.dispatch_typed_action(action)
    })
    .with_cursor(Cursor::PointingHand)
    .finish();
    row.add_child(SavePosition::new(more, &host.more_position()).finish());
    Container::new(row.finish())
        .with_uniform_padding(2.)
        .with_background(theme.surface_1())
        .with_border(Border::all(1.).with_border_fill(theme.surface_3()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
        .finish()
}

#[cfg(test)]
#[path = "post_menu_tests.rs"]
mod tests;
