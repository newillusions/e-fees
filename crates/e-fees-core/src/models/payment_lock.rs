//! Payment-status edits on a stage-locked fee.
//!
//! An issued fee is locked so its price cannot change silently, but recording
//! that a stage was invoiced or paid is bookkeeping, not a price change. Both
//! write paths (desktop `update_fee_pricing`, HTTP `PUT /fees/{id}`) call
//! [`locked_payment_status_edit`] so a locked fee accepts exactly the payment
//! status fields and nothing else, without an unlock.

use serde_json::{json, Map, Value};

/// Keys of a payment line that may change on a locked fee: the invoiced/paid
/// status, its dates and the invoice reference. Every other key of a line
/// (id, type, description, stage link, amount, percentages, due date) is
/// locked with the price.
pub const PAYMENT_STATUS_FIELDS: &[&str] =
    &["status", "invoice_number", "invoice_date", "paid_date"];

/// Values `status` may take.
pub const PAYMENT_STATUSES: &[&str] = &["pending", "invoiced", "paid"];

/// Longest invoice reference accepted.
const INVOICE_NUMBER_MAX_CHARS: usize = 200;

/// Top-level keys of a payment schedule.
const SCHEDULE_KEYS: &[&str] = &[
    "entries",
    "total_invoiced",
    "total_paid",
    "total_outstanding",
];

fn locked(msg: String) -> String {
    format!("{msg} (payment status edits only on a locked fee; unlock the fee to change prices)")
}

/// Numbers compare by value (stored `100.0` equals body `100`); a missing key
/// equals `null`.
fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    fn norm(v: Option<&Value>) -> Option<&Value> {
        v.filter(|v| !v.is_null())
    }
    match (norm(a), norm(b)) {
        (None, None) => true,
        (Some(x), Some(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(fx), Some(fy)) => fx == fy,
            _ => x == y,
        },
        _ => false,
    }
}

fn check_status_field(id: &str, key: &str, v: Option<&Value>) -> Result<(), String> {
    match (key, v) {
        (_, None | Some(Value::Null)) if key != "status" => Ok(()),
        ("status", Some(Value::String(s))) if PAYMENT_STATUSES.contains(&s.as_str()) => Ok(()),
        ("status", _) => Err(format!(
            "payment line '{id}': status must be one of pending, invoiced, paid"
        )),
        ("invoice_number", Some(Value::String(s)))
            if s.chars().count() <= INVOICE_NUMBER_MAX_CHARS =>
        {
            Ok(())
        }
        ("invoice_date" | "paid_date", Some(Value::String(s)))
            if s.is_empty() || chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() =>
        {
            Ok(())
        }
        (k, _) => Err(format!(
            "payment line '{id}': '{k}' must be a string (dates as YYYY-MM-DD)"
        )),
    }
}

/// Validate `new` as a status-only edit of the `stored` payment schedule and
/// return the schedule to write: the stored lines with the new status fields
/// applied and the totals recomputed from the lines (a caller's totals are
/// never trusted).
///
/// Refused (with a message): no stored schedule, unknown schedule keys, added,
/// removed or reordered lines, and any change to a line key outside
/// [`PAYMENT_STATUS_FIELDS`] (amounts, percentages, stage links, type,
/// description, due date).
pub fn locked_payment_status_edit(stored: Option<&Value>, new: &Value) -> Result<Value, String> {
    let stored = stored
        .and_then(Value::as_object)
        .ok_or_else(|| locked("The fee has no payment schedule to update".to_string()))?;
    let new = new
        .as_object()
        .ok_or_else(|| locked("'payment_schedule' must be an object".to_string()))?;
    if let Some(k) = new.keys().find(|k| !SCHEDULE_KEYS.contains(&k.as_str())) {
        return Err(locked(format!("'payment_schedule.{k}' cannot be changed")));
    }
    let empty = Vec::new();
    let old_entries = stored
        .get("entries")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let new_entries = new
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| locked("'payment_schedule.entries' is required".to_string()))?;
    let id_of = |e: &Value| e.get("id").and_then(Value::as_str).map(str::to_string);
    if old_entries.len() != new_entries.len()
        || old_entries
            .iter()
            .zip(new_entries)
            .any(|(o, n)| id_of(o) != id_of(n) || id_of(o).is_none())
    {
        return Err(locked(
            "Payment lines cannot be added, removed or reordered".to_string(),
        ));
    }

    let mut out_entries = Vec::with_capacity(old_entries.len());
    for (old, new) in old_entries.iter().zip(new_entries) {
        let (Some(old), Some(new)) = (old.as_object(), new.as_object()) else {
            return Err(locked("Payment lines must be objects".to_string()));
        };
        let id = old.get("id").and_then(Value::as_str).unwrap_or_default();
        let keys: std::collections::BTreeSet<&String> = old.keys().chain(new.keys()).collect();
        for k in keys {
            if PAYMENT_STATUS_FIELDS.contains(&k.as_str()) {
                continue;
            }
            if !same(old.get(k), new.get(k)) {
                return Err(locked(format!("'{k}' of payment line '{id}' is locked")));
            }
        }
        let mut line: Map<String, Value> = old.clone();
        for k in PAYMENT_STATUS_FIELDS {
            check_status_field(id, k, new.get(*k))?;
            match new.get(*k) {
                None | Some(Value::Null) => {
                    line.remove(*k);
                }
                Some(v) => {
                    line.insert((*k).to_string(), v.clone());
                }
            }
        }
        out_entries.push(Value::Object(line));
    }

    let amount = |e: &Value| e.get("amount").and_then(Value::as_f64).unwrap_or(0.0);
    fn status(e: &Value) -> &str {
        e.get("status").and_then(Value::as_str).unwrap_or("pending")
    }
    let total: f64 = out_entries.iter().map(amount).sum();
    let invoiced: f64 = out_entries
        .iter()
        .filter(|e| matches!(status(e), "invoiced" | "paid"))
        .map(amount)
        .sum();
    let paid: f64 = out_entries
        .iter()
        .filter(|e| status(e) == "paid")
        .map(amount)
        .sum();

    let mut out = stored.clone();
    out.insert("entries".into(), Value::Array(out_entries));
    out.insert("total_invoiced".into(), json!(invoiced));
    out.insert("total_paid".into(), json!(paid));
    out.insert("total_outstanding".into(), json!(total - paid));
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored() -> Value {
        json!({
            "entries": [
                {"id": "p1", "type": "mobilisation", "description": "Mobilisation",
                 "amount": 1000.0, "percentage_of_total": 10.0, "status": "pending"},
                {"id": "p2", "type": "milestone", "description": "Concept", "stage_id": "s1",
                 "stage_percentage": 100.0, "amount": 9000.0, "percentage_of_total": 90.0,
                 "due_date": "2026-03-01", "status": "pending"}
            ],
            "total_invoiced": 0.0, "total_paid": 0.0, "total_outstanding": 10000.0
        })
    }

    #[test]
    fn status_dates_and_reference_are_accepted_and_totals_recomputed() {
        let mut new = stored();
        new["entries"][0]["status"] = json!("paid");
        new["entries"][0]["invoice_number"] = json!("INV-7");
        new["entries"][0]["invoice_date"] = json!("2026-02-01");
        new["entries"][0]["paid_date"] = json!("2026-02-20");
        new["entries"][1]["status"] = json!("invoiced");
        // forged totals are ignored
        new["total_paid"] = json!(99999);
        let out = locked_payment_status_edit(Some(&stored()), &new).unwrap();
        assert_eq!(out["entries"][0]["status"], "paid");
        assert_eq!(out["entries"][0]["invoice_number"], "INV-7");
        assert_eq!(out["entries"][0]["paid_date"], "2026-02-20");
        assert_eq!(out["total_invoiced"], json!(10000.0));
        assert_eq!(out["total_paid"], json!(1000.0));
        assert_eq!(out["total_outstanding"], json!(9000.0));
    }

    #[test]
    fn integer_body_amounts_equal_stored_floats() {
        let mut new = stored();
        new["entries"][0]["amount"] = json!(1000);
        new["entries"][0]["status"] = json!("invoiced");
        assert!(locked_payment_status_edit(Some(&stored()), &new).is_ok());
    }

    #[test]
    fn amount_change_is_refused() {
        let mut new = stored();
        new["entries"][1]["amount"] = json!(9500.0);
        assert!(locked_payment_status_edit(Some(&stored()), &new)
            .unwrap_err()
            .contains("'amount'"));
    }

    #[test]
    fn percentage_changes_are_refused() {
        for key in ["percentage_of_total", "stage_percentage"] {
            let mut new = stored();
            new["entries"][1][key] = json!(50.0);
            assert!(
                locked_payment_status_edit(Some(&stored()), &new)
                    .unwrap_err()
                    .contains(key),
                "{key}"
            );
        }
    }

    #[test]
    fn stage_link_type_description_and_due_date_changes_are_refused() {
        for (key, val) in [
            ("stage_id", json!("s2")),
            ("type", json!("final")),
            ("description", json!("Renamed")),
            ("due_date", json!("2026-09-09")),
        ] {
            let mut new = stored();
            new["entries"][1][key] = val;
            assert!(
                locked_payment_status_edit(Some(&stored()), &new)
                    .unwrap_err()
                    .contains(key),
                "{key}"
            );
        }
    }

    #[test]
    fn adding_removing_and_reordering_lines_is_refused() {
        let mut added = stored();
        added["entries"].as_array_mut().unwrap().push(json!(
            {"id": "p3", "type": "milestone", "description": "x", "amount": 1.0,
             "percentage_of_total": 0.0, "status": "pending"}));
        let mut removed = stored();
        removed["entries"].as_array_mut().unwrap().pop();
        let mut reordered = stored();
        reordered["entries"].as_array_mut().unwrap().reverse();
        for new in [added, removed, reordered] {
            assert!(locked_payment_status_edit(Some(&stored()), &new)
                .unwrap_err()
                .contains("added, removed or reordered"));
        }
    }

    #[test]
    fn unknown_status_and_non_string_fields_are_refused() {
        let mut bad_status = stored();
        bad_status["entries"][0]["status"] = json!("overdue");
        let mut bad_date = stored();
        bad_date["entries"][0]["paid_date"] = json!("yesterday");
        let mut bad_ref = stored();
        bad_ref["entries"][0]["invoice_number"] = json!(12);
        for new in [bad_status, bad_date, bad_ref] {
            assert!(locked_payment_status_edit(Some(&stored()), &new).is_err());
        }
    }

    #[test]
    fn unknown_schedule_keys_and_missing_schedule_are_refused() {
        let mut new = stored();
        new["currency"] = json!("USD");
        assert!(locked_payment_status_edit(Some(&stored()), &new).is_err());
        assert!(locked_payment_status_edit(None, &stored()).is_err());
    }
}
