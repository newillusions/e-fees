//! Fee entity and pricing types.

use serde::{Deserialize, Serialize};
use surrealdb::types::{RecordId, SurrealValue};
use surrealdb_types::Value as DbValue;

use super::common::{dbvalue_to_json, json_to_dbvalue, TimeStamps};

// ============================================================================
// OPT_DBVALUE_JSON SERDE MODULE
// ============================================================================

/// Serde module for Option<DbValue> fields that converts to/from plain JSON.
/// Use with `#[serde(default, with = "opt_dbvalue_json")]` on struct fields.
pub mod opt_dbvalue_json {
    use super::{dbvalue_to_json, json_to_dbvalue};
    use serde::{self, Deserialize, Deserializer, Serialize, Serializer};
    use surrealdb_types::Value as DbValue;

    pub fn serialize<S>(val: &Option<DbValue>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match val {
            None => serializer.serialize_none(),
            Some(v) => dbvalue_to_json(v).serialize(serializer),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<DbValue>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let opt: Option<serde_json::Value> = Option::deserialize(deserializer)?;
        Ok(opt.map(|v| json_to_dbvalue(&v)))
    }
}

// ============================================================================
// FEE ENTITY
// ============================================================================

/// Fee entity representing fee proposals.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
pub struct Fee {
    pub id: Option<RecordId>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub number: String,
    #[serde(default)]
    pub rev: i64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub issue_date: String,
    #[serde(default)]
    pub activity: String,
    #[serde(default)]
    pub package: String,
    pub project_id: RecordId,
    pub company_id: RecordId,
    pub contact_id: RecordId,
    #[serde(default)]
    pub staff_name: String,
    #[serde(default)]
    pub staff_email: String,
    #[serde(default)]
    pub staff_phone: String,
    #[serde(default)]
    pub staff_position: String,
    #[serde(default)]
    pub strap_line: String,
    #[serde(default)]
    pub revisions: Vec<Revision>,
    pub time: TimeStamps,

    // Pricing fields — use DbValue for SurrealDB v3 binary protocol compatibility.
    // serde_json::Value CANNOT handle native SurrealDB types from binary protocol.
    // DbValue handles binary deserialization natively via SurrealValue trait.
    // Custom serde via opt_dbvalue_json converts to/from plain JSON for Tauri IPC.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_dbvalue_json"
    )]
    pub pricing: Option<DbValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_contract_items: Option<Vec<PostContractItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reimbursable_costs: Option<Vec<ReimbursableCost>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_dbvalue_json"
    )]
    pub payment_schedule: Option<DbValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing_revisions: Option<Vec<PricingRevision>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_revision_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_release_number: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_dbvalue_json"
    )]
    pub import_source: Option<DbValue>,
    /// Issue date the proposal was sent to the client (ISO date, YYYY-MM-DD).
    /// Schemaless on the `fee` table, so no migration is needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// Record key of the `contacts` row the proposal was sent to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_to: Option<String>,
    /// Last day the proposal can be accepted (ISO date, YYYY-MM-DD). Internal
    /// status/expiry tracking only: never auto-filled and never rendered into
    /// a client document from a default (the approved Proposal Validity clause
    /// is 60 days; the settings default is a separate, owner-gated value).
    /// Schemaless on the `fee` table, so no migration is needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<String>,
    /// Date the client signed the accepted proposal (ISO date, YYYY-MM-DD).
    /// Set by `POST /fees/{id}/accept`. Schemaless on the `fee` table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_date: Option<String>,
    /// Project-folder-relative path of the stored signed copy (PDF).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_file_path: Option<String>,
    /// Stage lock. `None` = never set: the fee is locked iff its status is
    /// `Sent` or `Accepted` (see [`stage_lock_active`]). `Some(false)` is an
    /// explicit unlock (logged to `activity_log`); the lock re-engages when the
    /// status next moves into Sent/Accepted. Schemaless on the `fee` table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_locked: Option<bool>,
    /// Days this proposal stays valid. `None` on proposals created before the
    /// field existed: they keep the template's own wording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validity_days: Option<i64>,
    /// Days within which this proposal asks for payment. `None` as above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payment_days: Option<i64>,
}

/// Starting values of a new fee proposal (owner, 23 December: "60 and 14").
/// They are also the numbers written in the locked proposal template.
pub const DEFAULT_VALIDITY_DAYS: i64 = 60;
pub const DEFAULT_PAYMENT_DAYS: i64 = 14;
/// Accepted range for both values.
pub const PROPOSAL_DAYS_RANGE: std::ops::RangeInclusive<i64> = 1..=365;

/// Error text when a validity or payment period is out of range.
pub fn check_proposal_days(
    validity_days: Option<i64>,
    payment_days: Option<i64>,
) -> Result<(), String> {
    for (label, value) in [("Validity", validity_days), ("Payment", payment_days)] {
        if value.is_some_and(|d| !PROPOSAL_DAYS_RANGE.contains(&d)) {
            return Err(format!(
                "{label} days must be a whole number from {} to {}",
                PROPOSAL_DAYS_RANGE.start(),
                PROPOSAL_DAYS_RANGE.end()
            ));
        }
    }
    Ok(())
}

fn default_validity_days() -> Option<i64> {
    Some(DEFAULT_VALIDITY_DAYS)
}

fn default_payment_days() -> Option<i64> {
    Some(DEFAULT_PAYMENT_DAYS)
}

/// Statuses that lock a fee's stages/pricing once reached (issued or accepted).
pub const STAGE_LOCK_STATUSES: &[&str] = &["Sent", "Accepted"];

/// Error text shared by every write path that rejects an edit to a locked fee.
pub const STAGE_LOCK_MESSAGE: &str = "Fee stages are locked after issue or acceptance: create a new revision, or unlock the stage lock explicitly";

/// Whether a fee with this status and stored `stage_locked` flag is locked.
pub fn stage_lock_active(status: &str, stage_locked: Option<bool>) -> bool {
    stage_locked.unwrap_or_else(|| STAGE_LOCK_STATUSES.contains(&status))
}

/// True when a status change from `previous` to `new` (re)engages the lock:
/// the fee moves into Sent/Accepted from some other status.
pub fn stage_lock_engages(previous: &str, new: &str) -> bool {
    previous != new && STAGE_LOCK_STATUSES.contains(&new)
}

/// Fields a PUT may change on a locked fee without creating a revision: the
/// status lifecycle (issue, negotiate, accept, lose) and its bookkeeping. Every
/// other field (pricing, stages, costs, header text, links) is locked.
pub const STAGE_LOCK_LIFECYCLE_FIELDS: &[&str] = &[
    "status",
    "sent_at",
    "sent_to",
    "valid_until",
    "signed_date",
    "signed_file_path",
    "internal_note",
];

/// True when `body` is exactly `stored` followed by ONE new entry numbered
/// `max(stored) + 1` (1 for a fee with no revisions). The caller-supplied list
/// is never proof of a revision by itself: padding, jumping ahead (`99`),
/// replacing, reordering or dropping entries all fail.
pub fn is_exact_next_revision(stored: &[i64], body: &[i64]) -> bool {
    let next = stored.iter().copied().max().unwrap_or(0) + 1;
    body.len() == stored.len() + 1 && body[..stored.len()] == *stored && body[stored.len()] == next
}

/// Revision numbers of a revisions list, in order.
pub fn revision_numbers(revisions: &[Revision]) -> Vec<i64> {
    revisions.iter().map(|r| r.revision_number).collect()
}

/// Whether an edit to a fee may proceed.
///
/// Unlocked fees always may. On a locked fee an edit is allowed when it only
/// touches lifecycle fields (`touches_locked_fields == false`), or when it
/// creates the next revision: the body's `revisions[]` is the stored list plus
/// exactly one entry numbered `max(stored) + 1` ([`is_exact_next_revision`]).
/// Bumping `current_revision_number` alone, or sending a longer / higher list
/// that is not exactly the next entry, is not a revision.
pub fn stage_lock_allows_edit(
    locked: bool,
    touches_locked_fields: bool,
    stored_revisions: &[i64],
    body_revisions: Option<&[i64]>,
) -> bool {
    if !locked || !touches_locked_fields {
        return true;
    }
    body_revisions.is_some_and(|b| is_exact_next_revision(stored_revisions, b))
}

/// Error text when a revision edit's `current_revision_number` disagrees with
/// the revision the server is about to create.
pub const REVISION_COUNTER_MISMATCH_MESSAGE: &str =
    "current_revision_number must equal the new revision number";

/// Longest author email/name kept on a revision entry built by the server.
pub const REVISION_AUTHOR_MAX_CHARS: usize = 200;
/// Longest note kept on a revision entry built by the server.
pub const REVISION_NOTES_MAX_CHARS: usize = 2000;

/// Keep newlines and tabs (notes are multi-line), drop other control characters.
fn cap_chars(text: &str, max: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .take(max)
        .collect()
}

/// Marker THROWn by [`seen_state_guard_statement`] when the stored fee no longer
/// matches the state the stage-lock check was made against.
pub const FEE_CHANGED_MARKER: &str = "efees:fee_changed";

/// What the lock check saw on the stored fee: status, stored lock flag
/// (`true` / `false` / `"unset"`), and the revision count and highest number.
/// Shared by the API and the desktop so both abort the same way when another
/// writer got in between the check and the write.
#[derive(Debug, Clone, PartialEq)]
pub struct SeenFeeState {
    pub status: String,
    pub lock: serde_json::Value,
    pub revision_count: i64,
    pub revision_max: i64,
    /// `time.updated_at` of the row as read. Every write stamps it, so a
    /// payment schedule, price or amount changed in between is caught even
    /// though it is not part of the lock state.
    pub updated_at: String,
    /// The payment schedule as read, for writes that rewrite it (a locked
    /// fee's payment status save). Compared in the transaction by
    /// [`seen_schedule_guard_statement`], so a changed amount or another
    /// person's recorded payment is caught even by a writer that did not
    /// stamp `updated_at`, or one that unlocked, changed and re-locked.
    pub schedule: Option<serde_json::Value>,
}

impl SeenFeeState {
    pub fn of(stored: &Fee) -> Self {
        Self {
            status: stored.status.clone(),
            lock: stored
                .stage_locked
                .map_or_else(|| serde_json::json!("unset"), serde_json::Value::Bool),
            revision_count: stored.revisions.len() as i64,
            revision_max: max_revision_number(&stored.revisions),
            updated_at: stored.time.updated_at.to_string(),
            schedule: None,
        }
    }

    /// This state plus the stored payment schedule (see `schedule`).
    pub fn with_schedule_of(mut self, stored: &Fee) -> Self {
        self.schedule = Some(
            stored
                .payment_schedule
                .as_ref()
                .map_or(serde_json::Value::Null, super::common::dbvalue_to_json),
        );
        self
    }

    /// The `(name, value)` bindings [`seen_state_guard_statement`] reads.
    pub fn bindings(&self) -> Vec<(&'static str, serde_json::Value)> {
        let mut out = vec![
            ("seen_status", serde_json::json!(self.status)),
            ("seen_rev_count", serde_json::json!(self.revision_count)),
            ("seen_rev_max", serde_json::json!(self.revision_max)),
            ("seen_lock", self.lock.clone()),
            ("seen_updated_at", serde_json::json!(self.updated_at)),
        ];
        if let Some(schedule) = &self.schedule {
            out.push(("seen_schedule", schedule.clone()));
        }
        out
    }
}

/// In-transaction compare: THROWs [`FEE_CHANGED_MARKER`] unless `fee:{key}`
/// still matches the [`SeenFeeState`] bindings. Run it first inside the
/// BEGIN/COMMIT of every write that depends on a lock decision made on an
/// earlier read. `key` must already be validated.
pub fn seen_state_guard_statement(key: &str) -> String {
    format!(
        "IF array::len(SELECT VALUE id FROM fee:{key} WHERE status = $seen_status AND array::len(revisions ?? []) = $seen_rev_count AND (array::max(revisions.revision_number ?? []) ?? 0) = $seen_rev_max AND (stage_locked ?? 'unset') = $seen_lock AND time.updated_at = <datetime> $seen_updated_at) = 0 {{ THROW '{FEE_CHANGED_MARKER}'; }};"
    )
}

/// In-transaction compare of the payment schedule against the
/// `seen_schedule` binding (see [`SeenFeeState::schedule`]). Run it after
/// [`seen_state_guard_statement`] in a write that rewrites the schedule from a
/// copy read earlier. `key` must already be validated.
pub fn seen_schedule_guard_statement(key: &str) -> String {
    format!(
        "IF array::len(SELECT VALUE id FROM fee:{key} WHERE payment_schedule = $seen_schedule) = 0 {{ THROW '{FEE_CHANGED_MARKER}'; }};"
    )
}

/// A locked-fee edit that was accepted because it creates the next revision.
/// The history here is built by the server side of the write path (API or
/// desktop), never taken from the caller's `revisions[]`.
#[derive(Debug, Clone, PartialEq)]
pub struct LockedRevisionEdit {
    /// Number of the revision this edit creates (`stored max + 1`).
    pub new_number: i64,
    /// Highest stored revision number before the edit.
    pub old_max: i64,
    /// The stored history verbatim plus one new entry stamped by the server.
    pub revisions: Vec<Revision>,
}

/// The `activity_log` row for an accepted locked-fee revision edit. Written
/// with [`LOCKED_REVISION_EDIT_LOG_STATEMENT`] in the same query as the edit.
#[derive(Debug, Clone, PartialEq)]
pub struct RevisionEditLog {
    pub fee_number: String,
    pub description: String,
    pub old_value: String,
    pub new_value: String,
}

impl LockedRevisionEdit {
    /// The audit row for this edit. `fields` = the locked fields it changed.
    pub fn log(&self, fee_number: &str, fields: &[String]) -> RevisionEditLog {
        RevisionEditLog {
            fee_number: fee_number.to_string(),
            description: locked_revision_edit_description(fee_number, self.new_number, fields),
            old_value: format!("revision {}", self.old_max),
            new_value: format!("revision {}", self.new_number),
        }
    }
}

/// The ONE rule for editing a fee through the stage lock, shared by the HTTP
/// API and the desktop app so they cannot drift.
///
/// * Not locked, or only lifecycle fields touched: `Ok(None)` (nothing to
///   rebuild, nothing to log).
/// * Locked with locked fields touched: accepted only when the body's revision
///   numbers are the stored numbers plus exactly one entry `max + 1`
///   ([`is_exact_next_revision`]) and `body_counter` (when sent) equals it.
///   The caller must also leave the stored prefix unaltered
///   (`prefix_unaltered`; the caller compares the entries it was sent against
///   the stored ones): an edit that rewrites an old entry while appending is
///   refused, not silently repaired. The result carries the stored history
///   plus a NEW entry built here (`Revision::new`, server timestamp); the
///   caller's date is discarded. `author` = (email, name, notes) taken from the
///   caller's last entry, the only caller-supplied text kept, and capped
///   ([`REVISION_AUTHOR_MAX_CHARS`], [`REVISION_NOTES_MAX_CHARS`]).
/// * Anything else: `Err` with the user-facing message.
pub fn plan_locked_revision_edit(
    locked: bool,
    touches_locked_fields: bool,
    stored: &[Revision],
    body_numbers: Option<&[i64]>,
    body_counter: Option<i64>,
    prefix_unaltered: bool,
    author: (&str, &str, &str),
) -> Result<Option<LockedRevisionEdit>, &'static str> {
    let stored_numbers = revision_numbers(stored);
    if !stage_lock_allows_edit(locked, touches_locked_fields, &stored_numbers, body_numbers) {
        return Err(STAGE_LOCK_MESSAGE);
    }
    if !(locked && touches_locked_fields) {
        return Ok(None);
    }
    if !prefix_unaltered {
        return Err(STAGE_LOCK_MESSAGE);
    }
    let old_max = stored_numbers.iter().copied().max().unwrap_or(0);
    let new_number = old_max + 1;
    if body_counter.is_some_and(|c| c != new_number) {
        return Err(REVISION_COUNTER_MISMATCH_MESSAGE);
    }
    let mut revisions = stored.to_vec();
    revisions.push(Revision::new(
        new_number,
        cap_chars(author.0, REVISION_AUTHOR_MAX_CHARS),
        cap_chars(author.1, REVISION_AUTHOR_MAX_CHARS),
        cap_chars(author.2, REVISION_NOTES_MAX_CHARS),
    ));
    Ok(Some(LockedRevisionEdit {
        new_number,
        old_max,
        revisions,
    }))
}

/// One shared case for the "forged / altered prefix" tests that both write
/// paths run (see `LOCKED_REVISION_CASES`).
pub struct LockedRevisionCase {
    pub name: &'static str,
    pub stored: &'static [i64],
    pub body: &'static [i64],
    pub accepted: bool,
}

/// Cases every write path must treat identically on a locked fee that touches
/// locked fields. The API and the desktop tests both iterate this table.
pub const LOCKED_REVISION_CASES: &[LockedRevisionCase] = &[
    LockedRevisionCase {
        name: "exact next",
        stored: &[1, 2],
        body: &[1, 2, 3],
        accepted: true,
    },
    LockedRevisionCase {
        name: "gap in stored numbers",
        stored: &[1, 3],
        body: &[1, 3, 4],
        accepted: true,
    },
    LockedRevisionCase {
        name: "first revision",
        stored: &[],
        body: &[1],
        accepted: true,
    },
    LockedRevisionCase {
        name: "jump ahead",
        stored: &[1],
        body: &[1, 99],
        accepted: false,
    },
    LockedRevisionCase {
        name: "two new entries",
        stored: &[1],
        body: &[1, 2, 3],
        accepted: false,
    },
    LockedRevisionCase {
        name: "padded duplicate",
        stored: &[1],
        body: &[1, 1],
        accepted: false,
    },
    LockedRevisionCase {
        name: "nothing new",
        stored: &[1],
        body: &[1],
        accepted: false,
    },
    LockedRevisionCase {
        name: "history replaced",
        stored: &[1, 2],
        body: &[5, 3],
        accepted: false,
    },
    LockedRevisionCase {
        name: "altered prefix",
        stored: &[1, 2],
        body: &[1, 9, 3],
        accepted: false,
    },
    LockedRevisionCase {
        name: "reordered prefix",
        stored: &[1, 2],
        body: &[2, 1, 3],
        accepted: false,
    },
    LockedRevisionCase {
        name: "shrunk",
        stored: &[1, 2],
        body: &[],
        accepted: false,
    },
    LockedRevisionCase {
        name: "first revision wrong number",
        stored: &[],
        body: &[7],
        accepted: false,
    },
    LockedRevisionCase {
        name: "missing number sentinel",
        stored: &[1],
        body: &[1, i64::MIN],
        accepted: false,
    },
];

/// True when a fee created with this status starts locked (issued/accepted).
pub fn stage_lock_on_create(status: &str) -> bool {
    STAGE_LOCK_STATUSES.contains(&status)
}

/// SurrealQL that writes the lock EXPLICITLY on a legacy fee (no
/// `stage_locked` stored) that is currently Sent/Accepted. Run it BEFORE any
/// statement that changes the status: once the status moves away, a `None`
/// flag no longer reads as locked, so a legacy issued fee would silently
/// unlock. A fee with an explicit flag (including a logged unlock,
/// `Some(false)`) is left alone. `key` must already be validated.
pub fn lock_legacy_issued_statement(key: &str) -> String {
    format!(
        "UPDATE fee:{key} SET stage_locked = true WHERE (stage_locked = NONE OR stage_locked = NULL) AND status INSIDE {} RETURN NONE;",
        stage_lock_status_list()
    )
}

/// Same rule as [`lock_legacy_issued_statement`] for a batch status change
/// (`$ids` = record keys).
pub fn lock_legacy_issued_batch_statement() -> String {
    format!(
        "UPDATE fee SET stage_locked = true WHERE meta::id(id) IN $ids AND (stage_locked = NONE OR stage_locked = NULL) AND status INSIDE {} RETURN NONE;",
        stage_lock_status_list()
    )
}

fn stage_lock_status_list() -> String {
    let items: Vec<String> = STAGE_LOCK_STATUSES
        .iter()
        .map(|s| format!("'{s}'"))
        .collect();
    format!("[{}]", items.join(", "))
}

/// The activity_log row written when a locked fee is edited through a new
/// revision (the one way past the lock besides the logged unlock). Binds:
/// `$entity_id`, `$entity_name`, `$description`, `$old_value`, `$new_value`,
/// `$user`.
pub const LOCKED_REVISION_EDIT_LOG_STATEMENT: &str = "CREATE activity_log SET entity_type = 'fee', entity_id = $entity_id, entity_name = $entity_name, action = 'update', description = $description, old_value = $old_value, new_value = $new_value, user = $user;";

/// `activity_log.description` for a revision-based edit of a locked fee.
pub fn locked_revision_edit_description(
    fee_number: &str,
    new_revision: i64,
    fields: &[String],
) -> String {
    format!(
        "Locked fee {} edited through revision {} (fields: {})",
        fee_number,
        new_revision,
        fields.join(", ")
    )
}

/// Highest `revision_number` in a revisions list (0 when empty).
pub fn max_revision_number(revisions: &[Revision]) -> i64 {
    revisions
        .iter()
        .map(|r| r.revision_number)
        .max()
        .unwrap_or(0)
}

/// Why an unlock request is refused, or `Ok` when it may proceed.
pub fn stage_unlock_check(locked: bool, reason: &str) -> Result<(), &'static str> {
    if reason.trim().is_empty() {
        return Err("A reason is required to unlock");
    }
    if !locked {
        return Err("Fee stages are not locked");
    }
    Ok(())
}

/// The one transaction both the HTTP API and the desktop app run to unlock a
/// fee: clear the lock and append the `activity_log` row together, so an
/// unlock is never unlogged. Binds: `$entity_id`, `$entity_name`,
/// `$description`, `$user`. `key` must already be validated.
pub fn stage_unlock_transaction(key: &str) -> String {
    format!(
        "BEGIN TRANSACTION; \
         UPDATE fee:{key} SET stage_locked = false, time.updated_at = time::now() RETURN NONE; \
         CREATE activity_log SET entity_type = 'fee', entity_id = $entity_id, \
           entity_name = $entity_name, action = 'update', description = $description, \
           old_value = 'locked', new_value = 'unlocked', user = $user; \
         COMMIT TRANSACTION;"
    )
}

/// `activity_log.description` for an unlock.
pub fn stage_unlock_description(fee_number: &str, reason: &str) -> String {
    format!("Stage lock released on {}: {}", fee_number, reason.trim())
}

impl Fee {
    /// Whether this fee's stage lock is active.
    pub fn is_stage_locked(&self) -> bool {
        stage_lock_active(&self.status, self.stage_locked)
    }

    /// True when the proposal is still open (Sent or Negotiation) and
    /// `valid_until` is before `today`. The valid_until day itself is still
    /// valid. A missing or unparseable date, or any other status, is never
    /// expired.
    pub fn is_expired(&self, today: chrono::NaiveDate) -> bool {
        is_expired(&self.status, self.valid_until.as_deref(), today)
    }

    /// Convert the native DbValue pricing back to a typed PricingBreakdown.
    /// DbValue → plain JSON (via dbvalue_to_json) → PricingBreakdown (via serde),
    /// which handles int→float coercion automatically.
    pub fn pricing_typed(&self) -> Option<PricingBreakdown> {
        self.pricing.as_ref().and_then(|v| {
            let json = dbvalue_to_json(v);
            serde_json::from_value(json).ok()
        })
    }

    /// Replace the stages in the pricing breakdown, preserving all other pricing data.
    /// If pricing is None, creates a default PricingBreakdown with the given stages.
    pub fn set_pricing_stages(&mut self, stages: Vec<Stage>) {
        let mut breakdown = self.pricing_typed().unwrap_or_default();
        breakdown.stages = stages;
        if let Ok(json) = serde_json::to_value(&breakdown) {
            self.pricing = Some(json_to_dbvalue(&json));
        }
    }
}

/// Fee creation struct.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct FeeCreate {
    pub name: String,
    pub number: String,
    pub rev: i64,
    pub status: String,
    pub issue_date: String,
    pub activity: String,
    pub package: String,
    pub project_id: String,
    pub company_id: String,
    pub contact_id: String,
    pub staff_name: String,
    pub staff_email: String,
    pub staff_phone: String,
    pub staff_position: String,
    pub strap_line: String,
    #[serde(default)]
    pub revisions: Vec<Revision>,

    // Pricing fields (optional)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing: Option<PricingBreakdown>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_contract_items: Option<Vec<PostContractItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reimbursable_costs: Option<Vec<ReimbursableCost>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payment_schedule: Option<PaymentSchedule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing_revisions: Option<Vec<PricingRevision>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_revision_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_release_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_source: Option<serde_json::Value>,
    #[serde(
        default = "default_validity_days",
        skip_serializing_if = "Option::is_none"
    )]
    pub validity_days: Option<i64>,
    #[serde(
        default = "default_payment_days",
        skip_serializing_if = "Option::is_none"
    )]
    pub payment_days: Option<i64>,
}

/// Fee update struct.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
pub struct FeeUpdate {
    pub name: String,
    pub number: String,
    pub rev: i64,
    pub status: String,
    #[serde(default)]
    pub issue_date: String,
    pub activity: Option<String>,
    pub package: Option<String>,
    pub project_id: String,
    pub company_id: String,
    pub contact_id: String,
    pub staff_name: Option<String>,
    pub staff_email: Option<String>,
    pub staff_phone: Option<String>,
    pub staff_position: Option<String>,
    pub strap_line: Option<String>,
    #[serde(default)]
    pub revisions: Vec<Revision>,

    // Pricing fields (optional)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing: Option<PricingBreakdown>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_contract_items: Option<Vec<PostContractItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reimbursable_costs: Option<Vec<ReimbursableCost>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payment_schedule: Option<PaymentSchedule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pricing_revisions: Option<Vec<PricingRevision>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_revision_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_release_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validity_days: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payment_days: Option<i64>,
}

/// SurrealQL statement that stamps `sent_at` on the transition INTO Sent.
///
/// Binds `$sent_today` (ISO date). It MUST run before the statement that
/// writes the new status: it fires only while the stored status is still not
/// `Sent`, so an edit of an already-Sent fee (legacy rows with no `sent_at`
/// included) never fabricates a date. It also only fills an empty `sent_at`,
/// so a date entered by hand, or kept from an earlier Sent, survives. `key`
/// must already be a validated record key. Shared by the HTTP API and the
/// desktop app so both stamp identically.
pub fn stamp_sent_at_statement(key: &str) -> String {
    format!(
        "UPDATE fee:{key} SET sent_at = $sent_today WHERE status != 'Sent' AND (sent_at = NONE OR sent_at = NULL) RETURN NONE;"
    )
}

/// Business time zone for stamped dates: Dubai, UTC+4, no DST. Fixed so the
/// API container (usually UTC) and the desktop (local time) agree on the day.
pub const SENT_AT_UTC_OFFSET_SECS: i32 = 4 * 3600;

/// The calendar date (`YYYY-MM-DD`) in the business time zone at `now`.
pub fn sent_date_at(now: chrono::DateTime<chrono::Utc>) -> String {
    let tz = chrono::FixedOffset::east_opt(SENT_AT_UTC_OFFSET_SECS).expect("valid offset");
    now.with_timezone(&tz)
        .date_naive()
        .format("%Y-%m-%d")
        .to_string()
}

/// Today's date in the business time zone (the value bound to `$sent_today`).
pub fn sent_today() -> String {
    sent_date_at(chrono::Utc::now())
}

/// Expiry rule behind [`Fee::is_expired`], usable without a full `Fee`.
pub fn is_expired(status: &str, valid_until: Option<&str>, today: chrono::NaiveDate) -> bool {
    if !matches!(status, "Sent" | "Negotiation") {
        return false;
    }
    valid_until
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .is_some_and(|d| d < today)
}

/// Revision entry for fee proposals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SurrealValue)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Revision {
    pub revision_number: i64,
    pub revision_date: String,
    pub author_email: String,
    pub author_name: String,
    pub notes: String,
    /// Company and contact details as they stood when this revision was issued.
    /// `None` on drafts and on revisions issued before snapshots existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[surreal(default)]
    pub snapshot: Option<PartySnapshot>,
    /// What this revision answers to (e.g. "RFP"), printed in the document-control
    /// table. Entered in the proposal editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[surreal(default)]
    pub reference: Option<String>,
}

/// Company and contact details copied into an issued revision, so later edits
/// to the company or contact records cannot change what was issued.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SurrealValue)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PartySnapshot {
    pub company_name: String,
    pub company_city: String,
    pub company_country: String,
    /// Display address: city and country, comma separated (the company record
    /// holds no street address).
    pub company_address: String,
    pub contact_name: String,
    pub contact_email: String,
}

impl PartySnapshot {
    /// Copy the current company and contact details.
    pub fn capture(company: &super::Company, contact: &super::Contact) -> Self {
        let contact_name = contact.full_name.clone().unwrap_or_else(|| {
            format!(
                "{} {}",
                contact.first_name.clone().unwrap_or_default(),
                contact.last_name.clone().unwrap_or_default()
            )
        });
        let address: Vec<&str> = [company.city.trim(), company.country.trim()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        Self {
            company_name: company.name.clone(),
            company_city: company.city.clone(),
            company_country: company.country.clone(),
            company_address: address.join(", "),
            contact_name,
            contact_email: contact.email.clone().unwrap_or_default(),
        }
    }
}

/// True when a fee write must copy company/contact details into its newest
/// revision: a locked fee is revised (`revised`), or the status moves INTO
/// Sent/Accepted from a status that is not itself issued. Moving Sent to
/// Accepted keeps the details frozen at issue.
pub fn party_snapshot_needed(previous_status: &str, new_status: &str, revised: bool) -> bool {
    revised
        || (stage_lock_engages(previous_status, new_status)
            && !STAGE_LOCK_STATUSES.contains(&previous_status))
}

/// The `revisions[]` JSON to write with `snapshot` set on the newest entry.
/// `body` is the caller's (or server-rebuilt) list; when absent the stored
/// history is used. The write paths (HTTP API and desktop) both call this after
/// [`party_snapshot_needed`], so issue and revise stamp identically. Any
/// snapshot the caller sent on that entry is replaced by the server's.
pub fn revisions_with_party_snapshot(
    stored: &[Revision],
    body: Option<&serde_json::Value>,
    snapshot: &PartySnapshot,
) -> serde_json::Value {
    let mut list = match body.and_then(serde_json::Value::as_array) {
        Some(a) => a.clone(),
        None => serde_json::to_value(stored)
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default(),
    };
    let number = |v: &serde_json::Value| {
        v.get("revision_number")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(i64::MIN)
    };
    let newest = (0..list.len()).max_by_key(|i| number(&list[*i]));
    if let (Some(i), Ok(snap)) = (newest, serde_json::to_value(snapshot)) {
        if let Some(entry) = list[i].as_object_mut() {
            entry.insert("snapshot".into(), snap);
        }
    }
    serde_json::Value::Array(list)
}

impl Fee {
    /// The party details frozen on the newest revision, once the fee is issued
    /// (Sent/Accepted). `None` for drafts and for fees issued before snapshots.
    pub fn issued_snapshot(&self) -> Option<&PartySnapshot> {
        if !STAGE_LOCK_STATUSES.contains(&self.status.as_str()) {
            return None;
        }
        self.revisions
            .iter()
            .max_by_key(|r| r.revision_number)
            .and_then(|r| r.snapshot.as_ref())
    }

    /// Party details for an export: the issued snapshot when there is one,
    /// otherwise the live company and contact.
    pub fn resolve_parties(
        &self,
        company: &super::Company,
        contact: &super::Contact,
    ) -> PartySnapshot {
        self.issued_snapshot()
            .cloned()
            .unwrap_or_else(|| PartySnapshot::capture(company, contact))
    }
}

impl Revision {
    /// Build a revision entry stamped with the current time.
    ///
    /// `fee.rev` is a DB-computed field (`math::max(revisions[*].revision_number)`,
    /// see `docs/development/DATABASE_SCHEMA.md` "fee" table) - every write path
    /// that creates a fee row MUST populate `revisions[]` with at least one entry
    /// matching the `rev` it intends, or the DB recomputes `rev` from an empty
    /// array instead of trusting the submitted value. See
    /// `docs/development/DATABASE_SCHEMA.md` "Revision Management" and
    /// `crates/e-fees-core/src/backfill/p1_index_load.rs`'s header comment for
    /// the collision this caused before every FeeCreate site was fixed to call
    /// this constructor (obs: e-fees revision-audit, 2026-08-28).
    pub fn new(
        revision_number: i64,
        author_email: impl Into<String>,
        author_name: impl Into<String>,
        notes: impl Into<String>,
    ) -> Self {
        Self::at(
            revision_number,
            author_email,
            author_name,
            notes,
            chrono::Utc::now().to_rfc3339(),
        )
    }

    /// Same as `new`, but with an explicit `revision_date` instead of "now".
    /// Used by backfill tooling (`crate::backfill::fee_revisions_seed`) so a
    /// planning pass is deterministic and reproducible across a dry-run and
    /// its later real apply, rather than stamping a fresh timestamp each
    /// time `plan_row_backfill` is called.
    pub fn at(
        revision_number: i64,
        author_email: impl Into<String>,
        author_name: impl Into<String>,
        notes: impl Into<String>,
        revision_date: impl Into<String>,
    ) -> Self {
        Self {
            revision_number,
            revision_date: revision_date.into(),
            author_email: author_email.into(),
            author_name: author_name.into(),
            notes: notes.into(),
            snapshot: None,
            reference: None,
        }
    }
}

// ============================================================================
// PRICING STRUCTURES
// ============================================================================

/// Discipline allocation for fee breakdown.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Discipline {
    pub id: String,
    pub name: String,
    pub percentage: f64,
    pub order: i64,
}

/// Design stage definition.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Stage {
    pub id: String,
    pub name: String,
    pub code: String,
    pub percentage: f64,
    pub order: i64,
    pub is_post_contract: bool,
    /// Optional line: excluded from the quoted total and reported separately.
    #[serde(default)]
    #[surreal(default)]
    pub optional: bool,
    /// Optional internal delivery cost (same currency as the fee). SCHEMALESS,
    /// display only: never feeds any fee total. `None` = unknown (not zero).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub internal_cost: Option<f64>,
}

/// Fee, cost and margin for one stage (display only).
#[derive(Debug, Clone, PartialEq)]
pub struct StageMargin {
    pub stage_id: String,
    pub fee: f64,
    pub cost: Option<f64>,
    pub margin_percent: Option<f64>,
}

fn margin_percent(fee: f64, cost: Option<f64>) -> Option<f64> {
    let cost = cost.filter(|c| c.is_finite())?;
    if fee > 0.0 {
        Some((fee - cost) / fee * 100.0)
    } else {
        None
    }
}

impl PricingBreakdown {
    /// Per design stage (post-contract excluded, matching the UI) fee (sum of cells, override wins), internal cost and margin %.
    /// Reads only; fee totals are never affected by cost.
    pub fn stage_margins(&self) -> Vec<StageMargin> {
        self.stages
            .iter()
            .filter(|s| !s.is_post_contract)
            .map(|s| {
                let fee: f64 = self
                    .cells
                    .iter()
                    .filter(|c| c.stage_id == s.id)
                    .map(|c| c.override_amount.unwrap_or(c.amount))
                    .sum();
                StageMargin {
                    stage_id: s.id.clone(),
                    fee,
                    cost: s.internal_cost,
                    margin_percent: margin_percent(fee, s.internal_cost),
                }
            })
            .collect()
    }

    /// Total fee, cost and margin %. Cost/margin are `None` unless EVERY stage
    /// has a cost (a partial sum would overstate margin).
    pub fn total_margin(&self) -> StageMargin {
        let rows = self.stage_margins();
        let fee: f64 = rows.iter().map(|r| r.fee).sum();
        let cost = if rows.is_empty() || rows.iter().any(|r| r.cost.is_none()) {
            None
        } else {
            Some(rows.iter().filter_map(|r| r.cost).sum())
        };
        StageMargin {
            stage_id: String::new(),
            fee,
            cost,
            margin_percent: margin_percent(fee, cost),
        }
    }
}

/// Pricing configuration.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue, Default)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PricingConfig {
    #[serde(default)]
    pub target_fee: f64,
    #[serde(default)]
    pub buffer_percent: f64,
    #[serde(default)]
    pub quoted_fee: f64,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub vat_percent: f64,
    #[serde(default)]
    pub vat_included: bool,
    #[serde(default)]
    pub mobilisation_percent: f64,
}

/// Discipline x Stage pricing cell.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PricingCell {
    pub discipline_id: String,
    pub stage_id: String,
    pub amount: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub override_amount: Option<f64>,
}

/// Reimbursable cost/expense.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReimbursableCost {
    pub id: String,
    pub description: String,
    pub stage_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discipline_id: Option<String>,
    pub base_cost: f64,
    pub markup_percent: f64,
    pub cost_to_client: f64,
    pub date_incurred: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// Post-contract line item (different structure from design stages).
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PostContractItem {
    pub id: String,
    pub stage_id: String,
    pub description: String,
    pub quantity: f64,
    pub unit: String,
    pub rate: f64,
    pub amount: f64,
    /// Optional line: excluded from the quoted total and reported separately.
    #[serde(default)]
    #[surreal(default)]
    pub optional: bool,
    /// Rate card role this rate was filled from (absent on older items).
    /// Mirrors `role?` on the TypeScript `PostContractItem`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[surreal(default)]
    pub role: Option<String>,
}

/// Payment schedule entry.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PaymentScheduleEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub payment_type: String, // "mobilisation", "milestone", "final"
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage_percentage: Option<f64>,
    pub amount: f64,
    pub percentage_of_total: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_date: Option<String>,
    pub status: String, // "pending", "invoiced", "paid"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invoice_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invoice_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid_date: Option<String>,
}

/// Payment tracking summary.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PaymentSchedule {
    pub entries: Vec<PaymentScheduleEntry>,
    pub total_invoiced: f64,
    pub total_paid: f64,
    pub total_outstanding: f64,
}

/// Complete pricing breakdown.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue, Default)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PricingBreakdown {
    #[serde(default)]
    pub config: PricingConfig,
    #[serde(default)]
    pub disciplines: Vec<Discipline>,
    #[serde(default)]
    pub stages: Vec<Stage>,
    #[serde(default)]
    pub cells: Vec<PricingCell>,
    #[serde(default)]
    pub costs: Vec<ReimbursableCost>,
    #[serde(default)]
    pub design_phase_total: f64,
    #[serde(default)]
    pub post_contract_total: f64,
    #[serde(default)]
    pub costs_total: f64,
    #[serde(default)]
    pub subtotal: f64,
    #[serde(default)]
    pub vat_amount: f64,
    #[serde(default)]
    pub grand_total: f64,
}

/// Quoted vs optional line totals (pre-rounding, pre-tax).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct OptionalSplit {
    /// Design stage cells + post-contract items not flagged optional.
    pub quoted_total: f64,
    /// Same, for lines flagged `optional = true` (shown separately).
    pub optional_total: f64,
}

/// Split line totals into quoted and optional. A cell belongs to its stage;
/// a cell whose stage is unknown counts as quoted.
///
/// Mirrors the rules of the TS `calculatePricingTotals` (src/types/database.ts):
/// an optional stage makes its cells and items optional, and a flagged item is
/// optional. The TS function is the only live totals path. Rust exports (Excel,
/// manifest, InDesign workbook) do NOT use this helper and are out of scope for
/// the data-and-totals step (efp-019); wire it in when exports learn about
/// optional lines. Amounts are unrounded and pre-tax.
pub fn split_optional_totals(
    stages: &[Stage],
    cells: &[PricingCell],
    items: &[PostContractItem],
) -> OptionalSplit {
    let mut out = OptionalSplit::default();
    for c in cells {
        let amt = c.override_amount.unwrap_or(c.amount);
        let opt = stages.iter().any(|s| s.id == c.stage_id && s.optional);
        if opt {
            out.optional_total += amt;
        } else {
            out.quoted_total += amt;
        }
    }
    for i in items {
        let opt = i.optional || stages.iter().any(|s| s.id == i.stage_id && s.optional);
        if opt {
            out.optional_total += i.amount;
        } else {
            out.quoted_total += i.amount;
        }
    }
    out
}

/// Pricing update struct - for updating only pricing-related fields on a fee.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
pub struct PricingUpdate {
    pub pricing: Option<PricingBreakdown>,
    pub post_contract_items: Option<Vec<PostContractItem>>,
    pub reimbursable_costs: Option<Vec<ReimbursableCost>>,
    pub payment_schedule: Option<PaymentSchedule>,
}

/// Pricing revision tracking (append-only).
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PricingRevision {
    pub id: String,
    pub fee_id: String,
    pub revision_number: i64,
    pub created_at: String,
    pub created_by: String,
    pub change_summary: String,
    pub pricing_snapshot: PricingBreakdown,
    pub is_client_release: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_number: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::common::TimeStamps;
    use surrealdb::types::RecordId;
    use surrealdb_types::Datetime;

    fn make_fee() -> Fee {
        Fee {
            id: None,
            name: String::new(),
            number: "25-97191-1".to_string(),
            rev: 0,
            status: "Draft".to_string(),
            issue_date: "202601".to_string(),
            activity: "Test".to_string(),
            package: String::new(),
            project_id: RecordId::new("projects", "test"),
            company_id: RecordId::new("company", "test"),
            contact_id: RecordId::new("contacts", "test"),
            staff_name: String::new(),
            staff_email: String::new(),
            staff_phone: String::new(),
            staff_position: String::new(),
            strap_line: String::new(),
            revisions: vec![],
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
            stage_locked: None,
            validity_days: None,
            payment_days: None,
            sent_to: None,
        }
    }

    #[test]
    fn test_set_pricing_stages_on_empty_pricing() {
        let mut fee = make_fee();
        assert!(fee.pricing.is_none());

        let stages = vec![Stage {
            id: "sd-01".to_string(),
            name: "Schematic Design".to_string(),
            code: "SD".to_string(),
            percentage: 25.0,
            order: 1,
            is_post_contract: false,
            optional: false,
            internal_cost: None,
        }];

        fee.set_pricing_stages(stages);

        let breakdown = fee.pricing_typed().expect("pricing should be set");
        assert_eq!(breakdown.stages.len(), 1);
        assert_eq!(breakdown.stages[0].name, "Schematic Design");
    }

    #[test]
    fn test_set_pricing_stages_preserves_existing_pricing() {
        let mut fee = make_fee();

        let mut breakdown = PricingBreakdown::default();
        breakdown.config.quoted_fee = 50000.0;
        breakdown.stages = vec![Stage {
            id: "sd-01".to_string(),
            name: "Schematic Design".to_string(),
            code: "SD".to_string(),
            percentage: 25.0,
            order: 1,
            is_post_contract: false,
            optional: false,
            internal_cost: None,
        }];
        let json = serde_json::to_value(&breakdown).unwrap();
        fee.pricing = Some(json_to_dbvalue(&json));

        let new_stages = vec![
            Stage {
                id: "sd-01".to_string(),
                name: "Schematic Design".to_string(),
                code: "SD".to_string(),
                percentage: 25.0,
                order: 1,
                is_post_contract: false,
                optional: false,
                internal_cost: None,
            },
            Stage {
                id: "bim-01".to_string(),
                name: "BIM Coordination".to_string(),
                code: "BC".to_string(),
                percentage: 0.0,
                order: 2,
                is_post_contract: false,
                optional: false,
                internal_cost: None,
            },
        ];
        fee.set_pricing_stages(new_stages);

        let result = fee.pricing_typed().unwrap();
        assert_eq!(result.stages.len(), 2);
        assert_eq!(result.config.quoted_fee, 50000.0); // preserved
    }

    #[test]
    fn sent_at_and_sent_to_default_to_none_and_roundtrip() {
        let mut fee = make_fee();
        assert!(fee.sent_at.is_none() && fee.sent_to.is_none());
        // Absent when unset, so existing consumers see no new keys.
        let json = serde_json::to_value(&fee).unwrap();
        assert!(json.get("sent_at").is_none() && json.get("sent_to").is_none());

        fee.sent_at = Some("2026-10-23".to_string());
        fee.sent_to = Some("337uzkskfneokcpuzpjz".to_string());
        let json = serde_json::to_value(&fee).unwrap();
        assert_eq!(json["sent_at"], "2026-10-23");
        assert_eq!(json["sent_to"], "337uzkskfneokcpuzpjz");
        let back: Fee = serde_json::from_value(json).unwrap();
        assert_eq!(back.sent_at.as_deref(), Some("2026-10-23"));
        assert_eq!(back.sent_to.as_deref(), Some("337uzkskfneokcpuzpjz"));
    }

    #[test]
    fn stamp_sent_at_statement_only_fires_on_a_transition_into_sent() {
        let q = stamp_sent_at_statement("26_97193_0");
        assert!(q.starts_with("UPDATE fee:26_97193_0 SET sent_at = $sent_today"));
        assert!(q.contains("WHERE status != 'Sent'"));
        assert!(q.contains("sent_at = NONE OR sent_at = NULL"));
        assert!(chrono::NaiveDate::parse_from_str(&sent_today(), "%Y-%m-%d").is_ok());
    }

    #[test]
    fn sent_date_uses_dubai_time_across_the_midnight_boundary() {
        use chrono::TimeZone;
        let at = |h, m, s| chrono::Utc.with_ymd_and_hms(2026, 11, 16, h, m, s).unwrap();
        // 23:59:59 in Dubai is still the 16th ...
        assert_eq!(sent_date_at(at(19, 59, 59)), "2026-11-16");
        // ... 00:00:00 in Dubai is the 17th, although UTC is still the 16th.
        assert_eq!(sent_date_at(at(20, 0, 0)), "2026-11-17");
        // Early UTC morning is already the same Dubai day.
        assert_eq!(sent_date_at(at(0, 0, 0)), "2026-11-16");
    }

    fn day(s: &str) -> chrono::NaiveDate {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn is_expired_boundary_day_is_still_valid() {
        let mut fee = make_fee();
        fee.status = "Sent".to_string();
        fee.valid_until = Some("2026-11-16".to_string());
        assert!(!fee.is_expired(day("2026-11-15")));
        assert!(!fee.is_expired(day("2026-11-16")), "valid_until day itself");
        assert!(fee.is_expired(day("2026-11-17")));
    }

    #[test]
    fn is_expired_only_for_open_statuses() {
        let past = Some("2026-01-01");
        let today = day("2026-11-16");
        assert!(is_expired("Sent", past, today));
        assert!(is_expired("Negotiation", past, today));
        for s in ["Draft", "Accepted", "Rejected", "No Response", "Superseded"] {
            assert!(!is_expired(s, past, today), "{s}");
        }
    }

    #[test]
    fn is_expired_false_without_a_usable_date() {
        let today = day("2026-11-16");
        assert!(!is_expired("Sent", None, today));
        assert!(!is_expired("Sent", Some(""), today));
        assert!(!is_expired("Sent", Some("not-a-date"), today));
    }

    #[test]
    fn valid_until_defaults_to_none_and_roundtrips() {
        let mut fee = make_fee();
        assert!(fee.valid_until.is_none());
        let json = serde_json::to_value(&fee).unwrap();
        assert!(json.get("valid_until").is_none());
        fee.valid_until = Some("2026-12-31".to_string());
        let json = serde_json::to_value(&fee).unwrap();
        assert_eq!(json["valid_until"], "2026-12-31");
        let back: Fee = serde_json::from_value(json).unwrap();
        assert_eq!(back.valid_until.as_deref(), Some("2026-12-31"));
    }

    fn opt_stage(id: &str, optional: bool) -> Stage {
        Stage {
            id: id.into(),
            name: id.into(),
            code: id.into(),
            percentage: 0.0,
            order: 1,
            is_post_contract: false,
            optional,
            internal_cost: None,
        }
    }

    fn opt_item(id: &str, amount: f64, optional: bool) -> PostContractItem {
        PostContractItem {
            id: id.into(),
            stage_id: "pc".into(),
            description: id.into(),
            quantity: 1.0,
            unit: "lump sum".into(),
            rate: amount,
            amount,
            optional,
            role: None,
        }
    }

    #[test]
    fn post_contract_item_role_round_trips() {
        let with_role = serde_json::json!({
            "id": "i1", "stage_id": "s1", "description": "Site Visit",
            "quantity": 2.0, "unit": "visit", "rate": 500.0, "amount": 1000.0,
            "optional": false, "role": "Senior Lighting Designer"
        });
        let item: PostContractItem = serde_json::from_value(with_role.clone()).unwrap();
        assert_eq!(item.role.as_deref(), Some("Senior Lighting Designer"));
        assert_eq!(serde_json::to_value(&item).unwrap(), with_role);

        let without_role = serde_json::json!({
            "id": "i2", "stage_id": "s1", "description": "Site Visit",
            "quantity": 1.0, "unit": "visit", "rate": 500.0, "amount": 500.0
        });
        let item: PostContractItem = serde_json::from_value(without_role).unwrap();
        assert_eq!(item.role, None);
        let out = serde_json::to_value(&item).unwrap();
        assert!(out.get("role").is_none(), "absent role must not serialise");
    }

    #[test]
    fn optional_lines_excluded_from_quoted_total() {
        let stages = vec![opt_stage("sd", false), opt_stage("dd", true)];
        let cell = |st: &str, a: f64| PricingCell {
            discipline_id: "d".into(),
            stage_id: st.into(),
            amount: a,
            override_amount: None,
        };
        let cells = vec![cell("sd", 1000.0), cell("dd", 400.0)];
        let items = vec![opt_item("a", 200.0, false), opt_item("b", 50.0, true)];
        let r = split_optional_totals(&stages, &cells, &items);
        assert_eq!(r.quoted_total, 1200.0);
        assert_eq!(r.optional_total, 450.0);
    }

    #[test]
    fn optional_flag_defaults_false_when_absent() {
        let st: Stage = serde_json::from_value(serde_json::json!({
            "id": "a", "name": "A", "code": "A", "percentage": 1.0,
            "order": 1, "is_post_contract": false
        }))
        .unwrap();
        assert!(!st.optional);
        let it: PostContractItem = serde_json::from_value(serde_json::json!({
            "id": "a", "stage_id": "s", "description": "d", "quantity": 1.0,
            "unit": "u", "rate": 1.0, "amount": 1.0
        }))
        .unwrap();
        assert!(!it.optional);
    }

    fn margin_pricing(costs: [Option<f64>; 2]) -> PricingBreakdown {
        let mk = |id: &str, c: Option<f64>| Stage {
            id: id.into(),
            name: id.into(),
            code: id.into(),
            percentage: 50.0,
            order: 1,
            is_post_contract: false,
            optional: false,
            internal_cost: c,
        };
        let cell = |s: &str, amount: f64, o: Option<f64>| PricingCell {
            discipline_id: "d".into(),
            stage_id: s.into(),
            amount,
            override_amount: o,
        };
        PricingBreakdown {
            stages: vec![mk("a", costs[0]), mk("b", costs[1])],
            cells: vec![cell("a", 600.0, None), cell("b", 300.0, Some(400.0))],
            ..Default::default()
        }
    }

    #[test]
    fn stage_margin_computes_per_stage_and_total() {
        let p = margin_pricing([Some(300.0), Some(200.0)]);
        let rows = p.stage_margins();
        assert_eq!(rows[0].fee, 600.0);
        assert_eq!(rows[0].margin_percent, Some(50.0));
        assert_eq!(rows[1].fee, 400.0); // override wins
        assert_eq!(rows[1].margin_percent, Some(50.0));
        let t = p.total_margin();
        assert_eq!(
            (t.fee, t.cost, t.margin_percent),
            (1000.0, Some(500.0), Some(50.0))
        );
    }

    #[test]
    fn stage_margin_blank_cost_is_unknown_and_fee_unchanged() {
        let blank = margin_pricing([None, None]);
        let costed = margin_pricing([Some(1.0), Some(2.0)]);
        let rows = blank.stage_margins();
        assert!(rows
            .iter()
            .all(|r| r.cost.is_none() && r.margin_percent.is_none()));
        let t = blank.total_margin();
        assert_eq!((t.cost, t.margin_percent), (None, None));
        assert_eq!(t.fee, 1000.0);
        assert_eq!(t.fee, costed.total_margin().fee);
        // Cost is display only: pricing totals and cells are identical either way.
        assert_eq!(blank.cells.len(), costed.cells.len());
        assert_eq!(blank.subtotal, costed.subtotal);
        assert_eq!(blank.grand_total, costed.grand_total);
        assert_eq!(blank.design_phase_total, costed.design_phase_total);
    }

    #[test]
    fn stage_margin_excludes_post_contract_stages() {
        let mut p = margin_pricing([Some(300.0), Some(200.0)]);
        p.stages[1].is_post_contract = true;
        assert_eq!(p.stage_margins().len(), 1);
        assert_eq!(p.total_margin().fee, 600.0);
    }

    #[test]
    fn stage_margin_partial_cost_gives_no_total() {
        let p = margin_pricing([Some(100.0), None]);
        let pct = p.stage_margins()[0].margin_percent.unwrap();
        assert!((pct - 500.0 / 6.0).abs() < 1e-9);
        assert_eq!(p.total_margin().cost, None);
    }

    #[test]
    fn stage_margin_zero_cost_is_real_and_zero_fee_has_no_percent() {
        let p = margin_pricing([Some(0.0), Some(0.0)]);
        assert_eq!(p.total_margin().margin_percent, Some(100.0));
        assert_eq!(margin_percent(0.0, Some(5.0)), None);
    }

    #[test]
    fn stage_margin_serde_omits_blank_cost_and_defaults_missing() {
        let p = margin_pricing([None, Some(5.0)]);
        let v = serde_json::to_value(&p.stages).unwrap();
        assert!(v[0].get("internal_cost").is_none());
        assert_eq!(v[1]["internal_cost"], 5.0);
        let s: Stage = serde_json::from_value(serde_json::json!({
            "id":"x","name":"x","code":"x","percentage":1.0,"order":1,"is_post_contract":false
        }))
        .unwrap();
        assert_eq!(s.internal_cost, None);
    }

    #[test]
    fn stage_lock_defaults_to_issued_or_accepted_status() {
        assert!(stage_lock_active("Sent", None));
        assert!(stage_lock_active("Accepted", None));
        for open in ["Draft", "Negotiation", "Lost"] {
            assert!(!stage_lock_active(open, None), "{open}");
        }
        let mut f = make_fee();
        f.status = "Sent".into();
        assert!(f.is_stage_locked());
    }

    #[test]
    fn stage_lock_explicit_flag_wins_over_status() {
        assert!(!stage_lock_active("Sent", Some(false)));
        assert!(stage_lock_active("Draft", Some(true)));
    }

    #[test]
    fn stage_lock_engages_only_on_a_move_into_sent_or_accepted() {
        assert!(stage_lock_engages("Draft", "Sent"));
        assert!(stage_lock_engages("Sent", "Accepted"));
        assert!(!stage_lock_engages("Sent", "Sent"));
        assert!(!stage_lock_engages("Sent", "Negotiation"));
    }

    #[test]
    fn stage_lock_rejects_edits_unless_the_exact_next_revision_is_created() {
        // Unlocked: anything goes.
        assert!(stage_lock_allows_edit(false, true, &[1], None));
        // Locked, plain pricing edit: rejected.
        assert!(!stage_lock_allows_edit(true, true, &[1], None));
        // Same list re-sent: still an edit.
        assert!(!stage_lock_allows_edit(true, true, &[1], Some(&[1])));
        // Longer list but no higher revision number: not a revision.
        assert!(!stage_lock_allows_edit(true, true, &[1], Some(&[1, 1])));
        // A genuine next revision entry is allowed.
        assert!(stage_lock_allows_edit(true, true, &[1], Some(&[1, 2])));
        // Forged lists: jump ahead, two entries, replaced history, reordered, shrunk.
        assert!(!stage_lock_allows_edit(true, true, &[1], Some(&[1, 99])));
        assert!(!stage_lock_allows_edit(true, true, &[1], Some(&[1, 2, 3])));
        assert!(!stage_lock_allows_edit(true, true, &[1, 2], Some(&[5, 3])));
        assert!(!stage_lock_allows_edit(
            true,
            true,
            &[1, 2],
            Some(&[2, 1, 3])
        ));
        assert!(!stage_lock_allows_edit(true, true, &[1, 2], Some(&[])));
        // A fee with no revisions: the first must be number 1.
        assert!(stage_lock_allows_edit(true, true, &[], Some(&[1])));
        assert!(!stage_lock_allows_edit(true, true, &[], Some(&[7])));
    }

    fn stored_revisions(numbers: &[i64]) -> Vec<Revision> {
        numbers
            .iter()
            .map(|n| {
                Revision::at(
                    *n,
                    "a@b.c",
                    "A",
                    format!("stored {n}"),
                    "2026-01-01T00:00:00Z",
                )
            })
            .collect()
    }

    #[test]
    fn plan_locked_revision_edit_follows_the_shared_case_table() {
        for case in LOCKED_REVISION_CASES {
            let stored = stored_revisions(case.stored);
            let planned = plan_locked_revision_edit(
                true,
                true,
                &stored,
                Some(case.body),
                None,
                true,
                ("e", "n", "t"),
            );
            assert_eq!(planned.is_ok(), case.accepted, "{}", case.name);
            if let Ok(Some(edit)) = planned {
                // Stored history is kept verbatim, then one server-built entry.
                assert_eq!(
                    &edit.revisions[..stored.len()],
                    &stored[..],
                    "{}",
                    case.name
                );
                assert_eq!(edit.revisions.len(), stored.len() + 1, "{}", case.name);
                let last = edit.revisions.last().unwrap();
                assert_eq!(last.revision_number, edit.new_number);
                assert_ne!(last.revision_date, "000101", "{}", case.name);
                assert_eq!(last.notes, "t");
            }
        }
    }

    #[test]
    fn plan_locked_revision_edit_skips_unlocked_and_lifecycle_edits() {
        let stored = stored_revisions(&[1]);
        // Unlocked: the body may say anything; nothing is rebuilt or logged.
        assert_eq!(
            plan_locked_revision_edit(false, true, &stored, Some(&[9]), None, true, ("", "", "")),
            Ok(None)
        );
        // Locked but lifecycle-only.
        assert_eq!(
            plan_locked_revision_edit(true, false, &stored, None, None, true, ("", "", "")),
            Ok(None)
        );
    }

    #[test]
    fn plan_locked_revision_edit_refuses_an_altered_prefix_and_caps_author_text() {
        let stored = stored_revisions(&[1, 2]);
        assert_eq!(
            plan_locked_revision_edit(
                true,
                true,
                &stored,
                Some(&[1, 2, 3]),
                None,
                false,
                ("", "", "")
            ),
            Err(STAGE_LOCK_MESSAGE)
        );
        let long = "x".repeat(5000);
        let edit = plan_locked_revision_edit(
            true,
            true,
            &stored,
            Some(&[1, 2, 3]),
            None,
            true,
            (&long, &long, &format!("a\u{7}b{long}")),
        )
        .unwrap()
        .unwrap();
        let last = edit.revisions.last().unwrap();
        assert_eq!(last.author_email.chars().count(), REVISION_AUTHOR_MAX_CHARS);
        assert_eq!(last.author_name.chars().count(), REVISION_AUTHOR_MAX_CHARS);
        assert_eq!(last.notes.chars().count(), REVISION_NOTES_MAX_CHARS);
        assert!(
            last.notes.starts_with("ab"),
            "control characters are dropped"
        );
        let multi = plan_locked_revision_edit(
            true,
            true,
            &stored,
            Some(&[1, 2, 3]),
            None,
            true,
            ("", "", "line one\nline two\tend"),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            multi.revisions.last().unwrap().notes,
            "line one\nline two\tend"
        );
    }

    #[test]
    fn seen_state_guard_reads_the_bindings_the_state_provides() {
        let fee_state = SeenFeeState {
            status: "Sent".into(),
            lock: serde_json::json!("unset"),
            revision_count: 2,
            revision_max: 3,
            updated_at: "2026-01-01T00:00:00Z".into(),
            schedule: None,
        };
        let q = seen_state_guard_statement("k1");
        for (name, _) in fee_state.bindings() {
            assert!(q.contains(&format!("${name}")), "{name}: {q}");
        }
        assert!(
            q.contains(FEE_CHANGED_MARKER) && q.contains("fee:k1"),
            "{q}"
        );
    }

    #[test]
    fn plan_locked_revision_edit_checks_the_counter_and_builds_the_log() {
        let stored = stored_revisions(&[1, 2]);
        assert_eq!(
            plan_locked_revision_edit(
                true,
                true,
                &stored,
                Some(&[1, 2, 3]),
                Some(7),
                true,
                ("", "", "")
            ),
            Err(REVISION_COUNTER_MISMATCH_MESSAGE)
        );
        let edit = plan_locked_revision_edit(
            true,
            true,
            &stored,
            Some(&[1, 2, 3]),
            Some(3),
            true,
            ("", "", ""),
        )
        .unwrap()
        .unwrap();
        let log = edit.log("26-1-FP-01", &["name".into(), "pricing".into()]);
        assert_eq!(log.old_value, "revision 2");
        assert_eq!(log.new_value, "revision 3");
        assert_eq!(
            log.description,
            "Locked fee 26-1-FP-01 edited through revision 3 (fields: name, pricing)"
        );
    }

    #[test]
    fn exact_next_revision_follows_the_stored_maximum_not_the_length() {
        // Gap in the stored numbers: next is max + 1, not len + 1.
        assert!(is_exact_next_revision(&[1, 3], &[1, 3, 4]));
        assert!(!is_exact_next_revision(&[1, 3], &[1, 3, 3]));
        assert!(!is_exact_next_revision(&[1, 3], &[1, 3, 2]));
    }

    #[test]
    fn stage_lock_lifecycle_only_edits_pass_on_a_locked_fee() {
        assert!(stage_lock_allows_edit(true, false, &[1], None));
        assert!(STAGE_LOCK_LIFECYCLE_FIELDS.contains(&"status"));
        assert!(!STAGE_LOCK_LIFECYCLE_FIELDS.contains(&"pricing"));
        assert!(!STAGE_LOCK_LIFECYCLE_FIELDS.contains(&"current_revision_number"));
    }

    #[test]
    fn legacy_issued_fee_gets_an_explicit_lock_before_its_status_moves() {
        let q = lock_legacy_issued_statement("26_97191_1");
        assert!(
            q.starts_with("UPDATE fee:26_97191_1 SET stage_locked = true WHERE"),
            "{q}"
        );
        assert!(q.contains("stage_locked = NONE"), "{q}");
        assert!(q.contains("status INSIDE ['Sent', 'Accepted']"), "{q}");
        // Never touches an explicit flag (an explicit unlock must stay unlocked).
        assert!(!q.contains("stage_locked = false"), "{q}");
        let b = lock_legacy_issued_batch_statement();
        assert!(
            b.contains("meta::id(id) IN $ids") && b.contains("status INSIDE ['Sent', 'Accepted']"),
            "{b}"
        );
    }

    #[test]
    fn fees_created_issued_start_locked() {
        assert!(stage_lock_on_create("Sent"));
        assert!(stage_lock_on_create("Accepted"));
        assert!(!stage_lock_on_create("Draft"));
        assert!(!stage_lock_on_create("Negotiation"));
    }

    #[test]
    fn locked_revision_edit_log_is_a_single_bound_statement() {
        let q = LOCKED_REVISION_EDIT_LOG_STATEMENT;
        for needle in [
            "CREATE activity_log SET",
            "entity_id = $entity_id",
            "description = $description",
            "old_value = $old_value",
            "new_value = $new_value",
            "user = $user",
        ] {
            assert!(q.contains(needle), "{needle}");
        }
        assert_eq!(
            locked_revision_edit_description("26-1-FP-01", 3, &["pricing".into(), "name".into()]),
            "Locked fee 26-1-FP-01 edited through revision 3 (fields: pricing, name)"
        );
    }

    #[test]
    fn stage_lock_max_revision_number_handles_empty_and_gaps() {
        assert_eq!(max_revision_number(&[]), 0);
        let revs = vec![
            Revision::new(1, "a@b.c", "A", "n"),
            Revision::new(3, "a@b.c", "A", "n"),
        ];
        assert_eq!(max_revision_number(&revs), 3);
    }

    #[test]
    fn stage_lock_unlock_requires_reason_and_a_locked_fee() {
        assert!(stage_unlock_check(true, "client revised scope").is_ok());
        assert!(stage_unlock_check(true, "   ").is_err());
        assert_eq!(
            stage_unlock_check(false, "why"),
            Err("Fee stages are not locked")
        );
    }

    #[test]
    fn stage_lock_unlock_transaction_clears_flag_and_logs_atomically() {
        let q = stage_unlock_transaction("26_97191_1");
        assert!(q.starts_with("BEGIN TRANSACTION;"), "{q}");
        assert!(q.trim_end().ends_with("COMMIT TRANSACTION;"), "{q}");
        let clear = q
            .find("UPDATE fee:26_97191_1 SET stage_locked = false")
            .unwrap();
        let log = q.find("CREATE activity_log SET").unwrap();
        assert!(clear < log);
        for needle in [
            "entity_type = 'fee'",
            "entity_id = $entity_id",
            "action = 'update'",
            "description = $description",
            "old_value = 'locked'",
            "new_value = 'unlocked'",
            "user = $user",
        ] {
            assert!(q.contains(needle), "{needle}: {q}");
        }
        assert_eq!(
            stage_unlock_description("26-97191-FP-01", " scope change "),
            "Stage lock released on 26-97191-FP-01: scope change"
        );
    }

    #[test]
    fn a_new_fee_starts_with_60_and_14_and_an_old_one_stays_empty() {
        let body = serde_json::json!({
            "name": "n", "number": "1", "rev": 1, "status": "Draft", "issue_date": "261223",
            "activity": "a", "package": "p", "project_id": "p1", "company_id": "c1",
            "contact_id": "k1", "staff_name": "s", "staff_email": "e", "staff_phone": "t",
            "staff_position": "q", "strap_line": "l"
        });
        let new: FeeCreate = serde_json::from_value(body.clone()).unwrap();
        assert_eq!((new.validity_days, new.payment_days), (Some(60), Some(14)));

        let mut chosen = body.clone();
        chosen["validity_days"] = serde_json::json!(90);
        chosen["payment_days"] = serde_json::json!(30);
        let new: FeeCreate = serde_json::from_value(chosen).unwrap();
        assert_eq!((new.validity_days, new.payment_days), (Some(90), Some(30)));

        // An update that says nothing must not add values to an existing fee.
        let update: FeeUpdate = serde_json::from_value(body).unwrap();
        assert_eq!((update.validity_days, update.payment_days), (None, None));
    }
}
