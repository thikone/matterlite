# Reported issues tracking

- All user-reported acceptance issues are recorded here.
- Never remove existing issues or change their identifiers.
- Preserve the original issue description.
- When fixing an issue, document the resolution, affected files, and regression tests.
- Mark implemented fixes as Fixed.
- Only mark issues as Verified after successful acceptance verification.
- New issues can be added to the list any time by user or agent.

# Plan

The issues are fixed one at a time, each in its own commit, the small ones first:
1. TAB-001, which FILE-001 builds on.
2. FILE-001.
3. COMP-005.
4. CHAT-003.
5. CHAT-001.
6. MAP-001.
7. CAL-001.
8. COMP-002.
9. COMP-001.
10. The other menus move to COMP-001's shared menu look, with no change in what they show (user decision).
    - Done: the post, files, MapWrap topic, team, tab, ⚙ and account menus and History's menus use `render_menu` (`crates/warp_core/src/ui/menu.rs`); History's focus list keeps its scrolling rows in the shared card (`menu_card`).
    - One spacing for all of them, and a bar on the left marks the current choice, in place of History's "• " and highlighted row (user decisions).
    - The team menu's bar takes the theme accent, as the account menu's does.
11. UI-002 with COMP-004, area by area, one commit each (user decision):
    1. The base (the delay setting, delayed button tooltips, a shortcut per button) and the composer (COMP-004).
    2. The file view.
    3. The chat: its header, the post toolbar, threads and the right panel.
    4. The tool panel's pages.
    5. The tab bar and the window buttons.
    6. Settings and themes.
    7. Dialogs and sign-in.
    8. Calendar, MapWrap and the image viewer.
12. COMP-003, in four steps (user decision):
    1. The webapp's layout, the send button, and the in-place edit's Save and Cancel.
    2. The formatting keys, the Show/Hide formatting toggle and bar, saved in the webapp's preference; with formatting hidden, the buttons on the text's line (step 2c).
    3. The emoji button and Ctrl/Cmd+Alt+E.
    4. The send button's schedule menu and its custom time dialog (user decision: scheduling from the composer, as the webapp's split send button), in two commits (user decision): 4a the server call, the split button and the menu's times; 4b "Choose a custom time" with its dialog (a month grid and a time list) and Repeat weekly.
    - UI-003, found after step 3, is fixed before step 4, as an issue of its own (user decision).
13. CHAT-002, in three steps (user decision):
    1. Dragging to select text in a message, Ctrl+C, the post menu's Copy text as shown (the selection or the whole message) and Select all.
    2. Copy HTML and Copy Markdown; Ctrl+C puts the HTML beside the text.
    3. Save as… with the format chosen in the save dialog.
14. CHAT-004, which reuses CHAT-002's copy and save formats, in four steps (user decision):
    1. Selecting messages: Ctrl+click, Shift+click, how they look, what clears them, "not loaded" rows.
    2. Copying and saving them: the menu, the three formats with each message's author and time, Ctrl+C and Ctrl+S.
    3. The alternative keys Ctrl+Insert, Shift+Insert and Shift+Delete, wherever their main shortcuts work.
    4. The shortcuts of a message's own buttons (UI-002 step 3).

# Issues list

- [CAL-001](#cal-001-calendar-days-not-loaded-look-like-days-without-messages): Calendar days not loaded look like days without messages.
- [CHAT-001](#chat-001-my-status-on-my-own-messages-stays-away): My status on my own messages stays Away.
- [COMP-001](#comp-001-the-composer-has-no-right-click-menu): The composer has no right-click menu.
- [CHAT-002](#chat-002-message-text-cannot-be-selected): Message text cannot be selected.
- [COMP-002](#comp-002-typing-outside-the-composer-does-not-go-to-the-composer): Typing outside the composer does not go to the composer.
- [COMP-003](#comp-003-the-composer-has-no-send-button): The composer has no send button.
- [MAP-001](#map-001-loading-from-mapwrap-leaves-history-between-not-loaded): Loading from MapWrap leaves history between not loaded.
- [COMP-004](#comp-004-the-composer-buttons-have-no-tooltips): The composer buttons have no tooltips.
- [FILE-001](#file-001-esc-in-the-snippet-editor-types-a-character): Esc in the snippet editor types a character.
- [TAB-001](#tab-001-closing-a-file-tab-does-not-go-back-to-its-chat): Closing a file tab does not go back to its chat.
- [COMP-005](#comp-005-every-new-text-file-gets-the-same-name): Every new text file gets the same name.
- [UI-002](#ui-002-buttons-have-no-tooltips-with-their-shortcuts): Buttons have no tooltips with their shortcuts.
- [CHAT-003](#chat-003-hovering-other-messages-while-a-menu-is-open-moves-the-menu): Hovering other messages while a menu is open moves the menu.
- [CHAT-004](#chat-004-messages-cannot-be-selected): Messages cannot be selected.
- [UI-003](#ui-003-characters-missing-from-the-ui-font-show-as-boxes-on-windows): Characters missing from the UI font show as boxes on Windows.
- Action bar on message hover might appear clipped for the last message in view - add some spacer above composer, this also improves readability as it would better separate composer from chat.

## UI-001: Example of UI issue

- Reported: 2026-12-24
- Status: Open

### Description
Something is not updated.

### Steps to reproduce
1. Open a chat.
2. Click on something.

### Expected behavior
Text somehwere is updated.

### Resolution
Pending.

### Verification
Pending.

## CAL-001: Calendar days not loaded look like days without messages

- Reported: 2026-12-24
- Status: Fixed

### Description
Check what happens when not all messages are loaded but calendar shows dates starting with chat creation time - show them or not show, load on click for that date or load all up to it.

### Steps to reproduce
1. Open a long chat whose oldest messages are not in the cache.
2. Open History and its Calendar, and scroll to the top.
3. Click a day older than the oldest loaded message.

### Expected behavior
- The Calendar keeps showing the days and months from the chat's creation, so it is clear when the chat started.
- Days and months with no messages loaded yet look clearly different from days and months without messages, like the "not loaded" blocks in MapWrap.
- A partly loaded month is split by a diagonal from its bottom left corner to its top right corner: one half shows its heat, the other half the "not loaded" mark.
- The "not loaded" half is the one on the side of the days not loaded:
  - the top left half when the month's last day is loaded (the days not loaded come first);
  - otherwise the bottom right half.
- A partly loaded day is split the same way by a horizontal line: the top half is marked when the day's end is loaded, otherwise the bottom half.
- A click on a day or month that is not loaded, or partly loaded, loads that day (a month: its days), so the Calendar shows all its topics and its real heat.

### Analysis
- The Calendar runs from the channel's creation date (`create_at`) to today, as MatterLite-Calendar.md §10 specifies.
- `CalendarModel` in `crates/ml_chat/src/calendar.rs` takes the earliest of the creation date, the oldest loaded message and today as its first day.
- The days older than the oldest loaded message are one gap up to the creation date, with no count or heat.
- The Calendar marks days not loaded (`day_cell` and `hatch` in `crates/ml_chat/src/calendar_view.rs`), but more weakly than MapWrap does:
  - Week and Month: a faint fill (the muted colour at 14 %) with a dashed edge, and no stripes.
  - MapWrap's gap block (`paint` in `crates/ml_chat/src/map_wrap.rs`) has a dashed edge and a stripe every 4 px.
  - Year: a day not loaded is a square in the muted colour at 30 %, next to the faint squares of loaded days without messages.
  - All: a month is marked only when none of its days is loaded; a partly loaded month has no mark.
  - A partly loaded day gets a marked corner and a "+" after its count ("12+").
- A click on a gap day (`CalendarAction::OpenGap` → `HistoryEvent::ShowGap` → `ChannelView::show_gap_on` in `channel_map.rs`) only scrolls the chat to that gap's "not loaded" row.
- Nothing is loaded for the clicked day itself.
- The row of the gap above the newest stretch loads older pages by itself once it is near the viewport (`LOAD_MARGIN` in `channel_view.rs`), so the click can start loading from the newest stretch backwards.
- `Command::LoadAround` loads around a post, so loading "that date" needs a post of that date first, for example from a server search with `on:YYYY-MM-DD in:<channel>`.

### Open questions
None.

### Resolution
- Built in two steps (user decision): CAL-001a the marks, CAL-001b loading on click.
- CAL-001a, the marks:
  - Days and months not loaded are drawn as MapWrap draws its gaps: a faint fill, a dashed edge and a line every 4 px (`Calendar::not_loaded` in `crates/ml_chat/src/calendar_view.rs`), at every level: Week and Month (day cells), Year (the small squares) and All (months).
  - A partly loaded day says which part isn't loaded (`Gap::Part(Missing)` in `crates/ml_chat/src/calendar.rs`): its end is missing when a gap starts on it, after its last loaded message, and ends on a later day; else its start.
  - Its cell is split by a horizontal line: the top half hatched for a missing start, the bottom half for a missing end, the heat in the other half (`not_loaded_half`); the count keeps its "+".
  - A month is not loaded when none of its days is, and partly loaded when some are (`CalendarModel::month_gap`); a partly loaded month has its top left half hatched when its last day's end is loaded, else its bottom right half (`not_loaded_diagonal`).
  - The scene draws rectangles only, so a month's half is a staircase of 1 px rows, every fourth one darker as MapWrap's lines.
  - The tooltips say which part isn't loaded: "(earlier ones not loaded)", "(later ones not loaded)", and for a month "Not loaded", "Earlier days not loaded" or "Later days not loaded".
  - Before, a partly loaded day had a marked corner, a month was marked only when none of its days was loaded, and a Year square not loaded was only a darker square.
  - `docs/MatterLite-Calendar.md` §10: the marks.
  - Tests: `gaps_mark_days_not_loaded` extended with the missing halves and months (`crates/ml_chat/src/calendar_tests.rs`); `history_not_loaded_is_drawn_like_mapwrap_gaps`, `a_partly_loaded_day_marks_the_half_not_loaded` and `a_partly_loaded_month_marks_the_half_beyond_its_diagonal` (`crates/ml_chat/src/calendar_view_tests.rs`).
  - Tested: `cargo fmt`, `cargo clippy -D warnings` and `cargo test --workspace` on Windows.
  - Not tested: how it looks in the app, and on the Linux VM.
- CAL-001b, loading on click:
  - A click on a day or month not loaded, all of it or part of it, loads it, a month all its days (no cap; user decision): `Command::LoadSpan` with the span in ms (`HistoryPane::load_days` in `crates/ml_chat/src/history_pane.rs`, the day starts from `Zone::day_start_ms` in `crates/mm_store/src/items.rs`).
  - The server can't be asked for a date's posts, so the engine pages from the loaded history (user decision, over a server search for a message of the day): from the loaded stretch nearest the span by time, towards it, 200 posts a page, until no gap of the timeline is left in it (`span_job` in `crates/mm_sync/src/span.rs`, new; `Engine::continue_span` in `engine.rs`).
    - The posts between the stretch and the span are loaded too.
    - The walk goes on after its own page only, and ends when the next page would be the same as the last (nothing came).
    - A new click replaces the chat's walk.
    - `Job::Older` takes a page size, as `Job::Newer` does.
  - A partly loaded day or month still shows its first message in the chat, and loads the rest (user decision; `open_day`, `open_month`).
  - The Calendar shows the messages as they come, so its topics and heat become the real ones.
  - Tooltips: "Click: load this day", "Click: load this month".
  - Removed: the Calendar's `OpenGap`, the History pane's `ShowGap` and `ChannelView::show_gap_on`, which showed the gap's row in the chat; nothing else used them.
  - `docs/MatterLite-Calendar.md` §8 (the click) and §10.
  - Tests: `a_span_not_loaded_pages_from_the_nearer_stretch` and `the_newest_posts_not_loaded_page_after_the_newest_loaded` (`crates/mm_sync/src/span_tests.rs`); `a_day_starts_at_its_midnight_in_the_zone` (`crates/mm_store/src/items_tests.rs`).
  - Tested: `cargo fmt`, `cargo clippy -D warnings` and `cargo test --workspace` on Windows.
  - Not tested: live against a server, and on the Linux VM.

### Verification
Pending.

## CHAT-001: My status on my own messages stays Away

- Reported: 2026-12-24
- Status: Fixed

### Description
My status is not updated on my messages - have to go to another chat and back to make them change to online after being away.

### Steps to reproduce
1. Open a chat with my own messages in view.
2. Leave the app until my status becomes Away.
3. Use the app again, so the status goes back to Online.
4. Look at the status on my pictures in the chat.

### Expected behavior
- As in the webapp, my status goes back to Online within about a second of moving the mouse or typing after being Away.
- The idle time after which MatterLite stops reporting activity is a setting, 60 s by default, as in the Desktop App.
- As the Desktop App does, MatterLite reports only that the user is active, never inactive; Away is set by the server after inactivity.
- The setting is at the end of the Chats page, in a new sub-section "Status".
- It is a local setting in `settings.toml` and applies to every account: MatterLite can be signed in to more than one server, so a value saved to one account would be ambiguous.
- The status on my messages changes with it, without switching chats.

### Analysis
- A post's status comes from `store.statuses` when the chat's rows are built (`Author.presence` in `crates/ml_chat/src/timeline.rs`).
- A `status_change` WebSocket event updates `store.statuses` and gives `StoreDelta::StatusChanged` (`crates/mm_store/src/apply.rs`).
- A status fetch does the same (`Store::set_statuses` in `crates/mm_store/src/store.rs`).
- On that delta `ChannelView` rebuilds its rows when the user wrote or reacted to a shown post (`shows_user` in `crates/ml_chat/src/channel_view.rs`).
- The status is part of each post row's hash in `channel_view.rs`, so a rebuilt row is drawn again when its status changes.
- The server sends `status_change` only to the user whose status changed (docs/M1.md).
- So my own status comes from that event, and other users' statuses come from the status poll.
- The poll (`poll_statuses` in `crates/mm_sync/src/engine.rs`, about every 60 s) asks for my status too.
- The server sets an automatic Away back to Online only on a new WebSocket connection, a new post (`set_online`, on by default) or a status set by hand (`SetStatusOnline` in `server/channels/app/platform/status.go`).
- M4's acceptance saw bob's change to Do not disturb arrive live (docs/M4.md), which is the poll path.
- The webapp tells the server about activity:
  - The Desktop App reports activity (`DesktopApp.onUserActivityUpdate`), and the webapp sends `user_update_active_status` with `user_is_active` over the WebSocket.
  - The code is `updateActiveStatus` in `webapp/channels/src/components/logged_in/logged_in.tsx` and `userUpdateActiveStatus` in `webapp/platform/client/src/websocket.ts`.
  - The Desktop App (`src/main/UserActivityMonitor.ts` in mattermost/desktop) reads the system idle time (`powerMonitor.getSystemIdleTime()`) every second.
  - More than 60 s idle counts as inactive.
  - It reports active on the first tick after the user is back, then at most every 60 s while active; it never reports inactive.
  - The server (`userUpdateActiveStatus` in `server/channels/wsapi/user.go`) sets Online at once, and `status_change` brings it back to the client: hence about a second.
- MatterLite never sends `user_update_active_status`: `ClientAction::UserUpdateActiveStatus` exists in `crates/mm_model/src/ws.rs`, but nothing uses it, although WebApp.md §15 says to send it from the system's idle state.
- So after Away the server keeps my status Away until a new WebSocket connection, a post or a status set by hand, which is the likely cause.
- Whether the messages on screen also miss a status change is to be checked once the activity is sent.
- The webapp and the Desktop App have no setting for the idle time; the Desktop App's 60 s is fixed.
- The Chats page (`build_page` in `crates/ml_chat/src/settings_pages.rs`) has one section, "Tabs", with `ChatSettings` and `TabSettings` values; "Status" comes after it.
- `timeline_tests.rs` checks only the status read when rows are built (offline until known, none with "availability_status_on_posts" off).
- No test was found for a status change redrawing messages already shown.
- Switching chats shows the right status, so the store holds it by then.
- Either no `StatusChanged` arrives for my own change, or the rebuilt rows are not redrawn.
- Not reproduced yet.

### Open questions
None.

### Resolution
- MatterLite now tells the server the user is active, as the Desktop App does: `Command::ReportActive` sends `user_update_active_status` with `user_is_active: true, manual: false` over the WebSocket (`crates/mm_sync/src/engine.rs`); the server sets an automatic Away back to Online and sends `status_change`, which redraws my messages (`StoreDelta::StatusChanged`).
- The idle time is read every second, off the main thread (`Session::watch_activity` in `crates/ml_chat/src/session.rs`).
- `ActivityReporter` (`crates/ml_chat/src/activity.rs`) decides when to report, as the Desktop App's `UserActivityMonitor`:
  - less idle time than the setting counts as active;
  - activity is reported at once when the user is back, then at most every 60 s;
  - inactivity is never reported; the server sets Away after its `UserStatusAwayTimeout` (5 minutes by default) without a report.
- Every signed-in account is told (user decision).
- The idle time is the system's, so input in any app counts (user decision; `crates/warpui/src/idle.rs`, new):
  - Windows: `GetLastInputInfo` (the `windows` feature `Win32_UI_Input_KeyboardAndMouse` added to `crates/warpui/Cargo.toml`);
  - macOS: `CGEventSourceSecondsSinceLastEventType`;
  - Linux on X11: the XScreenSaver extension, `libXss` loaded at run time with `x11-dl`;
  - Linux on Wayland under GNOME: Mutter's `org.gnome.Mutter.IdleMonitor` `GetIdletime` over D-Bus (`zbus`).
  - Elsewhere, input in MatterLite's own windows, which the event loop notes (`idle::note_input` in `crates/warpui/src/windowing/winit/event_loop/mod.rs`).
  - Deviation: KDE on Wayland isn't read, since its `org.freedesktop.ScreenSaver` `GetSessionIdleTime` answers NotSupported there (kscreenlocker `interface.cpp`); it uses MatterLite's own input.
- The setting is `status.away_after_secs`, 60 by default, 10 to 3600, on the Chats page in a new last section "Status" ("Seconds idle before activity stops"; `crates/ml_chat/src/settings.rs`, `crates/ml_chat/src/settings_pages.rs`).
  - The page's number control has − and + buttons only, so it steps by 10 s below a minute, by 30 s up to 5 minutes, then by a minute (`away_after_step`); a value in `settings.toml` outside the range is clamped.
- `docs/MatterLite.md` §7.2: the outgoing `user_update_active_status`.
- Tests:
  - `activity_is_reported_on_return_and_then_once_a_minute` (`crates/ml_chat/src/activity_tests.rs`);
  - `the_idle_time_before_activity_stops_is_on_the_chats_page` and `the_idle_time_steps_by_more_as_it_grows` (`crates/ml_chat/src/settings_pages_tests.rs`);
  - `input_in_the_app_resets_its_idle_time` and, on Windows and macOS, `the_system_idle_time_can_be_read` (`crates/warpui/src/idle_tests.rs`).
- Tested: `cargo fmt`, `cargo clippy -D warnings` and `cargo test --workspace` on Windows (the system idle time read); `cargo clippy -D warnings` and the `warpui` and `ml_chat` tests on the Linux VM, the idle time read from GNOME's Mutter over the VM's Wayland session bus.
- Not tested: live against a server (Away needs 5 minutes without input), X11's XScreenSaver, and macOS (not built).

### Verification
Pending.

## COMP-001: The composer has no right-click menu

- Reported: 2026-12-24
- Status: Fixed

### Description
No popup menu in composer to paste or copy anything.

### Steps to reproduce
1. Open a chat.
2. Right-click in the composer.

### Expected behavior
- A right-click opens a menu at the pointer with Cut, Copy, Paste and Select all.
- Each item appears only when it can be done:
  - Cut and Copy only with text selected (Cut only where the text can be edited);
  - Paste only with text to paste, where the text can be edited;
  - Select all always, even when there is no text to select.
- The menu is in every text field, and in a file tab or the right panel's file view, while viewing or editing the file.

### Analysis
- The composer is an `EditorView` (`crates/ml_editor/src/EditorView.rs`), which has Copy, Cut and Paste actions on keys but no menu.
- `EditorView` is also every one-line field (search, Ctrl+K, Settings, dialogs), so a menu there would serve them all.
- The post menu (`crates/ml_chat/src/post_menu.rs`) and `Dismiss` with its anchor (`crates/warpui_core/src/elements/gui/dismiss.rs`) are the pattern for a menu at the pointer.
- The file view (`FileView` in `crates/ml_file_views/src/view.rs`) has a text model of its own (`crates/ml_file_views/src/model.rs`), with Copy, Cut, Paste and Select all on keys and no right-click handling.
- So the menu is needed in two views, best built once and given what each view can do.
- Paste can check for text with `ctx.clipboard().read()`, as `EditorView`'s paste does.

### Open questions
None.

### Resolution
- One text menu for both views (`crates/ml_editor/src/text_menu.rs`): `offered` gives the items for what the text allows (`TextOffer`), and `with_text_menu` draws the open menu over the host at the pointer, closed by a click outside.
  - Cut and Copy with text selected, Cut only where the text can be changed; Paste with something to paste where the text can be changed; Select all always.
  - Each item shows its keys: Ctrl/Cmd+X, C and V, which can't be changed, and Select all's as bound now.
- Every text field (`EditorView` in `crates/ml_editor/src/EditorView.rs`): its element opens the menu on a right-click over the text (`EditorAction::OpenMenu`).
  - The field takes the keyboard as on a click; a right-click outside the selected text first moves the cursor there, as browsers do, so Paste puts the text at the pointer (user decision).
  - Paste is offered for text, and in the composer, which takes the paste itself, also for a copied image or files, which it attaches as Ctrl/Cmd+V does (user decision).
  - A password field offers no Cut or Copy.
- The file view (`FileView` in `crates/ml_file_views/src/view.rs`), in a file tab or the right panel: the same menu, Copy and Select all while viewing, Cut and Paste too while editing, with the same cursor rule.
  - Warp's rich text element passes the pointer's position to `RichTextAction::right_mouse_down` (`crates/warp_editor/src/render/element/mod.rs`); a right-click past the text, under its last line, opens the menu too.
- Esc closes the open menu and goes no further: it doesn't close the file, clear the selection or reach Vim (user decision: no arrow keys or keyboard opening yet).
- The menus' shared look (`crates/warp_core/src/ui/menu.rs`): `MenuItem`, `render_menu` and `menu_states`; the other menus move to it in the next step of the plan (user decision).
- The shortcut labels moved from `ml_workspace::keybindings` to `crates/warp_core/src/ui/shortcut.rs`, so text fields can show them; `keybindings` re-exports them.
- `docs/MatterLite.md`: §10.5 (Text menu) and §14.2.
- Tests:
  - `each_item_is_offered_only_when_it_can_be_done` and `the_fixed_keys_read_like_the_other_menus` (`crates/ml_editor/src/text_menu_tests.rs`);
  - `a_right_click_offers_what_can_be_done_with_the_text`, `a_read_only_text_offers_only_copy_and_select_all`, `copied_files_can_be_pasted_where_the_parent_takes_the_paste` and `esc_closes_the_text_menu_and_goes_no_further` (`crates/ml_editor/src/EditorView_tests.rs`);
  - `a_right_click_offers_copy_while_viewing_and_more_while_editing` (`crates/ml_file_views/src/view_tests.rs`).
- Tested: `cargo fmt`, `cargo clippy -D warnings` and `cargo test --workspace` on Windows.
- Not tested: live in the app (where the menu is drawn, a right-click on a real clipboard), and on the Linux VM.

### Verification
Pending.

## CHAT-002: Message text cannot be selected

- Reported: 2026-12-24
- Status: Fixed

### Description
Selecting text of a message is not implemented.

### Steps to reproduce
1. Open a chat.
2. Drag the pointer across the text of a message.

### Expected behavior
- A drag selects text within one message only, and Ctrl+C copies it.
- The message's menu (the post menu, from More or a right-click) gets Copy HTML and Copy Markdown next to Copy text, and Save as text, HTML or Markdown.
- Copy text copies the text as shown, not the Markdown as today.
- Saving is one "Save as…" item, with the format chosen in the save dialog where the system allows it.
- Where it doesn't, the format comes from the extension typed: `.txt`, `.html` or `.md`.
- With text selected in the message, every copy and save item takes only the selected text, in its format.
- Without a selection, they take the whole message.
- Select all selects the message's text.

### Analysis
- Messages are drawn with WarpUI `Text` elements.
- WarpUI has `SelectableArea` (`crates/warpui_core/src/elements/gui/selectable_area.rs`), and `Text` can be selectable inside one, but no MatterLite view uses it.
- Today a message's text is copied whole with the post menu's "Copy text" (`crates/ml_chat/src/post_menu.rs`), which copies the message's Markdown (`post.message`, in `channel_view.rs`).
- MatterLite has no Markdown to HTML conversion yet; the clipboard can hold HTML next to the text (`ClipboardContent.html` in `crates/warpui_core/src/clipboard.rs`).
- The save dialog exists: `FileView::save_as` uses `open_save_file_picker`.
- A right-click on a message opens the post menu today, so the two menus have to be told apart or joined.
- CHAT-004 wants the same copy and save formats for selected messages.
- WarpUI's save dialog takes a default file name and folder only (`SaveFilePickerConfiguration` in `crates/warpui_core/src/platform/file_picker.rs`), so a format choice needs file type filters added to it on each platform.

### Open questions
None.

### Resolution
Built in the three steps of the plan.

Step 1, selecting and copying the text as shown:
- A drag selects text within one message; a double click selects a word and a triple click a line; a new selection takes the place of another message's; a click, Esc or typing (which goes on to the composer) takes it away.
- Each message's text is drawn in a WarpUI `SelectableArea` (`selectable_message` in `crates/ml_chat/src/channel_view.rs`), which paints the selection in its texts.
  - What is copied doesn't come from the drawn characters but from the message's document: the message's texts and images are wrapped (`SelectableText`, `SelectableImage` in `crates/ml_chat/src/text_selection.rs`) and answer the area with records naming their leaf of the document and the characters selected in it; the view reads them back (`decode`, `ChannelAction::TextSelected`) and keeps which message has what selected (`TextSelections`).
  - The renderer numbers the leaves as it draws them (`MessageRenderer::leaves`; a run of inline spans, a code block, a formula block), in the order `MessageDoc::slice` walks them (`crates/mm_render/src/selection.rs`), and draws every span's text through `Span::shown`, so a text's characters are the document's.
  - `MessageDoc::slice` cuts the document down to the selected characters, keeping the blocks around them: a paragraph's selected words with their styles, the list items and table rows with something selected, the selected lines of a code block; an emoji or a formula is taken whole. Steps 2 and 3 write the same cut document as HTML and Markdown.
  - An emoji or formula image is selected when the selection runs from before its middle to after it, and is highlighted then.
- WarpUI additions (`PROVENANCE.md`): `Text::selected_chars`, `SelectionHandle::select_all`, `Wrap` and MatterLite's Markdown table take part in a selection (`elements/gui/selectable_children.rs`).
- Ctrl/Cmd+C with the chat having the keyboard (`chat:copy`, on the Shortcuts page) copies the selected text as shown (`MessageDoc::text_as_shown`): no Markdown, list items behind their bullets or numbers, a table's cells apart by tabs, a standard emoji as its character and a custom one as `:name:` (user decision). Without a selection the key goes on to the composer, as before.
  - A click on a message's text gives the chat the keyboard, as a click elsewhere in it does.
- The post menu: Copy text copies the text as shown, the selected part when the message has a selection, else all of it (it copied the Markdown before); Select all selects the message's text (user decision: in the menu; Ctrl+A keeps going to the composer).
- A right-click keeps the selection and opens the post menu, so the two menus are one.
- `docs/MatterLite.md` §10.4.
- Tests: `the_text_as_shown_has_no_markdown`, `leaves_are_counted_in_reading_order`, `a_selection_keeps_its_part_of_each_block`, `code_and_tables_are_cut_by_lines_and_cells` (`crates/mm_render/src/selection_tests.rs`); `records_are_read_back_whatever_is_between_them`, `an_image_is_selected_from_before_its_middle_to_after_it` (`crates/ml_chat/src/text_selection_tests.rs`); the post menu's tests have Select all.
- Tested live on Windows against the Entry test server: a drag in a message highlights its text and stops at the message's end when it goes on into the next one; a drag from a heading into a table highlights the headings, the text with its emoji, the quote, the lists and the cells; a right-click keeps the selection and opens the menu with Select all, which highlights the whole message; Esc takes the selection away.
- Not tested: what lands on the clipboard (Ctrl+C and Copy text), live: the clipboard held files of the user's at the time, which a copy would have replaced; a double and a triple click; a selection ending in a code block; on the Linux VM.

Follow-up to step 1 (reported 2026-12-28): one message's selection stayed while another's was being marked.
- A `SelectableArea` tells the view what is selected only when the button is let go, and the pressed message's area takes the press, so the other messages' areas don't see it and keep their selections; the view cleared them only at the drag's end.
- A press on a message's text now tells the view at once (`ChannelAction::TextPressed`, from `selectable_message`), which clears the other messages' selections (`TextSelections::begin`).
- A press in the message that has the selection no longer clears that message's own area a second time (`TextSelections::deselect`): the area had cleared itself and started the new drag, which the second clearing ended, so a new drag in the same message selected nothing.
- `Picked` and `TextSelections` moved from `channel_view.rs` to `crates/ml_chat/src/text_selection.rs`.
- Test: `a_press_in_a_message_takes_the_other_messages_selections_away` (`crates/ml_chat/src/text_selection_tests.rs`).
- Tested live on Windows against the Entry test server, with the window captured while the button was held: with text selected in one message, a drag in the next one shows only its own selection; a new drag in the message that has the selection selects the new text.

Step 2, copying as HTML and as Markdown:
- The post menu has Copy HTML and Copy Markdown after Copy text; each takes the selected part of the message, or all of it (`Copied` in `crates/ml_chat/src/message_copy.rs`, built by `ChannelView::copied`).
- What each copy puts on the clipboard (user decision; `CopyFormat`):
  - Copy text: the text as shown, alone;
  - Ctrl/Cmd+C: the text as shown with the same selection as HTML beside it, as a browser copies, so a rich editor pastes the formatting and a plain one the text;
  - Copy HTML: the HTML, with its markup as the text, so a rich editor pastes the formatting and a plain one the tags;
  - Copy Markdown: the Markdown as text.
- The HTML and the Markdown are written from the message's document (`MessageDoc::to_html`, `MessageDoc::to_markdown` in `crates/mm_render/src/export.rs`), so a selected part is written like a whole message.
  - Both walk a run of spans as events: bold, italic and struck text open and close once around the spans that share them, and a link's spans stay in one link.
  - The HTML is a fragment of plain tags: `p`, `h1`–`h6`, `strong`, `em`, `del`, `code`, `a`, `br`, `blockquote`, `ul`, `ol` (with `start`), `pre` with `code class="language-…"`, `table` (a column's alignment as `align`), `hr`, `img` for an inline image; a task is a disabled checkbox, as GitHub's Markdown writes it; an emoji is written as in the copied text; code has no syntax colours; a formula is its TeX.
  - The written Markdown reads back as the same message: text that Markdown would take for markup is escaped (only where it would: `snake_case`, `2 * 3` and `a < b` stay as they are); mentions, channels, hashtags and emoji are written as they were typed; a list has `-` bullets, code is fenced, an address that links by itself is written alone.
- Three settings on the Chats page, in a section "Copying messages", choose how they are written (user decision: each choice a setting; the defaults are the first of each):
  - "Copied HTML" (`chats.copy.html_style`): plain tags, or tags with light styles: table borders and padding, a bar beside quotes, a grey background and a monospace font on code;
  - "Channels and people in copied HTML" (`chats.copy.html_links`): plain text, or links with the webapp's addresses (user decision: channels and people): a `~channel` to `{site}/{team}/channels/{name}`, an `@mention` of a person to `{site}/{team}/messages/@{username}`; `@channel`, `@all`, `@here` and hashtags have no address and stay text;
  - "Copied Markdown of a whole message" (`chats.copy.markdown`): as typed (`post.message`), or written again from what is shown. A selected part, and a system message, which nobody typed (`mm_render::typed_source`), are always written again.
- Step 3's Save as… and CHAT-004 follow the same settings.
- `docs/MatterLite.md` §10.4.
- Tests: `a_message_is_written_as_html`, `html_keeps_marks_links_and_lists`, `html_links_channels_and_people_when_asked`, `styled_html_brings_borders_and_code_colours`, `a_message_is_written_as_markdown`, `markdown_reads_back_as_the_same_document`, `text_that_reads_as_markdown_is_escaped` (`crates/mm_render/src/export_tests.rs`); `each_copy_puts_its_format_on_the_clipboard`, `the_settings_choose_how_html_and_markdown_are_written` (`crates/ml_chat/src/message_copy_tests.rs`); `how_messages_are_copied_is_on_the_chats_page` (`crates/ml_chat/src/settings_pages_tests.rs`); the post menu's tests have the two items.
- Tested live on Windows against the Entry test server, reading the clipboard's formats after each copy:
  - Copy HTML of a message: the text is the markup and the HTML format holds the same fragment;
  - Copy Markdown and Copy text: text only;
  - Ctrl+C on a dragged selection: the selected words as text, with `<p>…</p>` of them as HTML;
  - the Chats page shows "Copying messages" with its three choices, and choosing the second of each writes `[chats.copy]` with `html_style = "styled"`, `html_links = true`, `markdown = "rewritten"` to `settings.toml`;
  - with them, Copy HTML of the showcase post has the styles on its inline code, quote, table and code blocks and `~dev` as a link to `{SiteURL}/matterlite/channels/dev`, and Copy Markdown writes the whole post again (headings, marks, the nested and the task lists, the table with its alignments, the fenced code and formula).
- Not tested: pasting into a rich editor (Word, mail); an `@mention` of a person as a link, live (the unit test covers it); on the Linux VM and on macOS, where the clipboard's HTML goes through other code.

Step 3, Save as…:
- The post menu has Save as… after Copy Markdown: it asks where to save the selected part of the message, or all of it, and writes it there (`ChannelView::save_message`).
- The format is the one the file's extension names (`SaveFormat::of` in `crates/ml_chat/src/message_copy.rs`): `.html` or `.htm` HTML, `.md` or `.markdown` Markdown, any other text. So the type picked in the dialog and the extension typed are one rule.
- The save dialog offers Text, HTML and Markdown (`SaveFormat::file_types`), text first:
  - WarpUI's save picker takes file types now (`SaveFileType`, `SaveFilePickerConfiguration::with_file_types`; `PROVENANCE.md`), which the winit platform passes to the dialog as filters;
  - Windows lists them under "Save as type" and gives the file the picked type's extension, also when another one is typed (`typed.md` with Text picked is saved as `typed.md.txt`: the dialog's own rule);
  - Linux shows them as file filters; the dialog asks again for a name without one of their extensions, so the format is the extension typed;
  - macOS has its own save panel code, which is unchanged (user decision): the format is the extension typed. Open: a format list in the macOS save panel, for when macOS is built.
- The dialog suggests the chat's name with the message's date and time, `Dev 2026-12-27 1130.txt` (user decision), made safe for a file name, and opens in the download folder when one is set; it always shows, since the format is picked in it.
- The file starts with a line naming the author and the message's date and time (user decision): the author as the chat shows them, in bold where the format has bold, the date as `2026-12-27` and the time as the chat shows it.
- A saved HTML file is a whole page (user decision; `mm_render::html_page`): doctype, UTF-8 named as its character set, the suggested name as its title, the line and the message in its body. Copy HTML stays a fragment.
- The files are UTF-8 with `\n` line ends; the "Copying messages" settings apply to them as to the copies.
- A file that can't be written shows why in the errors over the chat (`ChannelEvent::SaveFailed`).
- `docs/MatterLite.md` §10.4.
- Tests: `the_save_dialog_suggests_the_chat_and_the_time`, `the_files_extension_names_the_format`, `a_saved_message_is_under_its_author_and_time` (`crates/ml_chat/src/message_copy_tests.rs`); `a_page_wraps_a_fragment_for_a_file` (`crates/mm_render/src/export_tests.rs`); the post menu's tests have the item.
- Tested live on Windows against the Entry test server, with the download folder set to a scratch folder:
  - the dialog opens there with `Dev 2026-12-09 2345.txt` and "Text (*.txt)"; saving writes the author's line and the text as shown;
  - picking HTML in the type list changes the name to `.html`, and the file is a whole page with the line and the message;
  - with text selected in the message, picking Markdown saves the line and only the selected lines;
  - `typed.md` with Text picked is saved as `typed.md.txt`, as text;
  - Esc in the dialog writes nothing.
- Not tested: on the Linux VM (the filters and the extension typed) and on macOS; a file that can't be written.

### Verification
Pending.

## COMP-002: Typing outside the composer does not go to the composer

- Reported: 2026-12-24
- Status: Fixed

### Description
Move back to composer on typing text automatically and don't miss first typed character.

### Steps to reproduce
1. Open a chat.
2. Click a message, so the composer loses the focus.
3. Type a letter.

### Expected behavior
- Typing while the chat has the focus goes to the composer: the character is typed at the composer's last cursor position, and the composer takes the focus.
- No typed character is lost, the first one included.
- Typing elsewhere (other panes, text fields) is not redirected.
- While a menu is open, typing is not redirected.
- After a click on MapWrap, typing is redirected too.
- Ctrl+V while the chat has the focus pastes into the composer.
- To be consistent, every key press the chat doesn't use itself goes to the composer the same way: typed characters, Ctrl+V, Ctrl+A, the formatting shortcuts (COMP-003) and the other text keys.
- Keys the chat uses stay with it, for example Esc (CHAT-004) and Ctrl+C with messages selected.

### Analysis
- `ChannelView` (`crates/ml_chat/src/channel_view.rs`) has no handler that passes typed characters (`Event::TypedCharacters`) on to the composer.
- The webapp does this in `shouldFocusMainTextbox` (`webapp/channels/src/utils/post_utils.ts`), called on every key press by `use_textbox_focus.tsx`.
- It moves the focus for a single printable key without Ctrl, Alt or Cmd, and for Ctrl+V.
- It keeps the focus where it is in inputs, text areas and editable text, and for Space on a button or link.
- A left click anywhere in the chat's column, MapWrap included, focuses the chat view itself (`ChannelAction::Focus` sets `focus_timeline`), so the composer loses the keyboard.
- Otherwise a focused `ChannelView` passes the focus on to the composer (`on_focus`).
- WarpUI tries a key press first against the bindings of the focused view and its parents (`dispatch_keystroke` in `crates/warpui_core/src/core/app.rs`).
- A key no binding takes then reaches the elements as `Event::KeyDown` (`EventHandler`'s keydown callback in `crates/warpui_core/src/elements/gui/event_handler.rs`).
- A printable character is then sent as `Event::TypedCharacters` (`crates/warpui_core/src/event.rs`).
- So the chat view can catch the keys it doesn't use at that point and hand them to the composer after focusing it.

### Open questions
None.

### Resolution
- The chat view's root element passes keys and text on to the composer while the chat view itself has the keyboard (after a click on a message or on MapWrap) and no menu or picker is open (`ChannelView::render` in `crates/ml_chat/src/channel_view.rs`); a field of the chat with the keyboard (the composer, an edit, a name) and other panes keep theirs.
  - Typed text: the composer takes the keyboard and the text, at its cursor, so the first character isn't lost (`ChannelAction::TextToComposer`, `ComposerView::take_text` in `composer_view.rs`, `EditorView::type_text` in `crates/ml_editor/src/EditorView.rs`, Vim mode included).
  - Keys: a key no shortcut of the chat takes is sent on to the composer's text field as if pressed there, so its shortcuts take it: Ctrl/Cmd+V, +A, +X, +Z and the others, Backspace, Delete, the arrows, Home and End (`ChannelAction::KeyToComposer`, `goes_to_composer`; user decision).
  - Not passed on: Enter, which would send the draft, and Tab, which moves between controls (user decision).
  - Ctrl+Alt on Windows and Linux is AltGr, which types characters on many keyboards: those keys aren't claimed, and what they type comes as text, which goes on (user decision). The composer's Ctrl+Alt shortcuts (COMP-003's formatting keys) are to be sent on when COMP-003 adds them.
  - Keys the chat uses stay with it: Esc, PageUp/PageDown and the others bound to the chat are matched before this.
- WarpUI's `EventHandler` gets an `on_typed_characters` callback for text no descendant took (`crates/warpui_core/src/elements/gui/event_handler.rs`).
- `docs/MatterLite.md` §10.5: a row in the keyboard table.
- Tests:
  - `text_and_keys_from_another_view_act_as_if_typed_here` (`crates/ml_editor/src/EditorView_tests.rs`): text goes in at the kept cursor, and a shortcut sent to a field without the keyboard acts;
  - `keys_the_chat_doesnt_use_go_to_the_composer_but_enter_and_tab` (`crates/ml_chat/src/channel_map_tests.rs`).
- Tested: `cargo fmt`, `cargo clippy -D warnings` and `cargo test --workspace` on Windows.
- Not tested: live in the app, and on the Linux VM.

### Verification
Pending.

## COMP-003: The composer has no send button

- Reported: 2026-12-24
- Status: Fixed

### Description
Add send button.

### Steps to reproduce
1. Open a chat.
2. Look at the composer.

### Expected behavior
- The buttons work as in the Mattermost app.
- A send button sends the message, as Enter does, and is disabled while there is nothing to send.
- While a posted message is being edited, the button is Save.
- An emoji picker button opens the picker for the message (Ctrl+Alt+E).
- A Show Formatting / Hide Formatting button (Ctrl+Alt+T) shows or hides a formatting bar.
- The bar has the webapp's buttons and shortcuts:
  - Bold (Ctrl+B), Italic (Ctrl+I), Strikethrough (Shift+Alt+X), Heading (no shortcut), Link (Ctrl+Alt+K), Code (Ctrl+Alt+C), Quote (Shift+Alt+9), Bulleted list (Shift+Alt+8), Numbered list (Shift+Alt+7);
  - on macOS ⌘ in place of Ctrl and ⌥ in place of Alt.
- Whether the bar is hidden is saved in the webapp's preference, so both apps share it.

### Analysis
- The composer's row (`ComposerView::render` in `crates/ml_chat/src/composer_view.rs`) holds the editor, the Vim badge, and the snippet and attach buttons.
- A send button would go after the attach button.
- The webapp's is `webapp/channels/src/components/advanced_text_editor/send_button/send_button.tsx`.
- The webapp's emoji button opens its picker (`use_editor_emoji_picker.tsx`), shortcut Ctrl+Alt+E (`msgShowEmojiPicker`).
- Show Formatting / Hide Formatting (`toggle_formatting_bar.tsx`) shows or hides the formatting bar (`formatting_bar/`: bold, italic, strike, heading, link, code, quote, bulleted and numbered list), shortcut Ctrl+Alt+T.
- The webapp keeps the bar hidden or shown in the `advanced_text_editor` preference category, per composer: `post` in a channel, `comment` for a reply in the thread pane, `edit` for an edit there (`getFormattingBarPreferenceName` in `advanced_text_editor.tsx`).
- The shortcuts are the webapp's `keyboard_shortcuts.ts` (`components/keyboard_shortcuts/keyboard_shortcuts_sequence/`).
- MatterLite edits a posted message in place in its row, with an editor of its own (M4), so the Save button belongs to that editor.
- MatterLite's emoji picker (`EmojiPickerView` in `crates/ml_chat/src/emoji_picker.rs`) is used for reactions only, and the composer has no formatting keys or bar.

### Open questions
None.

### Resolution
Built in the four steps of the plan.

Step 1, the layout and the send button:
- The composer has the webapp's layout (user decision): the text on top, the buttons in a row under it, at its right: new text file, attach files and send (`ComposerView::render` in `crates/ml_chat/src/composer_view.rs`).
- The send button (`render_send_button`, `ComposerAction::Send`) sends the text as it is, as Enter does, through the same path (`send_message`): a command runs, a message goes with the ready attachments, a too long one says so.
  - It is faded and does nothing while there is nothing to send: no text and no attachment, or uploads still running (`can_send`); the composer redraws when its text turns blank or not.
  - Its tooltip "Send now" shows Enter, or Ctrl/Cmd+Enter with the "Send messages on Ctrl+Enter" preference.
  - A paper plane icon of MatterLite's own (`assets/matterlite/svg/send.svg`, `Icon::Send`).
- The in-place edit (`edit_box` in `crates/ml_chat/src/channel_view.rs`) has Cancel and Save buttons beside its keys' hint, as the webapp's inline edit (user decision); Save saves the text as it is (`save_edit_now`, `save_edited`), Cancel stops editing.
- `docs/MatterLite.md` §10.4 (editing a post) and §13.
- Tests: none new; the composer view needs a signed-in session, which the tests don't build.
- Not tested: live in the app, and on the Linux VM.

Step 2a, the formatting keys (step 2b: the Show/Hide formatting toggle and the bar):
- `crates/ml_editor/src/markdown_format.rs`: the webapp's `applyMarkdown` ported to Rust (Bold, Italic, Strikethrough, Heading, Link, Code, Quote, Bulleted and Numbered list), adding the Markdown or taking it away as the webapp does; its 32 test cases pass (`markdown_format_tests.rs`).
  - Two changes: a selection starting with a line break no longer repeats the text before it, and the offsets stay within the text and on its characters.
- `EditorAction::Format` and `EditorView::format_markdown`: the changed part of the text is replaced as a paste is (no closing bracket added), one step to undo, and the selection follows the webapp's (a link's `url` selected).
- The shortcuts, the webapp's keys (`FORMATTING` and `init` in `composer_view.rs`), in the Text editing group, in editors that set `MARKDOWN_FORMATTING`: the composer, the thread's and the in-place edit (`editor_options`).
  - Shift+Alt+9, 8 and 7 are bound as the symbols a US keyboard types with them (`shift-alt-(`, `*`, `&`), which the Shortcuts page shows as 9, 8 and 7.
- The chat passes a Ctrl+Alt key on to its composer when it is a formatting shortcut's, as bound now (`is_formatting_key`; COMP-002's open point).
- `PROVENANCE.md`: two rows; `docs/MatterLite.md` §13.
- Tests: `the_webapps_cases_give_the_webapps_results` and three more (`crates/ml_editor/src/markdown_format_tests.rs`), `formatting_changes_the_selection_in_place_as_one_undo_step` (`EditorView_tests.rs`), `the_formatting_shortcuts_have_the_webapps_keys_and_reach_the_composer` (`settings_shortcuts_tests.rs`); the default shortcuts still have no conflicts.
- Not tested: live in the app; on macOS, where Alt+Shift types other characters (the keys may not reach the bindings), and on the Linux VM.

Step 2b, the formatting bar (`crates/ml_chat/src/formatting_bar.rs`):
- The composer's button row (`composer_view.rs`) and the in-place edit's (`edit_box` in `channel_view.rs`) have the bar's buttons at the left, while it shows, and the "Aa" button at the right: "Show formatting" or "Hide formatting", with Ctrl/Cmd+Alt+T (`formatting:toggle_bar`, `EditorAction::ToggleFormattingBar`).
- Each button has Mattermost's icon (`assets/matterlite/svg`, user decision; `PROVENANCE.md`) and a tooltip with its name and keys, and formats the editor's selection.
- As many buttons show as fit the editor's width by the webapp's thresholds (9, 5, 2 or 1, narrower in a thread, `fitting`), the width from the editor box's position in the last frame; the rest are in a ⋯ menu with their icons and keys (user decision).
- Whether the bar shows is the webapp's preference (`advanced_text_editor`: `post`, `comment` or `edit`, as `getFormattingBarPreferenceName`), saved with `Command::SavePreferences`; shown unless the preference hides it, as in the webapp; the composer redraws when preferences change.
- The chat passes Ctrl/Cmd+Alt+T on to its composer too.
- Tests: `the_bar_shows_as_many_buttons_as_the_webapp_for_the_width` (`crates/ml_chat/src/formatting_bar_tests.rs`); the formatting shortcuts' test checks the toggle's keys.
- Not tested: live in the app (the bar, the ⋯ menu, the preference shared with the webapp), and on the Linux VM.

Step 2c, one line with formatting hidden (reported after step 2b: "When formatting is hidden the layout of the composer goes to single line in webapp but in MatterLite it only hides the formatting buttons."):
- With formatting hidden the editor's buttons go on the text's line, at its right and bottom, while the text is short, as the webapp's (`showFormattingSpacer` and `handleWidthChange` in `advanced_text_editor.tsx`): `TextWithTools` in `crates/ml_chat/src/text_with_tools.rs`, a layout element.
  - The buttons go under the text, at its right, when the text written on one line (its line breaks as spaces) reaches them (`fits_beside`), and always in a thread's composer and edit, as the webapp's `isRHS || isThreadView`.
  - The text's width is the sum of its glyphs' advances in the editor's font (`EditorView::one_line_width`), asked at each layout, so the layout follows the typing without the composer or the chat drawing again.
  - A single line of text is centred on the buttons; more lines start at the top with the buttons at the bottom.
- Attached files don't put the buttons under the text as the webapp's attachment previews do: MatterLite's chips are outside the box (user decision).
- The in-place edit follows the same rule with its "Aa" and emoji buttons; Cancel and Save stay in its footer (user decision).
- The formatting bar places the text and the buttons for both editors now (`FormattingBar::render_field`: the bar's row under the text, or `TextWithTools`); the composer and the edit give it their editor and their buttons after "Aa".
- `docs/MatterLite.md` §13.
- Tests: `the_buttons_go_beside_the_text_until_it_reaches_them` (`crates/ml_chat/src/text_with_tools_tests.rs`); `one_line_width` has none, as the test platform's glyphs have no width.
- Tested live on Windows against the test server, in a channel's composer: empty and with a short text the buttons are on the text's line; a text reaching them moves them under it; the emoji button opens the picker over it from there and the picked emoji is drawn in colour (UI-003); showing formatting brings the bar's row back; the edit of a long message has its buttons under the text.
- Not tested: a short edit, a thread's composer and edit (always under), and on the Linux VM.

Step 3, the emoji button:
- The composer's row has an emoji button between attach files and send, as the webapp's (user decision); the in-place edit has one after its "Aa" button (`EmojiButton` in `composer_view.rs`, `edit_box` in `channel_view.rs`).
  - Its tooltip "Emoji" shows Ctrl/Cmd+Alt+E, the webapp's key (`chat:emoji_picker`, `EditorAction::ShowEmojiPicker`), in the Text editing group; the chat passes the key on to its composer too.
  - It shows while the chat takes messages and the server has the picker on (`EnableEmojiPicker`).
  - The webapp's unlisted Ctrl+Shift+E isn't bound: it splits a pane down in MatterLite.
- The button and the key open the chat's emoji picker (`open_message_picker`): above the button, right edges aligned, or below an edit's button in the chat's upper half (user decision); a click on the button while it is open closes it.
  - What the picker is open for is now a reaction, the composer or the edit (`Picking` in `channel_view.rs`).
- A picked emoji goes in place of the selection as the webapp's `insertTextAtCaret` does (user decision): a system emoji as its character, a custom one as `:name:` (`PickerEmoji::in_message`), with a space before it unless it starts the text or follows white space, and a space after it (`EditorView::insert_spaced`), one step to undo.
  The keyboard goes back to the editor.
- The emoji moves up in Recently Used when it is picked, as a reaction's does (user decision; the webapp counts only `:name:` emoji when the message is sent): `Command::UseEmoji`, which shares the reaction's code in the engine (`use_emoji` in `crates/mm_sync/src/engine.rs`).
- `docs/MatterLite.md` §13.
- Tests: `an_emoji_goes_in_place_of_the_selection_with_the_webapps_spaces` (`EditorView_tests.rs`), `a_message_gets_a_system_emojis_character_and_a_custom_ones_name` (`emoji_picker_tests.rs`); the formatting shortcuts' test checks the emoji key and that the chat passes it on.
- Not tested: live in the app (the button, the picker's place over the composer and an edit, how a Unicode emoji looks in the editor, Recently Used), and on the Linux VM.

Step 4a, scheduling with the menu's times (step 4b: "Choose a custom time" and its dialog, with Repeat weekly):
- On a server that schedules posts (`Store::scheduled_posts_enabled`: licensed, `ScheduledPosts` on) the send button is a split button, as the webapp's (`render_send_button` in `composer_view.rs`): its right half, "Schedule message" (`chat:schedule_message`, without keys as in the webapp), opens a menu over it; it is faded with the send half while there is nothing to send. Elsewhere the send button is as before.
- The menu (`render_schedule_menu`, the shared menu look) has the webapp's fixed times by the day of the week (`offers` in `crates/ml_chat/src/schedule.rs`, after `CoreMenuOptions`): Tomorrow at 9:00 AM and Monday at 9:00 AM, Monday only on Friday and Saturday, tomorrow only on Sunday, "Next Monday" on a Monday; on my clock and in my time format.
  - In a DM with a person (not a bot, not myself) each has the teammate's time beside it ("8:00 AM bob's time", `teammate_time`; UTC for a teammate without a timezone, as the webapp) (user decision).
  - The recently used custom time (`scheduled_posts/recently_used_custom_time`, `recent_offer`) follows, while it is ahead, was chosen in the last thirty days and isn't one of the fixed times; it is set by the webapp until step 4b.
  - Esc and a click elsewhere close the menu.
- A choice schedules the message as typed, with the ready attachments (`ComposerView::schedule`, `Command::SchedulePost`); its text isn't run as a slash command, as in the webapp.
  - The engine saves it with `POST /posts/schedule` (`create_scheduled_post` in `crates/mm_api/src/client.rs`, `schedule_post` in `crates/mm_sync/src/engine.rs`) and answers with `Event::Scheduled`.
  - The field empties when the server has the message (the chat doesn't jump to its end); when another chat shows by then, the draft of the chat it was written in goes. The server's error shows under the box and the text stays.
- A line above the box tells of the scheduled messages waiting in the chat or thread, as the webapp's (user decision; `indicator`, `render_scheduled_line`, `Store::scheduled_in`): "Message scheduled for Tomorrow at 9:00 AM." for one, "N scheduled messages in channel." or "in thread." for more, none for failed ones and for weekly ones alone.
  - "See all." opens the Activity tab's Scheduled list (`ComposerEvent::SeeScheduled`, `ActivityPane::show`).
- So the line is right from the start, the engine loads every team's scheduled posts at start and after a resync (`sync_scheduled`), and the server's `scheduled_post_created`, `_updated` and `_deleted` events keep the lists current (`WsEvent::ScheduledPostSaved` and `ScheduledPostDeleted`, `Store::upsert_scheduled` and `remove_scheduled`); Activity › Scheduled follows them too.
- `ScheduledPost` has the server's `repeat_type` and `repeat_timezone` (for step 4b); `Zone::local_ms` turns a wall-clock time into a moment.
- `docs/MatterLite.md` §13.
- The custom time dialog is step 4b.
- Tests: `the_fixed_times_follow_the_day_of_the_week`, `the_recent_custom_time_is_offered_while_ahead_and_chosen_lately`, `a_teammates_time_is_on_their_clock`, `the_composers_line_counts_the_waiting_messages` (`crates/ml_chat/src/schedule_tests.rs`); `scheduled_posts_follow_their_events_and_count_per_chat_and_thread` (`crates/mm_store/src/store_tests.rs`); `scheduled_post_events_carry_the_post_as_a_string` (`crates/mm_model/src/ws_tests.rs`); the create call in `activity_lists_use_the_webapp_routes` (`crates/mm_api/src/client_tests.rs`); the chat buttons' shortcut test has `chat:schedule_message`.
- Tested live on Windows against the Entry test server (licensed), in the DM with bob on a Sunday: the split button; the menu with "Tomorrow at 9:00 AM" and bob's time; the choice empties the field and the line "Message scheduled for Tomorrow at 9:00 AM. See all." shows; "See all." opens Activity › Scheduled with the message; deleting it there takes the line away. On the Team server (unlicensed) the send button is single.
- Not tested: live, a thread, attachments, the server's error, the recently used time, another app's scheduled posts arriving by event; on the Linux VM.

Step 4b, "Choose a custom time":
- The schedule menu ends with "Choose a custom time", which opens a dialog over the window (`ScheduleDialog` in `crates/ml_chat/src/schedule_dialog.rs`, after the webapp's `ScheduledPostCustomTimeModal`); the root view shows it and remembers the chat it was opened from (`open_schedule_dialog` in `root_view.rs`, `ChannelEvent::ChooseScheduleTime`).
- The dialog starts at tomorrow, nine o'clock, as the webapp's, and has:
  - my timezone under the title ("Europe/Berlin (UTC+01:00)", `zone_label`);
  - a month grid for the day (user decision; `MonthGrid` in `crates/ml_chat/src/month_grid.rs`, a new element other features can use): the month with buttons to the months beside it, the weeks from the Calendar's week start (`history.week_start`, user decision), the chosen day filled, today outlined, days before today faded and not to pick;
  - the chosen day in words and the time's dropdown: times a quarter of an hour apart, of today only the ones still ahead (`times_of`), the list opening at the chosen one (`dropdown_row_height` in `crates/ml_workspace/src/settings_page.rs`);
  - in a DM with a person, the chosen time on their clock ("Tomorrow at 8:15 AM for bob", `teammate_line`) (user decision);
  - "Repeat weekly" where the server offers weekly posts (`Store::recurring_scheduled_posts_enabled`: the `RecurringScheduledPosts` feature flag) and my zone has a name to keep the time in (the account's, or this computer's); faded, with why, for a message with attachments, which the server refuses to repeat.
- Keys (user decision): Enter schedules and Esc cancels (the time list first, while open); Left and Right move the day, Up and Down by a week, PageUp and PageDown by a month, never before today.
- Schedule has the composer of that chat schedule the message as step 4a does (`ChannelView::schedule_message`, `ComposerView::schedule`), weekly in my zone when ticked, and saves the time as the recently used custom one (`recent_preference`), whatever the server answers, as the webapp. A time that has passed by then is refused in the dialog.
  - The dialog closes at once; the server's error shows under the composer's box, where the webapp shows it in the dialog.
- `docs/MatterLite.md` §13.
- Tests: `the_custom_times_are_a_quarter_apart_and_ahead`, `a_months_grid_has_whole_weeks_from_the_week_start`, `the_dialog_names_my_zone_and_a_teammates_time` (`crates/ml_chat/src/schedule_tests.rs`).
- Tested live on Windows against the Entry test server, in the DM with bob: the menu's "Choose a custom time"; the dialog with the grid, my zone and bob's time; Right and Down move the day and the grid follows into the next month; the time list opens at the chosen time; 9:15 AM and Schedule empty the field and the line says "Message scheduled for Tomorrow at 9:15 AM."; the menu then offers "Tomorrow at 9:15 AM, Recently used custom time"; Esc closes the menu. The scheduled message was deleted afterwards.
- Not tested: Repeat weekly (the Entry server's 12.2.0 doesn't offer it, so the row doesn't show), a message with attachments, a channel and a thread, PageUp and PageDown, a refused time; on the Linux VM.

### Verification
Pending.

## MAP-001: Loading from MapWrap leaves history between not loaded

- Reported: 2026-12-24
- Status: Fixed

### Description
Click in the top of not fully loaded chat loads oldest messages and keeps messages in between not loaded. Clicking on that not loaded area on MapWrap loads all messages in self-propelling manner like it used to do when I scrolled up to "not loaded" marker in chat.

### Steps to reproduce
1. Open a long chat whose history is not all loaded.
2. Click near the top of MapWrap.
3. Click the "not loaded" block between the oldest messages and the rest.

### Expected behavior
- A click on a "not loaded" block between two loaded stretches loads the messages at the beginning of that gap and shows them at the top of the chat.
- This works like a click on a segment's strip, which shows the beginning of the segment.
- A click that loads messages anchors one message at the top of the chat and loads messages from it.
- It loads as much as scrolling to the "not loaded" row does (one page, `PAGE`: 60 messages), plus enough messages to fill the view.
- Once those messages are shown, the chat stays still: no more loading, and no scrolling on its own.
- More loads only when the user scrolls to a "not loaded" row again.

### Analysis
- MapWrap shows the loaded messages and a block for each gap (`MapModel::gaps` with `GapKind::Older`, `Between` and `Newer` in `crates/ml_chat/src/map_wrap.rs`).
- A click on a message scrolls the chat to its time (`MapAction::Scrub` → `scroll_to_time` in `channel_map.rs`), and a click on a segment jumps to its first message.
- A click on a gap block shows its "not loaded" row (`MapAction::Gap` → `show_gap`).
- The same endless loading after scrolling up to the "not loaded" row was fixed in `22f8007` ("loading older posts no longer runs to the start of the history"):
  - the list kept the first visible row in place, and that was the "not loaded" row, so each older page went in under it and the row asked for the next page;
  - since then the list keeps the first visible message or activity row in place (`RowKey::holds_place` in `timeline.rs`, used in `timeline_list.rs`).
- A click on the gap block gets around that fix, judging by the code (not reproduced yet):
  - With the newest messages loaded, the newest hole is `HoleKind::Older` (`hole_kind` in `timeline.rs`), even with an older stretch loaded above it.
  - `show_gap` puts that hole's row 40 px below the top (`HOLE_OFFSET` in `channel_map.rs`), so the first visible message is the newest one of the older stretch, above the hole.
  - The chat loads older pages by itself while that row is within `LOAD_MARGIN` (4) rows of the viewport (`channel_view.rs`).
  - `Command::LoadOlder` extends the newest stretch (`load_older` in `crates/mm_sync/src/engine.rs`), so each page goes in below the hole.
  - The message kept in place is above the hole, so the hole stays in view and asks for the next page.
- A hole between two older stretches (`HoleKind::Gap`) waits for its Load button (`ChannelAction::LoadGap`, a `LoadAround` of the message below it) or the history backfill.
- What loaded the oldest messages on the click in step 2 is not confirmed yet.
- Loading the beginning of a gap means a page after the newest message above it (`GET /channels/{id}/posts?after=`).
- `Job::Newer` makes that request (`crates/mm_sync/src/scheduler.rs`), but `Command::LoadNewer` asks for it only after the last stretch (`load_newer` in `engine.rs`).

### Open questions
None.

### Resolution
- Cause, confirmed in the code: the hole between the older stretch and the newest one always loaded older posts before the newest stretch, below the hole; reached from above (after a MapWrap click, or scrolling down), the list kept a message above the hole in place, so each page went in under the hole, which stayed in view and asked for the next.
- A hole now loads on the side of the message the list keeps in place, the first message on screen (`load_if_near_an_end` and `HoleLoads` in `crates/ml_chat/src/channel_view.rs`):
  - with a message above the hole on screen: the posts after the newest one above it, a page (60) plus as many as the rows on screen (`Command::LoadAfter`, `after=`);
  - otherwise: a page before the oldest one below it (`Command::LoadBefore`, `before=`);
  - at the bottom the list keeps the bottom in place, so it loads before the posts below;
  - each page moves the hole away from the screen, so the chat stays still until the user scrolls to a hole again.
- The posts on both sides of a hole come from the channel's timeline, not the rows, which may start mid-stretch or combine posts (`hole_bounds`, `RowData::Hole.above` and `below`).
- Holes between older stretches now load the same way when scrolled to; their Load button stays (user decision).
- A MapWrap click on a gap between loaded stretches shows the last loaded message before it at the top, beneath the buttons there; its hole then loads the posts after it (`show_gap` and `scroll_to_time_at` in `crates/ml_chat/src/channel_map.rs`).
- The gap before the oldest loaded message still shows its row, which loads backwards from the oldest loaded message (user decision).
- The engine: `Command::LoadBefore` and `Command::LoadAfter` (`crates/mm_sync/src/lib.rs`, `engine.rs`); `Job::Newer` takes a page size (`scheduler.rs`), at most the server's 200.
- The store already joins an `after=` page to the stretch it touches.
- Not confirmed: what loaded the oldest messages on the click near the top of MapWrap (step 2).
- `docs/MatterLite-Sense.md` §4.5: the click and the loading.
- Tests (`crates/ml_chat/src/channel_map_tests.rs`):
  - `a_hole_loads_on_the_side_of_the_message_kept_in_place`;
  - `a_hole_knows_the_loaded_posts_on_both_sides`.
- Tested: `cargo fmt`, `cargo clippy -D warnings` and `cargo test --workspace` on Windows.
- Not tested: live in a long chat with gaps, and on the Linux VM.

### Verification
Pending.

## COMP-004: The composer buttons have no tooltips

- Reported: 2026-12-24
- Status: Fixed

### Description
Add tooltips for buttons in composer - attach new text file and attach file.

### Steps to reproduce
1. Open a chat.
2. Hover the new text file button and the attach button at the composer's right.

### Expected behavior
- Each button shows a tooltip with what it does, and its shortcut if it has one (UI-002).
- Each button's action can be given a keyboard shortcut.

### Analysis
- The two buttons are `Hoverable` icons in `ComposerView::render` (`crates/ml_chat/src/composer_view.rs`), for `ComposerAction::NewSnippet` and `ComposerAction::Attach`, with no tooltip.
- The right panel's file buttons show how: `icon_button_with_color(...).with_tooltip(...)` in `crates/ml_file_views/src/view.rs`.
- `keybindings::label` (`crates/ml_workspace/src/keybindings.rs`) gives a shortcut's keys as menus and tooltips show them.
- UI-002 asks the same for every button.

### Open questions
None.

### Resolution
- The two buttons show a tooltip above them after the buttons' delay (UI-002): "New text file, attached to the message" and "Attach files", each with its shortcut's keys when it has some (`ComposerView::render` in `crates/ml_chat/src/composer_view.rs`, with `tooltip_button` and `shortcut_tooltip` from `crates/ml_workspace/src/tooltips.rs`).
- Each button's action is a shortcut in the chat, its composer included (`ChannelAction::Composer` in `crates/ml_chat/src/channel_view.rs`; user decision), in the Chat group of the Shortcuts page:
  - `chat:attach_files`, Ctrl/Cmd+U by default, as in the webapp;
  - `chat:new_text_file`, without keys (user decision: keys only where one is known).
  - Either does nothing while the composer can't attach files, as its button isn't there then (`ComposerView::press`).
- `docs/MatterLite.md` §10.5 (a row and Button tooltips) and §14.2.
- Tests: `the_composer_buttons_have_shortcuts_attach_on_ctrl_u` (`crates/ml_chat/src/settings_shortcuts_tests.rs`); the default shortcuts still have no conflicts.
- Tested: `cargo fmt`, `cargo clippy -D warnings` and `cargo test --workspace` on Windows.
- Not tested: live in the app (the tooltip's place and delay), and on the Linux VM.

### Verification
Pending.

## FILE-001: Esc in the snippet editor types a character

- Reported: 2026-12-24
- Status: Fixed

### Description
Pressing `Esc` in editor for snippet.txt inserts character instead of discarding changes or going back to chat.

### Steps to reproduce
1. Open a chat.
2. Click the composer's new text file button.
3. Type some text.
4. Press Esc.

### Expected behavior
- With changes, Esc asks first and then discards them.
- Without changes, Esc closes the tab, which leads back to the chat it was opened from (TAB-001).
- In Vim mode Esc keeps its Vim meaning, and in Normal mode it does nothing.
- Every action button of the file view can be given a keyboard shortcut (UI-002).

### Analysis
- The file view binds Esc only in Vim mode (`vim("escape", "escape")` in `init` in `crates/ml_file_views/src/view.rs`).
- Without Vim, Esc has no binding there.
- Typed text goes to the model as it comes (`user_typed` → `FileViewAction::Type` → `FileViewModel::type_text`), with no filter for control characters.
- So Esc's character is likely inserted as text; not reproduced yet.
- "Discard changes" (`FileViewAction::Discard`) puts the file back as it is on disk, read-only.

### Open questions
None.

### Resolution
- Cause: on Windows winit gives Esc the text "\u{1b}", and a key no shortcut takes is sent on as typed text (`crates/warpui/src/windowing/winit/event_loop/mod.rs`); the file view had no Esc shortcut outside Vim and inserted the text as it came.
- Typed text made only of control characters (Esc, Backspace, Enter, Tab, Delete) is no longer sent, in every view (`typed_text` in `crates/warpui/src/windowing/winit/event_loop/key_events.rs`; user decision).
  - So no text field gets one either, for example Shift+Esc in the composer.
  - The keys still work through their shortcuts: Tab and Shift+Tab indent and unindent in the file editor, as in Warp.
- Esc in the file view is a shortcut, "Close the file (asks first about changes)" (`file_viewer:close`, `FileViewAction::Close`, `FileViewEvent::Close` in `crates/ml_file_views/src/view.rs`), rebindable on the Shortcuts page.
  - It works while the file is viewed or edited, outside Vim (user decision).
  - In Vim mode Esc stays Vim's, and in Normal mode it does nothing.
  - An open find or go-to-line bar takes Esc first and closes.
- `RootView::close_file` (`crates/ml_chat/src/root_view.rs`) closes the file where it is shown:
  - in the right panel, the panel;
  - in a split tab, the file's pane; otherwise its tab, which shows its chat (TAB-001).
- With changes not sent or saved, it asks first with the "Discard your changes?" dialog; "Discard and close" discards them and closes the file (user decision).
  - The dialog now also closes the right panel's file, and says "Closing the file discards them." in place of "Closing the tab…".
- The shortcuts for the file view's other buttons come with UI-002's file view area (user decision).
- `docs/MatterLite.md` §10.5: the Esc row.
- Tests:
  - `escape_asks_the_host_to_close_the_file_outside_vim` (`crates/ml_file_views/src/view_tests.rs`): Esc through the keymap closes while viewing and editing, leaves the text as it is, and stays Vim's in Vim mode;
  - `control_characters_are_not_typed_text` (`crates/warpui/src/windowing/winit/event_loop/key_events_tests.rs`).
- Tested: `cargo fmt`, `cargo clippy -D warnings` and `cargo test --workspace` on Windows.
- Not tested: live in the app (the dialog and the panel), and on the Linux VM.

### Verification
Pending.

## TAB-001: Closing a file tab does not go back to its chat

- Reported: 2026-12-24
- Status: Verified

### Description
Closing tab with attached file opens next tab on the left instead of going back to chat that had the file, if such connection can be found and tab with chat is open.

### Steps to reproduce
1. Open a chat and open one of its files (or a new text file) in a tab.
2. Close the file's tab.

### Expected behavior
- Closing a file tab shows the chat the file belongs to, when its tab is open.
- Otherwise, and on closing any other tab, the most recently used tab is shown, not the tab next to it.

### Analysis
- `ChatTabs::close` (`crates/ml_chat/src/tabs.rs`) makes the tab now at the closed tab's place active: the right neighbour, or the left one when the closed tab was the last.
- A file tab knows its chat (`FileTab.channel` in `crates/ml_chat/src/root_view.rs`).
- "Attach to message" already goes back to the chat (`RootView::with_chat`).
- The tabs keep a most-recently-used order (`used`) for Ctrl+Tab.

### Open questions
None.

### Resolution
- `ChatTabs::close` (`crates/ml_chat/src/tabs.rs`) picks the tab shown after the active tab closes:
  - for a file tab, the tab showing the file's channel, or else a thread of that channel, the most recently used first; in a split tab, that pane gets the focus (`ChatTabs::chat_of`);
  - otherwise the most recently used tab (`recent_order`, Ctrl+Tab's order), not the neighbour.
- `close` takes the channel of a key, since a thread's channel is in the store: `RootView::close_tab` (`crates/ml_chat/src/root_view.rs`) gives it with `key_channel`.
- Every close of a whole tab goes through it: the tab's close button and Ctrl+W, a sent or saved file, a discarded file, a closed DM.
- Other closes, unchanged:
  - "Close tabs to the right" still shows the tab whose menu was used (user decision);
  - "Close other tabs" shows the tab kept;
  - chats left or deleted already gave way to the most recently used tab (`retain`);
  - closing a pane of a split tab is not a tab close;
  - closing Settings shows the chat tab shown before.
- Tests in `crates/ml_chat/src/tabs_tests.rs`:
  - `closing_activates_the_most_recently_used_tab_and_reopen_brings_it_back` (it replaces the neighbour test);
  - `closing_a_file_shows_its_chat_or_else_a_thread_of_it`: the chat over a tab used later, a thread when no tab shows the channel, the most recently used tab when none shows the chat, and the chat's pane in a split tab.
- Tested: `cargo fmt`, `cargo clippy -D warnings` and `cargo test --workspace` on Windows.
- Not tested: live in the app, and on the Linux VM.

### Verification
- 2026-12-24: tested by the user in the app: OK.

## COMP-005: Every new text file gets the same name

- Reported: 2026-12-24
- Status: Fixed

### Description
Attaching new text file multiple times should name them unique rather than always naming them `snippet.txt`.

### Steps to reproduce
1. Open a chat.
2. Click the composer's new text file button, and attach the file.
3. Do it again.

### Expected behavior
- Each new text file gets a name not used by the other files attached to the same message: `snippet.txt`, `snippet-2.txt`, `snippet-3.txt`, and so on.
- The file can be renamed in the file editor's header only.
- "Rename tab" stays a change of the tab's title only, and doesn't change the file's name in the file view's header.

### Analysis
- `RootView::new_snippet` (`crates/ml_chat/src/root_view.rs`) writes each new file to `snippets/<time in ms>/snippet.txt` in the account's folder, and names its tab "snippet.txt".
- The folders keep the files apart on disk, but the names are all the same.

### Open questions
None.

### Resolution
- A new text file gets a name no other file of its message has (`unique_name` and `is_taken` in `crates/ml_chat/src/attachments.rs`, used by `RootView::new_snippet` in `crates/ml_chat/src/root_view.rs`).
  - Names are compared ignoring case, as Windows and macOS file systems do.
  - The names taken are those of the files attached to the message in a composer, and of the other new text files open for it (`RootView::names_taken`; user decision).
  - A number freed by a removed file is used again.
- The name can be changed in the file editor's header while editing, for a new text file only (user decision):
  - a click on the name, or the Rename button, turns the name into a field with the name selected up to its extension (`FileViewAction::StartRename` in `crates/ml_file_views/src/view.rs`);
  - Enter renames; Esc or leaving the field cancels;
  - a name that can't be a file's (empty, `.` or `..`, a path separator, `: * ? " < > |`, a control character, a dot or space at the end) is refused in the header with why (`check_file_name`);
  - a name another file of the message has is refused by the host with why (`RootView::rename_snippet`);
  - the file on disk is renamed, and its tab takes the new name with its place, title and panes kept (`ChatTabs::replace_key` in `crates/ml_chat/src/tabs.rs`);
  - the attachment gets the new name.
- "Rename tab" still changes only the tab's title, and the header keeps showing the file's name.
- A new text file now goes back to the composer it was made from (user decision; it went to the chat's composer even when made from a thread's):
  - `FileTab.root` keeps the thread, and `ChannelEvent::NewSnippet` carries it;
  - "Attach to message" attaches it there: the thread's tab, or else the thread in the right panel (`RootView::with_composer`);
  - closing its tab shows that thread's tab first (`ChatTabs::chat_of`, TAB-001).
- A file view's events now find the file's tab as it is now (`RootView::current_file_tab`), since a rename changes it.
- Not changed: the highlighting stays the one picked when the file was opened (a `.txt` renamed to `.rs` gets no Rust highlighting until it is opened again).
- `docs/MatterLite.md` §14.2: the New snippet entry.
- Tests:
  - `new_text_files_get_names_no_other_file_of_the_message_has` (`crates/ml_chat/src/attachments_tests.rs`);
  - `a_new_text_file_is_renamed_in_the_header_while_editing` and `file_names_are_checked_and_selected_up_to_the_extension` (`crates/ml_file_views/src/view_tests.rs`);
  - `a_renamed_file_keeps_its_tab` and `closing_a_new_text_file_of_a_thread_shows_the_thread` (`crates/ml_chat/src/tabs_tests.rs`).
- Tested: `cargo fmt`, `cargo clippy -D warnings` and `cargo test --workspace` on Windows.
- Not tested: live in the app (the header field, attaching from a thread), and on the Linux VM.

### Verification
Pending.

## UI-002: Buttons have no tooltips with their shortcuts

- Reported: 2026-12-24
- Status: Fixed

### Description
Buttons should have tooltips with short description and assosiated keyboard shortcut if exists - like action buttons when editing a file or snippet.txt.

### Steps to reproduce
1. Open a file in a tab and click Edit.
2. Hover the buttons: Discard changes, Send as new version, Save as…, Open with app.

### Expected behavior
- Every clickable button shows a tooltip after the pointer rests on it for a delay, 2000 ms by default, the tool panel's pages included.
- Buttons that show a tooltip at once today get the delay too.
- The purpose is to make each action and its shortcut discoverable.
- The delay is a setting on the Appearance page, and 0 turns these tooltips off.
- The tooltips are there to show a new user what a button does and its shortcut: the tooltip says what happens on a click, and shows the shortcut if it has one.
- Every clickable button can be given a keyboard shortcut.
- Other tooltips (not on buttons) stay as they are, and the tab tooltips keep their 700 ms.
- This is a large change, so it is built in steps, area by area (for example the composer, the file view, the tool panel's pages, the chat header, the dialogs).

### Analysis
- The file view's text buttons (`button` in `FileView::render`, `crates/ml_file_views/src/view.rs`) have no tooltip; only the right panel's icon buttons have one.
- Save as has a shortcut (`file_viewer:save_as`).
- `keybindings::label` (`crates/ml_workspace/src/keybindings.rs`) gives a shortcut's keys for a tooltip.
- `ml_chat` and `ml_workspace` use `with_tooltip` in 12 places.
- COMP-004 is the same for the composer's buttons.
- A button's tooltip shows at once today (`Button` in `crates/warpui_core/src/ui_components/button.rs` sets no hover delay on its `Hoverable`).
- `Hoverable::with_hover_in_delay` gives a delay; the tab tooltips use it with 700 ms (`TOOLTIP_DELAY` in `crates/ml_workspace/src/tab_bar.rs`).
- A shortcut for every button means an action with a name and a description for each, an `EditableBinding` like the other shortcuts (M9 step 5), so it shows on the Shortcuts page.

### Open questions
None.

### Resolution
Built area by area, in the steps of the plan.

Step 1, the base and the composer:
- The delay: `appearance.tooltips.button_delay_ms`, 2000 ms by default, 0 to 5000 in 100 ms steps, 0 turning the tooltips off (user decision), on Settings › Appearance › Tooltips (`crates/ml_themes/src/display.rs`, `crates/ml_chat/src/settings_pages.rs`).
- Every WarpUI `Button` with a tooltip waits for it (`set_tooltip_delay` and `Button::build` in `crates/warpui_core/src/ui_components/button.rs`); its hover look doesn't, as it follows the pointer at once.
  - So the buttons that showed a tooltip at once (the tab bar's, the post toolbar's, the panels' icon buttons and the others built on `Button`) wait for the delay from now on.
- A button a view draws itself gets the same tooltip with `tooltip_button`, and the tooltip text with `button_tooltip` or `shortcut_tooltip` (`crates/ml_workspace/src/tooltips.rs`); the tab bar's icon buttons use `button_tooltip` too.
- The tab tooltips keep their 700 ms (they are on tabs, not buttons).
- The composer's buttons: COMP-004.
- Tests: `a_tooltip_delay_of_0_turns_button_tooltips_off` (`crates/ml_themes/src/display.rs`) and `the_button_tooltip_delay_is_on_the_appearance_page` (`crates/ml_chat/src/settings_pages_tests.rs`).
- Not tested: live in the app, and on the Linux VM.

Step 2, the file view (`crates/ml_file_views/src/view.rs`):
- Its header's buttons are one list, `FileView::header_buttons` (`HeaderButton`), which draws them and decides their shortcuts: a shortcut does what a click does, and nothing while its button isn't shown.
- Each button has a tooltip saying what a click does, with its keys: Show Raw or Rendered, Edit, Rename, the host's send button (Send as new version, Attach to message, Replace attachment: the host gives its tooltip, `SendButton` in `root_view.rs`), Discard changes, Open with app, Save as… or Save to the download folder, and in the right panel Open in tab and Close.
- Shortcuts in the File viewer group: Save as on Ctrl/Cmd+S, now while viewing too (user decision); Rename on F2 (user decision); the others without keys.
- `docs/MatterLite.md` §10.5 (a row) and §14.2.
- Tests: `a_header_button_and_its_shortcut_act_only_while_the_button_is_shown` (`crates/ml_file_views/src/view_tests.rs`); the default shortcuts still have no conflicts.
- Not tested: live in the app, and on the Linux VM.

Step 3, the chat (`crates/ml_chat/src/channel_view.rs` unless named):
- Tooltips saying what a click does, with the keys:
  - the thread header: Follow or Following, and in the right panel Open the thread beside the chat, Open the thread in a tab, Close the thread (Esc);
  - a split pane's close button (`panes:close`);
  - the buttons over the timeline: Jump to newest (`chat:jump_to_newest`), the day's start and the segment's start;
  - the post toolbar: Add a reaction, Reply in the thread, More actions, and each quick reaction, "React with :name:" (`crates/ml_chat/src/post_menu.rs`); the `+` chip after the reactions;
  - a file card's cancel button (`file_cards.rs`) and a link preview's remove button (`embed_cards.rs`); integrations' buttons show their own label and have none (user decision: card buttons get tooltips only);
  - the edit history's close button (Esc, `edit_history.rs`) and the right panel's (Esc, `crates/ml_workspace/src/right_panel.rs`).
- New shortcuts in the Chat group, without keys: `chat:toggle_follow`, `chat:open_thread_beside`, `chat:open_thread_in_tab` (in the right panel only, where their buttons are), `chat:jump_to_day`, `chat:jump_to_segment` (only while their buttons are shown).
- A message's own buttons (the toolbar, quick reactions, the `+` chip) get their shortcuts with CHAT-004, for the selected message (user decision).
- Reaction chips and "(edited)" keep their immediate tooltips, and the timeline's links stay without (user decision: they aren't buttons).
- `esc_label` (`crates/ml_workspace/src/tooltips.rs`) gives Esc as tooltips show it.
- Tests: `the_chat_buttons_have_shortcuts_without_keys` (`crates/ml_chat/src/settings_shortcuts_tests.rs`); the default shortcuts still have no conflicts.
- Not tested: live in the app, and on the Linux VM.

Step 4a, the tool panel and its Chats, Activity and Channel pages (step 4b: Files, Search and the search bar's toggles; step 4c: History):
- The other button kind, `ui_components::button::Button` (the Channel page's, later the dialogs'), waits for the delay too and shows its hover look at once (`crates/ui_components/src/button.rs`); `component_tooltip` gives it a tooltip with a shortcut's keys (`crates/ml_workspace/src/tooltips.rs`).
- The tool panel's tab buttons show their keys as bound now, not a fixed "Alt+N", and its close button its shortcut (`crates/ml_workspace/src/tool_panel.rs`).
- The Chats page's team button, with more than one team: "Switch to another team", shortcut `chats:team_menu` (`chats_view.rs`).
- The Activity page's section tabs: what each shows, shortcuts `activity_page:show_*` (`activity_pane.rs`; user decision: page tabs get tooltips and shortcuts).
- The Channel page (`channel_pane.rs`):
  - its section tabs, `channel_page:show_*`;
  - Add to or Remove from Favorites, Mute or Unmute, Copy link, Leave channel, Add a link and Attach a file, `channel_page:*`; `ChannelPane::shown_buttons` decides when their shortcuts act, as the file view's header does;
  - the form buttons (Leave or Cancel, Save or Cancel, Delete or Cancel) and a bookmark's Copy, Edit, ↑, ↓ and Delete get tooltips only (user decisions).
- A new Tool panel group on the Shortcuts page holds the pages' shortcuts, without keys; they act while the page has the keyboard.
- The rows and cards of the pages (chats, threads, members, pinned messages, bookmarks themselves, category headers) aren't buttons and are unchanged.
- Tests: `the_tool_panel_pages_buttons_have_shortcuts_without_keys` (`crates/ml_chat/src/settings_shortcuts_tests.rs`); the default shortcuts still have no conflicts, and the groups come in the page's order.
- Not tested: live in the app (the Channel page's guards included), and on the Linux VM.

Step 4b, the search bar's toggles and the Files and Search pages:
- The search bar (`crates/ml_workspace/src/search_bar.rs`):
  - its toggles (Clear with Esc, Regex, Case sensitive, and a page's scope and filter toggles) show the buttons' delayed tooltip with their keys;
  - a page registers its toggles' shortcuts with `shortcut_bindings` and passes them on to its bar (`SearchBarView::press`), so they work anywhere on the page (user decision);
  - Regex on Alt+R and Case sensitive on Alt+C, Cmd+Alt+R and Cmd+Alt+C on macOS, as in VS Code's find bar (user decision); the page's toggles without keys.
- The Files page (`files_pane.rs`): the type chips, "Download & search remaining" and "Search on server" get tooltips and shortcuts (`files_page:*`, acting while shown, `FilesPane::shown_buttons`), and its toggles `files_page:regex`, `files_page:case_sensitive`, `files_page:match_names`, `files_page:match_content`, `files_page:active_chat`; "Show N more" a tooltip only.
- The Search page (`search_pane.rs`): the Messages and Files tabs and the file type chips get tooltips and shortcuts (`search_page:*`, while shown), the all-teams toggle `search_page:all_teams`; a file result's Open, Save and Go to message tooltips only.
- Its "Try again" and "Load more" lines are links in text, as the timeline's, and are unchanged.
- The other search bars (the file viewer's find bar, the chat list's and Settings' filters, the emoji picker's) show the delayed tooltips; the file viewer's find bar has no Regex and Case keys yet.
- Tests: `a_toggle_shortcut_acts_as_a_click_on_the_toggle` and `a_page_gets_regex_and_case_keys_and_its_toggles_without` (`crates/ml_workspace/src/search_bar_tests.rs`), `the_files_and_search_pages_have_shortcuts_regex_and_case_with_keys` (`crates/ml_chat/src/settings_shortcuts_tests.rs`); the default shortcuts still have no conflicts.
- Not tested: live in the app, and on the Linux VM.

Step 4c, the History page (`crates/ml_chat/src/history_pane.rs`):
- Its buttons are one list, `HistoryPane::shown_buttons` (`HistoryButton`), which decides when their shortcuts act (`history_page:*`, without keys); each has a tooltip saying what a click does, with its keys:
  - Outline and Calendar, Show ▾, the date range chip (clears it);
  - with an analysis: Focus ▾, ◀ and ▶ (the previous and next segment in the focus);
  - in the Outline: Download & search remaining, Load older messages, Search older on server;
  - in the footer: Re-analyse, Labels…, and the language model's line (Turn on, Use it, Allow, Set up… or Language model…, Not here), built once by `model_line` for drawing and for the shortcuts.
- Its search bar's toggles: `history_page:regex` and `history_page:case_sensitive` on Alt+R and Alt+C, `history_page:match_messages`, `match_topics`, `match_attachments` and `filter_chat` without keys.
- The Calendar's level buttons (Week, Month, Year, All) come with the Calendar, step 8.
- The Outline's months and lines aren't buttons and are unchanged.
- Tests: `the_history_page_has_shortcuts_regex_and_case_with_keys` (`crates/ml_chat/src/settings_shortcuts_tests.rs`); the default shortcuts still have no conflicts.
- Not tested: live in the app (the shortcuts' guards included), and on the Linux VM.

Step 5, the tab bar and the window buttons (`crates/ml_workspace/src/tab_bar.rs`, `window_controls.rs`, `workspace.rs`):
- The tool panel button ("Show or hide the tool panel"), the new tab button ("Open a chat") and the ⚙ button ("Settings, themes and zoom") show their keys; ⚙ gets a shortcut, `window:settings_menu`, without keys.
- Each tab's close button: "Close the tab", with Ctrl/Cmd+W on the active tab only, which is the one the keys close (user decision).
- The account button shows its status at once, as before; after the buttons' delay its tooltip adds "Open the account menu" and the keys of `window:account_menu`, a new shortcut without keys (user decision); no tooltip while its menu is open.
- The window buttons MatterLite draws (Windows and Linux): Minimize, Maximize or Restore down, and Close; `window:minimize` and `window:maximize` without keys; Close shows the system's Alt+F4 on Windows and has no shortcut of its own (user decision).
- The tab tooltips keep their 700 ms.
- Tests: `the_tab_bar_and_window_buttons_have_shortcuts_without_keys` (`crates/ml_chat/src/settings_shortcuts_tests.rs`); the default shortcuts still have no conflicts.
- Tested: also `cargo clippy` on the Linux VM, for the Linux window buttons.
- Not tested: live in the app (the account tooltip's two phases included).

Step 6, Settings and the theme dialogs, tooltips only (user decisions: no new shortcuts there):
- The Settings builders (`crates/ml_workspace/src/settings_page.rs`): `text_button` takes the tooltip, `stepper` gives − and + "One step down" and "One step up" with the setting's name, and `nav_item` "Show the … settings" for each page.
- The Settings tab (`settings_view.rs`): a row's button says the row and the button ("Light theme: Choose…"); the confirmation buttons say what they do; on the Shortcuts page Clear, Default, Cancel (Esc) and Save (`settings_shortcuts.rs`).
- Switches, dropdowns and the Shortcuts page's rows are form controls and rows, unchanged.
- The theme dialogs (`crates/ml_themes/src`): the chooser's close (Esc), reload and "Create a theme from an image" buttons (`theme_chooser.rs`); the colour editor's close and Cancel (Esc), Save, Reset and the surfaces' details button (`theme_editor.rs`); the image dialog's image, Cancel (Esc) and Create theme buttons (`theme_creator_dialog.rs`).
- The tooltip helpers moved to `crates/warp_core/src/ui/tooltips.rs`, so `ml_themes` can use them; `ml_workspace::tooltips` re-exports them and keeps `component_tooltip`; `ui_components::button::Tooltip::plain` and `with_keys` make a `ui_components` button's tooltip.
- Tests: none new (text only); the existing ones pass.
- Not tested: live in the app, and on the Linux VM.

Step 7, dialogs and sign-in, tooltips only (their buttons are form buttons, as decided for the pages' forms), with Esc or Enter where the dialog takes them:
- The window's dialogs (`root_view.rs`, `dialog_tooltip`): log out with or without the local data, pause or resume sync, the server change's two answers, discard edits, delete a theme or a message, open an executable, restore a version, a notice's OK; Cancel shows Esc.
- The dialogs' close button (`crates/ui_components/src/dialog.rs`): "Close", with the dialog's Esc.
- The sign-in screen (`login_view.rs`, `login_tooltip`): Continue and Log in (or Verify) with Enter, Back and Cancel with Esc, Open the browser again, the SSO providers' buttons, Use an access token, an account's Delete… and the confirmation's Delete and Cancel, a notice's close.
- The account form (`account_form.rs`), an integration's dialog (`dialog_view.rs`), the label editor (`label_editor.rs`) and the language model's setup (`llm_editor.rs`): Cancel with Esc and the confirming button with Enter.
- Their fields, choices and checkboxes are form controls, unchanged.
- Tests: `sign_in_tooltips_say_what_a_click_does_and_the_fields_keys` (`crates/ml_chat/src/login_view_tests.rs`).
- Not tested: live in the app, and on the Linux VM.

Step 8, the Calendar, MapWrap and the image viewer:
- The Calendar's level buttons in History's toolbar (Week, Month, Year, All, `history_pane.rs`): what each shows, with the keys; Week keeps `calendar:week_level` on Ctrl/Cmd+0, and `calendar:month_level`, `calendar:year_level` and `calendar:all_level` are new, without keys, while the Calendar is shown.
- The image viewer (`crates/ui_components/src/lightbox.rs`): Close the image (Esc), Previous image (←) and Next image (→).
- The Calendar's days and MapWrap's segments and gaps are drawn cells with their own tooltips (what is there, when the pointer rests), not buttons, and are unchanged.
- Tests: `every_calendar_level_has_a_shortcut_week_on_ctrl_0` (`crates/ml_chat/src/settings_shortcuts_tests.rs`).
- Not tested: live in the app, and on the Linux VM.

Left for later:
- A message's own buttons (the post toolbar, quick reactions, the `+` chip) got their shortcuts with CHAT-004 step 4, for the selected message or the one under the pointer.
- The file viewer's find bar has the delayed tooltips but no Regex and Case keys (step 4b).

### Verification
Pending.

## CHAT-003: Hovering other messages while a menu is open moves the menu

- Reported: 2026-12-24
- Status: Fixed

### Description
Messages have actions bar that is shown on mouse hover on right most side. Some actions open popup menu. While such popup menu is open showing actions bar for other messages on mouse hover does not make sense and only makes popup menu jump as anchor changes or something.

### Steps to reproduce
1. Open a chat.
2. Hover a message and click More in its action bar.
3. Move the pointer over other messages.

### Expected behavior
- An open menu or picker acts only on the message it was opened for.
- Until it is closed, other messages show no action bar and no hover background, and the menu stays where it opened.

### Analysis
- A message shows its action bar while hovered, or while its own menu or picker is open (`highlighted` in `crates/ml_chat/src/channel_view.rs`); an open menu on another message doesn't stop it.
- Every action bar saves its More button's position under the same id (`more_position()`, `<prefix>:post_more` in `crates/ml_chat/src/post_menu.rs`).
- A menu opened from More is placed at that position (`with_anchor_position(host.more_position())`).
- So when another message's bar draws its More button, the menu moves there: the jump.
- The emoji picker opened from React is placed the same way (`react_position()`).

### Open questions
None.

### Resolution
- While a message's menu or emoji picker is open, only that message shows its action bar and hover background; other messages show neither when hovered (`shows_actions` in `crates/ml_chat/src/post_menu.rs`, used for each post row in `crates/ml_chat/src/channel_view.rs`).
- So no other action bar draws the More or React button whose saved position the open menu or picker is placed at, and it stays where it opened.
- This covers the menu from More and from a right-click, and the picker from React, from the `+` chip and from the menu.
- Once the menu or picker closes, the message under the pointer shows its action bar again.
- Other places checked: the History pane's menus are placed at fixed buttons, not per row, and no other list uses the post action bar.
- The rule is per chat view: a menu open in the chat doesn't hide the action bars in the right panel's thread, which saves its positions under ids of its own.
- Test: `only_the_post_with_the_open_menu_or_picker_shows_its_toolbar` (`crates/ml_chat/src/post_menu_tests.rs`).
- Tested: `cargo fmt`, `cargo clippy -D warnings` and `cargo test --workspace` on Windows.
- Not tested: live in the app, and on the Linux VM.

### Verification
Pending.

## CHAT-004: Messages cannot be selected

- Reported: 2026-12-24
- Status: Fixed

### Description
Selecting messages should be possible. Clicking on a message with `Shift` key hold down selects all messages from the end up to and including the message. Clicking with `Ctrl` selects single message, click on another message with `Shift` then selects all messages from the last selected with `Ctrl` up to and including the message. Popup menu should be available with `Copy`, `Copy as HTML` and `Copy as MarkDown` as well as save to file in text, HTML or MarkDown.

### Steps to reproduce
1. Open a chat.
2. Shift+click or Ctrl+click a message.

### Expected behavior
- Ctrl+click selects one message; a second Ctrl+click on it unselects it.
- Shift+click selects every message from the last one selected with Ctrl+click up to and including the clicked one.
- With no message selected with Ctrl+click, the range starts at the newest message.
- A range over messages not loaded selects the "not loaded" row.
- When a selected "not loaded" row comes into view and loads, every message it loads is selected.
- A selected "not loaded" row gives a line in the copy or file saying that messages are omitted there.
- Each copied or saved message carries its author, date and time.
- With more than one message selected, a right-click opens a menu with only the copy and save items: Copy, Copy as HTML, Copy as Markdown, and saving as plain text, HTML or Markdown.
- With one message selected, a right-click opens the post menu, which has the same copy and save items (CHAT-002).
- A plain click on a message, Esc, or a drag across a message's text clears the selection; switching tabs keeps it.
- With messages selected, the first Esc only clears the selection; the next one marks the chat read, as Esc does today.
- Shortcuts, with their macOS counterparts (⌘ in place of Ctrl):
  - Ctrl+C copies the selected messages, as Copy does; on Windows Ctrl+Insert does too, as an alternative copy shortcut on the Shortcuts page;
  - Ctrl+S saves the selected messages, as Save as… does;
  - Ctrl+V pastes into the composer, Ctrl+A selects all of the composer's text, and Ctrl+X cuts in the composer, as every key the chat doesn't use goes there (COMP-002).
- The message's menu shows the current shortcut next to Copy and Save as….
- The Windows alternatives are separate entries on the Shortcuts page, set on Windows and Linux by default:
  - "Copy (alternative)": Ctrl+Insert;
  - "Paste (alternative)": Shift+Insert;
  - "Cut (alternative)": Shift+Delete.
- They work wherever their main shortcut does: on selected messages (copy), in every text field and the file view (COMP-001), and in the composer from the chat (COMP-002).
- Selecting every message is done by scrolling to the top and Shift+clicking the oldest message.

### Analysis
- The chat has no message selection.
- A long chat keeps only part of its history in rows (`MatterLite.md` §10.4), and parts of it may not be loaded at all.
- CHAT-002 asks for the same copy and save formats for the text of one message; the two can share the formats and the save dialog.
- Esc in a chat marks it read today (`ChannelAction::MarkRead`, bound to `escape` in `crates/ml_chat/src/channel_view.rs`).
- Ctrl+S is bound only in the file view while editing (`file_viewer:save_as`, Save a copy), so it is free in a chat.
- A shortcut has one key sequence and one user override (`EditableBinding`'s `trigger` and `custom_trigger` in `crates/warpui_core/src/keymap.rs`; `Trigger::Keystrokes` is a chord such as Ctrl+K Ctrl+S, not a list of alternatives).
- So each alternative is a binding of its own, with the same action as its main shortcut.

### Open questions
None.

### Resolution
Built in four steps (user decision; see the plan).

Step 1, selecting messages:
- Ctrl+click (Cmd+click on macOS, where Ctrl+click is a right-click) selects a message, or unselects a selected one; Shift+click selects from the last Ctrl+clicked message, or from the newest one, to the clicked one.
- The selection works as a file manager's (user decision): Shift+click makes the selection exactly that range, and another Shift+click reshapes it from the same message; Ctrl+click afterwards adds or removes single messages; Ctrl+Shift+click adds a range to what is selected.
- `MessageSelection` (`crates/ml_chat/src/message_selection.rs`) keeps a range by its two ends in the timeline (`mm_store::Key`, a post's time and id), not by its messages, beside the single messages added outside the ranges and removed inside them.
  - So what lies in a range is selected whether it is loaded or not: a "not loaded" row is selected when a range runs over the loaded messages on both its sides (`covers_gap`), and the messages it loads are selected as they come.
  - Each chat of a view has its own (`Chat::selection` in `crates/ml_chat/src/channel_view.rs`), so switching tabs keeps it.
- With Ctrl/Cmd or Shift held, a click anywhere on a message only selects (user decision): `ModifiedClick` (`crates/ml_chat/src/modified_click.rs`) wraps the row and takes such a press and its release before anything inside sees them, so links don't open, files and images don't, and no text selection starts.
  - It takes the click only where nothing is drawn over the row (a menu), as `Hoverable` tells it.
  - The message being edited isn't wrapped: there Shift+click is the editor's.
- System messages are selected like any other (user decision); those shown combined in one row are selected and unselected together (`Row::Activity::keys`), and a range from or to such a row takes all of it.
- A selected row has the colour that marks selected text as a light background, and a solid bar of it along its left edge (user decision; `SelectedRow` in `crates/ml_chat/src/selected_row.rs`); a selected "not loaded" row has the same.
- Clearing (user decision): a plain click in the chat (`ChannelAction::Focus`) and a press on a message's text (`TextPressed`, the start of a drag across it) take the selection away; a click on a link, an image, a file card, a reaction or a toolbar button does what it always does and leaves it, as typing in the composer does.
- Esc with messages selected only takes the selection away (after a text selection and an open menu, which go first); the next Esc marks the chat read, or closes the thread panel.
- Selecting messages takes a message's text selection away, and the other way round.
- Not in this step: a right-click still opens the clicked message's post menu; copying and saving the selected messages come with step 2.
- `docs/MatterLite.md` §10.4.
- Tests: `ctrl_click_selects_and_unselects_one_message`, `shift_click_selects_from_the_last_ctrl_clicked_message`, `without_a_ctrl_clicked_message_the_range_starts_at_the_newest`, `ctrl_shift_click_adds_a_range`, `a_range_selects_what_is_not_loaded_in_it`, `combined_system_messages_are_selected_together`, `unselecting_the_only_message_of_a_range_leaves_nothing_selected` (`crates/ml_chat/src/message_selection_tests.rs`).
- Tested live on Windows against the Entry test server: Ctrl+click on two messages (one on its mention) marks both; Shift+click on a later message makes the selection the range from the last Ctrl+clicked one, the system row between included, and drops the other; Ctrl+click on a file card selects its message and opens no file; the selection is there after showing another tab and coming back; Esc, a plain click on empty space and a drag over a message's text each take it away, the drag selecting its text.
- Not tested: a "not loaded" row inside a range and the messages it loads, live (the unit test covers the rule); the thread panel; Ctrl+Shift+click and Ctrl+click on a combined system row, live; Cmd+click on macOS; on the Linux VM.

Step 2, copying and saving the selected messages:
- Ctrl/Cmd+C (`chat:copy`) copies the selected messages and Ctrl/Cmd+S (`chat:save`, new, on the Shortcuts page) saves them to a file, as "Save as…" does. With text selected in a message instead, the keys copy and save that text (user decision); with neither, they go on to the composer as before.
- A right-click acts on what is marked, as in a file manager (user decision):
  - on one of several selected messages it opens their menu (`SelectionMenu` in `crates/ml_chat/src/post_menu.rs`): Copy, Copy as HTML, Copy as Markdown and Save as…, with the keys at Copy and Save as…;
  - on the one selected message it opens that message's post menu, which shows the save key at Save as… (also when the message has the selected text: the key saves the same thing);
  - on a message that isn't selected the selection goes and that message's post menu opens;
  - a selected row without a menu of its own (system messages, messages not loaded) opens the selected messages' menu.
- What is copied (`Transcript` in `crates/ml_chat/src/message_copy.rs`, built by `ChannelView::selected_transcript`):
  - every loaded message of the selection, oldest first, taken from the chat's timeline in the store, so also those outside the rows the view holds; in a thread, its root and replies;
  - each message under a line with its author and its date and time (`2026-12-09 11:45 PM`), the author in bold in HTML and Markdown; a system message's author is "System" (user decision), each on its own although the chat shows several combined;
  - under a message with attached files, a line naming them, `Files: main.rs, notes.md` (user decision); the files aren't copied or linked;
  - `[Messages not loaded]` (in italics in HTML and Markdown) where a selected stretch isn't loaded;
  - a blank line between messages in text and Markdown.
- Copy and Ctrl/Cmd+C put the text with the HTML beside it, as a copy of selected text does (CHAT-002); Copy as HTML the HTML with its markup as the text; Copy as Markdown the Markdown. The "Copying messages" settings apply.
- One selected message is copied with its author line by Ctrl/Cmd+C, while its post menu's copy items copy the bare message as before (user decision).
- Saving uses CHAT-002's save dialog and formats; the file is named for the chat and the first message's time. "Save as…" on one message (CHAT-002) is the same `Transcript` of one message, and now names the message's files too.
- `docs/MatterLite.md` §10.4.
- Tests: `selected_messages_carry_author_time_and_file_names`, `copying_selected_messages_puts_the_html_beside_the_text` (`crates/ml_chat/src/message_copy_tests.rs`); `one_selected_message_is_told_from_several` (`crates/ml_chat/src/message_selection_tests.rs`).
- Tested live on Windows against the Entry test server, with six messages selected by Ctrl+click and Shift+click: a right-click on one opens the menu with Ctrl+C and Ctrl+S beside Copy and Save as…; Copy puts the six messages with their author lines, the files' line and the system message as "System" on the clipboard as text and as HTML; Copy as Markdown puts the Markdown alone; Ctrl+C does as Copy; Ctrl+S opens the save dialog and writes `Dev 2026-12-09 2345.txt`; a right-click on a message outside the selection takes the selection away and opens that message's post menu; a right-click on the one selected message opens its post menu with Ctrl+S at Save as….
- Open: a message that is only a message attachment (a bot's card, `props.attachments`) gives just its author line: the card's text isn't part of the message's document.
- Not tested: a selection over messages not loaded, live (the unit test covers the line); the thread panel; a right-click on a selected system row; Copy as HTML, live (the unit test covers it); on the Linux VM and on macOS.

Step 3, the alternative keys:
- "Copy (alternative)", "Paste (alternative)" and "Cut (alternative)" are entries of the Shortcuts page, under Text editing (`edit:copy_alternative`, `edit:paste_alternative`, `edit:cut_alternative`), on Ctrl+Insert, Shift+Insert and Shift+Delete on Windows and Linux and without keys on macOS; their keys can be changed or cleared there like any shortcut's.
- An alternative key is read as its main key (user decision; this takes the place of the analysis's "a binding of its own with the same action"): before a key press reaches any shortcut or view, Ctrl+Insert becomes Ctrl/Cmd+C, Shift+Insert Ctrl/Cmd+V and Shift+Delete Ctrl/Cmd+X (`crates/ml_workspace/src/alternative_keys.rs`, through WarpUI's `AppContext::set_event_munger`, which MatterLite didn't use before).
  - Copy, paste and cut are separate, fixed shortcuts in three places (the editor of every text field, the file view, the chat's `chat:copy`), and the chat passes paste and cut on to its composer as key presses, not as actions; reading the key as the main one covers all of them, and views added later, with one piece of code.
  - So an alternative does what Ctrl/Cmd+C, V or X does where it is pressed. With the chat's copy moved away from Ctrl/Cmd+C on the Shortcuts page, Ctrl+Insert in a chat follows Ctrl/Cmd+C (the composer's copy), not the new key.
  - The entry's own action (`AlternativeKey`) is never dispatched: no view handles it.
  - While the Shortcuts page records a key (key bindings are switched off for the window), keys aren't read as others, so Ctrl+Insert can be recorded for any shortcut, and the alternatives themselves can be given other keys.
- `docs/MatterLite.md` §10.5.
- Tests: `an_alternative_key_is_read_as_its_main_key`, `the_alternatives_are_shortcuts_whose_keys_can_be_changed` (`crates/ml_workspace/src/alternative_keys_tests.rs`).
- Tested live on Windows against the Entry test server: in the composer, Ctrl+Insert copies the selected text, Shift+Delete cuts it and Shift+Insert pastes it; with the chat having the keyboard, Shift+Insert pastes into the composer; with a message selected, Ctrl+Insert copies it under its author line; in the file view, Ctrl+Insert copies the selected code; the Shortcuts page lists the three with their keys, and recording Shift+Insert for one of them shows Shift+Insert (with the warning that Paste (alternative) has it).
- Not tested: the other text fields (search bars, Settings, dialogs; they are the same editor); the file view while editing (cut and paste); on the Linux VM; on macOS, where the three have no keys.

Step 4, the shortcuts of a message's own buttons (left from UI-002 step 3):
- Six shortcuts in the Chat group, without keys by default (user decision), to be given keys on the Shortcuts page: Add a reaction (`chat:message_react`), Reply in the thread (`chat:message_reply`), More actions (`chat:message_more`) and the quick reactions by their place in the toolbar (`chat:message_quick_reaction_1` to `_3`). The `+` chip after a message's reactions does what Add a reaction does, so it shares that shortcut.
- They act on the one selected message, or without a selection on the message under the pointer (user decision; `ChannelView::button_target` in `crates/ml_chat/src/channel_view.rs`). With several messages selected they do nothing, nor when the message isn't on screen or is being edited.
- A shortcut does what a click on its button does (`press_message_button`), and only where the message has the button: Add a reaction where I may react and the picker is on, Reply in a channel (a thread has its composer), a quick reaction where the toolbar shows one at that place.
  - The menu and the picker open at the message's toolbar, which a message shows while its menu or picker is open; upwards when the message is in the chat's lower half (the one selected message's row saves its position for that, `PostMenuHost::selected_position`).
- The buttons' tooltips show the keys once the shortcuts have some (`ButtonKeys`, read when the view renders): the toolbar's buttons and the `+` chip.
- With this, UI-002's "every clickable button can be given a keyboard shortcut" holds for a message's buttons too.
- `docs/MatterLite.md` §10.4.
- Tests: `a_messages_buttons_and_the_chats_copy_and_save_have_shortcuts` (`crates/ml_chat/src/settings_shortcuts_tests.rs`).
- Tested live on Windows against the Entry test server, with keys given in `keybindings.yaml` for the test (Alt+R, Alt+Y, Alt+M, Alt+Q): with nothing selected, More actions opens the menu of the message under the pointer; with one message selected and the pointer over another, More actions and Add a reaction open the selected message's menu and picker at its toolbar; the first quick reaction's key adds my reaction to it and takes it away again; Reply in the thread opens its thread in the right panel; the More button's tooltip shows "More actions" with Alt+M.
- Not tested: the second and third quick reactions; the `+` chip's tooltip; the keys with several messages selected (they should do nothing); the thread panel; on the Linux VM and on macOS.

### Verification
Pending.

## UI-003: Characters missing from the UI font show as boxes on Windows

- Reported: 2026-12-27
- Status: Fixed

### Description
Emoji inserted into composer look like square character.

### Steps to reproduce
1. On Windows, open a chat.
2. Pick an emoji with the composer's emoji button (COMP-003 step 3), or type or paste one.

### Expected behavior
- The emoji shows as the emoji, in colour.
- Any character the UI font lacks (other scripts such as Chinese, symbols such as ✓) shows in an installed font that has it, wherever MatterLite draws text.

### Analysis
- On Windows the text is laid out by cosmic-text (`layout_line` and `layout_text` in `crates/warpui/src/windowing/winit/fonts.rs`), which falls back only to fonts in its own database.
- MatterLite loads only Segoe UI there (`load_ui_font_family` in `crates/ml_themes/src/appearance.rs`), so a character Segoe UI lacks gets glyph 0, the font's box.
- A probe laid out "a👍b", "a中b" and "a✓b" with Segoe UI: the emoji, 中 and ✓ had glyph 0; with Segoe UI Emoji also loaded, the emoji fell back to it.
- Warp's per-character DirectWrite fallback (`get_fallback_fonts_for_character` in `fonts/windows.rs`) is used only for single glyphs (`glyph_for_char`), not for laid out text.
- The missing characters are reported (`chars_with_missing_glyphs`) to Warp's app fallback fonts, which Warp sets only on the web (`set_fallback_font_fn`), and MatterLite sets none.
- Messages are not affected for emoji, which they draw as images; their other text is.
- Linux loads each font's fontconfig fallbacks with it (`load_fallback_fonts`), and macOS lays text out with Core Text.

### Open questions
None.

### Resolution
- On Windows, text with characters its fonts lack is laid out again after DirectWrite's fallback fonts for them are loaded (user decision: on demand, for every character, not only emoji): `load_missing_fallbacks` in `crates/warpui/src/windowing/winit/fonts.rs`, called by `layout_line` and `layout_text` (the old bodies are `layout_line_once` and `layout_text_once`).
  - Each character is asked about once per run of the app (`fallback_asked`), and a font is loaded once (`insert_font` dedups by file); the text is laid out again only when a font came.
  - Elsewhere `load_missing_fallbacks` does nothing.
- The emoji are drawn in colour: Segoe UI Emoji's colour glyphs come from the swash rasterizer as colour images (`is_emoji`).
- Tests: `characters_the_font_lacks_fall_back_to_an_installed_font` (`crates/warpui/src/windowing/winit/text_layout_tests.rs`, Windows only): 👍 gets a glyph of another font and rasterizes in colour, and a paragraph with 中文 and ✓ has no missing glyphs.
  - `test_layout_text_first_line_indent_small_bidirectional`, Warp's, lays out Arabic in Roboto, which has none: with the Arabic now from an installed font, its 5 px indent gives 4 or 5 lines (it expected 4, from the boxes' widths).
- Tested live on Windows: an emoji picked in the composer is drawn in colour (with COMP-003 step 2c).
- Not tested: other scripts live (chat names, messages); on the Linux VM, where only the empty `load_missing_fallbacks` compiles.

### Verification
Pending.
