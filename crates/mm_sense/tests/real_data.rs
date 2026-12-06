// SPDX-License-Identifier: AGPL-3.0-only

//! The no-model pipeline on real chats against the prototype's numbers (MatterLite-Sense.md
//! §15), ignored by default:
//!
//! ```sh
//! MATTERLITE_SENSE_DATA=path/to/cache.sqlite \
//!     cargo test --release -p mm_sense --test real_data -- --ignored --nocapture
//! ```
//!
//! The reference boundaries are `sense/annotations/<chat>.json` (post ids only). The cache is
//! copied first; only metrics, counts and timings are printed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use mm_model::{ChannelId, PostId};
use mm_sense::metrics::{self, Window};
use mm_sense::{ChatModel, Corrections, Level, Message, Params, analyse, text, vectors};
use mm_store::Store;
use serde::Deserialize;

#[derive(Deserialize)]
struct Annotations {
    channel: String,
    windows: Vec<AnnotatedWindow>,
}

#[derive(Deserialize)]
struct AnnotatedWindow {
    first: String,
    last: String,
    boundaries: Vec<String>,
}

fn store() -> Store {
    let Some(source) = std::env::var_os("MATTERLITE_SENSE_DATA").map(PathBuf::from) else {
        panic!("set MATTERLITE_SENSE_DATA to a cache.sqlite");
    };
    let dir = tempfile::tempdir().unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{suffix}", source.display()));
        if from.exists() {
            std::fs::copy(&from, dir.path().join(format!("cache.sqlite{suffix}"))).unwrap();
        }
    }
    let (mut cache, _) = mm_cache::Cache::open(&dir.path().join("cache.sqlite")).unwrap();
    cache.hydrate().unwrap().expect("a synced cache")
}

/// The chat's messages as MatterLite reads them; `attachments: false` as the prototype did
/// (`sense/data.py`, `load`).
fn messages(store: &Store, channel: &ChannelId, attachments: bool) -> Vec<Message> {
    let mut posts: Vec<_> = store
        .posts
        .values()
        .filter(|post| &post.channel_id == channel)
        .collect();
    posts.sort_by(|a, b| (a.create_at, &a.id).cmp(&(b.create_at, &b.id)));
    posts
        .into_iter()
        .filter_map(|post| {
            let user = store.users.get(&post.user_id).map_or_else(
                || post.user_id.to_string(),
                |user| match mm_store::full_name(user) {
                    name if name.is_empty() => user.username.clone(),
                    name => name,
                },
            );
            if attachments {
                Message::of(post, &user)
            } else {
                let mut post = (**post).clone();
                post.metadata = None;
                Message::of(&post, &user)
            }
        })
        .collect()
}

fn windows(path: &Path, messages: &[Message]) -> Vec<Window> {
    let a: Annotations = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let index: HashMap<&PostId, usize> = messages
        .iter()
        .enumerate()
        .map(|(i, m)| (&m.id, i))
        .collect();
    let at = |id: &str| index[&PostId::from(id)];
    a.windows
        .iter()
        .map(|w| {
            let (start, end) = (at(&w.first), at(&w.last));
            let mut reference = vec![false; end - start + 1];
            for id in &w.boundaries {
                reference[at(id) - start] = true;
            }
            Window {
                start,
                end,
                reference,
            }
        })
        .collect()
}

fn channel_of(path: &Path) -> ChannelId {
    let a: Annotations = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    a.channel.as_str().into()
}

#[test]
#[ignore = "needs MATTERLITE_SENSE_DATA"]
fn the_no_model_pipeline_finds_the_annotated_boundaries() {
    let annotations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sense/annotations");
    let store = store();
    // The prototype's no-model Pk and F1 with an exact SVD (`TruncatedSVD(algorithm="arpack")`).
    // Its randomised SVD varies with the seed: DM A Pk 0.26-0.30, F1 0.57-0.63; DM B Pk
    // 0.23-0.30, F1 0.62-0.68 (MatterLite-Sense.md §2.1).
    for (file, want_pk, want_f1) in [("dm-a.json", 0.298, 0.59), ("dm-b.json", 0.283, 0.65)] {
        let path = annotations.join(file);
        // As the prototype read the chat, and as MatterLite does (with attachment names).
        for attachments in [false, true] {
            let messages = messages(&store, &channel_of(&path), attachments);
            let windows = windows(&path, &messages);
            let start = Instant::now();
            let terms: Vec<Vec<String>> = messages.iter().map(|m| text::terms(&m.text)).collect();
            let vectors = vectors::lexical(&terms, 128);
            let t_vectors = start.elapsed();
            let p = Params::default();
            let sense = analyse(
                &messages,
                &terms,
                &vectors,
                Level::Words,
                &Corrections::default(),
                &p,
                i64::MAX,
            );
            let elapsed = start.elapsed();
            let mut bounds = vec![false; messages.len()];
            for segment in &sense.segments {
                bounds[segment.span.start] = true;
            }
            let e = metrics::evaluate(&windows, &bounds, 2);
            println!(
                "{file}, attachments {attachments}: {} messages, {} segments, {} specific / {} broad topics in {elapsed:?} (vectors {t_vectors:?}); Pk {:.3} WD {:.3} P {:.2} R {:.2} F1 {:.2} ({} predicted / {} true)",
                messages.len(),
                sense.segments.len(),
                sense.specific.len(),
                sense.broad.len(),
                e.pk,
                e.windowdiff,
                e.precision,
                e.recall,
                e.f1,
                e.predicted,
                e.reference
            );
            assert!(
                (e.pk - want_pk).abs() < 0.04,
                "{file}: Pk {} vs {want_pk}",
                e.pk
            );
            assert!(
                (e.f1 - want_f1).abs() < 0.06,
                "{file}: F1 {} vs {want_f1}",
                e.f1
            );
        }
    }
}

#[test]
#[ignore = "needs MATTERLITE_SENSE_DATA"]
fn updates_are_quick_and_keep_the_older_segments() {
    let annotations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sense/annotations");
    let store = store();
    let messages = messages(&store, &channel_of(&annotations.join("dm-a.json")), true);
    let n = messages.len();
    let (p, none) = (Params::default(), Corrections::default());
    let start = Instant::now();
    let (mut model, before) =
        ChatModel::analyse(messages[..n - 1].to_vec(), &none, &p, i64::MAX, None);
    let t_full = start.elapsed();
    // The newest message arrives.
    let start = Instant::now();
    let after = model.update(messages.clone(), &none, i64::MAX);
    let t_update = start.elapsed();
    let changed = before
        .segments
        .iter()
        .zip(&after.segments)
        .filter(|(a, b)| {
            (&a.first_post, &a.title, a.specific) != (&b.first_post, &b.title, b.specific)
        })
        .count();
    // After a restart, with ten more messages than stored.
    let stored = model.stored(&after, 0);
    let start = Instant::now();
    let snapshot = stored.snapshot(&messages, &none, None, &p, i64::MAX);
    let t_snapshot = start.elapsed();
    let start = Instant::now();
    let (_, restored) = ChatModel::restore(&stored, messages.clone(), &none, &p, i64::MAX);
    let t_restore = start.elapsed();
    println!(
        "dm-a: full {t_full:?}; one new message {t_update:?} ({changed} of {} segments changed); \
         stored snapshot {t_snapshot:?}, restore {t_restore:?}",
        before.segments.len()
    );
    assert_eq!(snapshot.segments, after.segments);
    assert_eq!(restored.segments.len(), after.segments.len());
    assert!(changed <= 2, "{changed} segments changed");
    assert!(t_update.as_millis() < 50, "update took {t_update:?}");
}
