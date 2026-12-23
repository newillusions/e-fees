//! Stage-lock guards for the desktop write paths.
//!
//! The HTTP API rejects edits to an issued/accepted fee (see
//! `e_fees_core::models::stage_lock_allows_edit`). These pure functions apply
//! the same rules to the desktop commands so no path writes `pricing`,
//! `stages` or `revisions[]` on a locked fee. They take already-fetched rows,
//! so they are unit-testable without a database.
//!
//! What stays editable on a locked fee from the desktop: only the lifecycle
//! `status` (issue, negotiate, accept, lose, supersede), exactly like the API's
//! `STAGE_LOCK_LIFECYCLE_FIELDS` for the fields `FeeUpdate` carries. Header
//! text, links, `rev`, `issue_date` and `revisions[]` are locked; the only way
//! to change them on a locked fee is a real new revision or an explicit unlock.
//!
//! The revision rule is NOT implemented here: it is
//! `e_fees_core::models::plan_locked_revision_edit`, the same function the HTTP
//! API calls, so the two paths cannot drift. On acceptance it returns the
//! stored history plus a server-built entry (never the caller's `revisions[]`)
//! and the `activity_log` row the write must emit.

use super::{FeeUpdate, PricingUpdate};
use e_fees_core::models::{
    dbvalue_to_json, locked_payment_status_edit, plan_locked_revision_edit, record_key_string,
    revision_numbers, Fee, LockedRevisionEdit, Revision, RevisionEditLog, STAGE_LOCK_MESSAGE,
};

/// Refuse a pricing/stages write when the stored fee is locked.
/// `stored` is `None` when the fee row was not found (nothing to protect).
pub fn check_pricing_write(stored: Option<&Fee>) -> Result<(), &'static str> {
    if stored.is_some_and(|f| f.is_stage_locked()) {
        return Err(STAGE_LOCK_MESSAGE);
    }
    Ok(())
}

/// Strip an optional `table:` prefix and normalise `-` to `_` (the desktop
/// stores project keys with underscores).
fn norm_key(s: &str) -> String {
    let key = s.split_once(':').map_or(s, |(_, k)| k);
    key.replace('-', "_")
}

/// Names of the fields in `upd` that differ from the stored fee and are
/// protected by the lock (everything except `status`). `Option<String>` fields
/// compare as empty-string when `None`, matching how `update_fee` writes them.
pub fn fee_update_touched_fields(stored: &Fee, upd: &FeeUpdate) -> Vec<String> {
    let opt = |o: &Option<String>| o.clone().unwrap_or_default();
    let checks: [(&str, bool); 17] = [
        ("name", stored.name != upd.name),
        ("number", stored.number != upd.number),
        ("rev", stored.rev != upd.rev),
        ("issue_date", stored.issue_date != upd.issue_date),
        ("activity", stored.activity != opt(&upd.activity)),
        ("package", stored.package != opt(&upd.package)),
        ("strap_line", stored.strap_line != opt(&upd.strap_line)),
        ("staff_name", stored.staff_name != opt(&upd.staff_name)),
        ("staff_email", stored.staff_email != opt(&upd.staff_email)),
        ("staff_phone", stored.staff_phone != opt(&upd.staff_phone)),
        (
            "staff_position",
            stored.staff_position != opt(&upd.staff_position),
        ),
        (
            "project_id",
            norm_key(&record_key_string(&stored.project_id.key)) != norm_key(&upd.project_id),
        ),
        (
            "company_id",
            norm_key(&record_key_string(&stored.company_id.key)) != norm_key(&upd.company_id),
        ),
        (
            "contact_id",
            norm_key(&record_key_string(&stored.contact_id.key)) != norm_key(&upd.contact_id),
        ),
        ("revisions", stored.revisions != upd.revisions),
        // Left out of an update means unchanged.
        (
            "validity_days",
            upd.validity_days.is_some() && upd.validity_days != stored.validity_days,
        ),
        (
            "payment_days",
            upd.payment_days.is_some() && upd.payment_days != stored.payment_days,
        ),
    ];
    checks
        .into_iter()
        .filter(|(_, changed)| *changed)
        .map(|(name, _)| name.to_string())
        .collect()
}

/// True when `upd` changes any field the lock protects.
pub fn fee_update_touches_locked_fields(stored: &Fee, upd: &FeeUpdate) -> bool {
    !fee_update_touched_fields(stored, upd).is_empty()
}

/// A locked-fee edit accepted as the next revision: the rebuilt history to
/// write instead of the caller's `revisions[]`, and the audit row to emit in
/// the same query.
#[derive(Debug, Clone)]
pub struct DesktopRevisionEdit {
    pub edit: LockedRevisionEdit,
    pub log: RevisionEditLog,
}

/// Decide a desktop `update_fee` against the stored fee. `Ok(None)`: write as
/// sent (unlocked, or only the status moves). `Ok(Some(..))`: a locked fee is
/// edited through the next revision; write `edit.revisions` (NOT the caller's)
/// and the `log` row. `Err`: refuse.
pub fn plan_fee_update(
    stored: &Fee,
    upd: &FeeUpdate,
) -> Result<Option<DesktopRevisionEdit>, &'static str> {
    let touched = fee_update_touched_fields(stored, upd);
    let last = upd.revisions.last();
    let author = last.map_or(("", "", ""), |r| {
        (
            r.author_email.as_str(),
            r.author_name.as_str(),
            r.notes.as_str(),
        )
    });
    let planned = plan_locked_revision_edit(
        stored.is_stage_locked(),
        !touched.is_empty(),
        &stored.revisions,
        Some(&revision_numbers(&upd.revisions)),
        upd.current_revision_number,
        // Deep equality of the stored prefix: an old entry cannot be rewritten
        // while appending.
        // The snapshot is server-owned (the client need not round-trip it), so
        // it is left out of the comparison.
        upd.revisions.len() >= stored.revisions.len()
            && upd.revisions[..stored.revisions.len()]
                .iter()
                .zip(&stored.revisions)
                .all(|(new, old)| {
                    Revision {
                        snapshot: None,
                        ..new.clone()
                    } == Revision {
                        snapshot: None,
                        ..old.clone()
                    }
                }),
        author,
    )?;
    Ok(planned.map(|edit| {
        let log = edit.log(&stored.number, &touched);
        DesktopRevisionEdit { edit, log }
    }))
}

/// What a desktop `update_fee_pricing` call may write.
#[derive(Debug, Clone, PartialEq)]
pub enum PricingWrite {
    /// Write the update as sent (unlocked or missing fee).
    AsSent,
    /// A locked fee takes only payment status changes: write this normalised
    /// schedule (stored lines plus the new status fields, totals recomputed)
    /// and log the change.
    PaymentStatusOnly(serde_json::Value),
}

/// Keys a desktop payment line carries (`PaymentScheduleEntry`). A stored line
/// written by the HTTP API may hold display-only extras (`quoted_stage_amount`)
/// the typed desktop schedule drops on every save; they are not compared.
const DESKTOP_PAYMENT_LINE_KEYS: &[&str] = &[
    "id",
    "type",
    "description",
    "stage_id",
    "stage_percentage",
    "amount",
    "percentage_of_total",
    "due_date",
    "status",
    "invoice_number",
    "invoice_date",
    "paid_date",
];

/// Decide a desktop pricing write against the stored fee. Unlocked or missing
/// fees write as sent. A locked fee takes a payment schedule alone (no
/// pricing, post-contract items or costs) and only its status fields, via the
/// shared [`locked_payment_status_edit`]; anything else is refused.
pub fn plan_pricing_update(
    stored: Option<&Fee>,
    upd: &PricingUpdate,
) -> Result<PricingWrite, String> {
    let Some(stored) = stored.filter(|f| f.is_stage_locked()) else {
        return Ok(PricingWrite::AsSent);
    };
    let only_schedule = upd.pricing.is_none()
        && upd.post_contract_items.is_none()
        && upd.reimbursable_costs.is_none();
    let Some(schedule) = upd.payment_schedule.as_ref().filter(|_| only_schedule) else {
        return Err(STAGE_LOCK_MESSAGE.to_string());
    };
    let mut stored_schedule = stored.payment_schedule.as_ref().map(dbvalue_to_json);
    if let Some(entries) = stored_schedule
        .as_mut()
        .and_then(|v| v.get_mut("entries"))
        .and_then(serde_json::Value::as_array_mut)
    {
        for line in entries
            .iter_mut()
            .filter_map(serde_json::Value::as_object_mut)
        {
            line.retain(|k, _| DESKTOP_PAYMENT_LINE_KEYS.contains(&k.as_str()));
        }
    }
    let new = serde_json::to_value(schedule).map_err(|e| e.to_string())?;
    locked_payment_status_edit(stored_schedule.as_ref(), &new).map(PricingWrite::PaymentStatusOnly)
}

/// Refuse-only view of [`plan_fee_update`].
pub fn check_fee_update(stored: &Fee, upd: &FeeUpdate) -> Result<(), &'static str> {
    plan_fee_update(stored, upd).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::types::TimeStamps;
    use e_fees_core::models::Revision;
    use surrealdb::types::RecordId;
    use surrealdb_types::Datetime;

    fn rev(n: i64) -> Revision {
        Revision {
            revision_number: n,
            revision_date: "260101".into(),
            author_email: "a@b.c".into(),
            author_name: "A".into(),
            notes: String::new(),
            snapshot: None,
            reference: None,
        }
    }

    fn fee(status: &str, stage_locked: Option<bool>, revisions: Vec<Revision>) -> Fee {
        Fee {
            id: Some(RecordId::new("fee", "f1")),
            name: "Fee".into(),
            number: "N-1".into(),
            rev: 1,
            status: status.into(),
            issue_date: "260101".into(),
            activity: String::new(),
            package: String::new(),
            project_id: RecordId::new("projects", "p_1"),
            company_id: RecordId::new("company", "c1"),
            contact_id: RecordId::new("contacts", "k1"),
            staff_name: String::new(),
            staff_email: String::new(),
            staff_phone: String::new(),
            staff_position: String::new(),
            strap_line: String::new(),
            revisions,
            time: TimeStamps {
                created_at: Datetime::default(),
                updated_at: Datetime::default(),
            },
            pricing: None,
            post_contract_items: None,
            reimbursable_costs: None,
            payment_schedule: None,
            pricing_revisions: None,
            current_revision_number: None,
            current_release_number: None,
            import_source: None,
            validity_days: None,
            payment_days: None,
            sent_at: None,
            valid_until: None,
            signed_date: None,
            signed_file_path: None,
            stage_locked,
            sent_to: None,
        }
    }

    /// An update that mirrors `stored` exactly (status-only edits start here).
    fn same(stored: &Fee) -> FeeUpdate {
        FeeUpdate {
            name: stored.name.clone(),
            number: stored.number.clone(),
            project_id: "p-1".into(), // hyphenated form the UI may send
            company_id: "c1".into(),
            contact_id: "k1".into(),
            status: stored.status.clone(),
            issue_date: stored.issue_date.clone(),
            activity: Some(String::new()),
            package: None,
            strap_line: None,
            staff_name: None,
            staff_email: None,
            staff_phone: None,
            staff_position: None,
            rev: stored.rev,
            revisions: stored.revisions.clone(),
            pricing: None,
            post_contract_items: None,
            reimbursable_costs: None,
            payment_schedule: None,
            pricing_revisions: None,
            current_revision_number: None,
            current_release_number: None,
            validity_days: None,
            payment_days: None,
        }
    }

    // ---- pricing / stages writes (update_fee_pricing, add_stage_to_fee) ----

    #[test]
    fn pricing_write_refused_on_sent_and_accepted_fees() {
        for status in ["Sent", "Accepted"] {
            let f = fee(status, None, vec![rev(1)]);
            assert_eq!(
                check_pricing_write(Some(&f)),
                Err(STAGE_LOCK_MESSAGE),
                "{status}"
            );
        }
    }

    #[test]
    fn pricing_write_refused_when_flag_says_locked_even_in_negotiation() {
        let f = fee("Negotiation", Some(true), vec![rev(1)]);
        assert_eq!(check_pricing_write(Some(&f)), Err(STAGE_LOCK_MESSAGE));
    }

    #[test]
    fn pricing_write_allowed_on_draft_explicit_unlock_and_missing_fee() {
        assert!(check_pricing_write(Some(&fee("Draft", None, vec![]))).is_ok());
        assert!(check_pricing_write(Some(&fee("Sent", Some(false), vec![rev(1)]))).is_ok());
        assert!(check_pricing_write(None).is_ok());
    }

    // ---- update_fee ----

    #[test]
    fn status_only_move_on_a_locked_fee_is_allowed() {
        let stored = fee("Sent", None, vec![rev(1)]);
        let mut upd = same(&stored);
        upd.status = "Negotiation".into();
        assert!(!fee_update_touches_locked_fields(&stored, &upd));
        assert!(check_fee_update(&stored, &upd).is_ok());
    }

    #[test]
    fn sent_fee_cannot_have_revisions_shrunk_via_update_fee() {
        let stored = fee("Sent", None, vec![rev(1), rev(2)]);
        for shrunk in [vec![], vec![rev(1)]] {
            let mut upd = same(&stored);
            upd.revisions = shrunk;
            assert_eq!(check_fee_update(&stored, &upd), Err(STAGE_LOCK_MESSAGE));
        }
    }

    #[test]
    fn locked_fee_refuses_header_and_link_edits() {
        let stored = fee("Accepted", None, vec![rev(1)]);
        let edits: Vec<Box<dyn Fn(&mut FeeUpdate)>> = vec![
            Box::new(|u| u.name = "x".into()),
            Box::new(|u| u.number = "x".into()),
            Box::new(|u| u.rev = 9),
            Box::new(|u| u.issue_date = "270101".into()),
            Box::new(|u| u.strap_line = Some("x".into())),
            Box::new(|u| u.staff_email = Some("x".into())),
            Box::new(|u| u.company_id = "other".into()),
            Box::new(|u| u.contact_id = "other".into()),
            Box::new(|u| u.project_id = "other".into()),
        ];
        for (i, edit) in edits.iter().enumerate() {
            let mut upd = same(&stored);
            edit(&mut upd);
            assert_eq!(
                check_fee_update(&stored, &upd),
                Err(STAGE_LOCK_MESSAGE),
                "edit {i}"
            );
        }
    }

    #[test]
    fn locked_fee_accepts_a_real_new_revision() {
        let stored = fee("Sent", None, vec![rev(1)]);
        let mut upd = same(&stored);
        upd.revisions = vec![rev(1), rev(2)];
        upd.rev = 2;
        assert!(check_fee_update(&stored, &upd).is_ok());
    }

    #[test]
    fn padded_revisions_without_a_higher_number_are_refused() {
        let stored = fee("Sent", None, vec![rev(1)]);
        let mut upd = same(&stored);
        upd.revisions = vec![rev(1), rev(1)];
        assert_eq!(check_fee_update(&stored, &upd), Err(STAGE_LOCK_MESSAGE));
    }

    #[test]
    fn desktop_follows_the_shared_locked_revision_case_table() {
        for case in e_fees_core::models::LOCKED_REVISION_CASES {
            let stored = fee("Sent", None, case.stored.iter().map(|n| rev(*n)).collect());
            let mut upd = same(&stored);
            // A missing-number entry cannot be expressed in a typed Revision;
            // its sentinel number (i64::MIN) is refused identically.
            upd.revisions = case.body.iter().map(|n| rev(*n)).collect();
            upd.name = "edited".into();
            assert_eq!(
                plan_fee_update(&stored, &upd).is_ok(),
                case.accepted,
                "{}",
                case.name
            );
        }
    }

    #[test]
    fn rewriting_an_old_entry_while_appending_is_refused() {
        let stored = fee("Sent", None, vec![rev(1), rev(2)]);
        let mut upd = same(&stored);
        let mut tampered = rev(1);
        tampered.notes = "rewritten".into();
        upd.revisions = vec![tampered, rev(2), rev(3)];
        upd.name = "Renamed".into();
        assert_eq!(
            plan_fee_update(&stored, &upd).unwrap_err(),
            STAGE_LOCK_MESSAGE
        );
    }

    #[test]
    fn accepted_revision_edit_rebuilds_history_and_returns_the_audit_row() {
        let stored = fee("Sent", None, vec![rev(1), rev(2)]);
        let mut upd = same(&stored);
        // Prefix untouched; the caller back-dates the new entry and overstuffs its text.
        let mut forged_new = rev(3);
        forged_new.revision_date = "000101".into();
        forged_new.notes = "client change".into();
        upd.revisions = vec![rev(1), rev(2), forged_new];
        upd.name = "Renamed".into();
        upd.rev = 3;
        let planned = plan_fee_update(&stored, &upd)
            .unwrap()
            .expect("revision edit");
        assert_eq!(planned.edit.revisions[..2], stored.revisions[..]);
        assert_eq!(planned.edit.revisions[2].revision_number, 3);
        assert_ne!(planned.edit.revisions[2].revision_date, "000101");
        assert_eq!(planned.edit.revisions[2].notes, "client change");
        assert_eq!(planned.log.old_value, "revision 2");
        assert_eq!(planned.log.new_value, "revision 3");
        assert!(
            planned.log.description.contains("name"),
            "{}",
            planned.log.description
        );
        assert!(
            planned.log.description.contains("revisions"),
            "{}",
            planned.log.description
        );
    }

    #[test]
    fn unlocked_and_status_only_edits_are_not_rebuilt_or_logged() {
        let draft = fee("Draft", None, vec![rev(1)]);
        let mut upd = same(&draft);
        upd.name = "free edit".into();
        assert!(plan_fee_update(&draft, &upd).unwrap().is_none());
        let sent = fee("Sent", None, vec![rev(1)]);
        let mut status = same(&sent);
        status.status = "Negotiation".into();
        assert!(plan_fee_update(&sent, &status).unwrap().is_none());
    }

    #[test]
    fn forged_jump_in_revisions_is_not_a_new_revision() {
        let stored = fee("Sent", None, vec![rev(1)]);
        for forged in [
            vec![rev(1), rev(99)],
            vec![rev(1), rev(2), rev(3)],
            vec![rev(5), rev(2)],
        ] {
            let mut upd = same(&stored);
            upd.revisions = forged;
            assert_eq!(check_fee_update(&stored, &upd), Err(STAGE_LOCK_MESSAGE));
        }
    }

    #[test]
    fn legacy_lock_survives_a_status_move_out_of_sent() {
        // None + Sent reads as locked; the guard sees the stored row, so a header
        // edit riding along with the status move is still refused.
        let stored = fee("Sent", None, vec![rev(1)]);
        let mut upd = same(&stored);
        upd.status = "Negotiation".into();
        upd.name = "renamed".into();
        assert_eq!(check_fee_update(&stored, &upd), Err(STAGE_LOCK_MESSAGE));
    }

    #[test]
    fn unlocked_fee_accepts_any_edit() {
        for stored in [
            fee("Draft", None, vec![rev(1), rev(2)]),
            fee("Sent", Some(false), vec![rev(1)]),
        ] {
            let mut upd = same(&stored);
            upd.name = "renamed".into();
            upd.revisions = vec![];
            assert!(check_fee_update(&stored, &upd).is_ok());
        }
    }

    #[test]
    fn a_locked_fee_refuses_a_changed_validity_or_payment_period() {
        let mut stored = fee("Sent", None, vec![rev(1)]);
        stored.validity_days = Some(60);
        stored.payment_days = Some(14);
        // Left out, or sent back unchanged: allowed.
        assert!(check_fee_update(&stored, &same(&stored)).is_ok());
        let mut unchanged = same(&stored);
        unchanged.validity_days = Some(60);
        unchanged.payment_days = Some(14);
        assert!(check_fee_update(&stored, &unchanged).is_ok());
        let mut validity = same(&stored);
        validity.validity_days = Some(30);
        assert!(check_fee_update(&stored, &validity).is_err());
        let mut payment = same(&stored);
        payment.payment_days = Some(30);
        assert!(check_fee_update(&stored, &payment).is_err());
    }

    #[test]
    fn a_locked_fee_refuses_a_changed_revision_reference() {
        let stored = fee("Sent", None, vec![rev(1)]);
        let mut upd = same(&stored);
        upd.revisions[0].reference = Some("Client comments".into());
        assert!(check_fee_update(&stored, &upd).is_err());
    }

    // ---- payment status on a locked fee (update_fee_pricing) ----

    fn schedule_json() -> serde_json::Value {
        serde_json::json!({
            "entries": [
                {"id": "p1", "type": "mobilisation", "description": "Mobilisation",
                 "amount": 1000.0, "percentage_of_total": 10.0, "status": "pending"},
                {"id": "p2", "type": "milestone", "description": "Concept", "stage_id": "s1",
                 "stage_percentage": 100.0, "amount": 9000.0, "percentage_of_total": 90.0,
                 "status": "pending"}
            ],
            "total_invoiced": 0.0, "total_paid": 0.0, "total_outstanding": 10000.0
        })
    }

    fn fee_with_schedule(status: &str) -> Fee {
        let mut f = fee(status, None, vec![rev(1)]);
        f.payment_schedule = Some(e_fees_core::models::json_to_dbvalue(&schedule_json()));
        f
    }

    fn schedule_update(schedule: serde_json::Value) -> PricingUpdate {
        PricingUpdate {
            pricing: None,
            post_contract_items: None,
            reimbursable_costs: None,
            payment_schedule: Some(serde_json::from_value(schedule).unwrap()),
        }
    }

    fn paid_first_line() -> serde_json::Value {
        let mut s = schedule_json();
        s["entries"][0]["status"] = serde_json::json!("paid");
        s["entries"][0]["invoice_number"] = serde_json::json!("INV-7");
        s["entries"][0]["invoice_date"] = serde_json::json!("2026-02-01");
        s["entries"][0]["paid_date"] = serde_json::json!("2026-02-20");
        s
    }

    #[test]
    fn locked_fee_accepts_a_payment_status_save() {
        for status in ["Sent", "Accepted"] {
            let f = fee_with_schedule(status);
            let planned = plan_pricing_update(Some(&f), &schedule_update(paid_first_line()))
                .unwrap_or_else(|m| {
                    panic!("{status}: payment status must save on a locked fee: {m}")
                });
            let PricingWrite::PaymentStatusOnly(written) = planned else {
                panic!("{status}: expected a status-only write");
            };
            assert_eq!(written["entries"][0]["status"], "paid");
            assert_eq!(written["entries"][0]["invoice_number"], "INV-7");
            assert_eq!(written["entries"][0]["paid_date"], "2026-02-20");
            assert_eq!(written["total_paid"], serde_json::json!(1000.0));
            assert_eq!(written["total_outstanding"], serde_json::json!(9000.0));
        }
    }

    #[test]
    fn locked_fee_refuses_amount_percentage_and_stage_link_changes() {
        let f = fee_with_schedule("Sent");
        for (key, val) in [
            ("amount", serde_json::json!(9500.0)),
            ("percentage_of_total", serde_json::json!(80.0)),
            ("stage_percentage", serde_json::json!(50.0)),
            ("stage_id", serde_json::json!("s2")),
        ] {
            let mut s = paid_first_line();
            s["entries"][1][key] = val;
            assert!(
                plan_pricing_update(Some(&f), &schedule_update(s)).is_err(),
                "{key} must stay locked"
            );
        }
    }

    #[test]
    fn locked_fee_refuses_adding_and_removing_payment_lines() {
        let f = fee_with_schedule("Sent");
        let mut added = paid_first_line();
        added["entries"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!(
            {"id": "p3", "type": "milestone", "description": "x", "amount": 1.0,
             "percentage_of_total": 0.0, "status": "pending"}));
        let mut removed = paid_first_line();
        removed["entries"].as_array_mut().unwrap().pop();
        for s in [added, removed] {
            assert!(plan_pricing_update(Some(&f), &schedule_update(s)).is_err());
        }
    }

    #[test]
    fn locked_fee_refuses_every_other_price_field_next_to_a_payment_status() {
        use e_fees_core::models::PricingBreakdown;
        let f = fee_with_schedule("Sent");
        let mut with_pricing = schedule_update(paid_first_line());
        with_pricing.pricing = Some(PricingBreakdown::default());
        let mut with_items = schedule_update(paid_first_line());
        with_items.post_contract_items = Some(vec![]);
        let mut with_costs = schedule_update(paid_first_line());
        with_costs.reimbursable_costs = Some(vec![]);
        let no_schedule = PricingUpdate {
            pricing: Some(PricingBreakdown::default()),
            post_contract_items: None,
            reimbursable_costs: None,
            payment_schedule: None,
        };
        for upd in [with_pricing, with_items, with_costs, no_schedule] {
            assert_eq!(
                plan_pricing_update(Some(&f), &upd),
                Err(STAGE_LOCK_MESSAGE.to_string())
            );
        }
    }

    #[test]
    fn unlocked_fee_writes_the_update_as_sent() {
        let f = fee_with_schedule("Draft");
        let mut s = paid_first_line();
        s["entries"][1]["amount"] = serde_json::json!(9500.0);
        assert_eq!(
            plan_pricing_update(Some(&f), &schedule_update(s)),
            Ok(PricingWrite::AsSent)
        );
        assert_eq!(
            plan_pricing_update(None, &schedule_update(paid_first_line())),
            Ok(PricingWrite::AsSent)
        );
    }

    #[test]
    fn recording_a_payment_status_does_not_unlock_the_periods() {
        let mut stored = fee_with_schedule("Sent");
        stored.validity_days = Some(60);
        stored.payment_days = Some(14);
        // The pricing path writes the schedule and nothing else.
        let planned = plan_pricing_update(Some(&stored), &schedule_update(paid_first_line()));
        let Ok(PricingWrite::PaymentStatusOnly(written)) = planned else {
            panic!("a payment status must save on a locked fee");
        };
        assert!(written.get("validity_days").is_none() && written.get("payment_days").is_none());
        // The fee update path refuses a period that rides along with it.
        for (validity, payment) in [(Some(30), None), (None, Some(30))] {
            let mut upd = same(&stored);
            upd.payment_schedule = schedule_update(paid_first_line()).payment_schedule;
            upd.validity_days = validity;
            upd.payment_days = payment;
            assert!(check_fee_update(&stored, &upd).is_err());
        }
    }

    #[test]
    fn recording_a_payment_status_does_not_unlock_the_revision_reference() {
        let stored = fee_with_schedule("Sent");
        let mut upd = same(&stored);
        upd.payment_schedule = schedule_update(paid_first_line()).payment_schedule;
        upd.revisions[0].reference = Some("Client comments".into());
        assert!(check_fee_update(&stored, &upd).is_err());
    }
}
