// SPDX-License-Identifier: AGPL-3.0-only

//! The message composer under a chat's timeline (MatterLite.md §13): `ml_editor::EditorView`,
//! multi-line, growing with its text up to a limit. Enter sends and Shift+Enter adds a line
//! (or the other way round with `send_on_ctrl_enter`); inside an open code block Enter adds a
//! line. The text is kept as a draft per chat (saved to the cache half a second after the last
//! edit and when the chat changes) and restored when the chat comes back; typing is announced
//! at most once per `TimeBetweenUserTypingUpdatesMilliseconds`. Archived chats show a notice
//! instead, read-only ones a disabled field.
//!
//! Files (§14.2): the paperclip button, files dropped on the chat and pasted images or files
//! are uploaded at once and shown as chips above the field with their progress; the post goes
//! once they are all up (a message may then be empty). A message too long to post can be sent
//! as a file instead.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ml_editor::markdown_format::MarkdownMode;
use ml_editor::{
    EditOrigin, EditorOptions, EditorView, EnterAction, EnterSettings, Event as EditorEvent,
    InteractionState, NavigationKey, PropagateAndNoOpNavigationKeys, TextOptions,
};
use ml_workspace::tooltips::{button_tooltip, shortcut_tooltip, tooltip_button};
use mm_model::{ChannelId, ChannelType, PostId};
use mm_sync::Command;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warp_core::ui::menu::{MenuItem, MenuRow, menu_states, render_menu};
use warpui::r#async::Timer;
use warpui::elements::{
    Border, ChildAnchor, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Dismiss,
    Flex, Hoverable, MouseStateHandle, OffsetPositioning, ParentAnchor, ParentElement,
    ParentOffsetBounds, Radius, Stack, Text, Wrap,
};
use warpui::geometry::vector::vec2f;
use warpui::platform::Cursor;
use warpui::ui_components::button::ButtonTooltipPosition;
use warpui::{
    AppContext, Element, Entity, FocusContext, SingletonEntity as _, View, ViewContext, ViewHandle,
};

use crate::attachments::{Attachments, Upload, pasted_image_name};
use crate::chats_view::{fade, icon};
use crate::composer::{
    self, EnterKey, EnterPrefs, OnEnter, TypingThrottle, length_error, max_post_size,
};
use crate::formatting_bar::{FormattingAction, FormattingBar, Place, TOGGLE_BAR};
use crate::schedule::{self, now_ms};
use crate::session::{Session, SessionEvent, UploadEvent};

/// The shortcuts of the composer's buttons, in the chat (`ChannelView`).
pub const NEW_TEXT_FILE: &str = "chat:new_text_file";
pub const ATTACH_FILES: &str = "chat:attach_files";
/// The schedule button's shortcut (ReportedIssues.md COMP-003), without keys as in the webapp.
pub const SCHEDULE_MESSAGE: &str = "chat:schedule_message";
/// The message editors' emoji picker key (ReportedIssues.md COMP-003).
pub const EMOJI_PICKER: &str = "chat:emoji_picker";

/// The composer grows with its text up to this height, then scrolls.
const MAX_EDITOR_HEIGHT: f32 = 240.;
/// The schedule menu: its width and the most rows it has (two fixed times, the recent one and
/// "Choose a custom time").
const SCHEDULE_MENU_WIDTH: f32 = 340.;
const SCHEDULE_ROWS: usize = 4;
/// Drafts are saved this long after the last edit.
const DRAFT_DELAY: Duration = Duration::from_millis(500);
/// Command suggestions are asked for this long after the last keystroke.
const COMMAND_DELAY: Duration = Duration::from_millis(150);
/// The command list shows at most this many lines (typing narrows it).
const MAX_COMMANDS: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposerEvent {
    /// A post was handed to the engine.
    Sent,
    /// Esc in the composer.
    Escape,
    /// `↑` in the empty composer: edit my last post (§13).
    EditLast,
    /// "New snippet": a new file to write and attach (§14.2).
    NewSnippet,
    /// A chip of an uploaded file was clicked: open it (to change it before sending).
    OpenAttachment(Box<mm_model::FileInfo>),
    /// Vim's `/`, `?`, `*` or `#`: search the chat (with the word under the cursor for `*`
    /// and `#`).
    Search(Option<String>),
    /// `/search …`: the Search tab with these words.
    SearchServer(String),
    /// `/leave` in a private channel, DM or GM (the server leaves open channels itself).
    Leave(ChannelId),
    /// `/logout`.
    Logout,
    /// The emoji button or its key: the chat opens its emoji picker for the message, at
    /// [`ComposerView::emoji_position`].
    PickEmoji,
    /// "See all" of the line about scheduled messages: the Activity tab's Scheduled list.
    SeeScheduled,
    /// "Choose a custom time" of the schedule menu: the root view's dialog for the message of
    /// this chat (with attachments or not), answered with [`ComposerView::schedule`].
    ChooseScheduleTime { channel: ChannelId, has_files: bool },
}

/// Why the chat takes no posts.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Blocked {
    Archived,
    ReadOnly,
}

pub struct ComposerView {
    editor: ViewHandle<EditorView>,
    channel: Option<ChannelId>,
    /// The thread replied to; empty for the channel's composer.
    root: PostId,
    blocked: Option<Blocked>,
    /// The text is too long to send.
    error: Option<String>,
    throttle: TypingThrottle,
    /// Bumped by every edit; a draft save only runs if no edit came after it.
    edits: u64,
    /// An edit since the draft was last saved.
    unsaved: bool,
    /// Files for the next post, per chat and thread.
    attachments: Attachments,
    /// Why files can't be attached or the post can't go yet.
    attach_error: Option<String>,
    /// Names this session's uploads.
    upload_prefix: String,
    attach_state: MouseStateHandle,
    /// The field's placeholder, which names it for screen readers too (M9 step 10c).
    label: String,
    snippet_state: MouseStateHandle,
    /// The send button (ReportedIssues.md COMP-003).
    send_state: MouseStateHandle,
    /// The emoji button.
    emoji: EmojiButton,
    /// The schedule button beside send (ReportedIssues.md COMP-003), its menu's rows, and
    /// whether the menu is open.
    schedule_state: MouseStateHandle,
    schedule_rows: Vec<MouseStateHandle>,
    schedule_open: bool,
    /// The chat and thread of a message the server was asked to schedule, until it answers.
    scheduling: Option<(ChannelId, PostId)>,
    /// "See all" of the line about scheduled messages.
    scheduled_link: MouseStateHandle,
    /// The formatting bar.
    formatting: FormattingBar,
    /// The text isn't blank, as last drawn: the send button redraws when it changes.
    has_text: bool,
    send_as_file_state: MouseStateHandle,
    /// The remove buttons of the chips, by client id.
    chip_states: HashMap<String, MouseStateHandle>,
    /// A slash command sent to the server, as sent and as typed, until it answers.
    running: Option<(String, String)>,
    /// A command the server didn't know: the same text sent again goes as a message.
    not_found: Option<String>,
    /// Why a slash command didn't run (shown on its own line until the text changes).
    command_error: Option<String>,
    /// The list under `/`: the server's suggestions for the command typed so far.
    commands: Vec<crate::slash::CommandItem>,
    /// The line Enter or Tab takes.
    command_selected: usize,
    /// What the list was (or is being) asked for; the same input isn't asked again.
    command_input: Option<String>,
    /// Bumped by every request; an answer only counts for the last one.
    command_seq: u64,
    command_states: Vec<MouseStateHandle>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposerAction {
    /// The paperclip: pick files to attach.
    Attach,
    /// A chip's ×.
    Remove(String),
    /// The message is too long: send it as a file.
    SendAsFile,
    NewSnippet,
    /// A chip was clicked.
    OpenChip(String),
    /// A line of the command list was clicked.
    TakeCommand(usize),
    /// The send button (ReportedIssues.md COMP-003): the message as it is, as Enter sends it.
    Send,
    /// A formatting bar button.
    Formatting(FormattingAction),
    /// The emoji button.
    PickEmoji,
    /// The schedule button: opens (or closes) its menu.
    ScheduleMenu(bool),
    /// A time of the schedule menu: the message is scheduled for it.
    ScheduleAt(i64),
    /// "Choose a custom time" of the schedule menu.
    ChooseScheduleTime,
    /// "See all" of the line about scheduled messages.
    SeeScheduled,
}

impl ComposerView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let mut options = editor_options(Appearance::as_ref(ctx));
        // Pasted images and files become attachments (`on_paste`).
        options.delegate_paste_handling = true;
        let editor = ctx.add_typed_action_view(|ctx| EditorView::new(options, ctx));
        ctx.subscribe_to_view(&editor, |me, _, event, ctx| me.on_editor_event(event, ctx));
        // A draft deleted elsewhere (the Activity tab) empties its composer.
        ctx.subscribe_to_model(&Session::handle(ctx), |me, _, event, ctx| match event {
            SessionEvent::DraftsChanged => me.on_drafts_changed(ctx),
            // the formatting bar's preference, and the scheduled messages its line counts
            SessionEvent::Changed(deltas)
                if deltas.iter().any(|delta| {
                    matches!(
                        delta,
                        mm_store::StoreDelta::PreferencesChanged
                            | mm_store::StoreDelta::ActivityChanged
                    )
                }) =>
            {
                ctx.notify()
            }
            SessionEvent::Scheduled {
                channel,
                root,
                result,
            } => me.on_scheduled(channel, root, result, ctx),
            SessionEvent::Upload(event) => me.on_upload(event, ctx),
            SessionEvent::CommandDone {
                channel,
                root,
                command,
                result,
            } => me.on_command_done(channel, root, command, result, ctx),
            SessionEvent::CommandSuggestions {
                channel,
                input,
                suggestions,
            } => me.on_command_suggestions(channel, input, suggestions, ctx),
            _ => {}
        });
        ctx.subscribe_to_model(&Appearance::handle(ctx), |me, _, _, ctx| {
            let appearance = Appearance::as_ref(ctx);
            let (font, size) = (appearance.ui_font_family(), appearance.ui_font_size() + 1.);
            me.editor.update(ctx, |editor, ctx| {
                editor.set_font_family(font, ctx);
                editor.set_font_size(size, ctx);
            });
            ctx.notify();
        });
        Self {
            editor,
            channel: None,
            root: PostId::default(),
            blocked: None,
            error: None,
            throttle: TypingThrottle::default(),
            edits: 0,
            unsaved: false,
            attachments: Attachments::default(),
            attach_error: None,
            upload_prefix: format!(
                "upload-{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |time| time.as_millis())
            ),
            attach_state: MouseStateHandle::default(),
            label: String::new(),
            snippet_state: MouseStateHandle::default(),
            send_state: MouseStateHandle::default(),
            emoji: EmojiButton::new(format!("ml_chat:composer:{}:emoji", ctx.view_id())),
            schedule_state: MouseStateHandle::default(),
            schedule_rows: menu_states(SCHEDULE_ROWS),
            schedule_open: false,
            scheduling: None,
            scheduled_link: MouseStateHandle::default(),
            formatting: FormattingBar::new(
                format!("ml_chat:composer:{}", ctx.view_id()),
                ctx.window_id(),
            ),
            has_text: false,
            send_as_file_state: MouseStateHandle::default(),
            chip_states: HashMap::new(),
            running: None,
            not_found: None,
            command_error: None,
            commands: Vec::new(),
            command_selected: 0,
            command_input: None,
            command_seq: 0,
            command_states: Vec::new(),
        }
    }

    /// A button from its shortcut (New text file, Attach files, Schedule message): as the
    /// button, when the composer shows it.
    pub fn press(&mut self, action: ComposerAction, ctx: &mut ViewContext<Self>) {
        let shown = match action {
            ComposerAction::ScheduleMenu(_) => self.can_schedule(ctx) && self.can_send(ctx),
            _ => self.can_attach(ctx),
        };
        if shown {
            warpui::TypedActionView::handle_action(self, &action, ctx);
        }
    }

    /// The saved position of the emoji button, where the chat opens the picker.
    pub fn emoji_position(&self) -> &str {
        &self.emoji.position
    }

    /// Puts an emoji picked for the message at the cursor (`PickerEmoji::in_message`).
    pub fn insert_emoji(&mut self, text: &str, ctx: &mut ViewContext<Self>) {
        self.editor
            .update(ctx, |editor, ctx| editor.insert_spaced(text, ctx));
    }

    /// Whether the emoji button shows: the chat takes posts and the server has the picker on
    /// (`EnableEmojiPicker`).
    fn can_pick_emoji(&self, app: &AppContext) -> bool {
        self.channel.is_some() && self.blocked.is_none() && emoji_picker_enabled(app)
    }

    /// Whether files can be attached here (the server allows them, the chat takes posts).
    fn can_attach(&self, app: &AppContext) -> bool {
        self.channel.is_some()
            && self.blocked.is_none()
            && Session::as_ref(app)
                .store()
                .and_then(|store| store.read().ok())
                .is_some_and(|store| store.config.get("EnableFileAttachments") != Some("false"))
    }

    /// Attaches files from disk (picked or dropped).
    pub fn add_paths(&mut self, paths: Vec<PathBuf>, ctx: &mut ViewContext<Self>) {
        let files: Vec<PathBuf> = paths.into_iter().filter(|path| path.is_file()).collect();
        if files.is_empty() {
            return;
        }
        for path in files {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "file".to_owned());
            let size = std::fs::metadata(&path).map_or(0, |meta| meta.len());
            if !self.add_upload(name, size, mm_sync::UploadSource::Path(path), ctx) {
                break;
            }
        }
    }

    /// The names of the files attached to the next message of a chat (`root` empty) or of a
    /// thread in it.
    pub fn attachment_names(&self, channel: &ChannelId, root: &PostId) -> Vec<String> {
        self.attachments
            .list(channel, root)
            .iter()
            .map(|attachment| attachment.name.clone())
            .collect()
    }

    /// Text typed in the chat while it had the keyboard (ReportedIssues.md COMP-002): the
    /// composer takes the keyboard and the text, at its cursor.
    pub fn take_text(&mut self, text: &str, ctx: &mut ViewContext<Self>) {
        ctx.focus(&self.editor);
        self.editor
            .update(ctx, |editor, ctx| editor.type_text(text, ctx));
    }

    /// The composer's text field, for keys the chat passes on to it.
    pub fn editor(&self) -> &ViewHandle<EditorView> {
        &self.editor
    }

    /// The thread this composer replies in; empty: the chat.
    pub fn root(&self) -> &PostId {
        &self.root
    }

    /// Attaches text as a file (a snippet).
    pub fn attach_text(&mut self, name: String, text: String, ctx: &mut ViewContext<Self>) {
        let bytes = text.into_bytes();
        let size = bytes.len() as u64;
        self.add_upload(name, size, mm_sync::UploadSource::Bytes(bytes), ctx);
    }

    /// An uploaded attachment was changed before sending: its new text replaces it.
    pub fn replace_attachment(
        &mut self,
        file: &mm_model::FileId,
        name: String,
        text: String,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(channel) = self.channel.clone() else {
            return;
        };
        let old = self
            .attachments
            .list(&channel, &self.root)
            .iter()
            .find(|attachment| matches!(&attachment.upload, Upload::Done(info) if info.id == *file))
            .map(|attachment| attachment.client_id.clone());
        if let Some(old) = old {
            self.attachments.remove(&old);
            self.chip_states.remove(&old);
        }
        self.attach_text(name, text, ctx);
    }

    /// Starts an upload for the next post; false when no more files fit.
    fn add_upload(
        &mut self,
        name: String,
        size: u64,
        source: mm_sync::UploadSource,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        let Some(channel) = self.channel.clone() else {
            return false;
        };
        if !self.can_attach(ctx) {
            self.attach_error = Some("Files can't be attached here.".to_owned());
            ctx.notify();
            return false;
        }
        if let Err(error) = self.attachments.check_room(&channel, &self.root, 1) {
            self.attach_error = Some(error);
            ctx.notify();
            return false;
        }
        self.attach_error = None;
        let max = Session::as_ref(ctx)
            .store()
            .and_then(|store| store.read().ok())
            .and_then(|store| store.config.int("MaxFileSize"))
            .filter(|max| *max > 0);
        let client_id = self.attachments.add(
            &channel,
            &self.root,
            &self.upload_prefix,
            name.clone(),
            size,
        );
        self.chip_states
            .insert(client_id.clone(), MouseStateHandle::default());
        match max {
            Some(max) if size as i64 > max => {
                self.attachments.update(
                    &client_id,
                    Upload::Failed(format!("Larger than {} MB", max >> 20)),
                );
            }
            _ => Session::as_ref(ctx).send(Command::UploadFile {
                channel,
                client_id,
                name,
                source,
            }),
        }
        ctx.notify();
        true
    }

    fn on_upload(&mut self, event: &UploadEvent, ctx: &mut ViewContext<Self>) {
        let (client_id, upload) = match event {
            UploadEvent::Progress {
                client_id,
                done,
                total,
            } => (
                client_id,
                Upload::Uploading {
                    done: *done,
                    total: *total,
                },
            ),
            UploadEvent::Done { client_id, info } => (client_id, Upload::Done(info.clone())),
            UploadEvent::Failed { client_id, error } => (client_id, Upload::Failed(error.clone())),
        };
        let done = matches!(upload, Upload::Done(_));
        if self.attachments.update(client_id, upload) {
            if done && let Some(target) = self.attachments.target_of(client_id) {
                self.save_files(target, ctx);
            }
            ctx.notify();
        }
    }

    /// Ctrl+V: images and copied files become attachments; text goes into the field.
    fn on_paste(&mut self, ctx: &mut ViewContext<Self>) {
        let content = ctx.clipboard().read();
        if self.can_attach(ctx) {
            if let Some(images) = content.images.as_ref().filter(|images| !images.is_empty()) {
                for (n, image) in images.iter().enumerate() {
                    let name =
                        pasted_image_name(image.filename.as_deref(), &image.mime_type, n + 1);
                    let source = mm_sync::UploadSource::Bytes(image.data.clone());
                    if !self.add_upload(name, image.data.len() as u64, source, ctx) {
                        break;
                    }
                }
                return;
            }
            let paths: Vec<PathBuf> = content.paths.iter().flatten().map(PathBuf::from).collect();
            if !paths.is_empty() && paths.iter().all(|path| path.is_file()) {
                self.add_paths(paths, ctx);
                return;
            }
        }
        let text = self.editor.as_ref(ctx).clipboard_text_content(content);
        if !text.is_empty() {
            self.editor
                .update(ctx, |editor, ctx| editor.user_insert(&text, ctx));
        }
    }

    fn pick_files(&mut self, ctx: &mut ViewContext<Self>) {
        let config =
            warpui::platform::file_picker::FilePickerConfiguration::new().allow_multi_select();
        ctx.open_file_picker(
            |result, ctx| {
                let Ok(paths) = result else {
                    return;
                };
                let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
                if let Some(me) = ctx.handle().upgrade(ctx) {
                    me.update(ctx, |me, ctx| me.add_paths(paths, ctx));
                }
            },
            config,
        );
    }

    /// The text in the field goes as a file (too long for a message).
    fn send_as_file(&mut self, ctx: &mut ViewContext<Self>) {
        let text = self.editor.as_ref(ctx).buffer_text(ctx);
        if text.trim().is_empty() {
            return;
        }
        let bytes = text.into_bytes();
        let size = bytes.len() as u64;
        if self.add_upload(
            "message.txt".to_owned(),
            size,
            mm_sync::UploadSource::Bytes(bytes),
            ctx,
        ) {
            self.editor.update(ctx, |editor, ctx| {
                editor.clear_buffer_and_reset_undo_stack(ctx)
            });
            self.sync_up_key(ctx);
            self.error = None;
            self.unsaved = true;
            self.save_draft(ctx);
            ctx.notify();
        }
    }

    /// A draft changed: deleted from the Drafts list, sent or edited in another app (synced
    /// drafts). The composer shows it unless it has an edit not saved yet, which is newer.
    fn on_drafts_changed(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(channel) = self.channel.clone() else {
            return;
        };
        if self.unsaved {
            return;
        }
        let (text, files) = {
            let session = Session::as_ref(ctx);
            let Some(active) = session.active() else {
                return;
            };
            (
                active
                    .draft(&channel, &self.root)
                    .unwrap_or_default()
                    .to_owned(),
                active.draft_files(&channel, &self.root).to_vec(),
            )
        };
        let shown = self.editor.as_ref(ctx).buffer_text(ctx);
        let shown = if shown.trim().is_empty() { "" } else { &shown };
        let mut changed = false;
        if shown != text {
            self.editor.update(ctx, |editor, ctx| {
                if text.is_empty() {
                    editor.clear_buffer_and_reset_undo_stack(ctx)
                } else {
                    editor.system_reset_buffer_text(&text, ctx);
                    editor.move_to_buffer_end(ctx);
                }
            });
            self.sync_up_key(ctx);
            self.error = None;
            changed = true;
        }
        // The files too, unless some are still uploading here.
        let uploading = self
            .attachments
            .list(&channel, &self.root)
            .iter()
            .any(|attachment| !matches!(attachment.upload, Upload::Done(_)));
        if !uploading && self.attachments.uploaded(&channel, &self.root) != files {
            for attachment in self.attachments.list(&channel, &self.root) {
                self.chip_states.remove(&attachment.client_id);
            }
            self.attachments.clear(&channel, &self.root);
            self.restore_files(&channel, &files);
            changed = true;
        }
        if changed {
            ctx.notify();
        }
    }

    /// Shows a draft's files as attachments (none when the composer has some for it).
    fn restore_files(&mut self, channel: &ChannelId, files: &[mm_model::FileInfo]) {
        self.attachments
            .restore(channel, &self.root, &self.upload_prefix, files);
        for attachment in self.attachments.list(channel, &self.root) {
            self.chip_states
                .entry(attachment.client_id.clone())
                .or_default();
        }
    }

    /// The files of a chat's or thread's next message changed: saved with its draft.
    fn save_files(&mut self, target: (ChannelId, PostId), ctx: &mut ViewContext<Self>) {
        if self.channel.as_ref() == Some(&target.0) && self.root == target.1 {
            self.unsaved = true;
            self.save_draft(ctx);
            return;
        }
        let files = self.attachments.uploaded(&target.0, &target.1);
        Session::handle(ctx).update(ctx, |session, ctx| {
            let text = session
                .active()
                .and_then(|active| active.draft(&target.0, &target.1))
                .unwrap_or_default()
                .to_owned();
            session.set_draft(&target.0, &target.1, text, files, ctx)
        });
    }

    /// Shows the composer of a chat (`root` empty) or of a thread in it: its draft, its
    /// placeholder, and whether it takes posts.
    pub fn set_target(
        &mut self,
        channel: Option<ChannelId>,
        root: PostId,
        ctx: &mut ViewContext<Self>,
    ) {
        if channel == self.channel && root == self.root {
            self.update_state(ctx);
            return;
        }
        self.save_draft(ctx);
        self.channel = channel;
        self.root = root;
        self.throttle.reset();
        self.error = None;
        self.running = None;
        self.not_found = None;
        self.command_error = None;
        self.schedule_open = false;
        self.close_commands();
        let draft = self
            .channel
            .as_ref()
            .and_then(|channel| {
                Session::as_ref(ctx)
                    .active()?
                    .draft(channel, &self.root)
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        self.editor.update(ctx, |editor, ctx| {
            editor.system_reset_buffer_text(&draft, ctx);
            editor.move_to_buffer_end(ctx);
        });
        if let Some(channel) = self.channel.clone() {
            let files = Session::as_ref(ctx)
                .active()
                .map(|active| active.draft_files(&channel, &self.root).to_vec())
                .unwrap_or_default();
            self.restore_files(&channel, &files);
        }
        self.sync_up_key(ctx);
        self.update_state(ctx);
    }

    /// Placeholder, Enter keys and whether the chat takes posts, from the store (also after
    /// it changed: archived, permissions, preferences).
    pub fn update_state(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(channel) = self.channel.clone() else {
            return;
        };
        let Some(store) = Session::as_ref(ctx).store().cloned() else {
            return;
        };
        let Ok(store) = store.read() else {
            return;
        };
        let name = store
            .channel_name(&channel)
            .unwrap_or_else(|| channel.to_string());
        let archived = store
            .channels
            .get(&channel)
            .is_some_and(|channel| channel.delete_at != 0);
        let blocked = if archived {
            Some(Blocked::Archived)
        } else if !store.has_channel_permission(&channel, "create_post") {
            Some(Blocked::ReadOnly)
        } else {
            None
        };
        drop(store);
        let placeholder = match blocked {
            Some(Blocked::ReadOnly) => {
                "This channel is read-only. Only members with permission can post here.".to_owned()
            }
            _ if !self.root.is_empty() => "Reply to thread".to_owned(),
            _ => format!("Write to {name}"),
        };
        let state = if blocked.is_some() {
            InteractionState::Disabled
        } else {
            InteractionState::Editable
        };
        self.label = placeholder.clone();
        self.editor.update(ctx, |editor, ctx| {
            editor.set_placeholder_text(placeholder, ctx);
            if editor.interaction_state(ctx) != state {
                editor.set_interaction_state(state, ctx);
            }
        });
        if blocked != self.blocked {
            self.blocked = blocked;
            ctx.notify();
        }
    }

    fn on_editor_event(&mut self, event: &EditorEvent, ctx: &mut ViewContext<Self>) {
        // While the command list is open, the arrows and Tab move in it and Esc closes it.
        if !self.commands.is_empty() {
            match event {
                EditorEvent::Navigate(NavigationKey::Down) => {
                    self.command_selected = (self.command_selected + 1) % self.commands.len();
                    ctx.notify();
                    return;
                }
                EditorEvent::Navigate(NavigationKey::Up) => {
                    let count = self.commands.len();
                    self.command_selected = (self.command_selected + count - 1) % count;
                    ctx.notify();
                    return;
                }
                EditorEvent::Navigate(NavigationKey::Tab) => {
                    self.take_command(self.command_selected, ctx);
                    return;
                }
                EditorEvent::Escape => {
                    // Closed until the text changes (the input stays as asked).
                    self.commands.clear();
                    self.sync_up_key(ctx);
                    ctx.notify();
                    return;
                }
                _ => {}
            }
        }
        match event {
            EditorEvent::Edited(origin) => self.on_edited(*origin, ctx),
            EditorEvent::Enter => self.on_enter(EnterKey::Plain, ctx),
            EditorEvent::CtrlEnter | EditorEvent::CmdEnter => {
                self.on_enter(EnterKey::CtrlOrCmd, ctx)
            }
            // Esc closes the schedule menu first
            EditorEvent::Escape if self.schedule_open => {
                self.schedule_open = false;
                ctx.notify();
            }
            EditorEvent::Escape => ctx.emit(ComposerEvent::Escape),
            EditorEvent::Paste => self.on_paste(ctx),
            EditorEvent::Search { term, .. } => ctx.emit(ComposerEvent::Search(term.clone())),
            EditorEvent::VimStatusUpdate => ctx.notify(),
            EditorEvent::ToggleFormattingBar => {
                self.on_formatting(FormattingAction::ToggleBar, ctx)
            }
            EditorEvent::ShowEmojiPicker if self.can_pick_emoji(ctx) => {
                ctx.emit(ComposerEvent::PickEmoji)
            }
            EditorEvent::Navigate(NavigationKey::Up)
                if self.blocked.is_none() && self.editor.as_ref(ctx).is_empty(ctx) =>
            {
                ctx.emit(ComposerEvent::EditLast)
            }
            _ => {}
        }
    }

    /// `↑` leaves the editor only while it is empty (then it edits my last post); with
    /// text it moves the cursor.
    fn sync_up_key(&self, ctx: &mut ViewContext<Self>) {
        let mode = if !self.commands.is_empty() {
            // The command list takes ↑, ↓ and Tab.
            PropagateAndNoOpNavigationKeys::Always
        } else if self.editor.as_ref(ctx).is_empty(ctx) {
            PropagateAndNoOpNavigationKeys::AtBoundary
        } else {
            PropagateAndNoOpNavigationKeys::Never
        };
        self.editor.update(ctx, |editor, _| {
            editor.set_propagate_vertical_navigation_keys(mode)
        });
    }

    fn on_edited(&mut self, origin: EditOrigin, ctx: &mut ViewContext<Self>) {
        self.sync_up_key(ctx);
        // the send button turns on and off with the text, whoever edited it
        let has_text = !self.editor.as_ref(ctx).buffer_text(ctx).trim().is_empty();
        if has_text != self.has_text {
            self.has_text = has_text;
            ctx.notify();
        }
        if !origin.is_user() {
            return;
        }
        self.update_commands(ctx);
        let Some(channel) = self.channel.clone() else {
            return;
        };
        let text = self.editor.as_ref(ctx).buffer_text(ctx);
        let (max, typing, interval) = match Session::as_ref(ctx)
            .store()
            .and_then(|store| store.read().ok())
        {
            Some(store) => (
                max_post_size(&store),
                composer::typing_enabled(&store, &channel),
                composer::typing_interval(&store),
            ),
            None => return,
        };
        let error = length_error(&text, max);
        if error != self.error || self.command_error.is_some() {
            self.error = error;
            self.command_error = None;
            ctx.notify();
        }
        if typing && !text.is_empty() && self.throttle.due(Instant::now(), interval) {
            Session::as_ref(ctx).send(Command::Typing {
                channel,
                root: self.root.clone(),
            });
        }
        // The draft is saved once the edits pause.
        self.unsaved = true;
        self.edits += 1;
        let edits = self.edits;
        let _ = ctx.spawn(
            async { Timer::after(DRAFT_DELAY).await },
            move |me, _, ctx| {
                if me.edits == edits {
                    me.save_draft(ctx);
                }
            },
        );
    }

    fn save_draft(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.unsaved {
            return;
        }
        self.unsaved = false;
        let Some(channel) = self.channel.clone() else {
            return;
        };
        let mut text = self.editor.as_ref(ctx).buffer_text(ctx);
        // Whitespace alone is no draft (as in the webapp).
        if text.trim().is_empty() {
            text.clear();
        }
        let root = self.root.clone();
        let files = self.attachments.uploaded(&channel, &root);
        Session::handle(ctx).update(ctx, |session, ctx| {
            session.set_draft(&channel, &root, text, files, ctx)
        });
    }

    fn on_enter(&mut self, key: EnterKey, ctx: &mut ViewContext<Self>) {
        let Some(channel) = self.channel.clone() else {
            return;
        };
        if self.blocked.is_some() {
            return;
        }
        // Enter takes the command list's line; Ctrl/Cmd+Enter runs what was typed.
        if !self.commands.is_empty() {
            let execute = key == EnterKey::CtrlOrCmd
                || self
                    .commands
                    .get(self.command_selected)
                    .is_some_and(|item| item.execute);
            if !execute {
                self.take_command(self.command_selected, ctx);
                return;
            }
            self.close_commands();
            self.sync_up_key(ctx);
        }
        let editor = self.editor.as_ref(ctx);
        let text = editor.buffer_text(ctx);
        let caret = editor.start_byte_index_of_first_selection(ctx).as_usize();
        let Some(store) = Session::as_ref(ctx).store().cloned() else {
            return;
        };
        let (prefs, max) = match store.read() {
            Ok(store) => (EnterPrefs::of(&store), max_post_size(&store)),
            Err(_) => return,
        };
        let message = match composer::on_enter(&text, caret, key, prefs) {
            OnEnter::NewLine => {
                self.editor
                    .update(ctx, |editor, ctx| editor.user_insert("\n", ctx));
                return;
            }
            OnEnter::Send(message) => message,
        };
        self.send_message(channel, message, max, ctx);
    }

    /// The send button: the message as typed, a command too, whatever Enter would do with it
    /// (a new line in a code block, the command list's line).
    fn send_now(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(channel) = self.channel.clone() else {
            return;
        };
        if self.blocked.is_some() {
            return;
        }
        if !self.commands.is_empty() {
            self.close_commands();
            self.sync_up_key(ctx);
        }
        let text = self.editor.as_ref(ctx).buffer_text(ctx);
        let Some(max) = Session::as_ref(ctx)
            .store()
            .and_then(|store| store.read().ok().map(|store| max_post_size(&store)))
        else {
            return;
        };
        self.send_message(channel, text, max, ctx);
    }

    /// Where the formatting bar is, for its preference.
    fn place(&self) -> Place {
        if self.root.is_empty() {
            Place::Channel
        } else {
            Place::ThreadComposer
        }
    }

    fn on_formatting(&mut self, action: FormattingAction, ctx: &mut ViewContext<Self>) {
        match action {
            FormattingAction::Format(mode) => {
                self.formatting.menu_open = false;
                self.editor
                    .update(ctx, |editor, ctx| editor.format_markdown(mode, ctx));
                ctx.focus(&self.editor);
            }
            FormattingAction::ToggleBar => FormattingBar::toggle(self.place(), ctx),
            FormattingAction::OpenMore => self.formatting.menu_open = true,
            FormattingAction::CloseMore => self.formatting.menu_open = false,
        }
        ctx.notify();
    }

    /// The send button: the accent's fill while there is something to send, faded otherwise, and
    /// a tooltip with the keys that send (Enter, or Ctrl/Cmd+Enter with that preference).
    fn render_send_button(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let enabled = self.can_send(app);
        let send_on_ctrl = Session::as_ref(app)
            .store()
            .and_then(|store| store.read().ok().map(|store| EnterPrefs::of(&store)))
            .is_some_and(|prefs| prefs.send_on_ctrl_enter);
        let keys = if send_on_ctrl {
            "cmdorctrl-enter"
        } else {
            "enter"
        };
        let keys = warpui::keymap::Keystroke::parse(keys).ok().map(|keys| {
            ml_workspace::keybindings::keystroke_label(&keys, cfg!(target_os = "macos"))
        });
        let tip = button_tooltip(appearance, "Send now", keys);
        let accent = theme.accent().into_solid();
        let on_accent = theme.main_text_color(theme.accent()).into_solid();
        let fill = move |over: bool| match (enabled, over) {
            (true, true) => fade(accent, 0.85),
            (true, false) => accent,
            (false, _) => fade(accent, 0.3),
        };
        // with scheduling it is the left half of a split button, as the webapp's
        let split = self.can_schedule(app);
        let corners = |left: bool| match (split, left) {
            (false, _) => CornerRadius::with_all(Radius::Pixels(4.)),
            (true, true) => CornerRadius::with_left(Radius::Pixels(4.)),
            (true, false) => CornerRadius::with_right(Radius::Pixels(4.)),
        };
        let mut send = tooltip_button(
            self.send_state.clone(),
            tip,
            ButtonTooltipPosition::AboveRight,
            move |over| {
                Container::new(icon(Icon::Send, on_accent, 16.))
                    .with_horizontal_padding(8.)
                    .with_vertical_padding(5.)
                    .with_background_color(fill(over))
                    .with_corner_radius(corners(true))
                    .finish()
            },
        );
        if enabled {
            send = send
                .with_cursor(Cursor::PointingHand)
                .on_click(|ctx, _, _| ctx.dispatch_typed_action(ComposerAction::Send));
        }
        if !split {
            return send.finish();
        }
        let open = self.schedule_open;
        let mut more = tooltip_button(
            self.schedule_state.clone(),
            shortcut_tooltip(app, "Schedule message", SCHEDULE_MESSAGE),
            ButtonTooltipPosition::AboveRight,
            move |over| {
                Container::new(icon(Icon::ChevronDown, on_accent, 16.))
                    .with_horizontal_padding(3.)
                    .with_vertical_padding(5.)
                    .with_background_color(fill(over || open))
                    .with_corner_radius(corners(false))
                    .finish()
            },
        );
        if enabled {
            more = more
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(ComposerAction::ScheduleMenu(!open))
                });
        }
        let mut more = Stack::new().with_child(more.finish());
        if let Some(menu) = self
            .schedule_open
            .then(|| self.render_schedule_menu(app))
            .flatten()
        {
            // over the button, right edges aligned; a click on the button only closes it
            let menu = Dismiss::new(menu)
                .on_dismiss(|ctx, _| ctx.dispatch_typed_action(ComposerAction::ScheduleMenu(false)))
                .with_anchor(self.schedule_state.clone())
                .finish();
            more.add_positioned_overlay_child(
                menu,
                OffsetPositioning::offset_from_parent(
                    vec2f(0., -4.),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopRight,
                    ChildAnchor::BottomRight,
                ),
            );
        }
        Flex::row()
            .with_spacing(1.)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(send.finish())
            .with_child(more.finish())
            .finish()
    }

    /// Whether the send button can send: a message or attachments, all uploaded, in a chat that
    /// takes messages.
    fn can_send(&self, app: &AppContext) -> bool {
        let Some(channel) = &self.channel else {
            return false;
        };
        if self.blocked.is_some() {
            return false;
        }
        let typed = !self.editor.as_ref(app).buffer_text(app).trim().is_empty();
        match self.attachments.ready(channel, &self.root) {
            Ok(files) => typed || !files.is_empty(),
            Err(_) => false,
        }
    }

    /// Sends `message` (a command, or a post with the ready attachments), up to `max`
    /// characters.
    fn send_message(
        &mut self,
        channel: ChannelId,
        message: String,
        max: usize,
        ctx: &mut ViewContext<Self>,
    ) {
        let message = message.trim_end().to_owned();
        if self.run_command(&channel, &message, ctx) {
            return;
        }
        let files = match self.attachments.ready(&channel, &self.root) {
            Ok(files) => files,
            Err(reason) => {
                self.attach_error = Some(reason.message().to_owned());
                ctx.notify();
                return;
            }
        };
        if message.trim().is_empty() && files.is_empty() {
            return;
        }
        if let Some(error) = length_error(&message, max) {
            self.error = Some(error);
            ctx.notify();
            return;
        }
        Session::as_ref(ctx).send(Command::SendPost {
            channel: channel.clone(),
            root: self.root.clone(),
            message,
            files,
        });
        self.attachments.clear(&channel, &self.root);
        self.attach_error = None;
        self.clear_after_send(&channel, ctx);
    }

    /// A message starting with `/` (`executeCommand`): commands the client handles, or the
    /// server's. False when it isn't a command, or is one the server didn't know and is sent
    /// again (it then goes as a message).
    fn run_command(
        &mut self,
        channel: &ChannelId,
        message: &str,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        if self.not_found.as_deref() == Some(message) {
            self.not_found = None;
            return false;
        }
        let command = match crate::slash::classify(message) {
            crate::slash::Slash::NotCommand => return false,
            crate::slash::Slash::Server(command) => command,
            crate::slash::Slash::Search(terms) => {
                ctx.emit(ComposerEvent::SearchServer(terms));
                self.clear_after_send(channel, ctx);
                return true;
            }
            crate::slash::Slash::Leave if !self.root.is_empty() => {
                self.command_error = Some(
                    "/leave is not supported in reply threads. Use it in the chat instead."
                        .to_owned(),
                );
                ctx.notify();
                return true;
            }
            crate::slash::Slash::Leave => {
                let open = Session::as_ref(ctx)
                    .store()
                    .and_then(|store| store.read().ok())
                    .and_then(|store| {
                        Some(store.channels.get(channel)?.channel_type == ChannelType::Open)
                    })
                    .unwrap_or(false);
                if open {
                    // The server leaves open channels (and says why it can't).
                    "/leave ".to_owned()
                } else {
                    ctx.emit(ComposerEvent::Leave(channel.clone()));
                    self.clear_after_send(channel, ctx);
                    return true;
                }
            }
            crate::slash::Slash::Logout => {
                ctx.emit(ComposerEvent::Logout);
                self.clear_after_send(channel, ctx);
                return true;
            }
            crate::slash::Slash::Unavailable(why) => {
                self.command_error = Some(why.to_owned());
                ctx.notify();
                return true;
            }
        };
        if self.running.is_some() {
            return true;
        }
        Session::as_ref(ctx).send(Command::ExecuteCommand {
            channel: channel.clone(),
            root: self.root.clone(),
            command: command.clone(),
        });
        self.running = Some((command, message.to_owned()));
        true
    }

    /// The server answered a command sent from here: done (the text goes), or its error
    /// (the text stays; an unknown command is sent as a message on the next Enter).
    fn on_command_done(
        &mut self,
        channel: &ChannelId,
        root: &PostId,
        command: &str,
        result: &Result<mm_model::CommandResponse, mm_sync::CommandError>,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.channel.as_ref() != Some(channel) || self.root != *root {
            return;
        }
        let Some((_, typed)) = self.running.take_if(|(sent, _)| sent == command) else {
            return;
        };
        match result {
            Ok(_) => self.clear_after_send(channel, ctx),
            Err(error) if error.not_found => {
                self.command_error = Some(format!(
                    "{} Press Enter again to send it as a message.",
                    error.message
                ));
                self.not_found = Some(typed);
                ctx.notify();
            }
            Err(error) => {
                self.command_error = Some(error.message.clone());
                ctx.notify();
            }
        }
    }

    /// Asks the server what to suggest when the text before the cursor is a command (a
    /// moment after typing stops), or closes the list when it isn't one.
    fn update_commands(&mut self, ctx: &mut ViewContext<Self>) {
        let editor = self.editor.as_ref(ctx);
        let text = editor.buffer_text(ctx);
        let caret = editor.start_byte_index_of_first_selection(ctx).as_usize();
        let input = text.get(..caret).and_then(crate::slash::command_input);
        let Some(input) = input else {
            if self.command_input.is_some() || !self.commands.is_empty() {
                self.close_commands();
                self.sync_up_key(ctx);
                ctx.notify();
            }
            return;
        };
        if self.command_input.as_deref() == Some(input.as_str()) {
            return;
        }
        let Some(channel) = self.channel.clone() else {
            return;
        };
        self.command_input = Some(input.clone());
        self.command_seq += 1;
        let seq = self.command_seq;
        let root = self.root.clone();
        let _ = ctx.spawn(
            async { Timer::after(COMMAND_DELAY).await },
            move |me, _, ctx| {
                if me.command_seq == seq {
                    Session::as_ref(ctx).send(Command::CommandSuggestions {
                        channel,
                        root,
                        input,
                    });
                }
            },
        );
    }

    fn on_command_suggestions(
        &mut self,
        channel: &ChannelId,
        input: &str,
        suggestions: &[mm_model::AutocompleteSuggestion],
        ctx: &mut ViewContext<Self>,
    ) {
        if self.channel.as_ref() != Some(channel) || self.command_input.as_deref() != Some(input) {
            return;
        }
        self.commands = crate::slash::command_items(input, suggestions);
        self.commands.truncate(MAX_COMMANDS);
        self.command_selected = 0;
        self.command_states
            .resize_with(self.commands.len(), MouseStateHandle::default);
        self.sync_up_key(ctx);
        ctx.notify();
    }

    /// Completes the command with a line of the list, then asks for the next suggestions
    /// (the arguments, or "Execute current command").
    fn take_command(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let Some(item) = self.commands.get(index).cloned() else {
            return;
        };
        if item.execute {
            self.close_commands();
            self.sync_up_key(ctx);
            self.on_enter(EnterKey::CtrlOrCmd, ctx);
            return;
        }
        let editor = self.editor.as_ref(ctx);
        let text = editor.buffer_text(ctx);
        let caret = editor.start_byte_index_of_first_selection(ctx).as_usize();
        let completed = crate::slash::accept_item(&text, caret, &item);
        self.editor.update(ctx, |editor, ctx| {
            editor.set_buffer_text(&completed, ctx);
            editor.move_to_buffer_end(ctx);
        });
        self.close_commands();
        self.unsaved = true;
        self.update_commands(ctx);
        self.sync_up_key(ctx);
        ctx.notify();
    }

    fn close_commands(&mut self) {
        self.commands.clear();
        self.command_input = None;
        self.command_seq += 1;
    }

    /// The command list above the field: the command, its hint and what it does.
    fn render_commands(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        if self.commands.is_empty() {
            return None;
        }
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let (font, size) = (appearance.ui_font_family(), appearance.ui_font_size());
        let text = theme.main_text_color(theme.background()).into_solid();
        let muted = theme.sub_text_color(theme.background()).into_solid();
        let accent = theme.accent().into_solid();
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (index, item) in self.commands.iter().enumerate() {
            let selected = index == self.command_selected;
            let mut row = Flex::row()
                .with_spacing(8.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    Text::new_inline(item.label.clone(), font, size)
                        .with_color(text)
                        .with_style(
                            warpui::fonts::Properties::default()
                                .weight(warpui::fonts::Weight::Bold),
                        )
                        .finish(),
                );
            if !item.hint.is_empty() {
                row.add_child(
                    Text::new_inline(item.hint.clone(), font, size - 1.)
                        .with_color(muted)
                        .finish(),
                );
            }
            if !item.description.is_empty() {
                row.add_child(
                    warpui::elements::Shrinkable::new(
                        1.,
                        Text::new_inline(item.description.clone(), font, size - 1.)
                            .with_color(muted)
                            .with_clip(warpui::text_layout::ClipConfig::ellipsis())
                            .finish(),
                    )
                    .finish(),
                );
            }
            let row = row.finish();
            let state = self.command_states.get(index).cloned().unwrap_or_default();
            column.add_child(
                Hoverable::new(state, move |hover| {
                    let mut container = Container::new(row)
                        .with_horizontal_padding(10.)
                        .with_vertical_padding(4.);
                    if selected {
                        container = container.with_background_color(fade(accent, 0.16));
                    } else if hover.is_hovered() {
                        container = container.with_background_color(fade(text, 0.06));
                    }
                    container.finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(ComposerAction::TakeCommand(index))
                })
                .finish(),
            );
        }
        Some(
            Container::new(column.finish())
                .with_vertical_padding(4.)
                .with_background_color(theme.background().into_solid())
                .with_border(Border::all(1.).with_border_color(fade(text, 0.2)))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
                .finish(),
        )
    }

    /// The field empties after a post or a command: the draft, the typing throttle and the
    /// errors go too.
    fn clear_after_send(&mut self, channel: &ChannelId, ctx: &mut ViewContext<Self>) {
        self.clear_field(channel, ctx);
        ctx.emit(ComposerEvent::Sent);
    }

    /// The field empties with its draft, typing throttle and errors.
    fn clear_field(&mut self, channel: &ChannelId, ctx: &mut ViewContext<Self>) {
        self.editor.update(ctx, |editor, ctx| {
            editor.clear_buffer_and_reset_undo_stack(ctx)
        });
        self.sync_up_key(ctx);
        self.unsaved = false;
        self.edits += 1;
        let root = self.root.clone();
        Session::handle(ctx).update(ctx, |session, ctx| {
            session.set_draft(channel, &root, String::new(), Vec::new(), ctx)
        });
        self.throttle.reset();
        self.error = None;
        self.command_error = None;
        ctx.notify();
    }

    /// Whether the schedule button shows: the chat takes posts and the server schedules them
    /// (`isScheduledPostsEnabled`).
    fn can_schedule(&self, app: &AppContext) -> bool {
        self.channel.is_some()
            && self.blocked.is_none()
            && Session::as_ref(app)
                .store()
                .and_then(|store| store.read().ok())
                .is_some_and(|store| store.scheduled_posts_enabled())
    }

    /// Schedules the message as typed for `at` (a time of the schedule menu or of the custom
    /// time dialog), with the ready attachments, weekly in the zone `weekly_in`.
    /// Its text isn't run as a command, as in the webapp, and stays until the server has the
    /// message ([`Self::on_scheduled`]).
    pub fn schedule(&mut self, at: i64, weekly_in: Option<String>, ctx: &mut ViewContext<Self>) {
        self.schedule_open = false;
        ctx.notify();
        let Some(channel) = self.channel.clone() else {
            return;
        };
        if self.blocked.is_some() || self.scheduling.is_some() {
            return;
        }
        let message = self
            .editor
            .as_ref(ctx)
            .buffer_text(ctx)
            .trim_end()
            .to_owned();
        let files = match self.attachments.ready(&channel, &self.root) {
            Ok(files) => files,
            Err(reason) => {
                self.attach_error = Some(reason.message().to_owned());
                return;
            }
        };
        if message.trim().is_empty() && files.is_empty() {
            return;
        }
        let max = Session::as_ref(ctx)
            .store()
            .and_then(|store| store.read().ok().map(|store| max_post_size(&store)));
        if let Some(error) = max.and_then(|max| length_error(&message, max)) {
            self.error = Some(error);
            return;
        }
        Session::as_ref(ctx).send(Command::SchedulePost {
            channel: channel.clone(),
            root: self.root.clone(),
            message,
            files: files.into_iter().map(|file| file.id).collect(),
            scheduled_at: at,
            weekly_in,
        });
        self.scheduling = Some((channel, self.root.clone()));
        self.command_error = None;
    }

    /// The server's answer about a message scheduled from here: saved (the field empties, or
    /// the draft of the chat it was written in, when another one shows now), or why not (the
    /// text stays).
    fn on_scheduled(
        &mut self,
        channel: &ChannelId,
        root: &PostId,
        result: &Result<i64, String>,
        ctx: &mut ViewContext<Self>,
    ) {
        if self
            .scheduling
            .take_if(|(asked, thread)| asked == channel && thread == root)
            .is_none()
        {
            return;
        }
        let here = self.channel.as_ref() == Some(channel) && self.root == *root;
        match result {
            Ok(_) => {
                self.attachments.clear(channel, root);
                self.attach_error = None;
                if here {
                    self.clear_field(channel, ctx);
                } else {
                    Session::handle(ctx).update(ctx, |session, ctx| {
                        session.set_draft(channel, root, String::new(), Vec::new(), ctx)
                    });
                }
            }
            Err(error) if here => {
                self.command_error = Some(format!("The message wasn't scheduled: {error}"));
            }
            Err(error) => log::warn!("scheduling a message in {channel}: {error}"),
        }
        ctx.notify();
    }

    /// The schedule menu's rows (ReportedIssues.md COMP-003, the webapp's `SendPostOptions`):
    /// the fixed times for today, each with the teammate's time in a DM, the recently used
    /// custom time, and "Choose a custom time".
    fn render_schedule_menu(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let muted = theme.sub_text_color(theme.surface_1()).into_solid();
        let (font, size) = (appearance.ui_font_family(), appearance.ui_font_size());
        let store = Session::as_ref(app).store()?.read().ok()?;
        let clock = crate::timeline::Clock::of(&store);
        let now = now_ms();
        // a DM with a person: their time beside mine
        let teammate = self.channel.as_ref().and_then(|channel| {
            let channel = store.channels.get(channel)?;
            if channel.channel_type != ChannelType::Direct {
                return None;
            }
            let other = mm_store::dm_partner(&channel.name, &store.me)?;
            let user = store.users.get(&other)?;
            (other != store.me && !user.is_bot).then(|| (user, store.user_name(&other)))
        });
        let note = |text: String| -> Option<Box<dyn Element>> {
            Some(
                Text::new_inline(text, font, size - 2.)
                    .with_color(muted)
                    .finish(),
            )
        };
        let fixed = schedule::offers(now, &clock).into_iter().map(|offer| {
            let theirs = teammate.as_ref().map(|(user, name)| {
                let time = schedule::teammate_time(offer.at, user, &clock);
                match name {
                    Some(name) => format!("{time} {name}'s time"),
                    None => format!("{time} their time"),
                }
            });
            MenuItem::new(offer.label, ComposerAction::ScheduleAt(offer.at))
                .with_trailing(theirs.and_then(&note))
                .into()
        });
        let header: MenuRow<ComposerAction> = MenuRow::Custom(
            Text::new_inline("Schedule message", font, size - 1.)
                .with_color(muted)
                .finish(),
        );
        let mut groups = vec![std::iter::once(header).chain(fixed).collect()];
        let recent = store.preference(schedule::CATEGORY, schedule::RECENT_CUSTOM_TIME);
        if let Some(offer) = schedule::recent_offer(recent, now, &clock) {
            groups.push(vec![
                MenuItem::new(offer.label, ComposerAction::ScheduleAt(offer.at))
                    .with_trailing(note("Recently used custom time".to_owned()))
                    .into(),
            ]);
        }
        groups.push(vec![
            MenuItem::new("Choose a custom time", ComposerAction::ChooseScheduleTime).into(),
        ]);
        Some(render_menu(
            groups,
            &self.schedule_rows,
            SCHEDULE_MENU_WIDTH,
            appearance,
        ))
    }

    /// The line above the box about the scheduled messages waiting in this chat or thread,
    /// with "See all" (ReportedIssues.md COMP-003, the webapp's `ScheduledPostIndicator`).
    fn render_scheduled_line(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let channel = self.channel.as_ref()?;
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let muted = theme.sub_text_color(theme.background()).into_solid();
        let link = theme.chat().link;
        let (font, size) = (appearance.ui_font_family(), appearance.ui_font_size());
        let line = {
            let store = Session::as_ref(app).store()?.read().ok()?;
            let posts = store.scheduled_in(channel, &self.root);
            let clock = crate::timeline::Clock::of(&store);
            schedule::indicator(&posts, !self.root.is_empty(), &clock, now_ms())?
        };
        let see_all = Hoverable::new(self.scheduled_link.clone(), move |state| {
            let mut label = Text::new_inline("See all.", font, size - 1.).with_color(link);
            if state.is_hovered() {
                label = label.with_style(
                    warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Medium),
                );
            }
            label.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(|ctx, _, _| ctx.dispatch_typed_action(ComposerAction::SeeScheduled))
        .finish();
        Some(
            Flex::row()
                .with_spacing(6.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    Text::new_inline(line, font, size - 1.)
                        .with_color(muted)
                        .finish(),
                )
                .with_child(see_all)
                .finish(),
        )
    }
}

/// A message editor (the composer's, and the one editing a post in place): multi-line,
/// growing with its text.
pub(crate) fn editor_options(appearance: &Appearance) -> EditorOptions {
    EditorOptions {
        text: TextOptions::ui_text(Some(appearance.ui_font_size() + 1.), appearance),
        autogrow: true,
        soft_wrap: true,
        placeholder_soft_wrap: true,
        enter_settings: enter_settings(),
        // Vim keybindings when the user turned them on (MatterLite-ComposerVim.md).
        supports_vim_mode: true,
        // the formatting keys (ReportedIssues.md COMP-003)
        keymap_context_modifier: Some(Box::new(|context, _| {
            context.set.insert(ml_editor::MARKDOWN_FORMATTING);
        })),
        ..EditorOptions::default()
    }
}

/// The message editors' formatting shortcuts, the webapp's (`keyboard_shortcuts.ts`): its
/// mode, name, description and keys (none for Heading). Shift with 9, 8 and 7 is the key's
/// symbol, as a US keyboard types it.
pub const FORMATTING: [(MarkdownMode, &str, &str, Option<&str>); 9] = [
    (
        MarkdownMode::Bold,
        "formatting:bold",
        "Bold",
        Some("cmdorctrl-b"),
    ),
    (
        MarkdownMode::Italic,
        "formatting:italic",
        "Italic",
        Some("cmdorctrl-i"),
    ),
    (
        MarkdownMode::Strike,
        "formatting:strikethrough",
        "Strikethrough",
        Some("shift-alt-X"),
    ),
    (MarkdownMode::Heading, "formatting:heading", "Heading", None),
    (
        MarkdownMode::Link,
        "formatting:link",
        "Link",
        Some("cmdorctrl-alt-k"),
    ),
    (
        MarkdownMode::Code,
        "formatting:code",
        "Code",
        Some("cmdorctrl-alt-c"),
    ),
    (
        MarkdownMode::Quote,
        "formatting:quote",
        "Quote",
        Some("shift-alt-("),
    ),
    (
        MarkdownMode::Bulleted,
        "formatting:bulleted_list",
        "Bulleted list",
        Some("shift-alt-*"),
    ),
    (
        MarkdownMode::Numbered,
        "formatting:numbered_list",
        "Numbered list",
        Some("shift-alt-&"),
    ),
];

/// The formatting shortcuts, in the message editors (ReportedIssues.md COMP-003).
pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;
    app.register_editable_bindings(FORMATTING.map(|(mode, name, description, keys)| {
        let binding = warpui::keymap::EditableBinding::new(
            name,
            ml_workspace::keybindings::described(description),
            ml_editor::EditorAction::Format(mode),
        )
        .with_context_predicate(id!("EditorView") & id!(ml_editor::MARKDOWN_FORMATTING))
        .with_group(ml_workspace::keybindings::group::TEXT_EDITING);
        match keys {
            Some(keys) => binding.with_key_binding(keys),
            None => binding,
        }
    }));
    app.register_editable_bindings([warpui::keymap::EditableBinding::new(
        TOGGLE_BAR,
        ml_workspace::keybindings::described("Show or hide the formatting bar"),
        ml_editor::EditorAction::ToggleFormattingBar,
    )
    .with_context_predicate(id!("EditorView") & id!(ml_editor::MARKDOWN_FORMATTING))
    .with_group(ml_workspace::keybindings::group::TEXT_EDITING)
    .with_key_binding("cmdorctrl-alt-t")]);
    // the webapp's `msgShowEmojiPicker`; its unlisted Ctrl+Shift+E splits a pane here
    app.register_editable_bindings([warpui::keymap::EditableBinding::new(
        EMOJI_PICKER,
        ml_workspace::keybindings::described("Open the emoji picker"),
        ml_editor::EditorAction::ShowEmojiPicker,
    )
    .with_context_predicate(id!("EditorView") & id!(ml_editor::MARKDOWN_FORMATTING))
    .with_group(ml_workspace::keybindings::group::TEXT_EDITING)
    .with_key_binding("cmdorctrl-alt-e")]);
}

/// Whether the message editors show the emoji button: the server has the picker on
/// (`EnableEmojiPicker`).
pub(crate) fn emoji_picker_enabled(app: &AppContext) -> bool {
    Session::as_ref(app)
        .store()
        .and_then(|store| store.read().ok())
        .is_some_and(|store| store.config.get("EnableEmojiPicker") != Some("false"))
}

/// The emoji button of a message editor (ReportedIssues.md COMP-003).
#[derive(Clone)]
pub(crate) struct EmojiButton {
    state: MouseStateHandle,
    /// Its saved position: the chat opens the picker at it.
    pub position: String,
}

impl EmojiButton {
    /// `position`: a saved position id unique in the window.
    pub fn new(position: String) -> Self {
        Self {
            state: MouseStateHandle::default(),
            position,
        }
    }

    /// The button's keys as its tooltip shows them.
    pub fn keys(app: &AppContext) -> Option<String> {
        ml_workspace::keybindings::label(app, EMOJI_PICKER)
    }

    /// The button: its tooltip names `keys`, and a click dispatches `action`.
    pub fn render<A: warpui::Action + Clone>(
        &self,
        keys: Option<String>,
        action: A,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let text = theme.main_text_color(theme.background()).into_solid();
        let muted = theme.sub_text_color(theme.background()).into_solid();
        let size = appearance.ui_font_size();
        let button = tooltip_button(
            self.state.clone(),
            button_tooltip(appearance, "Emoji", keys),
            ButtonTooltipPosition::AboveRight,
            move |over| icon(Icon::FaceSmile, if over { text } else { muted }, size + 2.),
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish();
        warpui::elements::SavePosition::new(button, &self.position).finish()
    }
}

/// Whether `keystroke` is a formatting shortcut's keys as bound now: the chat passes it on to
/// its composer although it holds Ctrl+Alt (ReportedIssues.md COMP-002).
pub fn is_formatting_key(app: &AppContext, keystroke: &warpui::keymap::Keystroke) -> bool {
    let names = FORMATTING.iter().map(|(_, name, _, _)| *name);
    names.chain([TOGGLE_BAR, EMOJI_PICKER]).any(|name| {
        ml_workspace::keybindings::keys(app, name)
            .is_some_and(|keys| keys.as_slice() == [keystroke.clone()])
    })
}

/// Enter and Ctrl+Enter emit and the composer decides (the preferences and open code blocks
/// change what they do); Shift+Enter and Alt+Enter add a line.
fn enter_settings() -> EnterSettings {
    EnterSettings {
        enter: EnterAction::Emit,
        ctrl_enter: EnterAction::Emit,
        shift_enter: EnterAction::InsertNewLineIfMultiLine,
        alt_enter: EnterAction::InsertNewLineIfMultiLine,
    }
}

impl ComposerView {
    /// Vim's mode next to the field (`text_editing.vim_status_bar`); hidden in Insert mode.
    fn vim_badge(&self, app: &AppContext) -> Option<String> {
        if !ml_editor::vim_registers::VimSettings::as_ref(app).shows_status() {
            return None;
        }
        self.editor.as_ref(app).vim_status_label(app)
    }
}

impl Entity for ComposerView {
    type Event = ComposerEvent;
}

impl View for ComposerView {
    fn ui_name() -> &'static str {
        "ComposerView"
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        match focus_ctx {
            FocusContext::SelfFocused => ctx.focus(&self.editor),
            // The field is named when it takes the keyboard.
            FocusContext::DescendentFocused(id) if *id == self.editor.id() => {
                if !self.label.is_empty() {
                    crate::a11y::announce(ctx, format!("{}, message field", self.label));
                }
            }
            FocusContext::DescendentFocused(_) => {}
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let chat = theme.chat();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let text = theme.main_text_color(theme.background()).into_solid();
        let muted = theme.sub_text_color(theme.background()).into_solid();
        let border = if self.error.is_some() {
            chat.error_text
        } else {
            fade(text, 0.2)
        };
        let field = match self.blocked {
            Some(Blocked::Archived) => Container::new(
                Text::new(
                    "You are viewing an archived channel. New messages cannot be posted.",
                    font,
                    size,
                )
                .with_color(muted)
                .finish(),
            )
            .with_uniform_padding(12.)
            .with_background_color(fade(text, 0.05))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
            .finish(),
            _ => {
                // the webapp's layout (ReportedIssues.md COMP-003): the text on top, the
                // buttons in a row under it, at its right; with formatting hidden, on the
                // text's line while the text is short
                // the buttons after "Aa"; the formatting bar places them and the text
                let bar = self.formatting.info(self.place(), app);
                let mut tools: Vec<Box<dyn Element>> = Vec::new();
                if let Some(label) = self.vim_badge(app) {
                    tools.push(
                        Text::new_inline(label, appearance.monospace_font_family(), size - 2.)
                            .with_color(muted)
                            .finish(),
                    );
                }
                if self.can_attach(app) {
                    // ReportedIssues.md COMP-004: what a click does and the shortcut
                    let button =
                        |state: &MouseStateHandle, glyph: Icon, label: &str, name: &str| {
                            tooltip_button(
                                state.clone(),
                                shortcut_tooltip(app, label, name),
                                ButtonTooltipPosition::AboveRight,
                                move |over| icon(glyph, if over { text } else { muted }, size + 2.),
                            )
                            .with_cursor(Cursor::PointingHand)
                        };
                    tools.push(
                        button(
                            &self.snippet_state,
                            Icon::TextBlock,
                            "New text file, attached to the message",
                            NEW_TEXT_FILE,
                        )
                        .on_click(|ctx, _, _| ctx.dispatch_typed_action(ComposerAction::NewSnippet))
                        .finish(),
                    );
                    tools.push(
                        button(
                            &self.attach_state,
                            Icon::Paperclip,
                            "Attach files",
                            ATTACH_FILES,
                        )
                        .on_click(|ctx, _, _| ctx.dispatch_typed_action(ComposerAction::Attach))
                        .finish(),
                    );
                }
                if self.can_pick_emoji(app) {
                    tools.push(self.emoji.render(
                        EmojiButton::keys(app),
                        ComposerAction::PickEmoji,
                        appearance,
                    ));
                }
                tools.push(self.render_send_button(app));
                let field = self.formatting.render_field(
                    &bar,
                    &self.editor,
                    MAX_EDITOR_HEIGHT,
                    tools,
                    ComposerAction::Formatting,
                    appearance,
                );
                let field = Container::new(field)
                    .with_horizontal_padding(12.)
                    .with_padding_top(10.)
                    .with_padding_bottom(6.)
                    .with_border(Border::all(1.).with_border_color(border))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
                    .finish();
                // its width decides how many formatting buttons fit
                warpui::elements::SavePosition::new(field, &self.formatting.position_id).finish()
            }
        };
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.);
        let list = match &self.channel {
            Some(channel) => self.attachments.list(channel, &self.root),
            None => &[],
        };
        if !list.is_empty() {
            let mut chips = Wrap::row().with_spacing(6.).with_run_spacing(6.);
            for attachment in list {
                let failed = attachment.failed();
                let client_id = attachment.client_id.clone();
                let state = self
                    .chip_states
                    .get(&client_id)
                    .cloned()
                    .unwrap_or_default();
                let remove = Hoverable::new(state, move |state| {
                    icon(
                        Icon::X,
                        if state.is_hovered() { text } else { muted },
                        size - 2.,
                    )
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(ComposerAction::Remove(client_id.clone()))
                })
                .finish();
                let open_id = attachment.client_id.clone();
                let uploaded = matches!(attachment.upload, Upload::Done(_));
                let mut label = warpui::elements::EventHandler::new(
                    ConstrainedBox::new(
                        Text::new_inline(attachment.name.clone(), font, size - 1.)
                            .with_color(if uploaded { chat.link } else { text })
                            .finish(),
                    )
                    .with_max_width(220.)
                    .finish(),
                );
                if uploaded {
                    label = label.on_left_mouse_down(move |ctx, _, _| {
                        ctx.dispatch_typed_action(ComposerAction::OpenChip(open_id.clone()));
                        warpui::elements::DispatchEventResult::StopPropagation
                    });
                }
                chips.add_child(
                    Container::new(
                        Flex::row()
                            .with_spacing(6.)
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_child(icon(Icon::File, muted, size))
                            .with_child(label.finish())
                            .with_child(
                                Text::new_inline(attachment.detail(), font, size - 2.)
                                    .with_color(if failed { chat.error_text } else { muted })
                                    .finish(),
                            )
                            .with_child(remove)
                            .finish(),
                    )
                    .with_horizontal_padding(8.)
                    .with_vertical_padding(4.)
                    .with_border(Border::all(1.).with_border_color(if failed {
                        chat.error_text
                    } else {
                        fade(text, 0.2)
                    }))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
                    .finish(),
                );
            }
            column.add_child(chips.finish());
        }
        if let Some(commands) = self.render_commands(app) {
            column.add_child(commands);
        }
        if let Some(line) = self.render_scheduled_line(app) {
            column.add_child(line);
        }
        column.add_child(field);
        if let Some(error) = &self.attach_error {
            column.add_child(
                Text::new(error.clone(), font, size - 1.)
                    .with_color(chat.error_text)
                    .finish(),
            );
        }
        if let Some(error) = &self.command_error {
            column.add_child(
                Text::new(error.clone(), font, size - 1.)
                    .with_color(chat.error_text)
                    .finish(),
            );
        }
        if let Some(error) = &self.error {
            let mut line = Flex::row()
                .with_spacing(10.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    Text::new(error.clone(), font, size - 1.)
                        .with_color(chat.error_text)
                        .finish(),
                );
            if self.can_attach(app) {
                let link = chat.link;
                line.add_child(
                    Hoverable::new(self.send_as_file_state.clone(), move |state| {
                        let mut label =
                            Text::new_inline("Send as file", font, size - 1.).with_color(link);
                        if state.is_hovered() {
                            label = label.with_style(
                                warpui::fonts::Properties::default()
                                    .weight(warpui::fonts::Weight::Medium),
                            );
                        }
                        label.finish()
                    })
                    .with_cursor(Cursor::PointingHand)
                    .on_click(|ctx, _, _| ctx.dispatch_typed_action(ComposerAction::SendAsFile))
                    .finish(),
                );
            }
            column.add_child(line.finish());
        }
        column.finish()
    }
}

impl warpui::TypedActionView for ComposerView {
    type Action = ComposerAction;

    fn handle_action(&mut self, action: &ComposerAction, ctx: &mut ViewContext<Self>) {
        match action {
            ComposerAction::Attach => self.pick_files(ctx),
            ComposerAction::Remove(client_id) => {
                let target = self.attachments.target_of(client_id);
                if self.attachments.remove(client_id) {
                    Session::as_ref(ctx).send(Command::CancelUpload(client_id.clone()));
                } else if let Some(target) = target {
                    self.save_files(target, ctx);
                }
                self.chip_states.remove(client_id);
                self.attach_error = None;
                ctx.notify();
            }
            ComposerAction::SendAsFile => self.send_as_file(ctx),
            ComposerAction::TakeCommand(index) => {
                self.take_command(*index, ctx);
                ctx.focus(&self.editor);
            }
            ComposerAction::NewSnippet => ctx.emit(ComposerEvent::NewSnippet),
            ComposerAction::Send => self.send_now(ctx),
            ComposerAction::Formatting(action) => self.on_formatting(*action, ctx),
            ComposerAction::PickEmoji => ctx.emit(ComposerEvent::PickEmoji),
            ComposerAction::ScheduleMenu(open) => {
                self.schedule_open = *open;
                ctx.notify();
            }
            ComposerAction::ScheduleAt(at) => self.schedule(*at, None, ctx),
            ComposerAction::ChooseScheduleTime => {
                self.schedule_open = false;
                if let Some(channel) = self.channel.clone() {
                    let has_files = !self.attachments.list(&channel, &self.root).is_empty();
                    ctx.emit(ComposerEvent::ChooseScheduleTime { channel, has_files });
                }
                ctx.notify();
            }
            ComposerAction::SeeScheduled => ctx.emit(ComposerEvent::SeeScheduled),
            ComposerAction::OpenChip(client_id) => {
                let info = self.channel.as_ref().and_then(|channel| {
                    self.attachments
                        .list(channel, &self.root)
                        .iter()
                        .find(|attachment| attachment.client_id == *client_id)
                        .and_then(|attachment| match &attachment.upload {
                            Upload::Done(info) => Some(info.clone()),
                            _ => None,
                        })
                });
                if let Some(info) = info {
                    ctx.emit(ComposerEvent::OpenAttachment(info));
                }
            }
        }
    }
}
