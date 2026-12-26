// SPDX-License-Identifier: AGPL-3.0-only
// Modelled on warp-terminal `app/src/settings_view/mod.rs` @ 5bb7bcc6a (a search box over a
// sidebar of pages, each with its match count while searching; Up/Down step through the pages;
// "No settings match your search."); the code is new.

//! The Settings tab (M9 step 1a): a sidebar of pages and the chosen page's settings. The pages
//! and what a change does are in [`crate::settings_pages`]; changes are written to
//! `settings.toml` at once, and edits to that file show here at once.

use std::collections::HashMap;

use mm_model::ChannelId;
use mm_store::StoreDelta;

use ml_editor::NavigationKey;
use ml_editor::vim_registers::VimSettings;
use ml_editor::{
    EditorSettings, EditorView, Event as EditorEvent, SelectionSettings, SingleLineEditorOptions,
    TextOptions,
};
use ml_themes::display::DisplaySettings;
use ml_themes::{ThemeChooserMode, ThemeSettings};
use ml_workspace::keybindings::{self, Keybindings};
use ml_workspace::settings_page::{
    MAX_PAGE_WIDTH, PAGE_PADDING, SIDEBAR_WIDTH, dropdown_button, dropdown_menu, nav_item,
    page_title, setting_row, stepper, sub_header, switch, text_button, with_dropdown_menu,
};
use ml_workspace::{SearchBarEvent, SearchBarOptions, SearchBarView};
use warp_core::ui::appearance::Appearance;
use warpui::elements::{
    Align, Border, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox,
    Container, CrossAxisAlignment, Flex, MainAxisSize, MouseStateHandle, ParentElement,
    ScrollbarWidth, Shrinkable, Text,
};
use warpui::keymap::{Context, FixedBinding, Keystroke};
use warpui::ui_components::switch::SwitchStateHandle;
use warpui::{
    AppContext, BlurContext, Element, Entity, FocusContext, SingletonEntity as _, TypedActionView,
    View, ViewContext, ViewHandle,
};

use crate::account_form::{AccountForm, AccountFormEvent, Field};
use crate::llm_editor::{LlmEditor, LlmEditorEvent};
use crate::settings::{ChatSettings, HistorySettings, OfflineSettings, SenseSettings};
use crate::settings_pages::{
    self, Change, Control, Effect, Row, SettingKey, SettingsPage, page_sections,
};
use crate::settings_shortcuts::{self, Recording, ShortcutChoice, ShortcutsPage};
use crate::{Session, SessionEvent};

#[derive(Clone, Debug, PartialEq)]
pub enum SettingsViewAction {
    SelectPage(SettingsPage),
    /// Up/Down in the sidebar.
    StepPage(bool),
    Change(SettingKey, Change),
    OpenDropdown(SettingKey),
    CloseDropdown,
    /// "Apply to all chats" confirmed (`true`) or cancelled.
    ApplyToAll(bool),
    /// A smaller history window confirmed (`true`, deleting the older messages) or cancelled.
    ConfirmPrune(bool),
    /// The row's deletion (Storage) confirmed or cancelled.
    Confirm(bool),
    /// Record new keys for the shortcut (Keyboard shortcuts).
    RecordShortcut(&'static str),
    /// Keys pressed while recording.
    ShortcutKey(Keystroke),
    /// The recording row's buttons.
    Shortcut(ShortcutChoice),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// The theme tools are its only events so far.
#[allow(clippy::enum_variant_names)]
pub enum SettingsViewEvent {
    /// Open the theme chooser for this theme; the workspace owns it.
    ChooseTheme(ThemeChooserMode),
    /// Open the colour editor on the active theme (in the workspace).
    EditTheme,
    /// Open "Create new theme from image" (the root view shows it).
    CreateTheme(ThemeChooserMode),
}

pub(crate) fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;
    app.register_fixed_bindings([
        FixedBinding::new(
            "up",
            SettingsViewAction::StepPage(false),
            id!("SettingsView"),
        ),
        FixedBinding::new(
            "down",
            SettingsViewAction::StepPage(true),
            id!("SettingsView"),
        ),
    ]);
}

/// A text setting's field.
const TEXT_FIELD_WIDTH: f32 = 320.;

/// What the form in place of the page is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FormKind {
    Email,
    Password,
    Mfa,
    Token,
    /// A new token's text, shown once.
    NewToken,
}

pub struct SettingsView {
    page: SettingsPage,
    search: ViewHandle<SearchBarView>,
    query: String,
    nav_states: HashMap<SettingsPage, MouseStateHandle>,
    switch_states: HashMap<SettingKey, SwitchStateHandle>,
    button_states: HashMap<SettingKey, MouseStateHandle>,
    stepper_states: HashMap<SettingKey, [MouseStateHandle; 2]>,
    /// The open dropdown, its options' mouse states and its list's scroll.
    dropdown: Option<Dropdown>,
    scroll_state: ClippedScrollStateHandle,
    /// "Apply to all chats" waits for Apply or Cancel.
    confirm_apply: bool,
    confirm_states: [MouseStateHandle; 2],
    /// A smaller history window waiting for the answer: its option and the messages it
    /// deletes.
    confirm_prune: Option<(usize, usize)>,
    /// The row whose deletion waits for the answer (Storage).
    confirm: Option<SettingKey>,
    /// The language model's setup, in place of the page.
    llm_editor: Option<ViewHandle<LlmEditor>>,
    /// A form in place of the page (M9 steps 7c, 7d), and what it is for.
    account_form: Option<(FormKind, ViewHandle<AccountForm>)>,
    /// Counts QR codes shown, for their asset ids.
    qr_codes: usize,
    /// The text settings' fields (`settings_account::TEXT_KEYS`).
    text_fields: HashMap<SettingKey, ViewHandle<EditorView>>,
    /// The Keyboard shortcuts page.
    pub(crate) shortcuts: ShortcutsPage,
}

/// An open dropdown.
struct Dropdown {
    key: SettingKey,
    /// The chat a chat's mode row sets, as listed when the dropdown opened.
    chat: Option<ChannelId>,
    states: Vec<MouseStateHandle>,
    scroll: ClippedScrollStateHandle,
}

impl Entity for SettingsView {
    type Event = SettingsViewEvent;
}

impl SettingsView {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        ctx.subscribe_to_model(&Appearance::handle(ctx), |_, _, _, ctx| ctx.notify());
        // Any change, here or in `settings.toml`, redraws the page.
        ctx.subscribe_to_model(&ChatSettings::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&SenseSettings::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&HistorySettings::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&OfflineSettings::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&ThemeSettings::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&EditorSettings::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&VimSettings::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&SelectionSettings::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&DisplaySettings::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(
            &ml_workspace::tab_settings::TabSettings::handle(ctx),
            |_, _, _, ctx| ctx.notify(),
        );
        ctx.subscribe_to_model(
            &ml_file_views::FileViewSettings::handle(ctx),
            |_, _, _, ctx| ctx.notify(),
        );
        if ctx.has_singleton_model::<Keybindings>() {
            ctx.subscribe_to_model(&Keybindings::handle(ctx), |_, _, _, ctx| ctx.notify());
        }
        // The Sense page lists the shown account's chats and its language-model consent.
        if ctx.has_singleton_model::<Session>() {
            ctx.subscribe_to_model(&Session::handle(ctx), |me, _, event, ctx| match event {
                SessionEvent::SenseModes | SessionEvent::SenseLlm(None)
                    if me.page == SettingsPage::Sense =>
                {
                    ctx.notify()
                }
                // The account pages show the account's preferences, my notification settings
                // and whether the account is online.
                SessionEvent::Changed(deltas)
                    if me.page.is_account()
                        && deltas.iter().any(|delta| match delta {
                            StoreDelta::PreferencesChanged
                            | StoreDelta::ConfigChanged
                            | StoreDelta::LicenseChanged => true,
                            StoreDelta::UserChanged(user) => Session::as_ref(ctx)
                                .store()
                                .and_then(|store| store.read().ok())
                                .is_some_and(|store| store.me == *user),
                            _ => false,
                        }) =>
                {
                    me.sync_text_fields(false, ctx);
                    ctx.notify()
                }
                // Offline & sync shows the background sync's progress.
                SessionEvent::StatusChanged if me.page == SettingsPage::OfflineSync => ctx.notify(),
                SessionEvent::StorageMeasured if me.page == SettingsPage::Storage => ctx.notify(),
                SessionEvent::SecurityChanged => me.on_security_changed(ctx),
                SessionEvent::StatusChanged if me.page.is_account() => {
                    me.sync_text_fields(false, ctx);
                    ctx.notify()
                }
                SessionEvent::StateChanged | SessionEvent::Reloaded => {
                    me.sync_text_fields(false, ctx);
                    // Another account, or this one started afresh: measured again.
                    if me.page == SettingsPage::Storage {
                        Session::handle(ctx)
                            .update(ctx, |session, ctx| session.measure_storage(ctx));
                    }
                    ctx.notify()
                }
                _ => {}
            });
        }
        // The font dropdown lists the installed monospace fonts; listing them takes a moment.
        let fonts =
            warpui::fonts::Cache::handle(ctx).update(ctx, |cache, ctx| cache.all_system_fonts(ctx));
        ctx.spawn(fonts, |_, fonts, ctx| {
            settings_pages::set_system_monospace_fonts(
                fonts
                    .into_iter()
                    .filter(|(_, info)| info.is_monospace)
                    .map(|(_, info)| info.family_name)
                    .collect(),
            );
            ctx.notify();
        });
        let search = ctx.add_typed_action_view(|ctx| {
            SearchBarView::new(
                SearchBarOptions {
                    placeholder: "Search settings".into(),
                    query_options: false,
                    query_shortcuts: None,
                    toggle_groups: Vec::new(),
                },
                ctx,
            )
        });
        ctx.subscribe_to_view(&search, |me, search, event, ctx| match event {
            SearchBarEvent::QueryChanged | SearchBarEvent::Cleared => {
                me.query = search.as_ref(ctx).query(ctx);
                me.dropdown = None;
                me.show_matching_page(ctx);
                ctx.notify();
            }
            SearchBarEvent::Navigate(NavigationKey::Up) => me.step_page(false, ctx),
            SearchBarEvent::Navigate(NavigationKey::Down) => me.step_page(true, ctx),
            _ => {}
        });
        let text_fields = crate::settings_account::TEXT_KEYS
            .into_iter()
            .chain(crate::settings_profile::TEXT_KEYS)
            .map(|key| (key, Self::text_field(key, ctx)))
            .collect();
        Self {
            page: SettingsPage::Appearance,
            search,
            query: String::new(),
            nav_states: enum_iterator::all::<SettingsPage>()
                .map(|page| (page, MouseStateHandle::default()))
                .collect(),
            switch_states: enum_iterator::all::<SettingKey>()
                .map(|key| (key, SwitchStateHandle::default()))
                .collect(),
            button_states: enum_iterator::all::<SettingKey>()
                .map(|key| (key, MouseStateHandle::default()))
                .collect(),
            stepper_states: enum_iterator::all::<SettingKey>()
                .map(|key| (key, Default::default()))
                .collect(),
            dropdown: None,
            scroll_state: ClippedScrollStateHandle::default(),
            confirm_apply: false,
            confirm_states: Default::default(),
            confirm_prune: None,
            confirm: None,
            llm_editor: None,
            account_form: None,
            qr_codes: 0,
            text_fields,
            shortcuts: ShortcutsPage {
                rows: ml_workspace::keybindings::shortcuts(ctx)
                    .into_iter()
                    .map(|shortcut| (shortcut.name, MouseStateHandle::default()))
                    .collect(),
                ..Default::default()
            },
        }
    }

    /// A text setting's field: saved on Enter and when it loses the focus; Escape puts the
    /// saved text back.
    fn text_field(key: SettingKey, ctx: &mut ViewContext<Self>) -> ViewHandle<EditorView> {
        let options = SingleLineEditorOptions {
            text: TextOptions::ui_text(None, Appearance::as_ref(ctx)),
            ..Default::default()
        };
        let editor = ctx.add_typed_action_view(|ctx| {
            let mut editor = EditorView::single_line(options, ctx);
            editor.set_placeholder_text(crate::settings_account::placeholder(key), ctx);
            editor
        });
        ctx.subscribe_to_view(&editor, move |me, editor, event, ctx| match event {
            EditorEvent::Enter | EditorEvent::Blurred => {
                let text = editor.as_ref(ctx).buffer_text(ctx);
                crate::settings_account::set_text(key, &text, ctx);
                if matches!(event, EditorEvent::Enter) {
                    ctx.focus_self();
                }
                // A profile field that wasn't saved says why in its row.
                ctx.notify();
            }
            EditorEvent::Escape => {
                ctx.focus_self();
                me.sync_text_fields(true, ctx);
            }
            _ => {}
        });
        editor
    }

    /// Puts the saved texts in the text fields (not in one being typed in, unless `all`).
    fn sync_text_fields(&mut self, all: bool, ctx: &mut ViewContext<Self>) {
        let rows: Vec<Row> = [SettingsPage::AccountNotifications, SettingsPage::Profile]
            .into_iter()
            .flat_map(|page| page_sections(page, "", ctx))
            .flat_map(|section| section.rows)
            .collect();
        for (key, editor) in &self.text_fields {
            let Some(Control::Text { value, .. }) = rows
                .iter()
                .find(|row| row.key == *key)
                .map(|row| row.control.clone())
            else {
                continue;
            };
            let (focused, text) = {
                let field = editor.as_ref(ctx);
                (field.is_focused(), field.buffer_text(ctx))
            };
            if (all || !focused) && text != value {
                editor.update(ctx, |editor, ctx| {
                    editor.system_reset_buffer_text(&value, ctx)
                });
            }
        }
    }

    /// A form in place of the page (M9 steps 7c, 7d). It closes once its change is sent; the
    /// server's answer shows on the page, or as an error.
    fn open_form(
        &mut self,
        kind: FormKind,
        title: &'static str,
        note: String,
        action: &'static str,
        fields: Vec<Field>,
        ctx: &mut ViewContext<Self>,
    ) -> ViewHandle<AccountForm> {
        let form =
            ctx.add_typed_action_view(|ctx| AccountForm::new(title, note, action, fields, ctx));
        ctx.subscribe_to_view(&form, move |me, form, event, ctx| {
            match event {
                AccountFormEvent::Submit(texts) => match me.submit_form(kind, texts, ctx) {
                    Ok(()) => me.close_form(ctx),
                    Err(problem) => {
                        form.update(ctx, |form, ctx| form.set_error(Some(problem), ctx))
                    }
                },
                AccountFormEvent::Cancel => me.close_form(ctx),
            }
            ctx.notify();
        });
        form.update(ctx, |form, ctx| form.focus(ctx));
        self.account_form = Some((kind, form.clone()));
        ctx.notify();
        form
    }

    fn close_form(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some((kind, _)) = self.account_form.take()
            && matches!(kind, FormKind::Mfa | FormKind::NewToken)
            && ctx.has_singleton_model::<Session>()
        {
            // The secret and the token's text are forgotten with the form.
            Session::handle(ctx).update(ctx, |session, ctx| session.clear_security_secrets(ctx));
        }
        ctx.focus_self();
        ctx.notify();
    }

    /// What a form's texts do: sent, or what's wrong.
    fn submit_form(
        &mut self,
        kind: FormKind,
        texts: &[String],
        ctx: &mut ViewContext<Self>,
    ) -> Result<(), String> {
        if kind == FormKind::Email {
            return crate::settings_profile::submit_email(texts, ctx);
        }
        if kind == FormKind::NewToken {
            if let Some(token) = texts.first() {
                ctx.clipboard()
                    .write(warpui::clipboard::ClipboardContent::plain_text(
                        token.clone(),
                    ));
            }
            return Ok(());
        }
        let (session, ready) =
            crate::settings_account::account(ctx).ok_or_else(|| "Not signed in.".to_owned())?;
        if !ready {
            return Err("Offline: it can't be saved now.".to_owned());
        }
        let command = match kind {
            FormKind::Password => {
                let store = session
                    .store()
                    .and_then(|store| store.read().ok())
                    .ok_or_else(|| "Not signed in.".to_owned())?;
                crate::settings_security::password_command(texts, &store)?
            }
            FormKind::Mfa => crate::settings_security::mfa_command(texts)?,
            FormKind::Token => crate::settings_security::token_command(texts)?,
            FormKind::Email | FormKind::NewToken => return Ok(()),
        };
        session.send(command);
        Ok(())
    }

    /// The form for a new email and the current password (M9 step 7c).
    fn open_email_form(&mut self, ctx: &mut ViewContext<Self>) {
        self.open_form(
            FormKind::Email,
            "Change your email",
            "Mattermost asks for your current password to change the email. If the server \
             verifies emails, it sends a message to the new address first."
                .to_owned(),
            "Change email",
            vec![
                Field::text("New email", ""),
                Field::password("Current password"),
            ],
            ctx,
        );
    }

    /// The Security page's lists or secrets changed: the page shows them, the MFA form gets
    /// its QR code, and a new token's text gets a form of its own.
    fn on_security_changed(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.notify();
        let Some(security) = Session::as_ref(ctx).security().cloned() else {
            return;
        };
        match &self.account_form {
            Some((FormKind::Mfa, form)) => {
                if let Some(secret) = &security.mfa_secret
                    && form.as_ref(ctx).image().is_none()
                {
                    let form = form.clone();
                    self.show_mfa_secret(&form, secret, ctx);
                }
            }
            None | Some((FormKind::Token, _)) => {
                if let Some(created) = &security.created {
                    let token = created.token.expose().to_owned();
                    self.open_form(
                        FormKind::NewToken,
                        "Your new token",
                        format!(
                            "\"{}\" is ready. Copy it now: it isn't shown again. Revoke it \
                             here when it is no longer needed.",
                            created.description
                        ),
                        "Copy and close",
                        vec![Field::text("Token", token)],
                        ctx,
                    );
                }
            }
            _ => {}
        }
    }

    /// The new MFA secret in the form: its QR code, and the key to type in.
    fn show_mfa_secret(
        &mut self,
        form: &ViewHandle<AccountForm>,
        secret: &mm_model::MfaSecret,
        ctx: &mut ViewContext<Self>,
    ) {
        use base64::Engine as _;
        self.qr_codes += 1;
        let id = format!("mfa-qr-{}", self.qr_codes);
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&secret.qr_code) {
            warpui::assets::asset_cache::AssetCache::handle(ctx).update(ctx, |cache, ctx| {
                cache.insert_raw_asset_bytes::<warpui::image_cache::ImageType>(
                    id.clone(),
                    &bytes,
                    ctx,
                )
            });
        }
        let key: Vec<String> = secret
            .secret
            .chars()
            .collect::<Vec<_>>()
            .chunks(4)
            .map(|chunk| chunk.iter().collect())
            .collect();
        form.update(ctx, |form, ctx| {
            form.set_image(Some(id), ctx);
            form.set_note(
                format!(
                    "Scan the code with an authenticator app (Google Authenticator, Microsoft \
                     Authenticator, 1Password…), or type this key into it: {}. Then enter \
                     the 6-digit code it shows.",
                    key.join(" ")
                ),
                ctx,
            );
        });
    }

    /// The language model's setup, in place of the page; saved to the settings and secure
    /// storage as the History pane's does.
    fn open_llm_editor(&mut self, ctx: &mut ViewContext<Self>) {
        let setup = Session::as_ref(ctx).llm().cloned();
        let editor = ctx.add_typed_action_view(|ctx| LlmEditor::new(setup.as_ref(), ctx));
        ctx.subscribe_to_view(&editor, |me, _, event, ctx| {
            if let LlmEditorEvent::Save {
                endpoint,
                tasks,
                key,
            } = event
            {
                let (endpoint, tasks, key) = (endpoint.clone(), *tasks, key.clone());
                Session::handle(ctx).update(ctx, |session, ctx| {
                    session.configure_llm(endpoint, tasks, key, ctx)
                });
            }
            me.llm_editor = None;
            ctx.focus_self();
            ctx.notify();
        });
        ctx.focus(&editor);
        self.llm_editor = Some(editor);
        ctx.notify();
    }

    pub fn select_page(&mut self, page: SettingsPage, ctx: &mut ViewContext<Self>) {
        if self.page != page {
            self.stop_recording(ctx);
            self.shortcuts.error = None;
            self.page = page;
            crate::a11y::announce(ctx, format!("{} page", page.title()));
            self.dropdown = None;
            self.confirm_apply = false;
            self.confirm_prune = None;
            self.confirm = None;
            self.llm_editor = None;
            if self.account_form.is_some() {
                self.close_form(ctx);
            }
            if page == SettingsPage::Security && ctx.has_singleton_model::<Session>() {
                Session::handle(ctx).update(ctx, |session, ctx| session.load_security(ctx));
            }
            if page == SettingsPage::Storage && ctx.has_singleton_model::<Session>() {
                Session::handle(ctx).update(ctx, |session, ctx| session.measure_storage(ctx));
            }
            self.scroll_state = ClippedScrollStateHandle::default();
            if matches!(
                page,
                SettingsPage::AccountNotifications | SettingsPage::Profile
            ) {
                self.sync_text_fields(true, ctx);
            }
            ctx.notify();
        }
    }

    /// The pages in the sidebar: all of them, or those with settings matching the search.
    pub fn visible_pages(&self, app: &AppContext) -> Vec<(SettingsPage, Option<usize>)> {
        let searching = !self.query.trim().is_empty();
        enum_iterator::all::<SettingsPage>()
            .filter_map(|page| {
                if !searching {
                    return Some((page, None));
                }
                let count = settings_pages::match_count(page, &self.query, app);
                (count > 0).then_some((page, Some(count)))
            })
            .collect()
    }

    /// While searching, stays on the page if it has matches, else shows the first that does.
    fn show_matching_page(&mut self, ctx: &mut ViewContext<Self>) {
        let pages = self.visible_pages(ctx);
        if !pages.iter().any(|(page, _)| *page == self.page)
            && let Some((page, _)) = pages.first()
        {
            self.select_page(*page, ctx);
        }
    }

    fn step_page(&mut self, forward: bool, ctx: &mut ViewContext<Self>) {
        let pages = self.visible_pages(ctx);
        let Some(index) = pages.iter().position(|(page, _)| *page == self.page) else {
            return;
        };
        let next = if forward {
            index + 1
        } else {
            index.wrapping_sub(1)
        };
        if let Some((page, _)) = pages.get(next) {
            self.select_page(*page, ctx);
        }
    }

    /// Starts recording new keys for the shortcut: the window's shortcuts are off until it
    /// ends, so the keys come here (Warp's `disable_key_bindings_dispatching`).
    fn record_shortcut(&mut self, name: &'static str, ctx: &mut ViewContext<Self>) {
        if self.shortcuts.recording.is_some() {
            return;
        }
        self.shortcuts.error = None;
        self.shortcuts.recording = Some(Recording {
            name,
            pending: None,
        });
        ctx.focus_self();
        ctx.disable_key_bindings_dispatching();
        ctx.notify();
    }

    fn shortcut_key(&mut self, keystroke: Keystroke, ctx: &mut ViewContext<Self>) {
        let Some(recording) = &mut self.shortcuts.recording else {
            return;
        };
        if keystroke.is_unmodified_key("escape") {
            self.stop_recording(ctx);
        } else {
            recording.pending = Some(keystroke);
        }
        ctx.notify();
    }

    fn shortcut_choice(&mut self, choice: ShortcutChoice, ctx: &mut ViewContext<Self>) {
        let Some(recording) = self.shortcuts.recording.clone() else {
            return;
        };
        self.stop_recording(ctx);
        let saved = match choice {
            ShortcutChoice::Save => match recording.pending {
                Some(keys) => keybindings::set(ctx, recording.name, Some(keys)),
                None => Ok(()),
            },
            ShortcutChoice::Clear => keybindings::set(ctx, recording.name, None),
            ShortcutChoice::Default => keybindings::reset(ctx, recording.name),
            ShortcutChoice::Cancel => Ok(()),
        };
        self.shortcuts.error = saved.err();
        ctx.notify();
    }

    /// Ends the recording, if any, and turns the window's shortcuts back on.
    fn stop_recording(&mut self, ctx: &mut ViewContext<Self>) {
        if self.shortcuts.recording.take().is_some() {
            ctx.enable_key_bindings_dispatching();
            ctx.notify();
        }
    }

    fn render_control(
        &self,
        row: &Row,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let key = row.key;
        let enabled = row.enabled;
        if key == SettingKey::ApplyToAll && self.confirm_apply {
            return Flex::row()
                .with_spacing(8.)
                .with_child(text_button(
                    appearance,
                    &self.confirm_states[0],
                    "Cancel",
                    "Change no chat",
                    true,
                    SettingsViewAction::ApplyToAll(false),
                ))
                .with_child(text_button(
                    appearance,
                    &self.confirm_states[1],
                    "Apply to all",
                    "Give every chat this mode now",
                    true,
                    SettingsViewAction::ApplyToAll(true),
                ))
                .finish();
        }
        if self.confirm == Some(key)
            && let Some(label) = crate::settings_storage::confirm_label(key, app)
                .or_else(|| crate::settings_themes::confirm_label(key))
                .or_else(|| crate::settings_security::confirm_label(key))
        {
            return Flex::row()
                .with_spacing(8.)
                .with_child(text_button(
                    appearance,
                    &self.confirm_states[0],
                    "Cancel",
                    "Change nothing",
                    true,
                    SettingsViewAction::Confirm(false),
                ))
                .with_child(text_button(
                    appearance,
                    &self.confirm_states[1],
                    &label,
                    &format!("{label} now"),
                    true,
                    SettingsViewAction::Confirm(true),
                ))
                .finish();
        }
        if key == SettingKey::SyncHistory
            && let Some((_, messages)) = self.confirm_prune
        {
            return Flex::row()
                .with_spacing(8.)
                .with_child(text_button(
                    appearance,
                    &self.confirm_states[0],
                    "Cancel",
                    "Keep the older messages and the history as it was",
                    true,
                    SettingsViewAction::ConfirmPrune(false),
                ))
                .with_child(text_button(
                    appearance,
                    &self.confirm_states[1],
                    &format!("Delete {} older messages", thousands(messages)),
                    "Delete them from this computer now",
                    true,
                    SettingsViewAction::ConfirmPrune(true),
                ))
                .finish();
        }
        match &row.control {
            Control::Toggle(on) => switch(
                appearance,
                &self.switch_states[&key],
                *on,
                enabled,
                SettingsViewAction::Change(key, Change::Toggle),
            ),
            Control::Choice { options, selected } => {
                let open = self.dropdown.as_ref().filter(|open| open.key == key);
                let button = dropdown_button(
                    appearance,
                    &self.button_states[&key],
                    options.get(*selected).map_or("", String::as_str),
                    open.is_some(),
                    enabled,
                    SettingsViewAction::OpenDropdown(key),
                );
                match open {
                    Some(open) => with_dropdown_menu(
                        button,
                        dropdown_menu(
                            appearance,
                            options,
                            *selected,
                            &open.states,
                            &open.scroll,
                            move |index| SettingsViewAction::Change(key, Change::Choose(index)),
                            (SettingsViewAction::CloseDropdown, &self.button_states[&key]),
                        ),
                    ),
                    None => button,
                }
            }
            Control::Number {
                value, min, max, ..
            } => stepper(
                appearance,
                &row.label,
                &value.to_string(),
                &self.stepper_states[&key],
                (enabled && value > min)
                    .then_some(SettingsViewAction::Change(key, Change::Step(false))),
                (enabled && value < max)
                    .then_some(SettingsViewAction::Change(key, Change::Step(true))),
            ),
            Control::Button { value, label } => {
                let theme = appearance.theme();
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(12.)
                    .with_child(
                        Text::new_inline(
                            value.clone(),
                            appearance.ui_font_family(),
                            appearance.ui_font_size() + 1.,
                        )
                        .with_color(theme.sub_text_color(theme.background()).into_solid())
                        .finish(),
                    )
                    .with_child(text_button(
                        appearance,
                        &self.button_states[&key],
                        label,
                        // the row's button: what it is for, as the row names it
                        &format!("{}: {label}", row.label),
                        enabled,
                        SettingsViewAction::Change(key, Change::Press),
                    ))
                    .finish()
            }
            Control::Text { value, .. } => {
                let theme = appearance.theme();
                // A field that can't be changed (set by the login provider, or offline) shows
                // its text only.
                let field = match self.text_fields.get(&key) {
                    Some(_) if !enabled => Text::new_inline(
                        value.clone(),
                        appearance.ui_font_family(),
                        appearance.ui_font_size(),
                    )
                    .with_color(theme.sub_text_color(theme.background()).into_solid())
                    .finish(),
                    Some(editor) => ChildView::new(editor).finish(),
                    None => warpui::elements::Empty::new().finish(),
                };
                ConstrainedBox::new(
                    Container::new(field)
                        .with_horizontal_padding(8.)
                        .with_vertical_padding(6.)
                        .with_border(Border::all(1.).with_border_fill(theme.outline()))
                        .with_corner_radius(warpui::elements::CornerRadius::with_all(
                            warpui::elements::Radius::Pixels(4.),
                        ))
                        .finish(),
                )
                .with_width(TEXT_FIELD_WIDTH)
                .finish()
            }
            Control::Info(text) => {
                let theme = appearance.theme();
                Text::new_inline(
                    text.clone(),
                    appearance.ui_font_family(),
                    appearance.ui_font_size() + 1.,
                )
                .with_color(theme.sub_text_color(theme.background()).into_solid())
                .finish()
            }
        }
    }

    fn render_sidebar(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let theme = appearance.theme();
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(2.)
            .with_child(
                Container::new(ChildView::new(&self.search).finish())
                    .with_margin_bottom(12.)
                    .finish(),
            );
        let mut heading = false;
        for (page, count) in self.visible_pages(app) {
            if page.is_account() && !std::mem::replace(&mut heading, true) {
                column.add_child(
                    Container::new(
                        Text::new_inline(
                            "MATTERMOST ACCOUNT".to_owned(),
                            appearance.ui_font_family(),
                            appearance.ui_font_size() - 2.,
                        )
                        .with_color(theme.sub_text_color(theme.background()).into_solid())
                        .finish(),
                    )
                    .with_margin_top(14.)
                    .with_margin_bottom(4.)
                    .with_padding_left(12.)
                    .finish(),
                );
            }
            column.add_child(nav_item(
                appearance,
                &self.nav_states[&page],
                page.title(),
                count,
                page == self.page,
                SettingsViewAction::SelectPage(page),
            ));
        }
        ConstrainedBox::new(
            Container::new(column.finish())
                .with_uniform_padding(12.)
                .with_border(Border::right(1.).with_border_fill(theme.outline()))
                .finish(),
        )
        .with_width(SIDEBAR_WIDTH)
        .finish()
    }

    fn render_page(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let theme = appearance.theme();
        let form = self
            .llm_editor
            .as_ref()
            .map(|editor| ChildView::new(editor).finish())
            .or_else(|| {
                self.account_form
                    .as_ref()
                    .map(|(_, form)| ChildView::new(form).finish())
            });
        if let Some(form) = form {
            return Container::new(
                Align::new(
                    ConstrainedBox::new(form)
                        .with_max_width(MAX_PAGE_WIDTH)
                        .finish(),
                )
                .top_left()
                .finish(),
            )
            .with_uniform_padding(PAGE_PADDING)
            .finish();
        }
        if self.page == SettingsPage::Shortcuts {
            return self.scrolled(
                settings_shortcuts::render(&self.shortcuts, &self.query, appearance, app),
                appearance,
            );
        }
        let sections = page_sections(self.page, &self.query, app);
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        if sections.is_empty() {
            column.add_child(
                Text::new_inline(
                    "No settings match your search.".to_owned(),
                    appearance.ui_font_family(),
                    appearance.ui_font_size() + 1.,
                )
                .with_color(theme.sub_text_color(theme.background()).into_solid())
                .finish(),
            );
        } else {
            column.add_child(page_title(appearance, self.page.title()));
            for (index, section) in sections.iter().enumerate() {
                column.add_child(sub_header(appearance, section.title, index == 0));
                for row in &section.rows {
                    column.add_child(setting_row(
                        appearance,
                        &row.label,
                        &row.description,
                        self.render_control(row, appearance, app),
                        row.enabled,
                    ));
                }
            }
        }
        self.scrolled(column.finish(), appearance)
    }

    /// The page, at most [`MAX_PAGE_WIDTH`] wide, in the page's scroll.
    fn scrolled(&self, column: Box<dyn Element>, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let page = Align::new(
            ConstrainedBox::new(column)
                .with_max_width(MAX_PAGE_WIDTH)
                .finish(),
        )
        .top_left()
        .finish();
        ClippedScrollable::vertical(
            self.scroll_state.clone(),
            Container::new(page)
                .with_uniform_padding(PAGE_PADDING)
                .finish(),
            ScrollbarWidth::Auto,
            theme.nonactive_ui_detail().into(),
            theme.active_ui_detail().into(),
            warpui::elements::Fill::None,
        )
        .finish()
    }
}

impl View for SettingsView {
    fn ui_name() -> &'static str {
        "SettingsView"
    }

    fn accessibility_contents(
        &self,
        _: &AppContext,
    ) -> Option<warpui::accessibility::AccessibilityContent> {
        Some(warpui::accessibility::AccessibilityContent::new(
            format!("Settings, {} page", self.page.title()),
            "Type to search the settings; up and down move between the pages.",
            warpui::accessibility::WarpA11yRole::WindowRole,
        ))
    }

    fn keymap_context(&self, _: &AppContext) -> Context {
        Self::default_keymap_context()
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        // While recording keys the view keeps the focus.
        if focus_ctx.is_self_focused() && self.shortcuts.recording.is_none() {
            self.search.update(ctx, |search, ctx| search.focus(ctx));
        }
    }

    fn on_blur(&mut self, blur_ctx: &BlurContext, ctx: &mut ViewContext<Self>) {
        // Focus going elsewhere (another tab, the search box) ends the recording, so the
        // window's shortcuts never stay off.
        if blur_ctx.is_self_blurred() {
            self.stop_recording(ctx);
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(self.render_sidebar(appearance, app))
            .with_child(Shrinkable::new(1., self.render_page(appearance, app)).finish())
            .finish()
    }
}

impl TypedActionView for SettingsView {
    type Action = SettingsViewAction;

    fn handle_action(&mut self, action: &SettingsViewAction, ctx: &mut ViewContext<Self>) {
        match action.clone() {
            SettingsViewAction::RecordShortcut(name) => self.record_shortcut(name, ctx),
            SettingsViewAction::ShortcutKey(keystroke) => self.shortcut_key(keystroke, ctx),
            SettingsViewAction::Shortcut(choice) => self.shortcut_choice(choice, ctx),
            SettingsViewAction::SelectPage(page) => self.select_page(page, ctx),
            SettingsViewAction::StepPage(forward) => self.step_page(forward, ctx),
            SettingsViewAction::OpenDropdown(key) => {
                let row = page_sections(self.page, &self.query, ctx)
                    .into_iter()
                    .flat_map(|section| section.rows)
                    .find(|row| row.key == key);
                let options = row.as_ref().map_or(0, |row| match &row.control {
                    Control::Choice { options, .. } => options.len(),
                    _ => 0,
                });
                // Each option its own state: `vec![state; n]` would share one.
                let states = (0..options).map(|_| MouseStateHandle::default()).collect();
                self.dropdown = Some(Dropdown {
                    key,
                    chat: row.and_then(|row| row.chat),
                    states,
                    scroll: ClippedScrollStateHandle::default(),
                });
                ctx.notify();
            }
            SettingsViewAction::Confirm(confirmed) => {
                if let Some(key) = self.confirm.take()
                    && confirmed
                {
                    crate::settings_storage::confirmed(key, ctx);
                    crate::settings_themes::confirmed(key, ctx);
                    crate::settings_security::confirmed(key, ctx);
                }
                ctx.notify();
            }
            SettingsViewAction::ConfirmPrune(confirmed) => {
                if let Some((index, _)) = self.confirm_prune.take()
                    && confirmed
                {
                    crate::settings_sync::set_history(index, ctx);
                }
                ctx.notify();
            }
            SettingsViewAction::ApplyToAll(apply) => {
                self.confirm_apply = false;
                if apply {
                    settings_pages::apply_to_all_chats(ctx);
                }
                ctx.notify();
            }
            SettingsViewAction::Change(SettingKey::ChatMode(_), Change::Choose(index)) => {
                let chat = self.dropdown.take().and_then(|open| open.chat);
                if let Some(chat) = chat {
                    settings_pages::set_chat_mode(&chat, index, ctx);
                }
                ctx.notify();
            }
            SettingsViewAction::CloseDropdown => {
                self.dropdown = None;
                ctx.notify();
            }
            SettingsViewAction::Change(key, change) => {
                self.dropdown = None;
                ctx.notify();
                // Read out the new value (M9 step 10c).
                if crate::a11y::listening(ctx)
                    && let Some(text) = page_sections(self.page, &self.query, ctx)
                        .into_iter()
                        .flat_map(|section| section.rows)
                        .find(|row| row.key == key)
                        .and_then(|row| crate::a11y::setting(&row, change))
                {
                    crate::a11y::announce(ctx, text);
                }
                match settings_pages::apply(key, change, ctx) {
                    Some(Effect::ChooseTheme(mode)) => {
                        ctx.emit(SettingsViewEvent::ChooseTheme(mode))
                    }
                    Some(Effect::EditTheme) => ctx.emit(SettingsViewEvent::EditTheme),
                    Some(Effect::CreateTheme(mode)) => {
                        ctx.emit(SettingsViewEvent::CreateTheme(mode))
                    }
                    Some(Effect::SetUpLlm) => self.open_llm_editor(ctx),
                    Some(Effect::ConfirmApplyToAll) => self.confirm_apply = true,
                    Some(Effect::Confirm(key)) => self.confirm = Some(key),
                    Some(Effect::ConfirmPrune { index, messages }) => {
                        self.confirm_prune = Some((index, messages))
                    }
                    Some(Effect::ChangeEmail) => self.open_email_form(ctx),
                    Some(Effect::ChangePassword) => {
                        let rules = Session::as_ref(ctx)
                            .store()
                            .and_then(|store| store.read().ok())
                            .map(|store| crate::settings_security::password_rules(&store))
                            .unwrap_or_default();
                        self.open_form(
                            FormKind::Password,
                            "Change your password",
                            rules,
                            "Change password",
                            vec![
                                Field::password("Current password"),
                                Field::password("New password"),
                                Field::password("New password again"),
                            ],
                            ctx,
                        );
                    }
                    Some(Effect::SetUpMfa) => {
                        self.open_form(
                            FormKind::Mfa,
                            "Set up multi-factor authentication",
                            "Getting a new secret from the server\u{2026}".to_owned(),
                            "Turn on",
                            vec![Field::text("Code", "")],
                            ctx,
                        );
                    }
                    Some(Effect::CreateToken) => {
                        self.open_form(
                            FormKind::Token,
                            "Create a personal access token",
                            "Name it after what will use it.".to_owned(),
                            "Create token",
                            vec![Field::text("Description", "")],
                            ctx,
                        );
                    }
                    Some(Effect::ChooseProfileImage) => {
                        ctx.open_file_picker(
                            |result, ctx| match result {
                                Ok(paths) => {
                                    if let Some(path) = paths.into_iter().next()
                                        && ctx.has_singleton_model::<Session>()
                                    {
                                        Session::as_ref(ctx)
                                            .send(mm_sync::Command::SetProfileImage(path.into()));
                                    }
                                }
                                Err(error) => log::warn!("Profile picture: {error}"),
                            },
                            warpui::platform::file_picker::FilePickerConfiguration::new()
                                .set_allowed_file_types(vec![
                                    warpui::platform::file_picker::FileType::Image,
                                ]),
                        );
                    }
                    Some(Effect::ChooseDownloadFolder) => {
                        ctx.open_file_picker(
                            |result, ctx| match result {
                                Ok(paths) => {
                                    if let Some(folder) = paths.into_iter().next() {
                                        crate::settings_files::set_download_folder(folder, ctx);
                                    }
                                }
                                Err(error) => log::warn!("Download folder: {error}"),
                            },
                            warpui::platform::file_picker::FilePickerConfiguration::new()
                                .folders_only(),
                        );
                    }
                    None => {}
                }
            }
        }
    }
}

/// 12345 as "12,345".
fn thousands(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
#[path = "settings_view_tests.rs"]
mod tests;
