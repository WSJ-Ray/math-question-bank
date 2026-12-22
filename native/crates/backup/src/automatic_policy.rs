//! Time and retention decisions for automatic backup.
//!
//! This module has no filesystem side effects. Only a verified backup index
//! should be passed in. Scheduling, publication and deletion are separate duties.
use chrono::{DateTime, Duration, Utc};

const DAYS_TO_KEEP: i64 = 30;
const FULL_TO_KEEP: usize = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Incremental,
    Full,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point {
    pub kind: Kind,
    pub published: DateTime<Utc>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    pub incremental_due: bool,
    pub full_due: bool,
    // Positions in the supplied index. Do not delete anything until all
    // replacements that are due have been published and verified.
    pub retention_candidates: Vec<usize>,
}

/// Reject future timestamps instead of deleting based on a clock that went
/// backwards. Equally dated points keep their original order.
pub fn plan(now: DateTime<Utc>, points: &[Point]) -> Option<Plan> {
    if points.iter().any(|p| p.published > now) {
        return None;
    }

    let due = |kind, days| {
        points
            .iter()
            .filter(|p| p.kind == kind)
            .map(|p| p.published)
            .max()
            .is_none_or(|last| now.signed_duration_since(last) >= Duration::days(days))
    };

    let mut full: Vec<_> = points
        .iter()
        .enumerate()
        .filter(|(_, p)| p.kind == Kind::Full)
        .collect();
    full.sort_by_key(|(_, p)| std::cmp::Reverse(p.published));
    let mut candidates: Vec<_> = full
        .into_iter()
        .skip(FULL_TO_KEEP)
        .map(|(index, _)| index)
        .collect();
    candidates.extend(
        points
            .iter()
            .enumerate()
            .filter(|(_, p)| now.signed_duration_since(p.published) >= Duration::days(DAYS_TO_KEEP))
            .map(|(index, _)| index),
    );
    candidates.sort_unstable();
    candidates.dedup();

    Some(Plan {
        incremental_due: due(Kind::Incremental, 1),
        full_due: due(Kind::Full, 7),
        retention_candidates: candidates,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).unwrap()
    }

    fn aged(kind: Kind, days: i64) -> Point {
        Point {
            kind,
            published: fixture() - Duration::days(days),
        }
    }

    #[test]
    fn independent_daily_and_weekly_boundaries() {
        let now = fixture();
        let empty = plan(now, &[]).unwrap();
        assert!(empty.incremental_due && empty.full_due);
        let recent = plan(now, &[aged(Kind::Incremental, 0), aged(Kind::Full, 6)]).unwrap();
        assert!(!recent.incremental_due && !recent.full_due);
        let due = plan(now, &[aged(Kind::Incremental, 1), aged(Kind::Full, 7)]).unwrap();
        assert!(due.incremental_due && due.full_due);
    }

    #[test]
    fn retention_caps_full_points_and_ages_out_both_kinds() {
        let p = plan(
            fixture(),
            &[
                aged(Kind::Full, 24),
                aged(Kind::Incremental, 29),
                aged(Kind::Full, 9),
                aged(Kind::Incremental, 30),
                aged(Kind::Full, 30),
                aged(Kind::Full, 16),
                aged(Kind::Full, 2),
            ],
        )
        .unwrap();
        assert_eq!(p.retention_candidates, [0, 3, 4]);
    }

    #[test]
    fn reversed_clock_cannot_plan_deletion() {
        assert_eq!(plan(fixture(), &[aged(Kind::Full, -1)]), None);
    }
}
