//! Time and retention decisions for automatic backup.
//!
//! This module has no filesystem side effects. Only a verified backup index
//! should be passed in. Scheduling, publication and deletion are separate duties.
use chrono::{DateTime, Datelike, Duration, Local, Utc};
use std::collections::HashSet;

const DAYS_TO_KEEP: i64 = 30;
const FULL_TO_KEEP: usize = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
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
    /// A fresh full backup is only warranted if the daily capture failed.
    pub full_due: bool,
    /// Promote this historical point, keeping its original publication time.
    pub promote: Option<usize>,
    // Positions in the supplied index. Do not delete anything until all
    // replacements that are due have been published and verified.
    pub retention_candidates: Vec<usize>,
}

/// Reject future timestamps instead of deleting based on a clock that went
/// backwards. Equally dated points keep their original order.
pub fn plan(now: DateTime<Utc>, points: &[Point]) -> Option<Plan> {
    plan_verified(now, points, |_| true)
}

pub(super) fn plan_verified(
    now: DateTime<Utc>,
    points: &[Point],
    complete: impl Fn(usize) -> bool,
) -> Option<Plan> {
    if points.iter().any(|p| p.published > now) {
        return None;
    }

    let day = |t: DateTime<Utc>| t.with_timezone(&Local).date_naive();
    let age = |p: &Point| (day(now) - day(p.published)).num_days();
    let due = |kind, days| !points.iter().any(|p| p.kind == kind && age(p) < days);
    let mut ordered: Vec<_> = points.iter().enumerate().collect();
    ordered.sort_by_key(|(i, p)| std::cmp::Reverse((day(p.published), complete(*i), p.published)));
    let mut keep = HashSet::new();
    let mut days = HashSet::new();
    let mut weeks = HashSet::new();
    let recent = ordered
        .iter()
        .find(|(_, p)| p.kind == Kind::Full)
        .map(|(_, p)| day(p.published));
    let promote = ordered.iter().find_map(|(i, p)| {
        (p.kind == Kind::Incremental
            && complete(*i)
            && age(p) >= 7
            && now - p.published <= Duration::days(DAYS_TO_KEEP)
            && recent.is_none_or(|date| (day(p.published) - date).num_days() >= 7))
        .then_some(*i)
    });
    let mut available = FULL_TO_KEEP;
    for (index, p) in ordered
        .iter()
        .copied()
        .filter(|(_, p)| now - p.published <= Duration::days(DAYS_TO_KEEP))
    {
        if p.kind == Kind::Full && available > 0 {
            keep.insert(index);
            available -= 1;
            weeks.insert(day(p.published).iso_week());
        } else if p.kind == Kind::Incremental && age(p) < 7 && days.insert(day(p.published)) {
            keep.insert(index);
        }
    }
    // Even when overdue the last standalone archive occupies a weekly slot
    // until a verified replacement exists.
    if available == FULL_TO_KEEP {
        if let Some((index, p)) = ordered.iter().find(|(_, p)| p.kind == Kind::Full) {
            keep.insert(*index);
            weeks.insert(day(p.published).iso_week());
            available -= 1;
        }
    }
    for (index, p) in ordered {
        if available > 0
            && p.kind == Kind::Incremental
            && age(p) >= 7
            && now - p.published <= Duration::days(DAYS_TO_KEEP)
            && weeks.insert(day(p.published).iso_week())
        {
            keep.insert(index);
            available -= 1;
        }
    }
    Some(Plan {
        incremental_due: due(Kind::Incremental, 1),
        full_due: due(Kind::Full, 7),
        promote,
        retention_candidates: (0..points.len()).filter(|i| !keep.contains(i)).collect(),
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
        assert_eq!(p.retention_candidates, [0, 1, 3, 4]);
    }

    #[test]
    fn keep_seven_dates_plus_three_weekly_slots_without_duplicates() {
        let points = (0..30)
            .map(|n| aged(Kind::Incremental, n))
            .collect::<Vec<_>>();
        let candidates = plan(fixture(), &points).unwrap().retention_candidates;
        assert_eq!(candidates.len(), 20);
        assert!(candidates.iter().all(|&i| i >= 7));
        let same = plan(fixture(), &[aged(Kind::Incremental, 0); 2]).unwrap();
        assert_eq!(same.retention_candidates, [1]);
    }

    #[test]
    fn reversed_clock_cannot_plan_deletion() {
        assert_eq!(plan(fixture(), &[aged(Kind::Full, -1)]), None);
    }

    #[test]
    fn incomplete_days_do_not_hide_weekly_sources_or_displace_the_last_zip() {
        let mut points = (0..=22)
            .map(|d| aged(Kind::Incremental, d))
            .collect::<Vec<_>>();
        points.push(aged(Kind::Full, 50));
        let p = plan_verified(fixture(), &points, |i| i != 7).unwrap();
        assert_eq!(p.promote, Some(8));
        assert!(!p.retention_candidates.contains(&23));
        assert_eq!(points.len() - p.retention_candidates.len(), 10);
    }

    #[test]
    fn weekly_source_is_historical_and_spaced_by_calendar_days() {
        let points = [
            aged(Kind::Incremental, 9),
            aged(Kind::Incremental, 7),
            aged(Kind::Incremental, 6),
            aged(Kind::Full, 14),
        ];
        assert_eq!(plan(fixture(), &points).unwrap().promote, Some(1));
        let mut points = points;
        points[3] = aged(Kind::Full, 13);
        assert_eq!(plan(fixture(), &points).unwrap().promote, None);
        let stale = plan(
            fixture(),
            &[aged(Kind::Full, 40), aged(Kind::Incremental, 31)],
        )
        .unwrap();
        assert_eq!(stale.retention_candidates, [1]);
    }
}
