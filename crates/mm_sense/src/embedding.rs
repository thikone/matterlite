// SPDX-License-Identifier: AGPL-3.0-only

//! Message vectors from the bundled embedding model (MatterLite-Sense.md §9.2, §13.4):
//! `paraphrase-multilingual-MiniLM-L12-v2`, its int8 ONNX export, run by ONNX Runtime
//! (Microsoft's CPU build, loaded at run time from the models folder), mean pooling over the
//! tokens, L2-normalised (`sense/embed.py`).
//!
//! One message per run: the int8 export quantises activations per tensor, so padding or other
//! messages in a batch change a message's vector (the spike of M5 step 8: batches of 32 gave a
//! cosine of 0.46 to the f32 vector for "ok", one at a time ≥ 0.989). A message costs about
//! 3 ms on one core.
//!
//! Vectors are stored as f16 ([`to_f16`], [`from_f16`]).

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;
use tokenizers::{Tokenizer, TruncationParams};

/// The model's name in the cache (`sense_vectors.model`): a new model or export gets a new
/// name, so old vectors are never mixed with new ones.
pub const MODEL_ID: &str = "minilm-l12-q8-e8f8c21";
/// Dimensions of a vector.
pub const DIM: usize = 384;
/// Tokens per message, special tokens included (the model's `max_seq_length`).
const MAX_TOKENS: usize = 128;
/// The files in the models folder (`script/fetch-models`).
pub const MODEL_FILE: &str = "model_qint8.onnx";
pub const TOKENIZER_FILE: &str = "tokenizer.json";

/// ONNX Runtime's library in the models folder.
pub fn runtime_file() -> &'static str {
    if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

/// Why the model can't be used.
#[derive(Clone, Debug, PartialEq)]
pub enum EmbedError {
    /// A file of the models folder is missing.
    Missing(PathBuf),
    /// ONNX Runtime failed to load or run.
    Runtime(String),
    Tokenizer(String),
}

impl fmt::Display for EmbedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EmbedError::Missing(path) => write!(f, "{} is missing", path.display()),
            EmbedError::Runtime(error) => write!(f, "ONNX Runtime: {error}"),
            EmbedError::Tokenizer(error) => write!(f, "tokenizer: {error}"),
        }
    }
}

impl std::error::Error for EmbedError {}

/// What turns a message's text into a vector: the bundled model, or a stand-in in tests.
pub trait TextEmbedder: Send {
    /// The name its vectors are stored under.
    fn model_id(&self) -> &str;
    /// The L2-normalised vector of `text` ([`DIM`] long for the bundled model).
    fn embed(&mut self, text: &str) -> Result<Vec<f32>, EmbedError>;
}

/// The bundled model.
pub struct Embedder {
    session: Session,
    tokenizer: Tokenizer,
    /// Kept alive with the session.
    _environment: ort::environment::Environment,
}

/// ONNX Runtime is loaded once per process; later loads reuse it (or its error).
static RUNTIME: OnceLock<Result<(), String>> = OnceLock::new();

impl Embedder {
    /// The model in `dir` (the models folder), on `threads` threads.
    pub fn load(dir: &Path, threads: usize) -> Result<Embedder, EmbedError> {
        let runtime = dir.join(runtime_file());
        for path in [&runtime, &dir.join(MODEL_FILE), &dir.join(TOKENIZER_FILE)] {
            if !path.is_file() {
                return Err(EmbedError::Missing(path.clone()));
            }
        }
        let runtime_error = |error: &dyn fmt::Display| EmbedError::Runtime(error.to_string());
        RUNTIME
            .get_or_init(|| {
                ort::init_from(&runtime)
                    .map(drop)
                    .map_err(|error| error.to_string())
            })
            .clone()
            .map_err(EmbedError::Runtime)?;
        let environment = ort::init().build().map_err(|e| runtime_error(&e))?;
        let session = Session::builder(&environment)
            .map_err(|e| runtime_error(&e))?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| runtime_error(&e))?
            .with_intra_threads(threads.max(1))
            .map_err(|e| runtime_error(&e))?
            .commit_from_file(dir.join(MODEL_FILE))
            .map_err(|e| runtime_error(&e))?;
        let mut tokenizer = Tokenizer::from_file(dir.join(TOKENIZER_FILE))
            .map_err(|e| EmbedError::Tokenizer(e.to_string()))?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: MAX_TOKENS,
                ..TruncationParams::default()
            }))
            .map_err(|e| EmbedError::Tokenizer(e.to_string()))?;
        tokenizer.with_padding(None);
        Ok(Embedder {
            session,
            tokenizer,
            _environment: environment,
        })
    }
}

impl TextEmbedder for Embedder {
    fn model_id(&self) -> &str {
        MODEL_ID
    }

    fn embed(&mut self, text: &str) -> Result<Vec<f32>, EmbedError> {
        let encoding = self
            .tokenizer
            .encode(text, true)
            .map_err(|e| EmbedError::Tokenizer(e.to_string()))?;
        let ids: Vec<i64> = encoding.get_ids().iter().map(|&id| i64::from(id)).collect();
        let n = ids.len();
        let runtime_error = |e: ort::Error| EmbedError::Runtime(e.to_string());
        let outputs = self
            .session
            .run(ort::inputs![
                "input_ids" => Tensor::from_array(([1usize, n], ids)).map_err(runtime_error)?,
                "attention_mask" => Tensor::from_array(([1usize, n], vec![1i64; n])).map_err(runtime_error)?,
                "token_type_ids" => Tensor::from_array(([1usize, n], vec![0i64; n])).map_err(runtime_error)?,
            ])
            .map_err(runtime_error)?;
        let (_, hidden) = outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(runtime_error)?;
        Ok(mean_pool(hidden, n))
    }
}

/// The normalised mean of `n` token vectors of [`DIM`] values each.
pub fn mean_pool(hidden: &[f32], n: usize) -> Vec<f32> {
    let mut v = vec![0.0f32; DIM];
    for token in hidden.as_chunks::<DIM>().0.iter().take(n) {
        v.iter_mut().zip(token).for_each(|(a, b)| *a += b);
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.iter_mut().for_each(|x| *x /= norm);
    v
}

/// A vector as little-endian IEEE half floats (round to nearest, ties to even).
pub fn to_f16(v: &[f32]) -> Vec<u8> {
    v.iter()
        .flat_map(|&x| f32_to_f16(x).to_le_bytes())
        .collect()
}

/// A vector from [`to_f16`]'s bytes.
pub fn from_f16(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| f16_to_f32(u16::from_le_bytes(b)))
        .collect()
}

fn f32_to_f16(x: f32) -> u16 {
    let bits = x.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = ((bits >> 23) & 0xff) as i32;
    let mantissa = bits & 0x7f_ffff;
    if exponent == 0xff {
        // Infinity or NaN.
        return sign | 0x7c00 | if mantissa != 0 { 0x200 } else { 0 };
    }
    let e = exponent - 127 + 15;
    if e >= 0x1f {
        return sign | 0x7c00;
    }
    if e <= 0 {
        // Subnormal or zero.
        if e < -10 {
            return sign;
        }
        let m = mantissa | 0x80_0000;
        let shift = (14 - e) as u32;
        let half = 1u32 << (shift - 1);
        let rest = m & ((1 << shift) - 1);
        let mut out = m >> shift;
        if rest > half || (rest == half && out & 1 == 1) {
            out += 1;
        }
        return sign | out as u16;
    }
    let mut out = ((e as u32) << 10) | (mantissa >> 13);
    let rest = mantissa & 0x1fff;
    if rest > 0x1000 || (rest == 0x1000 && out & 1 == 1) {
        // May carry into the exponent, up to infinity: that is the right rounding.
        out += 1;
    }
    sign | out as u16
}

fn f16_to_f32(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let exponent = u32::from((h >> 10) & 0x1f);
    let mantissa = u32::from(h & 0x3ff);
    let bits = match (exponent, mantissa) {
        (0, 0) => sign,
        (0, m) => {
            // Subnormal: normalise.
            let shift = m.leading_zeros() - 21;
            let m = (m << shift) & 0x3ff;
            sign | ((127 - 15 + 1 - shift) << 23) | (m << 13)
        }
        (0x1f, m) => sign | 0x7f80_0000 | (m << 13),
        (e, m) => sign | ((e + 127 - 15) << 23) | (m << 13),
    };
    f32::from_bits(bits)
}

/// A 64-bit FNV-1a hash of a message's text: a stored vector is reused while it matches, so
/// an edit embeds the message again and a reaction doesn't.
pub fn text_hash(text: &str) -> i64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash as i64
}

#[cfg(test)]
#[path = "embedding_tests.rs"]
mod tests;
