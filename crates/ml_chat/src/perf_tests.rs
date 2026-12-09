// SPDX-License-Identifier: AGPL-3.0-only

//! Timings of a chat tab's refresh on a real cache, for profiling (ignored by default):
//!
//! ```sh
//! MATTERLITE_PERF_CACHE=path/to/cache.sqlite \
//!     cargo test --release -p ml_chat perf_tests -- --ignored --nocapture
//! ```
//!
//! The cache is copied first (opening it may migrate it), and nothing is sent anywhere.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use mm_model::ChannelId;
use mm_store::ItemOptions;

use crate::channel_view::{RowParams, build_rows};
use crate::timeline::{self, ChatLookup};

fn time<T>(runs: usize, mut f: impl FnMut() -> T) -> (Duration, T) {
    let mut best = Duration::MAX;
    let mut last = None;
    for _ in 0..runs {
        let start = Instant::now();
        let value = f();
        best = best.min(start.elapsed());
        last = Some(value);
    }
    (best, last.expect("one run"))
}

#[test]
#[ignore = "needs MATTERLITE_PERF_CACHE"]
fn tab_switch_timings() {
    let Some(source) = std::env::var_os("MATTERLITE_PERF_CACHE").map(PathBuf::from) else {
        panic!("set MATTERLITE_PERF_CACHE to a cache.sqlite");
    };
    let dir = tempfile::tempdir().unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{suffix}", source.display()));
        if from.exists() {
            std::fs::copy(&from, dir.path().join(format!("cache.sqlite{suffix}"))).unwrap();
        }
    }
    let (mut cache, _) = mm_cache::Cache::open(&dir.path().join("cache.sqlite")).unwrap();
    let start = Instant::now();
    let store = cache.hydrate().unwrap().expect("a synced cache");
    println!(
        "hydrate: {:?} ({} posts, {} users)",
        start.elapsed(),
        store.posts.len(),
        store.users.len()
    );

    // The chats by size, the largest first.
    let mut chats: Vec<(&ChannelId, usize)> = store
        .timelines
        .iter()
        .map(|(channel, timeline)| (channel, timeline.len()))
        .collect();
    chats.sort_by_key(|(_, len)| std::cmp::Reverse(*len));
    let images = HashSet::new();
    let account_dir = None;
    let files = crate::file_cards::CardFiles::default();
    let embeds = super::channel_view::EmbedState::default();
    for (channel, len) in chats.into_iter().take(3) {
        let options = ItemOptions::default();
        let (items_time, items) = time(5, || store.timeline_items(channel, &options).len());
        let (rows_time, rows) = time(5, || timeline::rows(&store, channel, None));
        let (build_time, built) = time(5, || {
            build_rows(
                &store,
                &rows,
                &RowParams {
                    channel: Some(channel.clone()),
                    title: "chat",
                    theme_generation: 0,
                    images: &images,
                    account_dir: &account_dir,
                    in_thread: false,
                    sense: None,
                    files: &files,
                    embeds: &embeds,
                },
            )
        });
        let (lookup_time, _) = time(5, || ChatLookup::new(&store, channel, None));
        println!(
            "chat with {len} posts: {items} items in {items_time:?}; {} rows in {rows_time:?}; \
             row data in {build_time:?}; lookup in {lookup_time:?}",
            rows.len()
        );
        drop(built);
        // What a refresh does now: the rows of the newest part only.
        let (window_time, window_rows) = time(5, || {
            let span = timeline::bottom_span(&store, channel, timeline::WINDOW_POSTS);
            let rows = timeline::rows_in(&store, channel, None, &span);
            let built = build_rows(
                &store,
                &rows,
                &RowParams {
                    channel: Some(channel.clone()),
                    title: "chat",
                    theme_generation: 0,
                    images: &images,
                    account_dir: &account_dir,
                    in_thread: false,
                    sense: None,
                    files: &files,
                    embeds: &embeds,
                },
            );
            built.len()
        });
        println!("  windowed: {window_rows} rows in {window_time:?}");
        // MapWrap's model, before and with the analysis.
        let (plain_time, plain) = time(3, || {
            crate::map_wrap::MapModel::build(&store, channel, None, None).len()
        });
        let mut posts: Vec<_> = store
            .posts
            .values()
            .filter(|p| &p.channel_id == channel)
            .collect();
        posts.sort_by(|a, b| (a.create_at, &a.id).cmp(&(b.create_at, &b.id)));
        let messages: Vec<mm_sense::Message> = posts
            .into_iter()
            .filter_map(|p| mm_sense::Message::of(p, ""))
            .collect();
        let sense = std::sync::Arc::new(mm_sense::analyse_words(
            &messages,
            &mm_sense::Corrections::default(),
            &mm_sense::Params::default(),
            i64::MAX,
        ));
        let (map_time, segments) = time(3, || {
            crate::map_wrap::MapModel::build(&store, channel, Some(sense.clone()), None)
                .segments
                .len()
        });
        println!(
            "  map: {plain} messages in {plain_time:?} without analysis; {segments} segments in {map_time:?}"
        );
    }
}

/// The History pane's models on the largest chat and on a partly loaded one (M5 step 10:
/// "the Calendar on the long chat and a partly loaded chat"): marks, the Calendar's model, a
/// screen of week rows, and the Outline. Only counts and timings are printed.
#[test]
#[ignore = "needs MATTERLITE_PERF_CACHE"]
fn history_timings() {
    use crate::calendar::{self, CalPost, CalendarModel, Show, WeekStart};
    let Some(source) = std::env::var_os("MATTERLITE_PERF_CACHE").map(PathBuf::from) else {
        panic!("set MATTERLITE_PERF_CACHE to a cache.sqlite");
    };
    let dir = tempfile::tempdir().unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{suffix}", source.display()));
        if from.exists() {
            std::fs::copy(&from, dir.path().join(format!("cache.sqlite{suffix}"))).unwrap();
        }
    }
    let (mut cache, _) = mm_cache::Cache::open(&dir.path().join("cache.sqlite")).unwrap();
    let store = cache.hydrate().unwrap().expect("a synced cache");
    let now = chrono::Utc::now().timestamp_millis();
    let clock = timeline::Clock::of(&store);
    let today = clock.today(now);
    let mut chats: Vec<(&ChannelId, usize)> = store
        .timelines
        .iter()
        .map(|(channel, timeline)| (channel, timeline.len()))
        .collect();
    chats.sort_by_key(|(_, len)| std::cmp::Reverse(*len));
    // The largest chat, and the largest one whose older history isn't loaded.
    let partly = chats
        .iter()
        .find(|(channel, _)| {
            crate::history::gaps(&store, channel, now)
                .iter()
                .any(|&(from, _)| from == 0 || from < now - 86_400_000)
                && chats[0].0 != *channel
        })
        .copied();
    let picked: Vec<(&ChannelId, usize, &str)> =
        std::iter::once((chats[0].0, chats[0].1, "largest"))
            .chain(partly.map(|(c, n)| (c, n, "partly loaded")))
            .collect();
    let keys: Vec<String> = store
        .mention_search_keys()
        .iter()
        .map(|key| key.to_lowercase())
        .collect();
    for (channel, len, kind) in picked {
        let mut posts: Vec<_> = store
            .posts
            .values()
            .filter(|p| &p.channel_id == channel && !p.is_system())
            .cloned()
            .collect();
        posts.sort_by(|a, b| (a.create_at, &a.id).cmp(&(b.create_at, &b.id)));
        let messages: Vec<mm_sense::Message> = posts
            .iter()
            .filter_map(|p| mm_sense::Message::of(p, ""))
            .collect();
        let sense = mm_sense::analyse_words(
            &messages,
            &mm_sense::Corrections::default(),
            &mm_sense::Params::default(),
            i64::MAX,
        );
        let gaps = crate::history::gaps(&store, channel, now);
        let (marks_time, cal_posts) = time(3, || {
            posts
                .iter()
                .map(|post| CalPost {
                    id: post.id.clone(),
                    at: post.create_at,
                    user: post.user_id.clone(),
                    marks: calendar::marks_of(post, &store.me, &keys),
                })
                .collect::<Vec<_>>()
        });
        let show = Show::All;
        let (build_time, model) = time(3, || {
            CalendarModel::build(&calendar::Source {
                posts: &cal_posts,
                sense: Some(&sense),
                clock: &clock,
                last_viewed_at: store
                    .channel_members
                    .get(channel)
                    .map(|member| member.last_viewed_at),
                gaps: &gaps,
                created_at: store.channels.get(channel).map(|c| c.create_at),
                today,
                show: &show,
            })
        });
        // A screen of the Week level: eight rows ending today.
        let last_row = calendar::week_start_of(today, WeekStart::Monday);
        let (rows_time, lines) = time(5, || {
            (0..8)
                .map(|k| {
                    model
                        .week_lines(last_row - chrono::Days::new(7 * k), 3)
                        .lines
                        .len()
                })
                .sum::<usize>()
        });
        let gap_days = (0..365)
            .filter(|k| model.gap(today - chrono::Days::new(*k)).is_some())
            .count();
        let open = crate::outline::OpenMonths::default();
        let (outline_time, entries) = time(3, || {
            crate::outline::outline(&crate::outline::Input {
                posts: &posts,
                sense: Some(&sense),
                clock: &clock,
                matches: None,
                topic_match: None,
                open: &open,
                only: None,
            })
            .len()
        });
        println!(
            "{kind} chat, {len} timeline items, {} posts, {} segments, {} gaps ({gap_days} of the \
             last 365 days not loaded): marks {marks_time:?}; calendar {build_time:?}; a screen of \
             week rows ({lines} lines) {rows_time:?}; outline {entries} entries {outline_time:?}",
            posts.len(),
            sense.segments.len(),
            gaps.len()
        );
    }
}
