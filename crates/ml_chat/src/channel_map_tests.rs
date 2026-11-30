// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn not_loaded_rows_say_what_is_missing() {
    use timeline::HoleKind::*;
    // 2024-03-10 and 2024-06-20, UTC.
    let (march, june) = (1_710_072_000_000, 1_718_884_800_000);
    let utc: mm_model::User = serde_json::from_value(serde_json::json!({
        "id": "me", "timezone": {"useAutomaticTimezone": "true", "automaticTimezone": "UTC"},
    }))
    .unwrap();
    let zone = mm_store::Zone::of(&utc);
    assert_eq!(
        hole_label(Older, None, Some(june), Some(march), zone),
        "Older history not loaded (the chat started March 2024)"
    );
    assert_eq!(
        hole_label(Older, None, None, None, zone),
        "Older history not loaded"
    );
    assert_eq!(
        hole_label(Gap, Some(march), Some(june), None, zone),
        "Messages not loaded between March 2024 and June 2024"
    );
    assert_eq!(
        hole_label(Gap, Some(march), Some(march + 1), None, zone),
        "Messages not loaded in March 2024"
    );
    assert_eq!(
        hole_label(Newer, Some(june), None, None, zone),
        "Newer messages not loaded"
    );
}
