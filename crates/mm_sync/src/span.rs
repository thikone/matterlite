// SPDX-License-Identifier: AGPL-3.0-only

//! Loading a span of a chat's history by its time (ReportedIssues.md CAL-001: a day or month
//! of the History Calendar not loaded yet). The server can't be asked for the posts of a
//! date, so the engine pages from the loaded stretch nearest the span towards it, a page at
//! a time, until no gap of the timeline is left in the span; the posts between are loaded
//! too.

use mm_model::ChannelId;
use mm_store::{Key, Timeline};

use crate::scheduler::Job;

/// The posts asked for in each page of the walk: the server's most.
pub(crate) const SPAN_PAGE: u32 = 200;

/// A span being loaded and the page asked for last.
#[derive(Clone, Debug)]
pub(crate) struct SpanLoad {
    /// The span, in ms: from its start up to (not including) its end.
    pub from: i64,
    pub to: i64,
    pub job: Job,
}

/// The next page towards the span `from..to` (ms), or `None` when no gap of the loaded
/// history lies in it (or nothing is loaded, so there is no side to page from).
pub(crate) fn span_job(
    channel: &ChannelId,
    timeline: &Timeline,
    from: i64,
    to: i64,
) -> Option<Job> {
    let ranges = timeline.ranges();
    let (first, last) = (ranges.first()?, ranges.last()?);
    // each gap: the newest loaded post before it and the oldest after it
    let mut gaps: Vec<(Option<&Key>, Option<&Key>)> = Vec::new();
    if !first.start {
        gaps.push((None, Some(&first.oldest)));
    }
    for pair in ranges.windows(2) {
        gaps.push((Some(&pair[0].newest), Some(&pair[1].oldest)));
    }
    if !last.recent {
        gaps.push((Some(&last.newest), None));
    }
    let (before, after) = gaps.into_iter().find(|(before, after)| {
        before.is_none_or(|key| key.0 < to) && after.is_none_or(|key| key.0 > from)
    })?;
    let newer = |key: &Key| Job::Newer {
        channel: channel.clone(),
        anchor: key.1.clone(),
        count: SPAN_PAGE,
    };
    let older = |key: &Key| Job::Older {
        channel: channel.clone(),
        anchor: key.1.clone(),
        count: SPAN_PAGE,
    };
    match (before, after) {
        // from the nearer side by time; the distance only shrinks as pages come, so the walk
        // keeps its side
        (Some(before), Some(after)) => Some(if from - before.0 <= after.0 - to {
            newer(before)
        } else {
            older(after)
        }),
        (Some(before), None) => Some(newer(before)),
        (None, Some(after)) => Some(older(after)),
        (None, None) => None,
    }
}

#[cfg(test)]
#[path = "span_tests.rs"]
mod tests;
