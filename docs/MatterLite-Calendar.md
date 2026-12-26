# MatterLite — Calendar: navigating a chat's history by date

The History pane gets two modes: **◆ Outline** ([`MatterLite-Sense.md`](MatterLite-Sense.md)
§6) and **▦ Calendar**. The Calendar is based on Telegram's calendar for shared media, but a
day shows a chat's messages and topic segments instead of photos:

- **Ctrl+Wheel zooms** through four levels: **Week** rows with ISO week numbers, **Month**
  grids, **Year** and **All**. Every level scrolls continuously through the chat's history.
- A day shows how busy it was (heat), how many messages it had, its segments in their topic
  colours, and markers for mentions, files, pinned messages and unread.
- **Clicking a day** selects it and its first entry, and shows the day's first message in
  the chat. The pane stays in the Calendar; the Outline has the same selection when the user
  switches to it.
- Topic focus, filters, range selection and History search all show on the calendar, so it
  answers "when did we talk about this?".

**Summary:**
- **Two History modes**, Outline and Calendar. "By date" goes. Until a chat has segments,
  **a day is a segment**: both modes show one entry per day with its message count.
- **History search stays local to the active chat**, with two toggles: 💬 **messages** (as
  now, plus the server pass) and ◆ **topics & dates** (titles, topic and label names, typed
  dates). Matching messages appear as children of their segments in the Outline and as a
  clickable **search strip** in MapWrap.
- **Milestone M5**, after the Outline (Sense step 5).
- **A Python prototype** in `calendar/` (its own local repository) reads a MatterLite cache,
  takes its segments from the `sense` prototype and writes an HTML mock-up. It is there to
  settle the calendar's look and feel.

Related: [`MatterLite.md`](MatterLite.md) §8.3 (cache), §10.7 (chat tabs), §10.8 (History
pane), §11 (themes); [`MatterLite-Sense.md`](MatterLite-Sense.md) §3 (concepts), §4 (MapWrap),
§6 (Outline), §16 (M5 steps).

---

## Contents

1. [Decisions](#1-decisions)
2. [From Telegram](#2-from-telegram)
3. [Concepts](#3-concepts)
4. [The History pane](#4-the-history-pane)
5. [Levels and layout](#5-levels-and-layout)
6. [Zoom and scrolling](#6-zoom-and-scrolling)
7. [Cells](#7-cells)
8. [Interaction](#8-interaction)
9. [Search](#9-search)
10. [History not loaded](#10-history-not-loaded)
11. [Time, weeks and bounds](#11-time-weeks-and-bounds)
12. [Data and live updates](#12-data-and-live-updates)
13. [Crates and files](#13-crates-and-files)
14. [Settings and keyboard](#14-settings-and-keyboard)
15. [The prototype](#15-the-prototype)
16. [Testing](#16-testing)
17. [Milestone M5 steps](#17-milestone-m5-steps)
18. [Risks](#18-risks)
19. [Open questions](#19-open-questions)

---

## 1. Decisions

| Topic | Decision | Alternatives considered |
|---|---|---|
| Place | **A History mode**: `◆ outline` / `▦ calendar` in the toggle bar; "By date" goes | A calendar strip above the list; a third mode next to "By date" |
| Without segments | **A day is a segment**: one entry per day with its message count, in both modes (no Sense yet, Sense off, chat excluded, not yet analysed) | A separate "By date" mode |
| Groups of messages | **Sense segments** (implemented after them) | Bursts split at pauses; threads |
| Zoom | **Ctrl+Wheel** and Ctrl+= / Ctrl+-: Week rows → Month → Year → All; the date under the pointer stays in place | Pinch only; a level dropdown |
| Week level | **Week rows** with ISO week numbers, Mon–Fri wide, the weekend narrow unless it has messages | A week with an hour axis (Outlook-style time grid) |
| Order | **The chat's order in both modes**: oldest at the top, today at the bottom, opening at the bottom | Newest first, like the M3 date groups (found less usable) |
| Scrolling | **Continuous** at every level, as in Telegram | Paging by month or year |
| Click | **Only days and cells with messages**: select the day and its first entry, show the day's first message in the chat; the mode stays | Switch to the Outline (tried in the prototype: jumping away from the calendar felt wrong); clickable week numbers |
| Selection and scrolling | **Shared by both modes**; a pane scrolls only when the selection came from elsewhere and is out of view, never on a click inside it | Scroll the Outline to the clicked row (not useful: it is already in view) |
| Multi-day segments | **A bar across the days** (Week, Month) | The title repeated in every day |
| Heat | **5 levels from the chat's own quantiles** of messages per day | One scale for all chats |
| History search | **Local to the active chat**: 💬 messages (as now) and ◆ topics & dates toggles, both on by default; matched messages as children of their segments | Message search moved to the Search tab (it searches everything, M7) |
| Search in MapWrap | **A clickable search strip**: a 6 px lane at the right edge with one tick per match | Thin ticks across all lanes (Sense §4.1 before) |
| Range selection | **Drag or Shift+click across days**: limits the Outline and History search (`after:`/`before:` on the server) | Clearing history for the range (Mattermost can't delete others' posts) |
| Scope | **The active chat**; a calendar across all chats is not in M5 | All chats in one calendar |
| Milestone | **M5, after Sense step 5** (the Outline); acceptance together with Sense | M6 with the Files explorer |
| Prototype | **Python, HTML output**, in its own repository `calendar/`, segments from `sense.analyse()` | A WarpUI spike; reading `sense/out/` files |

---

## 2. From Telegram

Telegram's announcement ([Shared Media scrolling and calendar
view](https://telegram.org/blog/shared-media-scrolling-calendar-join-requests-and-more/),
November 2021) describes three things. Each becomes something else here:

| Telegram (shared media) | MatterLite (a chat's messages) |
|---|---|
| A **date bar** on the side: drag to scroll fast | **MapWrap** already does this for the chat (month and year ticks, drag to scrub, Sense §4). The History pane needs no extra scrubber. |
| **Pinch to zoom**: 2 large to ~12 small thumbnails per row | **Ctrl+Wheel** through Week, Month, Year and All (§6) |
| Tap the date bar for a **calendar with a preview per day**; tap a day to see its media | The **Calendar mode**: each day summarises its messages (heat, count, segments, markers); a click shows the day's first segment (§8) |
| Filter photos / videos | Filters for mine, mentions, files, pinned, from a person (§8.4) |

In the app (not in the post), Telegram's calendar stacks months vertically, shows a round
thumbnail on days with media and a plain number on others, and lets private chats clear
history for a selected range of days. MatterLite keeps the stacking, the plain number for
empty days and the range selection, but a range selects a span of history to look at, not
to delete.

---

## 3. Concepts

| Term | Meaning |
|---|---|
| **Entry** | What the Outline lists and the Calendar shows inside a day: a Sense **segment** (Sense §3), or a **day** where there are no segments (§4.2) |
| **Level** | The Calendar's zoom: Week, Month, Year, All |
| **Cell** | A day (Week, Month, Year) or a month (All) |
| **Active day** | A day with at least one message (after filters). Only active cells react to clicks |
| **Heat** | A cell's background, one of 5 levels from the chat's quantiles of messages per active day (§7.2) |
| **Gap day** | A day inside a gap of the cached history (Sense §3): hatched, count unknown (§10) |
| **Range** | Consecutive days selected in the Calendar; limits the Outline and History search |

---

## 4. The History pane

### 4.1 Toggle bar

```
┌ HISTORY · @carol ──────────────────────────────┐
│ [🔍 search…                  ] (x) | .* Aa      │  search field (MatterLite.md §10.10)
│ 💬 ◆ 📎 | ⏚ filter chat | ◆ outline ▦ calendar  │  toggles | mode
│ Focus: [all topics ▾]  Show: [all ▾]  9–20 Nov ✕│  focus, filter, range
│ …                                               │  Outline or Calendar
│ Local history: 9 Jun 2026 → now                 │
└─────────────────────────────────────────────────┘
```

- **Search toggles**: 💬 messages, ◆ topics & dates, 📎 files (from M6), regex and case
  (§9).
- **Filter chat** (⏚) works as now (MatterLite.md §10.8), with the matching messages.
- **Mode**: ◆ outline / ▦ calendar. The mode, the Calendar's level and its scroll position
  are kept per chat tab with the other History state (MatterLite.md §10.7).
- **Focus** is Sense's topic focus (Sense §6); **Show** is the filter (§8.4); the **range**
  chip appears while a range is selected (§8.3).
- As built (M5 step 6, [`M5.md`](M5.md) §6):
  - A mode bar under the search reads "◆ Outline ▦ Calendar", then Week Month Year All in
    the Calendar.
  - A row below holds "Show: … ▾", the range chip and what a date query says.
  - The focus bar stays below them.
  - There is no 📎 toggle before M6.

### 4.2 Entries without segments

A chat has no segments while Sense hasn't analysed it, when Sense is off (`sense.enabled`),
when the chat is excluded, and for the part of a chat that analysis hasn't reached yet. There,
**each day is one entry**:

- **Outline**: months → day rows, "Mon 9 Nov · 57". With segments, the rows are months →
  episodes → segments, as in Sense §6. Both run oldest to newest, like the chat.
- **Calendar**: the day shows heat and count; at Week level a single line "57 messages"
  takes the place of the segment lines.
- A partly analysed chat mixes both: segments where the analysis is done, days elsewhere.
  Clicking a day without segments selects the day entry and its first message.

---

## 5. Levels and layout

The Calendar runs in the chat's order, like the Outline: older weeks above, newer below, and
it opens with today's week at the bottom. Columns are the days of the week from the week
start (§11). **Mon–Fri are wide; Saturday and Sunday are narrow** (a quarter of a weekday)
unless the visible rows have messages on a weekend day, then that column is as wide as the
others.

### 5.1 Week

One row per week, the ISO week number on the left, the month's name at the row where it
starts.

```
      Mon 9        Tue 10       Wed 11       Thu 12       Fri 13      S S
W46 ┃ 57 ▓▓▓▓      12 ▒▒        –            31 ▓▓▓       4 ░        │ │
    ┃ ● Release p… ● Bikes                   ● Build fa…  ● Lunch    │ │
    ┃ ● Build fai… ● Release…               ● Release…              │ │
    ┃ +2 more      ══ Release plan ═══════════════════              │ │
Nov ┃ ...
W47 ┃ 18 ▒▒        –            9 ░          ░░ not loaded ░░░░░░░░ ░│░│
```

- A day: number, count, heat, markers (§7.3), up to **3 segment lines** (lane dot, time on
  hover, title) and "+N more".
- A **segment over several days** is a bar across them (lane colour, title) in the row's
  first free line.
- The row height fits 3 lines; a week with more segments still shows 3 and "+N more".
- As built (after M5, [`M5.md`](M5.md) "After M5"): the month's name and year are a
  heading in a gap above the row where the month starts ("November 2026"), not in the week
  number column. The heading of the month at the top stays under the weekday heading until
  the next month's pushes it up and takes its place.

### 5.2 Month

Months stacked, each a grid of week rows with the week numbers on the left and the month
and year as a header.

```
November 2026
     M   T   W   T   F   S S
W45  2   3   4   5   6   · ·
W46  9  10   –  12  13   · ·
     ▓▓  ▒   ·  ▓   ░
W47 16  17  ...
```

- A cell: day number, heat as its background, count, markers, and the day's largest segment
  title cut to the cell width (§7.1).
- Multi-day segments are a thin bar in their lane colour without a title (title on hover).

### 5.3 Year

Years stacked, each **12 small months** (3 columns × 4 rows, §19 question 1), a day being a
heat square with no text. Markers become a dot in the square's corner. A hover shows the
day's tooltip. As built: the top year's heading stays in view, as a month's does at the
Month level.

### 5.4 All

One row per year, **12 month cells**, heat from messages per month (quantiles of the chat's
active months). A click works on a month cell: the month's first segment.

---

## 6. Zoom and scrolling

- **Ctrl+Wheel** over the Calendar changes the level: one wheel step (or about 50 px of
  precise trackpad scroll) per level, Week ↔ Month ↔ Year ↔ All. `Event::ScrollWheel`
  carries `modifiers` and `precise` (`warpui_core/src/event.rs`).
- **Ctrl+= / Ctrl+-** zoom from the keyboard; **Ctrl+0** goes back to Week.
- **Anchor**: zooming with the wheel keeps the date under the pointer at the same height; from
  the keyboard, the selected day.
- **Wheel without Ctrl** scrolls. Rows are virtualised: only visible rows are laid out, and
  each level computes its row positions from the date range alone (no per-row
  measurement), so jumping years is instant.
- **Ctrl+Wheel over the Outline** does nothing (the Outline has no levels).
- Pinch on a trackpad is not handled (WarpUI has no gesture event; §19 question 3).
- As built: the Ctrl+Wheel anchor is the top of the cell or line under the pointer. A level
  chosen with its button or from the keyboard centres the selected day.

---

## 7. Cells

### 7.1 Content by level

| Level | Shows |
|---|---|
| Week | day number, count, heat, markers, 3 segment lines, "+N more", multi-day bars with titles |
| Month | day number, count, heat, markers, the largest segment title, thin multi-day bars |
| Year | heat square, one marker dot |
| All | month name, count, heat |

- Segment lines use the lane dot from `ChatColors::topics` and the title as in the Outline
  and MapWrap, with ✎ for corrected segments.
- The "largest" segment of a day is the one with the most messages that day.
- **Tooltip** on any cell: the date, count, segments of the day with their topics, markers
  spelled out ("2 mentions of you, 3 files"), "not loaded" for gap days.

### 7.2 Heat

- Five levels for active days, from the chat's 20/40/60/80 % quantiles of messages per active
  day; a day without messages has no heat; ties fall into the lower level.
- Computed per chat (and per filter, §8.4), so a quiet DM and a busy channel both show
  contrast. The tooltip gives the real count.
- Colours: one ramp in `ChatColors` (`calendar_heat`, 5 steps, light and dark variants) from
  the theme's background to its accent.

### 7.3 Markers

| Marker | When |
|---|---|
| `@` (accent) | A message that mentions me (my mention keys, `Store::mention_search_keys`) |
| 📎 | A message with files |
| 📌 | A pinned message |
| ● (unread colour) | Messages after my last view of the chat |

Week shows the icons, Month at most two (by the order above), Year a single dot.

---

## 8. Interaction

### 8.1 Click

| Input | Action |
|---|---|
| Click an active day (or month at All) | Select the day and its first entry (segment or day, §4.2), or with a filter the first entry with a filtered message; show the day's first (filtered) message in the chat (`ChannelView::show_post`, with `Command::LoadAround` when not loaded) with the permalink flash. The Calendar stays; MapWrap follows the chat |
| Click a segment line or bar | Select that segment and show its first message |
| Click an empty day, a week number, a month header | Nothing |
| Click a day or month not loaded, all of it or part of it | Load it: the engine pages from the nearest loaded history towards it (`Command::LoadSpan`) until none of it is left not loaded, and the Calendar shows its messages as they come; a partly loaded one also shows its first message in the chat (ReportedIssues.md CAL-001) |
| Hover a cell | Tooltip (§7.1) |
| Right-click a segment line | Sense's segment menu: Focus this topic, Focus this label/broad topic |

### 8.2 Keyboard

- **Arrows** move the selected day by a day or a week (all days, active or not); the view
  follows.
- **Enter** on an active day does what a click does.
- **PgUp / PgDn**: a month at Week and Month, a year at Year and All.
- **Home**: today.
- **Alt+PageUp / Alt+PageDown** (Sense's binding): the previous / next day with a segment of
  the focused topic, or with a search match.
- **Go to date…** (§14): a small field that takes the date forms of §9.3 and selects that
  day in the current mode. As built: `Ctrl/Cmd+Shift+G` puts the cursor in the History
  search field, which takes the same dates (◆ on) and scrolls to them.
- As built: the keys work while the Calendar has the pane's focus (a click in it gives it).
  Alt+PageUp/PageDown also open the day they reach.

### 8.3 Range selection

- Drag across days, or click a day and Shift+click another; at All, across months.
- The range shows as an outline around its days and a chip "9 – 20 Nov ✕" in the History
  pane; Esc or ✕ clears it.
- While set, the **Outline** shows only entries in the range, and **History search** looks
  only in the range: locally by time, on the server with `after:` / `before:` added to the
  query (MatterLite.md §10.8).
- Kept per chat tab with the other History state. As built: kept per chat for the run,
  not across restarts.

### 8.4 Filters

**Show:** All · Mine · Mentions · With files · Pinned · From… (a person picker with the
chat's members). A filter recounts every cell, recomputes the heat over the filtered counts,
and makes days without filtered messages inactive. The Outline shows only entries with
filtered messages. Kept per chat tab. As built: "From…" lists the chat's 12 most frequent
authors (not me) in the same menu; kept per chat for the run.

### 8.5 Topic focus

The focus dropdown is Sense's (Sense §6): a label or broad topic, a specific topic, or Low
confidence. In the Calendar, days without a focused segment are dimmed (they stay
clickable), and Alt+PageUp / Alt+PageDown move between the remaining days.

---

## 9. Search

### 9.1 Toggles

History search covers only the active chat (MatterLite.md §10.8). **Both toggles are on by
default** and combine:

- 💬 **Messages**: message text, author and attachment names, as now: local FTS, regex and
  case-sensitive locally, and the server pass ("Search older on server", or automatically
  past the local history). A segment shows if it contains a matching message; the **matching
  messages are its children** in the Outline, in the §10.8 row format (time, author,
  excerpt), and clicking one shows it in the chat.
- ◆ **Topics & dates**: segment titles, topic and label names, and dates (§9.3). A segment
  shows if its title or its topic matches.
- 📎 **Files** (M6) as planned in §10.8.

Months and episodes with matches open and show counts; the rest hide (Sense §6).

### 9.2 In the Calendar and MapWrap

- **Calendar**: days with matches get a **match-count badge** (matching messages, plus
  segments whose title or topic matches); other days are dimmed.
- **MapWrap search strip**: while 💬 has matches, a **6 px lane at MapWrap's right edge** shows
  one tick per matching message (accent colour, at least 2 px, at the message's height on the
  map's Y axis). A click jumps to the nearest match within 12 px, else the nearest one, and
  selects it (in the Outline or the Calendar, whichever is shown); hovering shows its excerpt
  (as built: "Match 12 of 111" and its date). The strip replaces Sense §4.1's
  "while a History query is active, its matches" ticks; the new-messages line and mentions
  stay as marks across the lanes.

### 9.3 Dates

With ◆ on, a query that reads as a date matches that day, month or year and **scrolls to it**
in either mode. Accepted forms (English month and day names, case-insensitive):

| Form | Example | Matches |
|---|---|---|
| Year | `2026` | the year |
| Month | `Nov`, `November`, `Nov 2026`, `2026-11` | the month (the latest one, if no year) |
| Day | `9 Nov`, `Nov 9`, `9 Nov 2026`, `2026-11-09` | the day |
| Week | `W47`, `W47 2026`, `2026-W47` | the ISO week |
| Relative | `today`, `yesterday` | the day |

A date query that also matches titles (`2026` in "2026 roadmap") shows both. A date outside
the chat's range says so ("The chat started on 3 Feb 2022").

---

## 10. History not loaded

- Days inside a gap of the cached history (Sense §3, `Store` gaps with their time spans,
  Sense §13.2) are **hatched** as MapWrap's gap blocks are: a faint fill, a dashed edge and
  a line every 4 px; they have no count or heat. So are months none of whose days is loaded
  (ReportedIssues.md CAL-001).
- A day only partly covered (a gap starts or ends inside it) shows its known count with
  "+" ("12+"); a horizontal line splits it, its heat in one half and the hatching in the
  other: the top half when its end is loaded (its start isn't), else the bottom half.
- A month only partly loaded is split the same way by the diagonal from its bottom left
  corner to its top right one: the top left half is hatched when its last day's end is
  loaded, else the bottom right half.
- A click on a day or month not loaded (all of it or part of it) loads it, a month all its
  days: the server can't be asked for a date's posts, so the engine pages (200 posts a
  page) from the loaded stretch nearest it by time, towards it, until no gap is left in it;
  the posts between are loaded too (`mm_sync` `span`, ReportedIssues.md CAL-001). No counts
  are estimated.
- The Calendar starts at the channel's creation date (`create_at`) and ends today. Days
  older than the oldest loaded post are one gap up to the creation date.

---

## 11. Time, weeks and bounds

- **Days** in the Mattermost user's timezone (automatic or manual), as the History date groups
  use now (`Clock`, `ml_chat::timeline`). A DST change only changes a day's length.
- **Weeks start on Monday** by default (`history.week_start`, §14); **ISO week numbers**
  (with a Sunday or Saturday start, the number of the week's Thursday, so a row keeps one
  number).
- The narrow weekend columns are always Saturday and Sunday, wherever the week start puts
  them: both at the end for a Monday start, at both ends for Sunday, at the start for
  Saturday.

---

## 12. Data and live updates

- **Source**: the chat's posts in `mm_store` (the History pane's `history::messages`) and
  Sense's segments (`sense_segments`, Sense §12). No new tables.
- **`CalendarModel`** per chat: for each day, counts (all and per filter), markers, entries
  (segments overlapping the day, or the day itself), and the gaps; heat thresholds per
  filter. Built in one pass over the posts (25k posts in a few milliseconds) off the UI
  thread, and on first use of the Calendar for a chat.
- **Updates**: a new, edited or deleted post changes its day's counts and markers; a
  `SenseUpdated` event replaces the entries of the affected days; loading history fills gap
  days. Heat thresholds are recomputed on each update (cheap: the active-day counts are
  sorted once).
- **Search** results come from the existing History search (`history::scan`, the server
  pass) and are mapped to days and MapWrap positions.
- As built: the model is rebuilt with the pane's refresh while the Calendar is shown (on the
  UI thread; each message's marks are kept while it isn't edited).

---

## 13. Crates and files

- `ml_chat`:
  - `calendar.rs` — `CalendarModel`, date maths (weeks, week start, ISO numbers), heat,
    filters, the date query parser (§9.3), with `calendar_tests.rs`.
  - `calendar_view.rs` — the element: levels, row layout and virtualisation, cells, bars,
    hit testing, zoom with anchor, range selection, keyboard.
  - `history_pane.rs` — the mode switch, the ◆ topics & dates toggle, day entries in the
    Outline, matching messages as children, the focus / filter / range row.
  - `history.rs` — "By date" grouping becomes the day entries (§4.2).
  - `map_wrap.rs` — the search strip (§9.2).
  - `settings.rs` — `[history]` (§14).
- `ml_themes`: `ChatColors::calendar_heat`. As built: the ramp is computed from the theme's
  background and accent (`CalendarColors::heat`), with no palette field.
- `mm_sense`: nothing new; the calendar reads `sense_segments` through the store.

---

## 14. Settings and keyboard

`settings.toml`, `[history]` (`ml_chat::settings`):

| Key | Default | Meaning |
|---|---|---|
| `history.week_start` | `"monday"` | `"monday"`, `"sunday"` or `"saturday"` |
| `history.calendar_weekends` | `"auto"` | `"auto"` (narrow unless they have messages), `"wide"`, `"narrow"` |

Key bindings (keymap actions, rebindable), while the Calendar has focus unless noted:

| Keys | Action |
|---|---|
| `Ctrl/Cmd+Wheel`, `Ctrl/Cmd+=` / `Ctrl/Cmd+-` | Zoom in / out |
| `Ctrl/Cmd+0` | Week level |
| Arrows, `PageUp` / `PageDown`, `Home` | Move the selected day (§8.2) |
| `Enter` | Open the selected day: its first message in the chat |
| `Alt+PageUp` / `Alt+PageDown` | Previous / next focused or matching day (Sense's binding) |
| `Ctrl/Cmd+Shift+G` (History pane and chat) | Go to date… |
| `Esc` | Clear the range |

---

## 15. The prototype

The calendar's look and feel is settled in a Python prototype first, as Sense was.

- **Repository**: `calendar/` inside the MatterLite checkout, its own local git repository
  (`main`), ignored by MatterLite's `.gitignore`. Nothing in MatterLite depends on it.
- **Segments**: from the `sense` prototype (`sense/`, a private repository). `sense` gets an
  `analyse(chat, msgs, options) -> Analysis` function (segments, topics, episodes, lane
  colours, confidence), taken out of `run.py cmd_report`, which then calls it too.
  `calendar` imports `sense` by path (`--sense PATH`, default `../sense`) and shares its
  embedding cache in `sense/out/emb/`, its chat selection (`--with`, `--channel`, `--all`)
  and its aliases.
- **Run**:

  ```
  python run.py page "../target/MatterLite data 20261118.zip" --with "DM A"
  python run.py page "../target/MatterLite data 20261118.zip" --all --cached-only
  python run.py page "../target/MatterLite data 20261118.zip" --channel "Town Square" --no-sense
  ```

  It writes `calendar/out/<chat>/calendar.html` and an index `calendar/out/index.html`.
  `--no-sense` shows the day entries (§4.2). The page embeds the chat, so `out/` is
  git-ignored and the page is never published.
- **The page**: the History pane on the left (resizable, 280–480 px, to try narrow widths),
  the messages in the middle, MapWrap on the right.
  - **Full fidelity**: the Calendar: the four levels, Ctrl+Wheel and keyboard zoom with the
    anchor, continuous scrolling, cells, heat, markers, multi-day bars, the weekend rule,
    gap days, click → selection and chat, keyboard, range selection, filters, focus, match
    badges and dimming, date queries.
  - **Simplified**: the Outline (months → entries, matching messages as children), the
    message list and MapWrap (lanes, band, search strip) reuse `sense/navigator.py`'s
    rendering where they can; search is a plain substring match for both toggles; markers
    come from what the cache has (mentions by `@username`, files, pinned, the channel's
    last view).
  - **Skipped**: the server pass, corrections, label editing, settings.
- **What it must answer** (§19): the Week level in a narrow pane, the Year layout, the heat
  thresholds, how many segment lines a day can show, the
  feel of the zoom steps. The answers come back into this document.

---

## 16. Testing

- **Unit tests** (`calendar_tests.rs`): ISO weeks across year ends (week 53, 1 January in
  week 52), each week start, DST days, the user's timezone vs. UTC; heat quantiles with few
  active days and with ties; filters recount and recompute heat; entries for a day from
  segments, from days, and mixed; multi-day segments placed in free lines; the click target
  (first entry, with a filter); gap and partly covered days; the date query parser (every
  form of §9.3, ambiguous and invalid input).
- **Layout**: row positions per level from the date range; hit testing of cells, lines, bars
  and gaps; zoom keeps the anchor date within one row; weekend columns widen and narrow.
- **MapWrap search strip**: tick positions with gaps, nearest-match click with tolerance.
- **Performance**: building the model for 25k posts < 10 ms; painting the visible rows < 2 ms;
  a level change < 1 frame.

---

## 17. Milestone M5 steps

After Sense step 5 (the Outline, which also brings the day entries and the search toggles):

1. **Prototype**: `sense.analyse()`; the `calendar` page; review of the look and feel; the
   answers written back here.
2. **Model**: `CalendarModel`, date maths, heat, filters, gaps, live updates.
3. **View**: the four levels, zoom with the anchor, continuous scrolling and virtualisation,
   cells, bars, tooltips, the `calendar_heat` colours.
4. **Interaction**: click → selection and chat, keyboard, Go to date…, range selection
   (Outline and search), filters, topic focus, persistence per tab.
5. **Search**: the ◆ topics & dates toggle and date queries, match badges and dimming,
   the MapWrap search strip.

Acceptance is Sense's last step, with the Calendar on the long chat and a partly loaded chat
on all three platforms.

Steps 1–5 are done (step 1 in `calendar/`, steps 2–5 as M5 step 6; [`M5.md`](M5.md) §6).
Acceptance (M5 step 10) ran the Calendar on the long chat and a partly loaded chat on
Windows; Linux and macOS haven't run the long chat yet.

---

## 18. Risks

- **Narrow pane**: five weekday columns in a 300 px pane leave ~50 px per day, too little for
  segment titles. The prototype tries it; the fallbacks are fewer lines with shorter titles,
  or a wider pane while the Calendar is shown.
- **Sparse chats**: a DM with a few messages a month is mostly empty days at Week level; the
  user zooms out, but the default level may need to depend on the chat (§19 question 2).
- **Partly loaded chats**: most of the calendar is hatched until history is loaded; the
  creation date and the hatching make that visible.
- **Two sources**: counts come from the store and entries from Sense; a recompute in between
  can show stale segment lines for a moment. `SenseUpdated` refreshes the affected days.

---

## 19. Open questions

Each has a proposed answer that the design above uses until decided; the prototype settles
most of them.

1. **Year layout**: 12 small months in 3 × 4, or a 53 × 7 heat strip per year? *Proposed:
   12 small months; the strip is too wide for the pane.* Built that way.
2. **Default level**: always Week, or chosen by the chat's activity (Month for chats with
   under ~3 active days a week)? *Proposed: Week, then the last level used for that chat.*
   Built that way.
3. **Trackpad pinch**: worth a WarpUI gesture event (magnify on macOS, precision touchpad
   on Windows)? *Proposed: not in M5; Ctrl+Wheel with `precise` scroll covers trackpads.*
4. **Go to date binding**: `Ctrl/Cmd+G` is taken in the editor on macOS; is
   `Ctrl/Cmd+Shift+G` free everywhere? *Proposed: yes; check the keymap when adding it.* No
   other binding uses it in MatterLite.

Decided with the user: History modes Outline and Calendar ("By date" goes), both in the
chat's order (oldest at the top, today at the bottom), a day as the
segment until segments exist, Sense segments as the groups (after Sense), week rows with
week numbers, Ctrl+Wheel zoom, clicks only on active days selecting the day's first entry and
showing its first message while the Calendar stays, one selection shared by both modes with no
scrolling of the pane that was clicked, multi-day bars, heat per chat, filters, range selection
for the Outline and search, gap days, user timezone and Monday weeks, keyboard, live updates,
no all-chats calendar and no deleting in M5; History search local to the chat with 💬
messages and ◆ topics & dates toggles (both on), matched messages as children of segments,
a clickable search strip in MapWrap; a Python prototype with HTML output in `calendar/`,
segments from `sense`, including MapWrap, focused on the calendar's look and feel.
