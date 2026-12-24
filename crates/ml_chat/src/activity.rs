// SPDX-License-Identifier: AGPL-3.0-only

//! When to tell the servers the user is at the computer (ReportedIssues.md CHAT-001), as the
//! Mattermost Desktop App's `UserActivityMonitor` does: the idle time is read every second;
//! less than `status.away_after_secs` counts as active; activity is reported at once when the
//! user is back, then at most every minute; inactivity is never reported, since the server
//! sets an automatic Away by itself (`UserStatusAwayTimeout`).

use std::time::{Duration, Instant};

/// How often the idle time is read.
pub const CHECK_EVERY: Duration = Duration::from_secs(1);
/// The least time between two reports while the user stays active (the Desktop App's).
pub const REPORT_EVERY: Duration = Duration::from_secs(60);

/// Whether the user was active at the last check, and when activity was last reported.
#[derive(Debug, Default)]
pub struct ActivityReporter {
    /// The user was active at the last check.
    active: bool,
    /// The last report, none yet.
    last_report: Option<Instant>,
}

impl ActivityReporter {
    /// One check of the idle time: whether to report the user active now.
    pub fn check(&mut self, idle: Duration, away_after: Duration, now: Instant) -> bool {
        let active = idle < away_after;
        let back = active && !self.active;
        self.active = active;
        if !active {
            return false;
        }
        let due = self
            .last_report
            .is_none_or(|last| now.duration_since(last) >= REPORT_EVERY);
        if back || due {
            self.last_report = Some(now);
        }
        back || due
    }
}

#[cfg(test)]
#[path = "activity_tests.rs"]
mod tests;
