// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn id(name: &str) -> ChatKey {
    ChatKey::Channel(ChannelId::from(name))
}

/// A channel key's own channel; threads "t<channel>" are in their channel ("ta" in "a").
fn channel_of(key: &ChatKey) -> Option<ChannelId> {
    match key {
        ChatKey::Channel(channel) => Some(channel.clone()),
        ChatKey::Thread(root) => root.as_str().strip_prefix('t').map(ChannelId::from),
        ChatKey::File(_) => None,
    }
}

fn thread(name: &str) -> ChatKey {
    ChatKey::Thread(PostId::from(name))
}

fn file_of(name: &str, channel: &str) -> ChatKey {
    ChatKey::File(FileTab {
        id: name.into(),
        name: format!("{name}.txt"),
        channel: channel.into(),
        post: PostId::from(""),
        root: PostId::default(),
        role: FileRole::Posted,
    })
}

fn names(tabs: &ChatTabs) -> Vec<String> {
    tabs.tabs()
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let mut name = tab.key.to_string();
            if tab.pinned {
                name.insert(0, '^');
            }
            if tabs.active() == Some(index) {
                name.push('*');
            }
            name
        })
        .collect()
}

#[test]
fn opening_focuses_or_adds_next_to_the_active_tab() {
    let mut tabs = ChatTabs::new(12);
    assert_eq!(tabs.open(id("a")), Opened::New { closed: vec![] });
    tabs.open(id("b"));
    tabs.open(id("c"));
    assert_eq!(names(&tabs), ["a", "b", "c*"]);
    assert_eq!(tabs.open(id("a")), Opened::Focused);
    tabs.open(id("d"));
    assert_eq!(names(&tabs), ["a", "d*", "b", "c"]);
}

#[test]
fn the_least_recently_used_unpinned_tab_closes_beyond_the_cap() {
    let mut tabs = ChatTabs::new(3);
    for name in ["a", "b", "c"] {
        tabs.open(id(name));
    }
    tabs.toggle_pin(0); // a pinned: not counted, never closed
    tabs.open(id("b")); // b used more recently than c
    assert_eq!(names(&tabs), ["^a", "b*", "c"]);
    tabs.open(id("d"));
    // e makes four unpinned tabs: c, used longest ago, closes.
    assert_eq!(
        tabs.open(id("e")),
        Opened::New {
            closed: vec![id("c")]
        }
    );
    assert_eq!(names(&tabs), ["^a", "b", "d", "e*"]);
    assert_eq!(
        tabs.open(id("f")),
        Opened::New {
            closed: vec![id("b")]
        }
    );
    assert_eq!(names(&tabs), ["^a", "d", "e", "f*"]);
    // A lower cap closes at once, never the active tab.
    assert_eq!(tabs.set_cap(1), vec![id("d"), id("e")]);
    assert_eq!(names(&tabs), ["^a", "f*"]);
}

#[test]
fn closing_activates_the_most_recently_used_tab_and_reopen_brings_it_back() {
    // ReportedIssues.md TAB-001: not the neighbour
    let mut tabs = ChatTabs::new(12);
    for name in ["a", "b", "c", "d"] {
        tabs.open(id(name));
    }
    tabs.activate(0);
    tabs.activate(2);
    assert_eq!(tabs.close(2, channel_of), Some(id("c")));
    assert_eq!(names(&tabs), ["a*", "b", "d"]);
    // closing a tab that isn't shown keeps the shown one
    tabs.close(1, channel_of);
    assert_eq!(names(&tabs), ["a*", "d"]);
    tabs.close(0, channel_of);
    assert_eq!(names(&tabs), ["d*"]);
    assert_eq!(tabs.reopen(), Some(id("a")));
    assert_eq!(tabs.reopen(), Some(id("b")));
    assert_eq!(names(&tabs), ["d", "a", "b*"]);
    tabs.close(0, channel_of);
    tabs.close(0, channel_of);
    tabs.close(0, channel_of);
    assert_eq!(tabs.active(), None);
}

#[test]
fn closing_a_file_shows_its_chat_or_else_a_thread_of_it() {
    // ReportedIssues.md TAB-001
    let mut tabs = ChatTabs::new(12);
    tabs.set_new_at_end(true);
    let close = |tabs: &mut ChatTabs, key: ChatKey| {
        let index = tabs.position(&key).unwrap();
        tabs.close(index, channel_of);
    };
    for key in [id("a"), thread("tb"), id("c"), file_of("f", "a")] {
        tabs.open(key);
    }
    // a is the chat, though c was used later
    close(&mut tabs, file_of("f", "a"));
    assert_eq!(names(&tabs), ["a*", "thread:tb", "c"]);
    // only a thread of b is open: it is shown
    tabs.open(file_of("g", "b"));
    close(&mut tabs, file_of("g", "b"));
    assert_eq!(names(&tabs), ["a", "thread:tb*", "c"]);
    // no tab shows its chat: the most recently used tab
    tabs.activate(2);
    tabs.open(file_of("h", "z"));
    close(&mut tabs, file_of("h", "z"));
    assert_eq!(names(&tabs), ["a", "thread:tb", "c*"]);
    // in a split tab, the chat's pane gets the focus
    assert!(tabs.split(0, id("x"), Direction::Right));
    tabs.activate(2);
    tabs.open(file_of("i", "a"));
    close(&mut tabs, file_of("i", "a"));
    assert_eq!(tabs.active(), Some(0));
    assert_eq!(tabs.active_key(), Some(&id("a")));
}

#[test]
fn pinning_moves_tabs_into_the_pinned_group() {
    let mut tabs = ChatTabs::new(12);
    for name in ["a", "b", "c"] {
        tabs.open(id(name));
    }
    assert_eq!(tabs.toggle_pin(2), 0);
    assert_eq!(names(&tabs), ["^c*", "a", "b"]);
    assert_eq!(tabs.toggle_pin(2), 1);
    assert_eq!(names(&tabs), ["^c*", "^b", "a"]);
    // New tabs never go between pinned ones.
    tabs.open(id("d"));
    assert_eq!(names(&tabs), ["^c", "^b", "d*", "a"]);
    assert_eq!(tabs.close_others(2), vec![id("a")]);
    assert_eq!(names(&tabs), ["^c", "^b", "d*"]);
    assert_eq!(tabs.toggle_pin(0), 1);
    assert_eq!(names(&tabs), ["^b", "c", "d*"]);
}

#[test]
fn saved_tabs_come_back_without_gone_chats() {
    let mut tabs = ChatTabs::new(12);
    for name in ["a", "b", "c"] {
        tabs.open(id(name));
    }
    tabs.toggle_pin(2);
    tabs.activate(2);
    let json = tabs.to_json();
    let restored = ChatTabs::from_json(&json, 12, |channel| *channel != id("a"));
    assert_eq!(names(&restored), ["^c", "b*"]);
    let restored = ChatTabs::from_json(&json, 12, |channel| *channel != id("b"));
    assert_eq!(names(&restored), ["^c*", "a"]);
    assert!(
        ChatTabs::from_json("garbage", 12, |_| true)
            .tabs()
            .is_empty()
    );
}

#[test]
fn chats_that_disappear_lose_their_tabs() {
    let mut tabs = ChatTabs::new(12);
    for name in ["a", "b", "c"] {
        tabs.open(id(name));
    }
    tabs.activate(0);
    tabs.activate(1);
    assert_eq!(tabs.retain(|channel| *channel != id("b")), vec![id("b")]);
    // The most recently used remaining tab becomes active.
    assert_eq!(names(&tabs), ["a*", "c"]);
}

#[test]
fn threads_have_tabs_too_and_old_lists_still_load() {
    let mut tabs = ChatTabs::new(12);
    tabs.open(id("a"));
    let thread = ChatKey::Thread("root".into());
    tabs.open(thread.clone());
    assert_eq!(names(&tabs), ["a", "thread:root*"]);
    // Focus-or-open works for threads as for chats.
    tabs.open(id("a"));
    assert_eq!(tabs.open(thread.clone()), Opened::Focused);

    let json = tabs.to_json();
    assert!(json.contains(r#"{"thread":"root"}"#), "{json}");
    let restored = ChatTabs::from_json(&json, 12, |_| true);
    assert_eq!(names(&restored), ["a", "thread:root*"]);

    // A list saved before threads: tabs by channel, the active one as a plain id.
    let old = r#"{"tabs":[{"channel":"a","pinned":true},{"channel":"b"}],"active":"b"}"#;
    let restored = ChatTabs::from_json(old, 12, |_| true);
    assert_eq!(names(&restored), ["^a", "b*"]);
}

#[test]
fn thread_titles_are_the_start_of_the_root() {
    assert_eq!(thread_title("Ship it?"), "Ship it?");
    assert_eq!(thread_title("\n  Release   plan\nmore"), "Release plan");
    assert_eq!(
        thread_title("Thread root: should we ship the WebSocket resume fix today?"),
        "Thread root: should we ship th…"
    );
    assert_eq!(thread_title("   "), "Thread");
}

#[test]
fn files_have_tabs_that_are_saved_with_their_names() {
    let mut tabs = ChatTabs::new(12);
    tabs.open(id("a"));
    let file = ChatKey::File(FileTab {
        id: "f1".into(),
        name: "notes.md".into(),
        channel: "a".into(),
        post: "p1".into(),
        root: PostId::default(),
        role: FileRole::Posted,
    });
    tabs.open(file.clone());
    assert_eq!(names(&tabs), ["a", "file:f1*"]);
    assert!(!file.is_chat() && file.channel().is_none());
    assert_eq!(file.file().map(|file| file.name.as_str()), Some("notes.md"));
    let json = tabs.to_json();
    assert!(
        json.contains(r#""file":{"id":"f1","name":"notes.md""#),
        "{json}"
    );
    let restored = ChatTabs::from_json(&json, 12, |_| true);
    assert_eq!(names(&restored), ["a", "file:f1*"]);
    assert_eq!(restored.active_key(), Some(&file));
}

#[test]
fn a_kept_tab_is_pinned_without_being_shown() {
    let mut tabs = ChatTabs::new(2);
    tabs.open(id("a"));
    tabs.open(id("b"));
    tabs.toggle_pin(0);
    assert_eq!(names(&tabs), ["^a", "b*"]);
    tabs.keep(id("f"));
    // After the pinned tabs; the shown tab stays the same and the cap closes nothing.
    assert_eq!(names(&tabs), ["^a", "^f", "b*"]);
    // A tab it has already stays as it is.
    tabs.keep(id("b"));
    assert_eq!(names(&tabs), ["^a", "^f", "b*"]);
}

#[test]
fn tabs_move_within_their_group() {
    let mut tabs = ChatTabs::new(12);
    for name in ["a", "b", "c", "d"] {
        tabs.open(id(name));
    }
    tabs.toggle_pin(0);
    tabs.activate(1);
    assert_eq!(names(&tabs), ["^a", "b*", "c", "d"]);
    // Dragged right twice: the active tab stays active.
    assert_eq!(tabs.move_tab(1, 3), Some(3));
    assert_eq!(names(&tabs), ["^a", "c", "d", "b*"]);
    // An unpinned tab can't go among the pinned ones, nor a pinned one out.
    assert_eq!(tabs.move_tab(1, 0), None);
    assert_eq!(tabs.move_tab(0, 2), None);
    assert_eq!(tabs.move_tab(3, 3), None);
    assert_eq!(names(&tabs), ["^a", "c", "d", "b*"]);
    // The order is saved with the tabs.
    let saved = ChatTabs::from_json(&tabs.to_json(), 12, |_| true);
    assert_eq!(names(&saved), ["^a", "c", "d", "b*"]);
}

#[test]
fn closing_to_the_right_keeps_the_pinned_tabs() {
    let mut tabs = ChatTabs::new(12);
    for name in ["a", "b", "c", "d"] {
        tabs.open(id(name));
    }
    tabs.toggle_pin(3);
    tabs.activate(3);
    assert_eq!(names(&tabs), ["^d", "a", "b", "c*"]);
    let closed = tabs.close_right(1);
    assert_eq!(closed, [id("b"), id("c")]);
    // The active tab was closed: the one kept becomes active.
    assert_eq!(names(&tabs), ["^d", "a*"]);
    // From a pinned tab: the unpinned ones go, pinned ones stay.
    tabs.open(id("e"));
    tabs.activate(0);
    assert_eq!(tabs.close_right(0), [id("a"), id("e")]);
    assert_eq!(names(&tabs), ["^d*"]);
    // Reopen brings them back.
    assert_eq!(tabs.reopen(), Some(id("e")));
}

#[test]
fn tabs_keep_their_names_and_know_which_were_shown_last() {
    let mut tabs = ChatTabs::new(12);
    for name in ["a", "b", "c"] {
        tabs.open(id(name));
    }
    tabs.activate(0);
    // Shown: a (now), c, b.
    assert_eq!(tabs.recent_order(), [0, 2, 1]);
    tabs.rename(1, Some("  Releases ".into()));
    assert_eq!(tabs.tabs()[1].title.as_deref(), Some("Releases"));
    let saved = ChatTabs::from_json(&tabs.to_json(), 12, |_| true);
    assert_eq!(saved.tabs()[1].title.as_deref(), Some("Releases"));
    // An empty name gives the chat's back.
    tabs.rename(1, Some(" ".into()));
    assert_eq!(tabs.tabs()[1].title, None);
    // New tabs at the end.
    tabs.set_new_at_end(true);
    tabs.open(id("d"));
    assert_eq!(names(&tabs), ["a", "b", "c", "d*"]);
    tabs.set_new_at_end(false);
    tabs.activate(0);
    tabs.open(id("e"));
    assert_eq!(names(&tabs), ["a", "e*", "b", "c", "d"]);
}

/// The panes of a tab as names, the focused one marked.
fn panes(tabs: &ChatTabs, index: usize) -> Vec<String> {
    let tab = &tabs.tabs()[index];
    tab.keys()
        .into_iter()
        .map(|key| {
            let mut name = key.to_string();
            if *key == tab.key {
                name.push('*');
            }
            name
        })
        .collect()
}

#[test]
fn splitting_adds_a_focused_pane_and_moves_a_chat_open_elsewhere() {
    let mut tabs = ChatTabs::new(12);
    tabs.open(id("a"));
    tabs.open(id("b"));
    tabs.open(id("c"));
    tabs.activate(0);
    assert!(tabs.split(0, id("d"), Direction::Right));
    assert_eq!(panes(&tabs, 0), ["a", "d*"]);
    assert_eq!(tabs.active_key(), Some(&id("d")));
    // b had a tab of its own: it moves into the split.
    assert!(tabs.split(0, id("b"), Direction::Down));
    assert_eq!(panes(&tabs, 0), ["a", "d", "b*"]);
    assert_eq!(names(&tabs), ["b*", "c"]);
    // Opening a chat in a pane focuses its tab and pane.
    tabs.open(id("c"));
    assert_eq!(tabs.open(id("a")), Opened::Focused);
    assert_eq!(tabs.active(), Some(0));
    assert_eq!(panes(&tabs, 0), ["a*", "d", "b"]);
    assert_eq!(tabs.position(&id("d")), Some(0));
    // A chat in this tab already only gets the focus.
    assert!(tabs.split(0, id("d"), Direction::Right));
    assert_eq!(panes(&tabs, 0), ["a", "d*", "b"]);
    assert!(!tabs.split(5, id("e"), Direction::Right));
}

#[test]
fn closing_a_pane_focuses_the_one_taking_its_place() {
    let mut tabs = ChatTabs::new(12);
    tabs.open(id("a"));
    tabs.split(0, id("b"), Direction::Right);
    tabs.split(0, id("c"), Direction::Down);
    // a | (b over c), c focused: b takes its place.
    assert_eq!(tabs.close_pane(0), Some(id("c")));
    assert_eq!(panes(&tabs, 0), ["a", "b*"]);
    assert_eq!(tabs.close_pane(0), Some(id("b")));
    // One pane left: no split, and closing a pane does nothing.
    assert!(tabs.tabs()[0].panes.is_none());
    assert_eq!(names(&tabs), ["a*"]);
    assert_eq!(tabs.close_pane(0), None);
    // A closed pane comes back as a tab.
    assert_eq!(tabs.reopen(), Some(id("b")));
    assert_eq!(names(&tabs), ["a", "b*"]);
}

#[test]
fn a_pane_moves_out_to_a_tab_of_its_own() {
    let mut tabs = ChatTabs::new(12);
    tabs.open(id("a"));
    tabs.open(id("z"));
    tabs.activate(0);
    tabs.split(0, id("b"), Direction::Right);
    assert!(tabs.move_pane_out(0, &id("a")));
    assert_eq!(names(&tabs), ["b", "a*", "z"]);
    assert!(!tabs.move_pane_out(0, &id("b")));
}

#[test]
fn split_tabs_are_saved_closed_and_reopened_whole() {
    let mut tabs = ChatTabs::new(12);
    tabs.open(id("a"));
    tabs.split(0, id("b"), Direction::Right);
    tabs.set_flexes(0, &[1.5, 0.5]);
    tabs.open(id("c"));
    let json = tabs.to_json();
    let back = ChatTabs::from_json(&json, 12, |_| true);
    assert_eq!(back.to_json(), json);
    assert_eq!(panes(&back, 0), ["a", "b*"]);
    assert_eq!(back.tabs()[0].panes.as_ref().unwrap().flexes(), [1.5, 0.5]);
    // Gone chats leave the split; a chat is in one place only.
    let back = ChatTabs::from_json(&json, 12, |key| *key != id("b"));
    assert_eq!(names(&back), ["a", "c*"]);
    assert!(back.tabs()[0].panes.is_none());
    // Closing the tab and reopening it brings the split back, without a chat open since.
    let mut tabs = back;
    tabs.split(0, id("b"), Direction::Right);
    tabs.split(0, id("d"), Direction::Right);
    tabs.close(0, channel_of);
    tabs.open(id("d"));
    assert_eq!(tabs.reopen(), Some(id("b")));
    let index = tabs.active().unwrap();
    assert_eq!(panes(&tabs, index), ["a", "b*"]);
}

#[test]
fn panes_of_gone_chats_close() {
    let mut tabs = ChatTabs::new(12);
    tabs.open(id("x"));
    tabs.open(id("a"));
    tabs.split(1, id("b"), Direction::Right);
    tabs.split(1, id("c"), Direction::Right);
    let removed = tabs.retain(|key| *key != id("c") && *key != id("x"));
    assert_eq!(removed, [id("x"), id("c")]);
    assert_eq!(tabs.active(), Some(0));
    assert_eq!(panes(&tabs, 0), ["a", "b*"]);
    tabs.retain(|key| *key != id("a") && *key != id("b"));
    assert!(tabs.tabs().is_empty());
    assert_eq!(tabs.active(), None);
}

#[test]
fn closing_a_new_text_file_of_a_thread_shows_the_thread() {
    // ReportedIssues.md COMP-005: it goes back to the composer it was made from
    let mut tabs = ChatTabs::new(12);
    tabs.set_new_at_end(true);
    let ChatKey::File(mut file) = file_of("s", "a") else {
        unreachable!()
    };
    file.root = PostId::from("ta");
    for key in [thread("ta"), id("a"), ChatKey::File(file)] {
        tabs.open(key);
    }
    tabs.close(2, channel_of);
    assert_eq!(names(&tabs), ["thread:ta*", "a"]);
}

#[test]
fn a_renamed_file_keeps_its_tab() {
    // ReportedIssues.md COMP-005
    let mut tabs = ChatTabs::new(12);
    tabs.open(id("a"));
    tabs.open(file_of("f", "a"));
    tabs.rename(1, Some("Mine".to_owned()));
    let ChatKey::File(mut renamed) = file_of("f", "a") else {
        unreachable!()
    };
    renamed.name = "notes.md".to_owned();
    assert!(tabs.replace_key(&file_of("f", "a"), ChatKey::File(renamed.clone())));
    assert_eq!(tabs.active_key(), Some(&ChatKey::File(renamed.clone())));
    // the tab's own title stays
    assert_eq!(tabs.tabs()[1].title.as_deref(), Some("Mine"));
    // in a split tab, its pane
    let mut tabs = ChatTabs::new(12);
    tabs.open(id("a"));
    assert!(tabs.split(0, file_of("g", "a"), Direction::Right));
    let ChatKey::File(mut renamed) = file_of("g", "a") else {
        unreachable!()
    };
    renamed.name = "other.md".to_owned();
    assert!(tabs.replace_key(&file_of("g", "a"), ChatKey::File(renamed.clone())));
    assert!(tabs.tabs()[0].keys().contains(&&ChatKey::File(renamed)));
    assert!(tabs.tabs()[0].keys().contains(&&id("a")));
    assert!(!tabs.replace_key(&id("z"), id("y")));
}
