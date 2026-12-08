// SPDX-License-Identifier: AGPL-3.0-only

use std::path::PathBuf;

use super::*;

fn models() -> PathBuf {
    std::env::var_os("MATTERLITE_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models"))
}

/// Texts that exercise every step: languages and scripts, special tokens in the text,
/// whitespace of all kinds, characters the vocabulary lacks, long words and truncation.
fn texts() -> Vec<String> {
    let mut texts: Vec<String> = [
        "The pump valve leaks into the tank again",
        "ok",
        "+1",
        "",
        "   ",
        "Der Build auf dem CI-Server ist wieder fehlgeschlagen",
        "Можешь посмотреть логи сервера?",
        "Встреча перенесена на завтра в десять",
        "日本語のテキストと中文混合",
        "한국어 문장입니다",
        "مرحبا بالعالم",
        "emoji 😀👍🏽 and flags 🇩🇪 and family 👨‍👩‍👧",
        "strike <s>this</s> out, mask <mask>, unk <unk> and <pad>",
        "tabs\tand\nnewlines\r\n and  double  spaces",
        "combining e\u{301} and ñ and ﬁ ligature and ① and Ｆｕｌｌｗｉｄｔｈ",
        "https://example.com/path?query=a&b=c#frag and a@b.org",
        "OutputSchema DMM6500 C# .NET µC 3.14159 1,000,000",
        "supercalifragilisticexpialidocious pneumonoultramicroscopicsilicovolcanoconiosis",
        "▁already▁prefixed and a ▁ alone",
        "\u{200b}zero\u{200d}width\u{feff}marks",
        "ⅷ ℌ ﬀ ㍿ ⑳",
        "𝔘𝔫𝔦𝔠𝔬𝔡𝔢 𝕞𝕒𝕥𝕙",
        "ǅ ǈ ǋ İ ı ß ẞ",
        "x̴̡̛̛̖͚͔̫͍̗̘̓̈́̓͐̐̉̂̎͆͝",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    texts.push("word ".repeat(300));
    texts.push("ab".repeat(400));
    texts
}

#[test]
#[ignore = "needs the models folder: script/fetch-models (or MATTERLITE_MODELS)"]
fn the_ids_are_the_tokenizers_crates() {
    let path = models().join(crate::embedding::TOKENIZER_FILE);
    let ours = SpmTokenizer::from_file(&path).unwrap();
    let mut theirs = tokenizers::Tokenizer::from_file(&path).unwrap();
    theirs
        .with_truncation(Some(tokenizers::TruncationParams {
            max_length: 128,
            ..Default::default()
        }))
        .unwrap();
    theirs.with_padding(None);
    for text in texts() {
        let want: Vec<u32> = theirs
            .encode(text.as_str(), true)
            .unwrap()
            .get_ids()
            .to_vec();
        assert_eq!(ours.encode(&text, 128), want, "{text:?}");
    }
}
