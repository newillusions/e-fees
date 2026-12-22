//! Pipeline value aggregation: quoted fees summed by project status and fee
//! status, per currency.
//!
//! # Rules
//!
//! * One fee per project. A project's value is its preferred fee, chosen by
//!   the same rule the win-ratio report uses (`is_preferred_fee`: an Accepted
//!   fee beats any other, then the highest revision, then the later issue
//!   date). Earlier revisions of the same proposal therefore never add up.
//! * Superseded lineage counts once. A project whose own status is
//!   `Superseded` is skipped - its continuation (the re-scoped record)
//!   carries the value. A fee whose own status is `Superseded` is skipped for
//!   the same reason.
//! * Cancelled projects are excluded entirely.
//! * Currencies are never blended (same rule as `win_ratio`): each bucket
//!   carries one total per currency.
//! * A project with no usable fee (none issued yet, or no positive quoted
//!   fee) still counts in its bucket, with `fee_status: None` when no fee
//!   exists at all, or in `unpriced_count` when a fee exists without a value.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::win_ratio::is_preferred_fee;
use crate::models::{record_id_string, CurrencyAmount, Fee, Project};

const CANCELLED: &str = "Cancelled";
const SUPERSEDED: &str = "Superseded";

/// One (project status, fee status) cell of the pipeline.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PipelineBucket {
    pub project_status: String,
    /// Status of the project's preferred fee; `None` when no fee exists yet.
    pub fee_status: Option<String>,
    /// Projects in this cell.
    pub count: i64,
    /// Of `count`, how many have no positive quoted fee (not in `totals`).
    pub unpriced_count: i64,
    /// Quoted-fee totals, one entry per currency, sorted by currency code.
    pub totals: Vec<CurrencyAmount>,
}

/// Pipeline report: buckets sorted by project status, then fee status
/// (no-fee last within a status).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PipelineReport {
    pub buckets: Vec<PipelineBucket>,
    /// Projects with no record id, which cannot be linked to fees. Surfaced
    /// rather than silently dropped.
    pub unlinked_project_count: i64,
}

#[derive(Default)]
struct Accumulator {
    count: i64,
    unpriced_count: i64,
    totals: BTreeMap<String, f64>,
}

/// Aggregate projects and fees into a pipeline report. Pure function - no DB
/// access - so it is unit-testable against fixture rows.
pub fn aggregate_pipeline(projects: &[Project], fees: &[Fee]) -> PipelineReport {
    // Preferred fee per project, ignoring Superseded fees.
    let mut preferred: BTreeMap<String, &Fee> = BTreeMap::new();
    for fee in fees.iter().filter(|f| f.status != SUPERSEDED) {
        preferred
            .entry(record_id_string(&fee.project_id))
            .and_modify(|existing| {
                if is_preferred_fee(fee, existing) {
                    *existing = fee;
                }
            })
            .or_insert(fee);
    }

    // (project status, fee status) -> accumulator. `None` sorts before
    // `Some`, so flip it in the final sort to put no-fee last.
    let mut cells: BTreeMap<(String, Option<String>), Accumulator> = BTreeMap::new();
    let mut unlinked_project_count = 0i64;

    for project in projects {
        if project.status == CANCELLED || project.status == SUPERSEDED {
            continue;
        }
        let Some(id) = &project.id else {
            unlinked_project_count += 1;
            continue;
        };
        let fee = preferred.get(&record_id_string(id)).copied();
        let cell = cells
            .entry((project.status.clone(), fee.map(|f| f.status.clone())))
            .or_default();
        cell.count += 1;

        let priced = fee.and_then(|f| f.pricing_typed()).and_then(|breakdown| {
            let quoted = breakdown.config.quoted_fee;
            (quoted > 0.0).then(|| (breakdown.config.currency, quoted))
        });
        match priced {
            Some((currency, quoted)) => *cell.totals.entry(currency).or_insert(0.0) += quoted,
            None if fee.is_some() => cell.unpriced_count += 1,
            None => {}
        }
    }

    let mut buckets: Vec<PipelineBucket> = cells
        .into_iter()
        .map(|((project_status, fee_status), acc)| PipelineBucket {
            project_status,
            fee_status,
            count: acc.count,
            unpriced_count: acc.unpriced_count,
            totals: acc
                .totals
                .into_iter()
                .map(|(currency, amount)| CurrencyAmount { currency, amount })
                .collect(),
        })
        .collect();
    buckets.sort_by(|a, b| {
        a.project_status
            .cmp(&b.project_status)
            .then_with(|| a.fee_status.is_none().cmp(&b.fee_status.is_none()))
            .then_with(|| a.fee_status.cmp(&b.fee_status))
    });

    PipelineReport {
        buckets,
        unlinked_project_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics::win_ratio::tests::{fee_row, fee_row_full};
    use crate::models::{ProjectNumber, TimeStamps};
    use surrealdb::types::RecordId;
    use surrealdb_types::Datetime;

    fn project(key: &str, status: &str) -> Project {
        Project {
            id: Some(RecordId::new("projects", key)),
            name: key.to_string(),
            name_short: key.to_string(),
            status: status.to_string(),
            area: String::new(),
            city: String::new(),
            country: String::new(),
            folder: String::new(),
            number: ProjectNumber {
                year: 26,
                country: 971,
                seq: 1,
                id: key.to_string(),
            },
            loss_reason: None,
            time: TimeStamps {
                created_at: Datetime::default(),
                updated_at: Datetime::default(),
            },
        }
    }

    fn bucket<'a>(
        report: &'a PipelineReport,
        project_status: &str,
        fee_status: Option<&str>,
    ) -> &'a PipelineBucket {
        report
            .buckets
            .iter()
            .find(|b| b.project_status == project_status && b.fee_status.as_deref() == fee_status)
            .unwrap_or_else(|| panic!("no bucket {project_status}/{fee_status:?}"))
    }

    fn total(b: &PipelineBucket, currency: &str) -> Option<f64> {
        b.totals
            .iter()
            .find(|t| t.currency == currency)
            .map(|t| t.amount)
    }

    #[test]
    fn multi_currency_totals_stay_separate() {
        let projects = vec![
            project("p1", "Submitted"),
            project("p2", "Submitted"),
            project("p3", "Submitted"),
        ];
        let fees = vec![
            fee_row("p1", "A", 1, 50000.0, "AED"),
            fee_row("p2", "A", 1, 25000.0, "AED"),
            fee_row("p3", "B", 1, 8000.0, "USD"),
        ];
        let report = aggregate_pipeline(&projects, &fees);

        assert_eq!(report.buckets.len(), 1);
        let b = bucket(&report, "Submitted", Some("Sent"));
        assert_eq!(b.count, 3);
        assert_eq!(b.unpriced_count, 0);
        assert_eq!(total(b, "AED"), Some(75000.0));
        assert_eq!(total(b, "USD"), Some(8000.0));
        assert_eq!(b.totals.len(), 2, "no blended total");
        // Sorted by currency code.
        assert_eq!(b.totals[0].currency, "AED");
    }

    #[test]
    fn project_with_several_revisions_counts_its_latest_fee_once() {
        let projects = vec![project("p1", "Submitted")];
        let fees = vec![
            fee_row("p1", "A", 1, 40000.0, "AED"),
            fee_row("p1", "A", 2, 55000.0, "AED"),
        ];
        let report = aggregate_pipeline(&projects, &fees);
        let b = bucket(&report, "Submitted", Some("Sent"));
        assert_eq!(b.count, 1);
        assert_eq!(total(b, "AED"), Some(55000.0));
    }

    #[test]
    fn accepted_fee_beats_a_later_unaccepted_revision() {
        let projects = vec![project("p1", "Awarded")];
        let fees = vec![
            fee_row_full("p1", "A", 1, 40000.0, "AED", "Accepted", "260101"),
            fee_row_full("p1", "A", 2, 99000.0, "AED", "Draft", "260201"),
        ];
        let report = aggregate_pipeline(&projects, &fees);
        assert_eq!(report.buckets.len(), 1);
        let b = bucket(&report, "Awarded", Some("Accepted"));
        assert_eq!(total(b, "AED"), Some(40000.0));
    }

    #[test]
    fn superseded_lineage_counts_once() {
        // p1 was re-scoped into p2: only the continuation carries the value.
        let projects = vec![project("p1", "Superseded"), project("p2", "Submitted")];
        let fees = vec![
            fee_row("p1", "A", 1, 30000.0, "AED"),
            fee_row("p2", "A", 1, 45000.0, "AED"),
        ];
        let report = aggregate_pipeline(&projects, &fees);
        assert_eq!(report.buckets.len(), 1);
        let b = bucket(&report, "Submitted", Some("Sent"));
        assert_eq!(b.count, 1);
        assert_eq!(total(b, "AED"), Some(45000.0));
    }

    #[test]
    fn superseded_fee_is_skipped_in_favour_of_the_live_one() {
        let projects = vec![project("p1", "Submitted")];
        let fees = vec![
            fee_row_full("p1", "A", 3, 90000.0, "AED", "Superseded", "260301"),
            fee_row_full("p1", "A", 2, 55000.0, "AED", "Sent", "260201"),
        ];
        let report = aggregate_pipeline(&projects, &fees);
        let b = bucket(&report, "Submitted", Some("Sent"));
        assert_eq!(total(b, "AED"), Some(55000.0));
    }

    #[test]
    fn cancelled_projects_are_excluded() {
        let projects = vec![project("p1", "Cancelled"), project("p2", "Submitted")];
        let fees = vec![
            fee_row("p1", "A", 1, 70000.0, "AED"),
            fee_row("p2", "A", 1, 10000.0, "AED"),
        ];
        let report = aggregate_pipeline(&projects, &fees);
        assert_eq!(report.buckets.len(), 1);
        assert_eq!(report.buckets[0].project_status, "Submitted");
        assert!(report
            .buckets
            .iter()
            .all(|b| b.project_status != "Cancelled"));
    }

    #[test]
    fn projects_without_a_fee_or_without_a_value_are_counted_not_summed() {
        let projects = vec![
            project("lead", "Lead"),
            project("zero", "Submitted"),
            project("noprice", "Submitted"),
        ];
        let mut no_price = fee_row("noprice", "A", 1, 0.0, "AED");
        no_price.pricing = None;
        let fees = vec![fee_row("zero", "A", 1, 0.0, "AED"), no_price];
        let report = aggregate_pipeline(&projects, &fees);

        let lead = bucket(&report, "Lead", None);
        assert_eq!((lead.count, lead.unpriced_count), (1, 0));
        assert!(lead.totals.is_empty());

        let sent = bucket(&report, "Submitted", Some("Sent"));
        assert_eq!((sent.count, sent.unpriced_count), (2, 2));
        assert!(sent.totals.is_empty());
    }

    #[test]
    fn splits_by_project_status_and_fee_status_and_sorts() {
        let projects = vec![
            project("p1", "Submitted"),
            project("p2", "Submitted"),
            project("p3", "Awarded"),
            project("p4", "Submitted"),
        ];
        let fees = vec![
            fee_row_full("p1", "A", 1, 10000.0, "AED", "Sent", "260101"),
            fee_row_full("p2", "A", 1, 20000.0, "AED", "Negotiation", "260101"),
            fee_row_full("p3", "A", 1, 30000.0, "AED", "Accepted", "260101"),
        ];
        let report = aggregate_pipeline(&projects, &fees);
        let order: Vec<(&str, Option<&str>)> = report
            .buckets
            .iter()
            .map(|b| (b.project_status.as_str(), b.fee_status.as_deref()))
            .collect();
        assert_eq!(
            order,
            vec![
                ("Awarded", Some("Accepted")),
                ("Submitted", Some("Negotiation")),
                ("Submitted", Some("Sent")),
                ("Submitted", None),
            ]
        );
        assert_eq!(
            total(bucket(&report, "Submitted", Some("Negotiation")), "AED"),
            Some(20000.0)
        );
    }

    #[test]
    fn project_without_id_is_surfaced_not_dropped() {
        let mut p = project("x", "Submitted");
        p.id = None;
        let report = aggregate_pipeline(&[p], &[]);
        assert!(report.buckets.is_empty());
        assert_eq!(report.unlinked_project_count, 1);
    }

    #[test]
    fn empty_input_gives_empty_report() {
        assert_eq!(aggregate_pipeline(&[], &[]), PipelineReport::default());
    }
}
