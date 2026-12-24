// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn activity_is_reported_on_return_and_then_once_a_minute() {
    // ReportedIssues.md CHAT-001: my status stayed Away after I came back
    let away_after = Duration::from_secs(60);
    let start = Instant::now();
    let at = |secs: u64| start + Duration::from_secs(secs);
    let mut reporter = ActivityReporter::default();
    // active at the start: reported
    assert!(reporter.check(Duration::ZERO, away_after, at(0)));
    // still active: not again within a minute, then again
    assert!(!reporter.check(Duration::from_secs(1), away_after, at(30)));
    assert!(reporter.check(Duration::from_secs(1), away_after, at(60)));
    // idle past the limit: nothing is reported, inactivity neither
    assert!(!reporter.check(Duration::from_secs(60), away_after, at(100)));
    assert!(!reporter.check(Duration::from_secs(300), away_after, at(340)));
    // back: at once, though the last report was less than a minute before for a short absence
    assert!(reporter.check(Duration::ZERO, away_after, at(341)));
    assert!(!reporter.check(Duration::from_secs(61), away_after, at(361)));
    assert!(reporter.check(Duration::ZERO, away_after, at(362)));
}
