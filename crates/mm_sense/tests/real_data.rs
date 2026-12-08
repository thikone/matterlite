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

/// The embedding model's vectors of `messages`: from the cache's `sense_vectors` where the
/// text is the same, the others embedded with the bundled model (`MATTERLITE_MODELS`, else
/// the repository's `models`).
fn embedded(messages: &[Message]) -> mm_sense::Rows {
    use mm_sense::embedding::{self, Embedder, TextEmbedder};
    let source = PathBuf::from(std::env::var_os("MATTERLITE_SENSE_DATA").unwrap());
    let dir = tempfile::tempdir().unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{suffix}", source.display()));
        if from.exists() {
            std::fs::copy(&from, dir.path().join(format!("cache.sqlite{suffix}"))).unwrap();
        }
    }
    let (mut cache, _) = mm_cache::Cache::open(&dir.path().join("cache.sqlite")).unwrap();
    let stored = cache.sense_vectors(embedding::MODEL_ID).unwrap();
    let models = std::env::var_os("MATTERLITE_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"));
    let mut embedder: Option<Embedder> = None;
    let (mut reused, mut fresh) = (0, 0);
    let rows: Vec<Vec<f32>> = messages
        .iter()
        .map(|m| match stored.get(&m.id) {
            Some((hash, bytes)) if *hash == embedding::text_hash(&m.text) => {
                reused += 1;
                embedding::from_f16(bytes)
            }
            _ => {
                fresh += 1;
                embedder
                    .get_or_insert_with(|| Embedder::load(&models, 2).unwrap())
                    .embed(&m.text)
                    .unwrap()
            }
        })
        .collect();
    println!("  vectors: {reused} from the cache, {fresh} embedded");
    mm_sense::Rows::from_rows(&rows)
}

/// The prototype's measures on the embedding pipeline (MatterLite-Sense.md §2.1, seed-free:
/// the model's vectors are fixed). The int8 model and MatterLite's text (attachment names)
/// differ a little from the prototype's f32 vectors of the bare message.
#[test]
#[ignore = "needs MATTERLITE_SENSE_DATA and the models folder"]
fn the_embedding_pipeline_finds_the_annotated_boundaries() {
    let annotations = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sense/annotations");
    let store = store();
    for (file, want_pk, want_f1) in [("dm-a.json", 0.16, 0.70), ("dm-b.json", 0.25, 0.65)] {
        let path = annotations.join(file);
        let messages = messages(&store, &channel_of(&path), true);
        let windows = windows(&path, &messages);
        let rows = embedded(&messages);
        let start = Instant::now();
        let (_, sense) = ChatModel::analyse_with(
            messages.clone(),
            mm_sense::Source::Embedded(rows),
            &Corrections::default(),
            None,
            &Params::default(),
            i64::MAX,
            None,
        );
        let elapsed = start.elapsed();
        let mut bounds = vec![false; messages.len()];
        for segment in &sense.segments {
            bounds[segment.span.start] = true;
        }
        let e = metrics::evaluate(&windows, &bounds, 2);
        println!(
            "{file} (embedding): {} messages, {} segments, {} broad topics in {elapsed:?}; Pk {:.3} WD {:.3} P {:.2} R {:.2} F1 {:.2} (prototype {want_pk} / {want_f1})",
            messages.len(),
            sense.segments.len(),
            sense
                .broad
                .iter()
                .filter(|t| !t.segments.is_empty())
                .count(),
            e.pk,
            e.windowdiff,
            e.precision,
            e.recall,
            e.f1
        );
        assert!(
            (e.pk - want_pk).abs() < 0.05,
            "{file}: Pk {} vs {want_pk}",
            e.pk
        );
        assert!(
            (e.f1 - want_f1).abs() < 0.07,
            "{file}: F1 {} vs {want_f1}",
            e.f1
        );
    }
}

#[derive(Deserialize)]
struct Taxonomy {
    labels: Vec<TaxonomyLabel>,
}

#[derive(Deserialize)]
struct TaxonomyLabel {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    catch_all: bool,
}

#[derive(Deserialize)]
struct LabelledSegments {
    segments: Vec<LabelledSegment>,
}

#[derive(Deserialize)]
struct LabelledSegment {
    first: String,
    last: String,
    label: String,
}

/// Label accuracy on the long chat's 36 reference segments with the user's taxonomy, as
/// `fixed_labels._accuracy` measures it: the majority label of each reference segment's
/// messages. The prototype's no-model labeller (refined, on the embedding pipeline's
/// segments) got 0.44, the embedding labeller 0.42 (MatterLite-Sense.md §2.3).
#[test]
#[ignore = "needs MATTERLITE_SENSE_DATA and the models folder"]
fn labels_match_the_annotated_labels() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sense");
    let taxonomy: Taxonomy =
        serde_json::from_str(&std::fs::read_to_string(root.join("taxonomy/dm-a.json")).unwrap())
            .unwrap();
    let set = mm_sense::LabelSet {
        labels: taxonomy
            .labels
            .into_iter()
            .map(|l| mm_sense::Label {
                name: l.name,
                description: l.description,
                catch_all: l.catch_all,
            })
            .collect(),
    };
    let reference: LabelledSegments = serde_json::from_str(
        &std::fs::read_to_string(root.join("annotations/dm-a_labels.json")).unwrap(),
    )
    .unwrap();
    let store = store();
    let path = root.join("annotations/dm-a.json");
    let messages = messages(&store, &channel_of(&path), true);
    let index: HashMap<&PostId, usize> = messages
        .iter()
        .enumerate()
        .map(|(i, m)| (&m.id, i))
        .collect();
    let rows = embedded(&messages);
    for (source, name) in [
        (mm_sense::Source::Embedded(rows), "embedding segments"),
        (mm_sense::Source::Words, "no-model segments"),
    ] {
        let start = Instant::now();
        let (_, sense) = ChatModel::analyse_with(
            messages.clone(),
            source,
            &Corrections::default(),
            Some(&set),
            &Params::default(),
            i64::MAX,
            None,
        );
        let elapsed = start.elapsed();
        let mut label_of = vec![0; messages.len()];
        for s in &sense.segments {
            label_of[s.span.start..s.span.end].fill(s.broad);
        }
        let mut right = 0;
        for r in &reference.segments {
            let (a, b) = (
                index[&PostId::from(r.first.as_str())],
                index[&PostId::from(r.last.as_str())],
            );
            let mut counts = vec![0usize; set.len()];
            label_of[a..=b].iter().for_each(|&l| counts[l] += 1);
            // The first largest, as `np.bincount(...).argmax()`.
            let mut best = 0;
            for (l, &c) in counts.iter().enumerate() {
                if c > counts[best] {
                    best = l;
                }
            }
            if set.labels[best].name == r.label {
                right += 1;
            }
        }
        let accuracy = right as f64 / reference.segments.len() as f64;
        println!(
            "dm-a labels (no-model labeller, {name}): {right} of {} reference segments, accuracy {accuracy:.2} in {elapsed:?} (prototype 0.44)",
            reference.segments.len()
        );
        assert!(accuracy >= 0.30, "{name}: accuracy {accuracy}");
    }
}

/// MatterLite's tokenizer (`mm_sense::spm`) gives the `tokenizers` crate's ids for every
/// message of the cache. Only counts are printed.
#[test]
#[ignore = "needs MATTERLITE_SENSE_DATA and the models folder"]
fn the_compact_tokenizer_agrees_on_every_message() {
    let models = std::env::var_os("MATTERLITE_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"));
    let path = models.join(mm_sense::embedding::TOKENIZER_FILE);
    let ours = mm_sense::spm::SpmTokenizer::from_file(&path).unwrap();
    let mut theirs = tokenizers::Tokenizer::from_file(&path).unwrap();
    theirs
        .with_truncation(Some(tokenizers::TruncationParams {
            max_length: 128,
            ..Default::default()
        }))
        .unwrap();
    theirs.with_padding(None);
    let store = store();
    let (mut checked, mut differ) = (0, 0);
    let start = Instant::now();
    for post in store.posts.values() {
        let Some(message) = Message::of(post, "") else {
            continue;
        };
        checked += 1;
        let want = theirs.encode(message.text.as_str(), true).unwrap();
        if ours.encode(&message.text, 128) != want.get_ids() {
            differ += 1;
        }
    }
    println!(
        "{checked} messages, {differ} with other ids, in {:?}",
        start.elapsed()
    );
    assert_eq!(differ, 0);
}
