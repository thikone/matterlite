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
