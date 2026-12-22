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

use super::FeeUpdate;
use e_fees_core::models::{
    plan_locked_revision_edit, record_key_string, revision_numbers, Fee, LockedRevisionEdit,
    Revision, RevisionEditLog, STAGE_LOCK_MESSAGE,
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
    let checks: [(&str, bool); 15] = [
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
}
