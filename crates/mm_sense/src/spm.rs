// SPDX-License-Identifier: AGPL-3.0-only

//! The embedding model's tokenizer, compact (M5 step 10): the pipeline its `tokenizer.json`
//! describes, as the `tokenizers` crate runs it, in a few megabytes rather than the 220 MB
//! that crate's Unigram model takes for its 250k-piece vocabulary (a trie with a map per
//! node).
//!
//! 1. Special tokens (`<s>`, `</s>`, `<unk>`, …) are found in the raw text, leftmost-longest.
//! 2. The rest is normalised by SentencePiece's precompiled charsmap (`spm_precompiled`, the
//!    crate `tokenizers` uses), grapheme by grapheme as `tokenizers` does.
//! 3. Split on whitespace; each word gets a "▁" prefix and is split before every "▁".
//! 4. Each piece is cut by Viterbi over the vocabulary's log-probabilities: prefixes in
//!    increasing length, the first best path kept on ties, a character no piece covers is
//!    `<unk>` (the lowest score − 10), consecutive unknowns fused.
//! 5. Truncated to the maximum with `<s>` … `</s>` around.
//!
//! The ids match `tokenizers`' (`spm_tests.rs`; the real-data test over a cache).

use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;
use spm_precompiled::Precompiled;
use unicode_segmentation::UnicodeSegmentation as _;

const UNK_PENALTY: f64 = 10.0;
const SPACE: char = '\u{2581}';

/// The parts of `tokenizer.json` this reads.
#[derive(Deserialize)]
struct File {
    model: Model,
    normalizer: Normalizer,
    added_tokens: Vec<AddedToken>,
}

#[derive(Deserialize)]
struct Model {
    vocab: Vec<(String, f64)>,
    unk_id: usize,
}

#[derive(Deserialize)]
struct Normalizer {
    precompiled_charsmap: String,
}

#[derive(Deserialize)]
struct AddedToken {
    id: u32,
    content: String,
}

pub struct SpmTokenizer {
    /// Piece → id and score.
    pieces: HashMap<Box<str>, (u32, f64)>,
    /// The longest piece, in bytes.
    longest: usize,
    unk_id: u32,
    unk_score: f64,
    normalizer: Precompiled,
    /// Special tokens matched in the raw text, longest first.
    specials: Vec<(String, u32)>,
    bos: u32,
    eos: u32,
}

impl SpmTokenizer {
    pub fn from_file(path: &Path) -> Result<SpmTokenizer, String> {
        let reader = std::io::BufReader::new(std::fs::File::open(path).map_err(|e| e.to_string())?);
        let file: File = serde_json::from_reader(reader).map_err(|e| e.to_string())?;
        use base64::Engine as _;
        let charsmap = base64::engine::general_purpose::STANDARD
            .decode(&file.normalizer.precompiled_charsmap)
            .map_err(|e| e.to_string())?;
        let normalizer = Precompiled::from(&charsmap).map_err(|e| e.to_string())?;
        let min_score = file
            .model
            .vocab
            .iter()
            .map(|(_, s)| *s)
            .fold(f64::INFINITY, f64::min);
        let longest = file
            .model
            .vocab
            .iter()
            .map(|(p, _)| p.len())
            .max()
            .unwrap_or(1);
        let mut pieces = HashMap::with_capacity(file.model.vocab.len());
        for (id, (piece, score)) in file.model.vocab.into_iter().enumerate() {
            // The first of a repeated piece, as `tokenizers`' map keeps the last: none repeat.
            pieces.insert(piece.into_boxed_str(), (id as u32, score));
        }
        let id_of = |name: &str| {
            file.added_tokens
                .iter()
                .find(|t| t.content == name)
                .map(|t| t.id)
        };
        let mut specials: Vec<(String, u32)> = file
            .added_tokens
            .iter()
            .map(|t| (t.content.clone(), t.id))
            .collect();
        specials.sort_by_key(|(content, _)| std::cmp::Reverse(content.len()));
        Ok(SpmTokenizer {
            pieces,
            longest,
            unk_id: file.model.unk_id as u32,
            unk_score: min_score - UNK_PENALTY,
            normalizer,
            bos: id_of("<s>").ok_or("no <s>")?,
            eos: id_of("</s>").ok_or("no </s>")?,
            specials,
        })
    }

    /// The ids of `text`, at most `max` with `<s>` and `</s>` around.
    pub fn encode(&self, text: &str, max: usize) -> Vec<u32> {
        let mut ids = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            match self.next_special(rest) {
                Some((at, content, id)) => {
                    self.encode_plain(&rest[..at], &mut ids);
                    ids.push(id);
                    rest = &rest[at + content.len()..];
                }
                None => {
                    self.encode_plain(rest, &mut ids);
                    break;
                }
            }
        }
        ids.truncate(max.saturating_sub(2));
        let mut out = Vec::with_capacity(ids.len() + 2);
        out.push(self.bos);
        out.extend(ids);
        out.push(self.eos);
        out
    }

    /// The leftmost special token in `text` (the longest where several start there).
    fn next_special<'a>(&'a self, text: &str) -> Option<(usize, &'a str, u32)> {
        self.specials
            .iter()
            .filter_map(|(content, id)| {
                text.find(content.as_str())
                    .map(|at| (at, content.as_str(), *id))
            })
            .min_by(|a, b| a.0.cmp(&b.0).then(b.1.len().cmp(&a.1.len())))
    }

    fn encode_plain(&self, text: &str, ids: &mut Vec<u32>) {
        let normalized = self.normalize(text);
        for word in normalized
            .split(char::is_whitespace)
            .filter(|w| !w.is_empty())
        {
            let word = if word.starts_with(SPACE) {
                word.to_owned()
            } else {
                format!("{SPACE}{word}")
            };
            // Split before every "▁", which stays with what follows.
            let mut start = 0;
            for (i, c) in word.char_indices().skip(1) {
                if c == SPACE {
                    self.viterbi(&word[start..i], ids);
                    start = i;
                }
            }
            self.viterbi(&word[start..], ids);
        }
    }

    /// The precompiled charsmap, grapheme by grapheme, else character by character
    /// (`tokenizers::normalizers::Precompiled`).
    fn normalize(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for grapheme in text.graphemes(true) {
            if grapheme.len() < 6
                && let Some(norm) = self.normalizer.transform(grapheme)
            {
                out.push_str(norm);
                continue;
            }
            for (i, c) in grapheme.char_indices() {
                match self.normalizer.transform(&grapheme[i..i + c.len_utf8()]) {
                    Some(norm) => out.push_str(norm),
                    None => out.push(c),
                }
            }
        }
        out
    }

    /// The best cut of `piece` (`Unigram::encode_optimized`).
    fn viterbi(&self, piece: &str, ids: &mut Vec<u32>) {
        #[derive(Clone, Copy)]
        struct Best {
            id: u32,
            score: f64,
            from: Option<usize>,
        }
        let size = piece.len();
        let mut best = vec![
            Best {
                id: 0,
                score: 0.0,
                from: None,
            };
            size + 1
        ];
        let mut at = 0;
        while at < size {
            let here = best[at].score;
            let first = piece[at..].chars().next().map_or(1, char::len_utf8);
            let mut single = false;
            let mut end = at;
            // Prefixes in increasing length, at character boundaries.
            for c in piece[at..].chars() {
                end += c.len_utf8();
                if end - at > self.longest {
                    break;
                }
                if let Some(&(id, score)) = self.pieces.get(&piece[at..end]) {
                    let node = &mut best[end];
                    if node.from.is_none() || here + score > node.score {
                        *node = Best {
                            id,
                            score: here + score,
                            from: Some(at),
                        };
                    }
                    if end - at == first {
                        single = true;
                    }
                }
            }
            if !single {
                let node = &mut best[at + first];
                if node.from.is_none() || here + self.unk_score > node.score {
                    *node = Best {
                        id: self.unk_id,
                        score: here + self.unk_score,
                        from: Some(at),
                    };
                }
            }
            at += first;
        }
        let mut path = Vec::new();
        let mut end = size;
        while end > 0 {
            let node = best[end];
            let from = node.from.unwrap_or(0);
            // Consecutive unknowns are one.
            if !(node.id == self.unk_id && path.last() == Some(&self.unk_id)) {
                path.push(node.id);
            }
            end = from;
        }
        ids.extend(path.into_iter().rev());
    }
}

#[cfg(test)]
#[path = "spm_tests.rs"]
mod tests;
