//! Activity log types.

use serde::{Deserialize, Serialize};
use surrealdb::types::{RecordId, SurrealValue};
use surrealdb_types::Datetime;

/// Activity log entry for tracking user actions.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
pub struct ActivityLog {
    pub id: Option<RecordId>,
    pub action: String,
    pub entity_type: String,
    pub entity_id: String,
    pub entity_name: String,
    pub description: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub user: String,
    pub timestamp: Datetime,
    pub metadata: Option<serde_json::Value>,
}

/// Create structure for new activity log entries.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
pub struct ActivityLogCreate {
    pub action: String,
    pub entity_type: String,
    pub entity_id: String,
    pub entity_name: String,
    pub description: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub user: Option<String>,
    pub metadata: Option<serde_json::Value>,
}

// ============================================================================
// FIELD-LEVEL CHANGE LOG FOR FEE UPDATES
// ============================================================================

/// One tracked field that a fee update changes: the field name and its old and
/// new value, rendered as compact JSON text (`"none"` when absent).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldChange {
    pub field: String,
    pub old_value: String,
    pub new_value: String,
}

/// Fields whose changes are logged, in log order. `quoted_fee` lives at
/// `pricing.config.quoted_fee`.
pub const CHANGE_LOGGED_FIELDS: &[&str] = &["status", "quoted_fee", "payment_schedule"];

/// One `activity_log` row per entry of `$changes` (see
/// [`field_changes_json`]); also bind `$change_entity_id`,
/// `$change_entity_name` and `$change_user`. Runs in the update transaction.
pub const FIELD_CHANGES_LOG_STATEMENT: &str = "FOR $c IN $changes { CREATE activity_log SET entity_type = 'fee', entity_id = $change_entity_id, entity_name = $change_entity_name, action = 'update', description = $c.description, old_value = $c.old_value, new_value = $c.new_value, user = $change_user; };";

/// The `$changes` binding: `[{description, field, old_value, new_value}]`.
/// The description is `"<field> changed"` so the row reads on its own.
pub fn field_changes_json(changes: &[FieldChange]) -> serde_json::Value {
    serde_json::Value::Array(
        changes
            .iter()
            .map(|c| {
                serde_json::json!({
                    "description": format!("{} changed", c.field),
                    "field": c.field,
                    "old_value": c.old_value,
                    "new_value": c.new_value,
                })
            })
            .collect(),
    )
}

fn render(v: Option<&serde_json::Value>) -> String {
    match v {
        None | Some(serde_json::Value::Null) => "none".to_string(),
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// SurrealDB `MERGE` semantics: objects merge recursively, anything else is
/// replaced by the patch.
fn deep_merge(base: &serde_json::Value, patch: &serde_json::Value) -> serde_json::Value {
    match (base, patch) {
        (serde_json::Value::Object(b), serde_json::Value::Object(p)) => {
            let mut out = b.clone();
            for (k, v) in p {
                let merged = match b.get(k) {
                    Some(old) => deep_merge(old, v),
                    None => v.clone(),
                };
                out.insert(k.clone(), merged);
            }
            serde_json::Value::Object(out)
        }
        _ => patch.clone(),
    }
}

/// Numbers compare by value, so a stored float `100.0` equals a body `100`.
fn same_value(a: Option<&serde_json::Value>, b: Option<&serde_json::Value>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(fx), Some(fy)) => fx == fy,
            _ => x == y,
        },
        (None, None) => true,
        _ => false,
    }
}

/// The tracked-field changes a fee update body (`data`, the MERGE payload)
/// makes against the stored fee. Only fields the body supplies and whose value
/// actually differs are reported. The DB `MERGE` is a deep merge (objects
/// merge key by key, arrays and scalars replace), so `quoted_fee` is only
/// changed when the body carries `pricing.config.quoted_fee`, and a partial
/// `payment_schedule` is logged as the merged result.
pub fn fee_field_changes(
    stored: &super::fee::Fee,
    data: &serde_json::Map<String, serde_json::Value>,
) -> Vec<FieldChange> {
    use super::common::dbvalue_to_json;
    let mut out = Vec::new();
    let mut push =
        |field: &str, old: Option<&serde_json::Value>, new: Option<&serde_json::Value>| {
            if !same_value(old, new) {
                out.push(FieldChange {
                    field: field.to_string(),
                    old_value: render(old),
                    new_value: render(new),
                });
            }
        };

    if let Some(new) = data.get("status") {
        let old = serde_json::Value::String(stored.status.clone());
        push("status", Some(&old), Some(new));
    }

    if let Some(pricing) = data.get("pricing") {
        let old_pricing = stored.pricing.as_ref().map(dbvalue_to_json);
        let old = old_pricing
            .as_ref()
            .and_then(|p| p.pointer("/config/quoted_fee"));
        if let Some(new) = pricing.pointer("/config/quoted_fee") {
            push("quoted_fee", old, Some(new));
        }
    }

    if let Some(new) = data.get("payment_schedule") {
        let old = stored.payment_schedule.as_ref().map(dbvalue_to_json);
        let merged = match &old {
            Some(o) => deep_merge(o, new),
            None => new.clone(),
        };
        push("payment_schedule", old.as_ref(), Some(&merged));
    }
    out
}

#[cfg(test)]
mod change_log_tests {
    use super::*;
    use serde_json::json;

    fn fee(
        status: &str,
        pricing: Option<serde_json::Value>,
        ps: Option<serde_json::Value>,
    ) -> super::super::fee::Fee {
        use super::super::common::{json_to_dbvalue, TimeStamps};
        use surrealdb::types::RecordId;
        super::super::fee::Fee {
            id: None,
            name: String::new(),
            number: "26-1-FP-01".into(),
            rev: 1,
            status: status.into(),
            issue_date: "261023".into(),
            activity: String::new(),
            package: String::new(),
            project_id: RecordId::new("projects", "p"),
            company_id: RecordId::new("company", "c"),
            contact_id: RecordId::new("contacts", "k"),
            staff_name: String::new(),
            staff_email: String::new(),
            staff_phone: String::new(),
            staff_position: String::new(),
            strap_line: String::new(),
            revisions: vec![],
            time: TimeStamps {
                created_at: Default::default(),
                updated_at: Default::default(),
            },
            pricing: pricing.as_ref().map(json_to_dbvalue),
            post_contract_items: None,
            reimbursable_costs: None,
            payment_schedule: ps.as_ref().map(json_to_dbvalue),
            pricing_revisions: None,
            current_revision_number: None,
            current_release_number: None,
            import_source: None,
            sent_at: None,
            sent_to: None,
            valid_until: None,
            signed_date: None,
            signed_file_path: None,
            stage_locked: None,
            validity_days: None,
            payment_days: None,
        }
    }

    fn data(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn change_log_lists_status_quoted_fee_and_payment_schedule() {
        let stored = fee(
            "Draft",
            Some(json!({ "config": { "quoted_fee": 100.0 } })),
            Some(json!({ "terms": "50/50" })),
        );
        let body = data(json!({
            "status": "Sent",
            "pricing": { "config": { "quoted_fee": 120000.0 } },
            "payment_schedule": { "terms": "30/70" }
        }));
        let c = fee_field_changes(&stored, &body);
        assert_eq!(c.len(), 3);
        assert_eq!(
            c[0],
            FieldChange {
                field: "status".into(),
                old_value: "Draft".into(),
                new_value: "Sent".into()
            }
        );
        assert_eq!(c[1].field, "quoted_fee");
        assert_eq!(c[1].old_value, "100.0");
        assert_eq!(c[1].new_value, "120000.0");
        assert_eq!(c[2].field, "payment_schedule");
        let old: serde_json::Value = serde_json::from_str(&c[2].old_value).unwrap();
        let new: serde_json::Value = serde_json::from_str(&c[2].new_value).unwrap();
        assert_eq!(old, json!({ "terms": "50/50" }));
        assert_eq!(new, json!({ "terms": "30/70" }));
    }

    #[test]
    fn change_log_skips_unchanged_untracked_and_absent_fields() {
        let stored = fee(
            "Sent",
            Some(json!({ "config": { "quoted_fee": 100.0 } })),
            None,
        );
        let body = data(json!({
            "status": "Sent",
            "pricing": { "config": { "quoted_fee": 100 } },
            "name": "x"
        }));
        assert!(fee_field_changes(&stored, &body).is_empty());
        assert!(fee_field_changes(&stored, &data(json!({ "name": "y" }))).is_empty());
    }

    #[test]
    fn change_log_follows_merge_semantics_for_partial_bodies() {
        let stored = fee(
            "Draft",
            Some(json!({ "config": { "quoted_fee": 100.0, "currency": "AED" } })),
            Some(json!({ "terms": "50/50", "days": 30 })),
        );
        // Pricing without a quoted_fee leaves it alone; a partial schedule is
        // logged as the merged result.
        let body = data(json!({
            "pricing": { "config": { "currency": "USD" } },
            "payment_schedule": { "days": 45 }
        }));
        let c = fee_field_changes(&stored, &body);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].field, "payment_schedule");
        let new: serde_json::Value = serde_json::from_str(&c[0].new_value).unwrap();
        assert_eq!(new, json!({ "days": 45, "terms": "50/50" }));
        // A partial schedule that changes nothing is not logged.
        assert!(fee_field_changes(
            &stored,
            &data(json!({ "payment_schedule": { "days": 30 } }))
        )
        .is_empty());
    }

    #[test]
    fn change_log_renders_absent_old_value_as_none() {
        let stored = fee("Draft", None, None);
        let body = data(json!({
            "pricing": { "config": { "quoted_fee": 5.0 } },
            "payment_schedule": { "terms": "x" }
        }));
        let c = fee_field_changes(&stored, &body);
        assert_eq!(c[0].old_value, "none");
        assert_eq!(c[1].old_value, "none");
    }

    #[test]
    fn change_log_statement_and_binding_line_up() {
        let changes = vec![
            FieldChange {
                field: "status".into(),
                old_value: "Draft".into(),
                new_value: "Sent".into(),
            },
            FieldChange {
                field: "quoted_fee".into(),
                old_value: "1".into(),
                new_value: "2".into(),
            },
        ];
        for needle in [
            "FOR $c IN $changes",
            "CREATE activity_log SET",
            "$c.old_value",
            "$c.new_value",
            "$c.description",
        ] {
            assert!(FIELD_CHANGES_LOG_STATEMENT.contains(needle), "{needle}");
        }
        let j = field_changes_json(&changes);
        assert_eq!(j.as_array().unwrap().len(), 2);
        assert_eq!(j[0]["description"], "status changed");
        assert_eq!(j[0]["field"], "status");
        assert_eq!(j[1]["old_value"], "1");
        assert_eq!(j[1]["new_value"], "2");
        assert_eq!(field_changes_json(&[]), serde_json::json!([]));
    }
}
