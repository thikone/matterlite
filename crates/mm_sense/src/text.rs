// SPDX-License-Identifier: AGPL-3.0-only

//! Message text for analysis: cleaning, tokens, stop words and terms (`sense/data.py`
//! `_clean`, `sense/text.py`). English stop words in M5 (MatterLite-Sense.md §9.1).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

/// Words that look like identifiers (OutputSchema, DMM6500, C#, .NET, µC) stay one token.
static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\W_][\w#+.µ'’-]*[\w#+µ]|[^\W\d_]").expect("token regex"));
static POSSESSIVE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"['’]s$").expect("possessive regex"));

static CODE_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)```.*?```").expect("code regex"));
static IMAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\[[^\]]*\]\([^)]*\)").expect("image regex"));
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\([^)]*\)").expect("link regex"));
static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://\S+").expect("url regex"));
static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("space regex"));

const STOP_WORDS: &str = "
a about above after again against all almost also although always am an and any anyway anyways are aren't around as at
back be because been before being below between both but by can can't cannot could couldn't did didn't do does doesn't
doing don't done down during each either else enough even ever every few for from further get gets getting got gotten had
hadn't has hasn't have haven't having he her here hers herself him himself his how however i i'd i'll i'm i've if in
into is isn't it it's its itself just know least less let let's like likely lot lots made make makes making many may
maybe me might mine more most much must my myself need needs no nor not nothing now of off often on once one only or
other others otherwise our ours ourselves out over own perhaps pretty probably quite rather really right same say says
see seems seem seen shall she should shouldn't since so some something somewhat still such sure take than that that's
the their theirs them themselves then there there's these they they're thing things think this those though thought
through thus to too took two under until up upon us use used using very via want wanted was wasn't way we we're well
were weren't what what's whatever when where whether which while who whom whose why will with within without won't
would wouldn't yes yet you you'd you'll you're you've your yours yourself
ok okay oh ah aha ahh hmm hm yeah yep yer yup nope hehe haha hah heh lol lmao xd hi hello hey bye thanks thank thx
cool nice good great fine bad true right sure indeed actually basically anyways kind kinda sort guess mean means
link code im ive dont doesnt didnt cant wont isnt thats theres stuff new old bit little big first last next time
ones today yesterday tomorrow week day work works worked working look looks looked
already again going gonna try tried trying take takes taking give gives given put puts keep keeps find found
happen happens happened wait waiting start started needed possible different whole real
";

static STOP: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| STOP_WORDS.split_whitespace().collect());

/// Whether `word` (lowercase) is a stop word.
pub fn is_stop(word: &str) -> bool {
    STOP.contains(word)
}

/// A message's text without code blocks, images, link targets and URLs, on one line.
pub fn clean(message: &str) -> String {
    let text = CODE_BLOCK.replace_all(message, " [code] ");
    let text = IMAGE.replace_all(&text, " ");
    let text = LINK.replace_all(&text, "$1");
    let text = URL.replace_all(&text, " [link] ");
    SPACE.replace_all(&text, " ").trim().to_owned()
}

/// Words as `str.split()` counts them.
pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Lowercase tokens, possessives stripped.
pub fn tokens(text: &str) -> Vec<String> {
    TOKEN
        .find_iter(text)
        .map(|token| {
            let lower = token.as_str().to_lowercase();
            POSSESSIVE.replace(&lower, "").into_owned()
        })
        .collect()
}

fn is_number(token: &str) -> bool {
    let digits: Vec<char> = token.chars().filter(|&c| c != '.').collect();
    !digits.is_empty() && digits.iter().all(|c| c.is_numeric())
}

/// Content unigrams plus bigrams of adjacent content words ("ultrasonic cleaner").
pub fn terms(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut prev: Option<String> = None;
    for token in tokens(text) {
        // Very long tokens are identifiers from pasted logs and code, not subjects.
        let len = token.chars().count();
        let ok = !is_stop(&token) && (3..=24).contains(&len) && !is_number(&token);
        if ok {
            if let Some(prev) = &prev {
                out.push(token.clone());
                out.push(format!("{prev} {token}"));
            } else {
                out.push(token.clone());
            }
            prev = Some(token);
        } else {
            prev = None;
        }
    }
    out
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
