// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn half_floats_round_to_nearest_even() {
    for (x, h) in [
        (0.0f32, 0x0000u16),
        (-0.0, 0x8000),
        (1.0, 0x3c00),
        (-2.0, 0xc000),
        (0.5, 0x3800),
        (65504.0, 0x7bff),
        (70000.0, 0x7c00),
        (f32::INFINITY, 0x7c00),
        // The smallest subnormal, and half of it (a tie, to even: zero).
        (2f32.powi(-24), 0x0001),
        (2f32.powi(-25), 0x0000),
        // 1 + 2^-11 lies halfway between 1 and the next half float: to even.
        (1.0 + 2f32.powi(-11), 0x3c00),
        (1.0 + 3.0 * 2f32.powi(-11), 0x3c02),
    ] {
        assert_eq!(f32_to_f16(x), h, "{x}");
    }
    assert!(f16_to_f32(0x7e00).is_nan());
    assert_eq!(f16_to_f32(0x0001), 2f32.powi(-24));
    assert_eq!(f16_to_f32(0x03ff), 1023.0 * 2f32.powi(-24));
}

#[test]
fn vectors_survive_the_half_float_round_trip() {
    let v: Vec<f32> = (0..DIM).map(|i| ((i as f32) * 0.37).sin() * 0.2).collect();
    let back = from_f16(&to_f16(&v));
    assert_eq!(to_f16(&v).len(), 2 * DIM);
    let cosine: f32 = v.iter().zip(&back).map(|(a, b)| a * b).sum::<f32>()
        / (v.iter().map(|x| x * x).sum::<f32>().sqrt()
            * back.iter().map(|x| x * x).sum::<f32>().sqrt());
    assert!(cosine > 0.99999, "{cosine}");
    for (a, b) in v.iter().zip(&back) {
        assert!((a - b).abs() < 1e-4);
    }
}

#[test]
fn mean_pooling_averages_the_tokens_and_normalises() {
    let mut hidden = vec![0.0f32; 3 * DIM];
    hidden[0] = 3.0;
    hidden[DIM + 1] = 4.0;
    // A third token past `n` is left out.
    hidden[2 * DIM + 2] = 100.0;
    let v = mean_pool(&hidden, 2);
    assert!((v[0] - 0.6).abs() < 1e-6);
    assert!((v[1] - 0.8).abs() < 1e-6);
    assert_eq!(v[2], 0.0);
}

#[test]
fn text_hashes_are_stable() {
    assert_eq!(text_hash(""), 0xcbf2_9ce4_8422_2325u64 as i64);
    assert_eq!(text_hash("a"), 0xaf63_dc4c_8601_ec8cu64 as i64);
    assert_ne!(text_hash("pump"), text_hash("pumps"));
}

#[test]
fn missing_files_are_named() {
    let dir = tempfile::tempdir().unwrap();
    let error = Embedder::load(dir.path(), 1).err().unwrap();
    assert_eq!(error, EmbedError::Missing(dir.path().join(runtime_file())));
}

/// The bundled model against sentence-transformers' f32 vectors of the same sentences
/// (`tests/fixtures/embedding.json`; English, German, Russian, and "ok", "+1", "lol").
#[test]
#[ignore = "needs the models folder: script/fetch-models (or MATTERLITE_MODELS)"]
fn the_bundled_model_matches_the_python_vectors() {
    let dir = std::env::var_os("MATTERLITE_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"));
    let mut embedder = Embedder::load(&dir, 1).unwrap();
    let fixture: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/embedding.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let texts: Vec<String> = serde_json::from_value(fixture["texts"].clone()).unwrap();
    let vectors: Vec<Vec<f32>> = serde_json::from_value(fixture["vectors"].clone()).unwrap();
    assert_eq!(texts.len(), vectors.len());
    for (text, expected) in texts.iter().zip(&vectors) {
        let v = embedder.embed(text).unwrap();
        assert_eq!(v.len(), DIM);
        let cosine: f32 = v.iter().zip(expected).map(|(a, b)| a * b).sum();
        assert!(cosine > 0.985, "{text}: cosine {cosine}");
    }
    // A message far longer than 128 tokens is cut, not refused.
    assert_eq!(embedder.embed(&"word ".repeat(500)).unwrap().len(), DIM);
}

/// One process, several embedders (a second account, an account started again): ONNX Runtime
/// allows one environment per process, so they share it.
#[test]
#[ignore = "needs the models folder: script/fetch-models (or MATTERLITE_MODELS)"]
fn the_model_loads_again_in_the_same_process() {
    let dir = std::env::var_os("MATTERLITE_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"));
    let first = Embedder::load(&dir, 1).unwrap();
    let mut second = Embedder::load(&dir, 1).unwrap();
    drop(first);
    let mut third = Embedder::load(&dir, 1).unwrap();
    assert_eq!(
        second.embed("hello").unwrap(),
        third.embed("hello").unwrap()
    );
}
