//! Fee per square metre report: quoted fee divided by gross floor area
//! (`projects.gfa_sqm`), grouped by project type and currency.
//!
//! # Rules
//!
//! * One fee per project: the preferred fee (same rule as the pipeline and
//!   win-ratio reports, via `is_preferred_fee`); Superseded fees are ignored.
//! * Cancelled and Superseded projects are skipped entirely (not counted as
//!   excluded - they are not part of the population).
//! * A project is included only when it has a project type, a positive
//!   `gfa_sqm` and a positive quoted fee. Every other in-population project
//!   is counted once in `excluded`, under the first reason that applies:
//!   no project type, then no/zero area, then no priced fee.
//! * Currencies are never blended: each row is one (project type, currency).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use surrealdb::types::{RecordId, SurrealValue};

use super::win_ratio::is_preferred_fee;
use crate::models::{record_id_string, Fee};

const CANCELLED: &str = "Cancelled";
const SUPERSEDED: &str = "Superseded";

/// Raw fields on `projects` this report needs.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
pub struct ProjectAreaRow {
    pub id: RecordId,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub project_type: Option<String>,
    #[serde(default)]
    pub gfa_sqm: Option<f64>,
}

/// Fee density for one (project type, currency).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FeeDensityRow {
    pub project_type: String,
    pub currency: String,
    /// Projects included.
    pub project_count: i64,
    /// Total quoted fee / total area (area-weighted).
    pub fee_per_sqm: f64,
    /// Lowest per-project fee per m2.
    pub min_fee_per_sqm: f64,
    /// Highest per-project fee per m2.
    pub max_fee_per_sqm: f64,
}

/// Projects left out of the report, by reason (each project counted once).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FeeDensityExcluded {
    pub missing_project_type: i64,
    pub missing_area: i64,
    pub missing_fee: i64,
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FeeDensityReport {
    /// Sorted by project type, then currency.
    pub rows: Vec<FeeDensityRow>,
    /// Projects with all three values.
    pub included_count: i64,
    pub excluded: FeeDensityExcluded,
}

#[derive(Default)]
struct Acc {
    count: i64,
    fee: f64,
    area: f64,
    min: f64,
    max: f64,
}

/// Pure aggregation over fixture-able rows.
pub fn aggregate_fee_density(projects: &[ProjectAreaRow], fees: &[Fee]) -> FeeDensityReport {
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

    let mut cells: BTreeMap<(String, String), Acc> = BTreeMap::new();
    let mut report = FeeDensityReport::default();

    for project in projects {
        if project.status == CANCELLED || project.status == SUPERSEDED {
            continue;
        }
        let project_type = project
            .project_type
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty());
        let area = project.gfa_sqm.filter(|a| a.is_finite() && *a > 0.0);
        let priced = preferred
            .get(&record_id_string(&project.id))
            .and_then(|f| f.pricing_typed())
            .and_then(|b| {
                let q = b.config.quoted_fee;
                (q.is_finite() && q > 0.0).then(|| (b.config.currency, q))
            });

        match (project_type, area, priced) {
            (Some(t), Some(area), Some((currency, quoted))) => {
                let density = quoted / area;
                let acc = cells.entry((t.to_string(), currency)).or_default();
                if acc.count == 0 {
                    acc.min = density;
                    acc.max = density;
                } else {
                    acc.min = acc.min.min(density);
                    acc.max = acc.max.max(density);
                }
                acc.count += 1;
                acc.fee += quoted;
                acc.area += area;
                report.included_count += 1;
            }
            (None, _, _) => report.excluded.missing_project_type += 1,
            (_, None, _) => report.excluded.missing_area += 1,
            (_, _, None) => report.excluded.missing_fee += 1,
        }
    }

    let e = &mut report.excluded;
    e.total = e.missing_project_type + e.missing_area + e.missing_fee;
    report.rows = cells
        .into_iter()
        .map(|((project_type, currency), a)| FeeDensityRow {
            project_type,
            currency,
            project_count: a.count,
            fee_per_sqm: a.fee / a.area,
            min_fee_per_sqm: a.min,
            max_fee_per_sqm: a.max,
        })
        .collect();
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics::win_ratio::tests::fee_row;

    fn row(key: &str, status: &str, ty: Option<&str>, gfa: Option<f64>) -> ProjectAreaRow {
        ProjectAreaRow {
            id: RecordId::new("projects", key),
            status: status.into(),
            project_type: ty.map(String::from),
            gfa_sqm: gfa,
        }
    }

    #[test]
    fn groups_by_type_and_states_exclusions() {
        let projects = vec![
            row("p1", "Submitted", Some("Hotel"), Some(1000.0)),
            row("p2", "Submitted", Some("Hotel"), Some(3000.0)),
            row("p3", "Submitted", Some("Villa"), Some(500.0)),
            row("p4", "Submitted", Some("Villa"), None),
            row("p5", "Submitted", None, Some(100.0)),
            row("p6", "Submitted", Some("Villa"), Some(200.0)),
            row("p7", "Submitted", Some("Villa"), Some(0.0)),
            row("p8", "Cancelled", Some("Villa"), None),
        ];
        let fees = vec![
            fee_row("p1", "A", 1, 100000.0, "AED"),
            fee_row("p2", "A", 1, 150000.0, "AED"),
            fee_row("p3", "A", 1, 25000.0, "AED"),
            fee_row("p4", "A", 1, 9000.0, "AED"),
            fee_row("p5", "A", 1, 9000.0, "AED"),
            fee_row("p7", "A", 1, 9000.0, "AED"),
        ];
        let r = aggregate_fee_density(&projects, &fees);
        assert_eq!(r.included_count, 3);
        assert_eq!(r.rows.len(), 2);
        let hotel = &r.rows[0];
        assert_eq!(hotel.project_type, "Hotel");
        assert_eq!(hotel.project_count, 2);
        assert!((hotel.fee_per_sqm - 62.5).abs() < 1e-9);
        assert!((hotel.min_fee_per_sqm - 50.0).abs() < 1e-9);
        assert!((hotel.max_fee_per_sqm - 100.0).abs() < 1e-9);
        assert_eq!(r.rows[1].project_type, "Villa");
        assert!((r.rows[1].fee_per_sqm - 50.0).abs() < 1e-9);
        assert_eq!(r.excluded.missing_project_type, 1);
        assert_eq!(r.excluded.missing_area, 2);
        assert_eq!(r.excluded.missing_fee, 1);
        assert_eq!(r.excluded.total, 4);
    }

    #[test]
    fn currencies_stay_separate_and_preferred_fee_used() {
        let projects = vec![
            row("p1", "Won", Some("Hotel"), Some(100.0)),
            row("p2", "Won", Some("Hotel"), Some(100.0)),
        ];
        let fees = vec![
            fee_row("p1", "A", 1, 1000.0, "AED"),
            fee_row("p1", "A", 2, 2000.0, "AED"),
            fee_row("p2", "B", 1, 500.0, "USD"),
        ];
        let r = aggregate_fee_density(&projects, &fees);
        assert_eq!(r.rows.len(), 2);
        assert_eq!(r.rows[0].currency, "AED");
        assert!((r.rows[0].fee_per_sqm - 20.0).abs() < 1e-9);
        assert_eq!(r.rows[1].currency, "USD");
        assert_eq!(r.excluded.total, 0);
    }
}
