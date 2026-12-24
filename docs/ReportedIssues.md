# Reported issues tracking

- All user-reported acceptance issues are recorded here.
- Never remove existing issues or change their identifiers.
- Preserve the original issue description.
- When fixing an issue, document the resolution, affected files, and regression tests.
- Mark implemented fixes as Fixed.
- Only mark issues as Verified after successful acceptance verification.
- New issues can be added to the list any time by user or agent.

# Issues list

- [CAL-001](#cal-001-calendar-days-not-loaded-look-like-days-without-messages): Calendar days not loaded look like days without messages.
- [CHAT-001](#chat-001-my-status-on-my-own-messages-stays-away): My status on my own messages stays Away.
- [COMP-001](#comp-001-the-composer-has-no-right-click-menu): The composer has no right-click menu.
- [CHAT-002](#chat-002-message-text-cannot-be-selected): Message text cannot be selected.
- [COMP-002](#comp-002-typing-outside-the-composer-does-not-go-to-the-composer): Typing outside the composer does not go to the composer.
- [COMP-003](#comp-003-the-composer-has-no-send-button): The composer has no send button.
- [MAP-001](#map-001-loading-from-mapwrap-leaves-history-between-not-loaded): Loading from MapWrap leaves history between not loaded.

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
- Status: Open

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
Pending.

### Verification
Pending.

## CHAT-001: My status on my own messages stays Away

- Reported: 2026-12-24
- Status: Open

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
- The setting is on the Advanced page, in a new sub-section "Status", and is saved to the Mattermost account.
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
- The idle time can be saved on the server:
  - The server takes a preference in any category of up to 32 characters, with a name of up to 32 characters (`Preference::IsValid` in `server/public/model/preference.go`).
  - The webapp and the Desktop App have no such preference; the Desktop App's 60 s is fixed.
  - The Advanced page (`advanced_sections` in `crates/ml_chat/src/settings_account.rs`) saves the webapp's own preferences with `Command::SavePreferences`, and its module comment says the names, values and defaults are the webapp's.
  - The idle time would be the first preference of MatterLite's own on the server.
- `timeline_tests.rs` checks only the status read when rows are built (offline until known, none with "availability_status_on_posts" off).
- No test was found for a status change redrawing messages already shown.
- Switching chats shows the right status, so the store holds it by then.
- Either no `StatusChanged` arrives for my own change, or the rebuilt rows are not redrawn.
- Not reproduced yet.

### Open questions
- Which category and name for the preference: a category of MatterLite's own, such as `matterlite` with `idle_seconds`, or a new name in the webapp's `advanced_settings`?

### Resolution
Pending.

### Verification
Pending.

## COMP-001: The composer has no right-click menu

- Reported: 2026-12-24
- Status: Open

### Description
No popup menu in composer to paste or copy anything.

### Steps to reproduce
1. Open a chat.
2. Right-click in the composer.

### Expected behavior
A menu opens at the pointer with Copy and Paste.

### Analysis
- The composer is an `EditorView` (`crates/ml_editor/src/EditorView.rs`), which has Copy, Cut and Paste actions on keys but no menu.
- `EditorView` is also every one-line field (search, Ctrl+K, Settings, dialogs), so a menu there would serve them all.
- The post menu (`crates/ml_chat/src/post_menu.rs`) and `Dismiss` with its anchor (`crates/warpui_core/src/elements/gui/dismiss.rs`) are the pattern for a menu at the pointer.

### Open questions
- Which items: Cut, Copy, Paste and Select all, or more (Undo, Redo)?
- In the composer only, or in every text field?

### Resolution
Pending.

### Verification
Pending.

## CHAT-002: Message text cannot be selected

- Reported: 2026-12-24
- Status: Open

### Description
Selecting test of a message is not implemented.

### Steps to reproduce
1. Open a chat.
2. Drag the pointer across the text of a message.

### Expected behavior
The text under the drag is selected, and Ctrl+C copies it.

### Analysis
- Messages are drawn with WarpUI `Text` elements.
- WarpUI has `SelectableArea` (`crates/warpui_core/src/elements/gui/selectable_area.rs`), and `Text` can be selectable inside one, but no MatterLite view uses it.
- Today a message's text is copied whole with the post menu's "Copy text" (`crates/ml_chat/src/post_menu.rs`).

### Open questions
- Selection within one message only, or across several messages as in the webapp?
- Should a copy give the text as shown or the message's Markdown?

### Resolution
Pending.

### Verification
Pending.

## COMP-002: Typing outside the composer does not go to the composer

- Reported: 2026-12-24
- Status: Open

### Description
Move back to composer on typing text automatically and don't miss first typed character.

### Steps to reproduce
1. Open a chat.
2. Click a message, so the composer loses the focus.
3. Type a letter.

### Expected behavior
The composer takes the focus and gets every typed character, the first one included.

### Analysis
- `ChannelView` (`crates/ml_chat/src/channel_view.rs`) has no handler that passes typed characters (`Event::TypedCharacters`) on to the composer.
- The webapp does this in `shouldFocusMainTextbox` (`webapp/channels/src/utils/post_utils.ts`), called on every key press by `use_textbox_focus.tsx`.
- It moves the focus for a single printable key without Ctrl, Alt or Cmd, and for Ctrl+V.
- It keeps the focus where it is in inputs, text areas and editable text, and for Space on a button or link.

### Open questions
- Only while the focus is in the chat, or anywhere except text fields and views with their own letter keys (the Calendar, MapWrap, lists)?
- Should Ctrl+V paste into the composer from outside it, as in the webapp?

### Resolution
Pending.

### Verification
Pending.

## COMP-003: The composer has no send button

- Reported: 2026-12-24
- Status: Open

### Description
Add send button.

### Steps to reproduce
1. Open a chat.
2. Look at the composer.

### Expected behavior
A button in the composer sends the message, as Enter does.

### Analysis
- The composer's row (`ComposerView::render` in `crates/ml_chat/src/composer_view.rs`) holds the editor, the Vim badge, and the snippet and attach buttons.
- A send button would go after the attach button.
- The webapp's is `webapp/channels/src/components/advanced_text_editor/send_button/send_button.tsx`.

### Open questions
- Disabled while there is nothing to send?
- The same button for an edit in place (Save)?

### Resolution
Pending.

### Verification
Pending.

## MAP-001: Loading from MapWrap leaves history between not loaded

- Reported: 2026-12-24
- Status: Open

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
Pending.

### Verification
Pending.
