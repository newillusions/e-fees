//! Database client abstraction for HTTP and WebSocket connections.

use log::{error, info, warn};
use surrealdb::engine::remote::http::{Client as HttpClient, Http};
use surrealdb::engine::remote::ws::{Client, Ws};
use surrealdb::opt::auth::{Database, Namespace, Root};
use surrealdb::{Error, Surreal};

use super::types::{
    Company, CompanyCreate, Contact, ContactCreate, Fee, FeeCreate, FeeUpdate, NewProject, Project,
};
use crate::commands::{CompanyUpdate, ContactUpdate, ProjectUpdate};

/// Serialize a commercial field for binding; a failure is an error, never a
/// silent drop (a write that claims success must have written the data).
fn to_binding<T: serde::Serialize>(value: &T, field: &str) -> Result<serde_json::Value, Error> {
    serde_json::to_value(value)
        .map_err(|e| Error::thrown(format!("Failed to serialize {}: {}", field, e)))
}

/// Build the single-statement `CREATE fee:{id}` query and its bindings.
///
/// Optional commercial fields (`pricing`, `post_contract_items`,
/// `reimbursable_costs`) are included in the SET clause only when present:
/// SurrealDB v3 rejects NULL for `option<T>` fields, so a `None` must be
/// omitted rather than bound as null (same rule as the REST transport in
/// `e-fees-api/src/routes/fees.rs`).
pub(crate) fn build_create_fee_query(
    fee: FeeCreate,
) -> Result<(String, serde_json::Map<String, serde_json::Value>), Error> {
    let fee_id = format!("{}_{}", fee.project_id.replace("-", "_"), fee.rev);

    // Validate all IDs (alphanumeric + underscores only)
    validate_record_id(&fee_id, "fee_id")?;
    validate_record_id(&fee.project_id.replace("-", "_"), "project_id")?;
    validate_record_id(&fee.company_id, "company_id")?;
    validate_record_id(&fee.contact_id, "contact_id")?;

    let mut bindings = serde_json::Map::new();

    // Each present optional field adds a `name = $name, ` clause (trailing
    // comma, so it slots between `revisions` and the record links).
    let mut optional_sets = String::new();
    if let Some(pricing) = &fee.pricing {
        optional_sets.push_str("pricing = $pricing, ");
        bindings.insert("pricing".into(), to_binding(pricing, "pricing")?);
    }
    if let Some(items) = &fee.post_contract_items {
        optional_sets.push_str("post_contract_items = $post_contract_items, ");
        bindings.insert(
            "post_contract_items".into(),
            to_binding(items, "post_contract_items")?,
        );
    }
    if let Some(costs) = &fee.reimbursable_costs {
        optional_sets.push_str("reimbursable_costs = $reimbursable_costs, ");
        bindings.insert(
            "reimbursable_costs".into(),
            to_binding(costs, "reimbursable_costs")?,
        );
    }

    e_fees_core::models::check_proposal_days(fee.validity_days, fee.payment_days)
        .map_err(Error::thrown)?;
    if let Some(days) = fee.validity_days {
        optional_sets.push_str("validity_days = $validity_days, ");
        bindings.insert("validity_days".into(), serde_json::json!(days));
    }
    if let Some(days) = fee.payment_days {
        optional_sets.push_str("payment_days = $payment_days, ");
        bindings.insert("payment_days".into(), serde_json::json!(days));
    }

    // A fee created already issued/accepted starts with the lock stored
    // explicitly, so a later status move cannot unlock it.
    if e_fees_core::models::stage_lock_on_create(&fee.status) {
        optional_sets.push_str("stage_locked = true, ");
    }

    // Single-statement CREATE SET with all fields inline.
    // SurrealDB v3 strict schema rejects NONE for record<T> fields,
    // so record links must be in the same CREATE, not a separate UPDATE.
    let project_key = fee.project_id.replace("-", "_");
    let query = format!(
        "CREATE fee:{fee_id} SET \
         name = $name, \
         number = $number, \
         rev = $rev, \
         status = $status, \
         issue_date = $issue_date, \
         activity = $activity, \
         package = $package, \
         strap_line = $strap_line, \
         staff_name = $staff_name, \
         staff_email = $staff_email, \
         staff_phone = $staff_phone, \
         staff_position = $staff_position, \
         revisions = $revisions, \
         {optional_sets}\
         project_id = type::record('projects', $project_key), \
         company_id = type::record('company', $company_id), \
         contact_id = type::record('contacts', $contact_id), \
         time = {{ created_at: time::now(), updated_at: time::now() }};",
        fee_id = fee_id,
        optional_sets = optional_sets,
    );

    bindings.insert("name".into(), serde_json::Value::String(fee.name));
    bindings.insert("number".into(), serde_json::Value::String(fee.number));
    bindings.insert("rev".into(), serde_json::json!(fee.rev));
    bindings.insert("status".into(), serde_json::Value::String(fee.status));
    bindings.insert(
        "issue_date".into(),
        serde_json::Value::String(fee.issue_date),
    );
    bindings.insert("activity".into(), serde_json::Value::String(fee.activity));
    bindings.insert("package".into(), serde_json::Value::String(fee.package));
    bindings.insert(
        "strap_line".into(),
        serde_json::Value::String(fee.strap_line),
    );
    bindings.insert(
        "staff_name".into(),
        serde_json::Value::String(fee.staff_name),
    );
    bindings.insert(
        "staff_email".into(),
        serde_json::Value::String(fee.staff_email),
    );
    bindings.insert(
        "staff_phone".into(),
        serde_json::Value::String(fee.staff_phone),
    );
    bindings.insert(
        "staff_position".into(),
        serde_json::Value::String(fee.staff_position),
    );
    bindings.insert(
        "revisions".into(),
        serde_json::to_value(&fee.revisions).unwrap_or(serde_json::json!([])),
    );
    bindings.insert("project_key".into(), serde_json::Value::String(project_key));
    bindings.insert(
        "company_id".into(),
        serde_json::Value::String(fee.company_id),
    );
    bindings.insert(
        "contact_id".into(),
        serde_json::Value::String(fee.contact_id),
    );

    Ok((query, bindings))
}

/// Build the single-transaction query for a new fee revision: CREATE the new
/// fee, then flip `source_key` to `Superseded`. A leading guard THROWs when the
/// source is missing (explicit rather than relying on a schema failure), which
/// rolls the whole transaction back. Result slots (verified live): 0 BEGIN,
/// 1 guard, 2 CREATE, 3 legacy-lock write, 4 supersede UPDATE, 5 COMMIT. The
/// legacy-lock write runs before the status moves, so a legacy Sent/Accepted
/// source (no stored flag) keeps its lock as Superseded.
pub(crate) fn build_create_and_supersede_query(
    fee: FeeCreate,
    source_key: &str,
) -> Result<(String, serde_json::Map<String, serde_json::Value>), Error> {
    validate_record_id(source_key, "source_fee_id")?;
    let (create, bindings) = build_create_fee_query(fee)?;
    let legacy_lock = e_fees_core::models::lock_legacy_issued_statement(source_key);
    let query = format!(
        "BEGIN TRANSACTION; \
         IF array::len(SELECT VALUE id FROM fee:{source_key}) = 0 {{ THROW 'supersede target fee:{source_key} not found'; }}; \
         {create} \
         {legacy_lock} \
         UPDATE fee:{source_key} SET status = 'Superseded', time.updated_at = time::now() RETURN AFTER; \
         COMMIT TRANSACTION;"
    );
    Ok((query, bindings))
}

/// Query + result slot for a batch status change. For fees, the lock is first
/// persisted on legacy Sent/Accepted rows (no stored flag) and re-engaged on a
/// move into Sent/Accepted, so the batch cannot silently unlock a fee. Binds
/// `$status` and `$ids`; the status UPDATE is the last statement (`slot`).
pub(crate) fn build_batch_status_query(table: &str, status: &str) -> (String, usize) {
    let mut pre = String::new();
    let mut slot = 0;
    if table == "fee" {
        pre.push_str(&e_fees_core::models::lock_legacy_issued_batch_statement());
        pre.push(' ');
        slot += 1;
        if e_fees_core::models::stage_lock_on_create(status) {
            pre.push_str(
                "UPDATE fee SET stage_locked = true WHERE meta::id(id) IN $ids AND status != $status RETURN NONE; ",
            );
            slot += 1;
        }
    }
    // One transaction (slot 0 is BEGIN): a failed lock statement must stop the
    // status UPDATE from running.
    let query = format!(
        "BEGIN TRANSACTION; {pre}UPDATE {table} SET status = $status, time.updated_at = time::now() \
         WHERE meta::id(id) IN $ids RETURN AFTER; COMMIT TRANSACTION;"
    );
    (query, slot + 1)
}

/// Single-transaction fee update: `[stamp] legacy-lock MERGE [audit row] relinks
/// SELECT`. Returns the query and the result slot of the final SELECT (slot 0 is
/// BEGIN). One transaction, so a failing lock statement (or any other) rolls the
/// whole edit back instead of letting the status move on without its lock.
/// `seen_guard`, `stamp` and `log_stmt` are empty or one trailing-space statement each.
pub(crate) fn build_update_fee_transaction(
    id: &str,
    seen_guard: &str,
    stamp: &str,
    legacy_lock: &str,
    log_stmt: &str,
) -> (String, usize) {
    let slot = 4
        + usize::from(!seen_guard.is_empty())
        + usize::from(!stamp.is_empty())
        + usize::from(!log_stmt.is_empty());
    let query = format!(
        "BEGIN TRANSACTION; \
         {seen_guard}\
         {stamp}\
         {legacy_lock} \
         UPDATE fee:{id} MERGE $data RETURN NONE; \
         {log_stmt}\
         UPDATE fee:{id} SET \
         project_id = type::record('projects', $project_key), \
         company_id = type::record('company', $company_id), \
         contact_id = type::record('contacts', $contact_id), \
         time.updated_at = time::now() RETURN NONE; \
         SELECT * OMIT import_source FROM fee:{id}; \
         COMMIT TRANSACTION;"
    );
    (query, slot)
}

/// Bindings for [`build_locked_payment_transaction`]: the merge payload plus
/// the seen-state the in-transaction guard compares against.
pub(crate) fn locked_payment_bindings(
    seen: &e_fees_core::models::SeenFeeState,
    schedule: serde_json::Value,
) -> serde_json::Map<String, serde_json::Value> {
    let mut data = serde_json::Map::new();
    data.insert("payment_schedule".into(), schedule);
    let mut bindings = serde_json::Map::new();
    bindings.insert("data".into(), serde_json::Value::Object(data));
    for (name, value) in seen.bindings() {
        bindings.insert(name.into(), value);
    }
    bindings
}

/// The transaction for a payment-status save on a locked fee: re-check the
/// lock decision, MERGE the normalised schedule, write the `activity_log` rows
/// (when something changed) and stamp `updated_at`, all or nothing. Returns the
/// query and the result slot of the final SELECT.
pub(crate) fn build_locked_payment_transaction(id: &str, with_log: bool) -> (String, usize) {
    let guard = format!(
        "{} {}",
        e_fees_core::models::seen_state_guard_statement(id),
        e_fees_core::models::seen_schedule_guard_statement(id)
    );
    let log = if with_log {
        format!("{} ", e_fees_core::models::FIELD_CHANGES_LOG_STATEMENT)
    } else {
        String::new()
    };
    // BEGIN, state guard, schedule guard, MERGE, [log], updated_at, SELECT.
    let slot = 5 + usize::from(with_log);
    let query = format!(
        "BEGIN TRANSACTION; \
         {guard} \
         UPDATE fee:{id} MERGE $data RETURN NONE; \
         {log}\
         UPDATE fee:{id} SET time.updated_at = time::now() RETURN NONE; \
         SELECT * OMIT import_source FROM fee:{id}; \
         COMMIT TRANSACTION;"
    );
    (query, slot)
}

/// The user-facing error when the in-transaction compare finds the fee changed
/// since it was read; any other error passes through unchanged.
pub(crate) fn map_fee_changed(err: Error) -> Error {
    if err.is_thrown()
        && err
            .to_string()
            .contains(e_fees_core::models::FEE_CHANGED_MARKER)
    {
        Error::thrown(
            "The fee changed while you were editing it. Reload the fee and try again.".to_string(),
        )
    } else {
        err
    }
}

/// The statement error to report from a failed transaction: the lowest-numbered
/// one that is not the echo ("cancelled/failed transaction" / "Cannot COMMIT")
/// the other statements report once one fails.
pub(crate) fn first_statement_error(mut errors: Vec<(usize, Error)>) -> Option<Error> {
    errors.sort_by_key(|(i, _)| *i);
    let root = errors
        .iter()
        .position(|(_, e)| {
            let m = e.to_string();
            // SurrealDB 3.x says "cancelled transaction"; 4.1.0 says "failed
            // transaction", and reports it for statements BEFORE the THROW too.
            !m.contains("cancelled transaction")
                && !m.contains("failed transaction")
                && !m.contains("Cannot COMMIT")
        })
        .unwrap_or(0);
    if errors.is_empty() {
        None
    } else {
        Some(errors.swap_remove(root).1)
    }
}

/// Normalize a SurrealDB WebSocket URL to ensure it ends with `/rpc`.
/// SurrealDB SDK v3 requires the `/rpc` endpoint; without it, connections
/// silently fail to execute queries.
pub(crate) fn normalize_ws_url(url: &str) -> String {
    if url.ends_with("/rpc") {
        url.to_string()
    } else {
        format!("{}/rpc", url.trim_end_matches('/'))
    }
}

/// Validate a record ID contains only alphanumeric chars, underscores, and hyphens.
/// Returns Error if invalid, preventing SQL injection in table:key references.
pub(crate) fn validate_record_id(id: &str, field_name: &str) -> Result<(), Error> {
    if id.is_empty() || id.len() > 100 {
        return Err(Error::thrown(format!("Invalid {} length", field_name)));
    }
    if !id
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
    {
        return Err(Error::thrown(format!(
            "Invalid {} format: only alphanumeric, underscores, hyphens allowed",
            field_name
        )));
    }
    Ok(())
}

/// Database client enum to handle different connection types.
#[derive(Clone)]
pub enum DatabaseClient {
    Http(Surreal<HttpClient>),
    WebSocket(Surreal<Client>),
}

/// Macro to eliminate repeated match patterns across Http and WebSocket clients.
/// This macro takes a method call and applies it to both client types.
macro_rules! delegate_to_client {
    ($self:expr, $method:ident $(, $args:expr)* $(,)?) => {
        match $self {
            DatabaseClient::Http(client) => client.$method($($args),*).await,
            DatabaseClient::WebSocket(client) => client.$method($($args),*).await,
        }
    };
}

/// Macro for delete operations on a table with ID.
/// QUAL-H1: Reduces match statement duplication for delete patterns.
macro_rules! delegate_delete {
    ($self:expr, $table:expr, $id:expr) => {
        match $self {
            DatabaseClient::Http(client) => client.delete(($table, $id)).await,
            DatabaseClient::WebSocket(client) => client.delete(($table, $id)).await,
        }
    };
}

/// Maximum stored length of `projects.loss_reason`.
pub(crate) const LOSS_REASON_MAX_CHARS: usize = 500;

/// Build a partial-update field map from a `ProjectUpdate`, including ONLY the
/// fields that are `Some`.
///
/// The `ProjectUpdate` struct is all-`Option<String>` to express partial updates,
/// but a `.merge()` of its `SurrealValue` derive serializes EVERY field, sending
/// `None` as `NONE`. On the SCHEMAFULL `projects` table that hard-errors for
/// required columns (`area`/`city`/`country`); elsewhere it silently clobbers data.
/// Emitting only the present fields lets [`DatabaseClient::partial_update`] SET just
/// what the caller actually changed..
pub(crate) fn project_update_to_merge(
    update: &ProjectUpdate,
) -> serde_json::Map<String, serde_json::Value> {
    let mut map = serde_json::Map::new();
    let mut set = |key: &str, value: &Option<String>| {
        if let Some(v) = value {
            map.insert(key.to_string(), serde_json::Value::String(v.clone()));
        }
    };
    set("name", &update.name);
    set("name_short", &update.name_short);
    set("status", &update.status);
    set("area", &update.area);
    set("city", &update.city);
    set("country", &update.country);
    set("folder", &update.folder);
    // loss_reason: an empty string clears the stored value (NONE); longer
    // reasons are capped server-side (the UI's maxlength is not a guarantee).
    if let Some(reason) = &update.loss_reason {
        let reason: String = reason.trim().chars().take(LOSS_REASON_MAX_CHARS).collect();
        map.insert(
            "loss_reason".to_string(),
            if reason.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(reason)
            },
        );
    }
    map
}

/// Build a partial-merge object from a `CompanyUpdate`, including ONLY the `Some`
/// fields. Same rationale as [`project_update_to_merge`].
pub(crate) fn company_update_to_merge(
    update: &CompanyUpdate,
) -> serde_json::Map<String, serde_json::Value> {
    let mut map = serde_json::Map::new();
    let mut set = |key: &str, value: &Option<String>| {
        if let Some(v) = value {
            map.insert(key.to_string(), serde_json::Value::String(v.clone()));
        }
    };
    set("name", &update.name);
    set("name_short", &update.name_short);
    set("abbreviation", &update.abbreviation);
    set("city", &update.city);
    set("country", &update.country);
    set("reg_no", &update.reg_no);
    set("tax_no", &update.tax_no);
    map
}

impl DatabaseClient {
    /// Connect via WebSocket with HTTP fallback.
    pub async fn connect(url: &str) -> Result<Self, Error> {
        if url.starts_with("ws://") || url.starts_with("wss://") {
            let is_secure = url.starts_with("wss://");

            let normalized_url = normalize_ws_url(url);
            if normalized_url != url {
                warn!(
                    "SURREALDB_URL missing /rpc suffix — auto-corrected to: {}",
                    normalized_url
                );
            }

            info!(
                "Attempting {} WebSocket connection to {}",
                if is_secure {
                    "secure (WSS)"
                } else {
                    "unencrypted (WS)"
                },
                normalized_url
            );

            let connection_address = normalized_url
                .strip_prefix("ws://")
                .or_else(|| normalized_url.strip_prefix("wss://"))
                .unwrap_or(&normalized_url)
                .to_string();

            match Surreal::new::<Ws>(connection_address).await {
                Ok(connection) => {
                    info!("Successfully established WebSocket connection");
                    if !is_secure {
                        warn!("WARNING: Using unencrypted WebSocket connection (ws://)");
                    }
                    Ok(DatabaseClient::WebSocket(connection))
                }
                Err(ws_err) => {
                    warn!(
                        "WebSocket connection failed: {}, attempting HTTP fallback",
                        ws_err
                    );

                    let http_url = if normalized_url.starts_with("ws://") {
                        normalized_url.replace("ws://", "http://")
                    } else {
                        normalized_url.replace("wss://", "https://")
                    };

                    match Surreal::new::<Http>(&http_url).await {
                        Ok(connection) => {
                            warn!(
                                "Connected via HTTP fallback ({}). Heads-up: the \
                                 SurrealDB Rust SDK v3.0.4 does not refresh its JWT \
                                 on HTTP transport, so after the server-side \
                                 DURATION FOR TOKEN elapses (1h on the standard \
                                 efees_app user) every subsequent query will return \
                                 401. If you see auth failures after extended use, \
                                 restart the app to reconnect.",
                                http_url
                            );
                            Ok(DatabaseClient::Http(connection))
                        }
                        Err(http_err) => {
                            error!("Both WebSocket and HTTP connections failed:");
                            error!("  WebSocket error: {}", ws_err);
                            error!("  HTTP error: {}", http_err);
                            Err(ws_err)
                        }
                    }
                }
            }
        } else {
            info!("Connecting via HTTP to {}", url);
            match Surreal::new::<Http>(url).await {
                Ok(connection) => {
                    warn!(
                        "Connected via HTTP transport. Heads-up: the SurrealDB \
                         Rust SDK v3.0.4 does not refresh its JWT on HTTP \
                         transport, so after the server-side DURATION FOR TOKEN \
                         elapses (1h on the standard efees_app user) every \
                         subsequent query will return 401. Prefer ws:// in \
                         SURREALDB_URL for sessions longer than ~1h. If you see \
                         auth failures after extended use, restart the app to \
                         reconnect."
                    );
                    Ok(DatabaseClient::Http(connection))
                }
                Err(err) => {
                    error!("Failed to establish HTTP connection: {}", err);
                    Err(err)
                }
            }
        }
    }

    /// Check connection health.
    pub async fn health(&self) -> Result<(), Error> {
        delegate_to_client!(self, health)
    }

    /// Sign in with root credentials.
    pub async fn signin_root(&self, username: &str, password: &str) -> Result<(), Error> {
        let username = username.to_string();
        let password = password.to_string();
        match self {
            DatabaseClient::Http(client) => {
                client.signin(Root { username, password }).await?;
                Ok(())
            }
            DatabaseClient::WebSocket(client) => {
                client.signin(Root { username, password }).await?;
                Ok(())
            }
        }
    }

    /// Sign in with namespace credentials.
    pub async fn signin_namespace(
        &self,
        namespace: &str,
        username: &str,
        password: &str,
    ) -> Result<(), Error> {
        let namespace = namespace.to_string();
        let username = username.to_string();
        let password = password.to_string();
        match self {
            DatabaseClient::Http(client) => {
                client
                    .signin(Namespace {
                        namespace,
                        username,
                        password,
                    })
                    .await?;
                Ok(())
            }
            DatabaseClient::WebSocket(client) => {
                client
                    .signin(Namespace {
                        namespace,
                        username,
                        password,
                    })
                    .await?;
                Ok(())
            }
        }
    }

    /// Sign in with database credentials.
    pub async fn signin_database(
        &self,
        namespace: &str,
        database: &str,
        username: &str,
        password: &str,
    ) -> Result<(), Error> {
        let namespace = namespace.to_string();
        let database = database.to_string();
        let username = username.to_string();
        let password = password.to_string();
        match self {
            DatabaseClient::Http(client) => {
                client
                    .signin(Database {
                        namespace,
                        database,
                        username,
                        password,
                    })
                    .await?;
                Ok(())
            }
            DatabaseClient::WebSocket(client) => {
                client
                    .signin(Database {
                        namespace,
                        database,
                        username,
                        password,
                    })
                    .await?;
                Ok(())
            }
        }
    }

    /// Select namespace and database.
    pub async fn use_ns_db(&self, namespace: &str, database: &str) -> Result<(), Error> {
        match self {
            DatabaseClient::Http(client) => {
                client.use_ns(namespace).use_db(database).await?;
                Ok(())
            }
            DatabaseClient::WebSocket(client) => {
                client.use_ns(namespace).use_db(database).await?;
                Ok(())
            }
        }
    }

    /// Execute a raw query.
    pub async fn query(&self, query: &str) -> Result<surrealdb::IndexedResults, Error> {
        delegate_to_client!(self, query, query)
    }

    /// Execute a parameterized query with bindings (SQL injection safe).
    pub async fn query_bind<T: surrealdb::types::SurrealValue + 'static>(
        &self,
        query: &str,
        bindings: T,
    ) -> Result<surrealdb::IndexedResults, Error> {
        match self {
            DatabaseClient::Http(client) => client.query(query).bind(bindings).await,
            DatabaseClient::WebSocket(client) => client.query(query).bind(bindings).await,
        }
    }

    /// Execute a parameterized query with multiple named bindings.
    /// Each map entry becomes a `$key` parameter in the query.
    pub async fn query_bind_map(
        &self,
        query: &str,
        bindings: serde_json::Map<String, serde_json::Value>,
    ) -> Result<surrealdb::IndexedResults, Error> {
        match self {
            DatabaseClient::Http(client) => {
                let mut q = client.query(query);
                for (key, value) in bindings {
                    q = q.bind((key, value));
                }
                q.await
            }
            DatabaseClient::WebSocket(client) => {
                let mut q = client.query(query);
                for (key, value) in bindings {
                    q = q.bind((key, value));
                }
                q.await
            }
        }
    }

    /// Apply a partial update to `table:id`, SET-ing ONLY the supplied fields via a
    /// parameterized query. Absent fields are left untouched (no NONE-clobber), and
    /// every value is bound (no SQL injection). An empty `fields` map is a no-op that
    /// returns the record unchanged..
    async fn partial_update<T>(
        &self,
        table: &str,
        id: &str,
        fields: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Option<T>, Error>
    where
        T: surrealdb::types::SurrealValue,
    {
        validate_record_id(id, "record id")?;

        let mut binds = serde_json::Map::new();
        binds.insert(
            "__id".to_string(),
            serde_json::Value::String(id.to_string()),
        );

        let query = if fields.is_empty() {
            // Nothing to change — return the record as-is rather than clobbering it.
            format!("SELECT * FROM type::record('{}', $__id)", table)
        } else {
            let set_clause = fields
                .iter()
                // A JSON null in the map means "clear the field": SurrealDB's
                // option<T> fields reject NULL but accept NONE.
                .map(|(key, value)| {
                    if value.is_null() {
                        format!("{key} = NONE")
                    } else {
                        format!("{key} = ${key}")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            for (key, value) in fields {
                if !value.is_null() {
                    binds.insert(key, value);
                }
            }
            format!(
                "UPDATE type::record('{}', $__id) SET {} RETURN AFTER",
                table, set_clause
            )
        };

        let mut response = self.query_bind_map(&query, binds).await?;
        let items: Vec<T> = response.take(0)?;
        Ok(items.into_iter().next())
    }

    // ==================== Project Operations ====================

    pub async fn create_project(&self, project: Project) -> Result<Option<Project>, Error> {
        match self {
            DatabaseClient::Http(client) => client.create("projects").content(project).await,
            DatabaseClient::WebSocket(client) => client.create("projects").content(project).await,
        }
    }

    pub async fn create_new_project(&self, project: NewProject) -> Result<Option<Project>, Error> {
        let project_id = project.number.id.replace("-", "_");

        // Normalize country name via fn::resolve_country; fall back to raw input if unresolved.
        let resolved_country = self
            .resolve_country(&project.country)
            .await
            .ok()
            .flatten()
            .and_then(|v| {
                v.get("name")
                    .and_then(|n| n.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| project.country.clone());

        let set_clauses = vec![
            format!("name = '{}'", project.name.replace("'", "''")),
            format!("name_short = '{}'", project.name_short.replace("'", "''")),
            format!("status = '{}'", project.status.replace("'", "''")),
            format!("area = '{}'", project.area.replace("'", "''")),
            format!("city = '{}'", project.city.replace("'", "''")),
            format!("country = '{}'", resolved_country.replace("'", "''")),
            format!("folder = '{}'", project.folder.replace("'", "''")),
            format!(
                "number = {{ year: {}, country: {}, seq: {}, id: '{}' }}",
                project.number.year,
                project.number.country,
                project.number.seq,
                project.number.id.replace("'", "''")
            ),
        ];

        let query = format!(
            "CREATE projects:{} SET {}",
            project_id,
            set_clauses.join(", ")
        );
        info!("Executing project creation query");

        let mut response = self.query(&query).await?;
        let result: Result<Vec<Project>, _> = response.take(0);
        match result {
            Ok(mut projects) => Ok(projects.pop()),
            Err(e) => Err(e),
        }
    }

    pub async fn update_project(
        &self,
        id: &str,
        project_data: ProjectUpdate,
    ) -> Result<Option<Project>, Error> {
        // SET only the fields the caller set; see project_update_to_merge.
        let fields = project_update_to_merge(&project_data);
        self.partial_update("projects", id, fields).await
    }

    pub async fn delete_project(&self, id: &str) -> Result<Option<Project>, Error> {
        delegate_delete!(self, "projects", id)
    }

    pub async fn search_projects(&self, query_str: &str) -> Result<Vec<Project>, Error> {
        // Sanitize input to prevent SQL injection
        // Only allow alphanumeric characters, spaces, hyphens, and underscores
        let sanitized_query: String = query_str
            .chars()
            .filter(|c| c.is_alphanumeric() || " -_".contains(*c))
            .collect();

        // Validate length
        if sanitized_query.is_empty() || sanitized_query.len() > 100 {
            info!("Project search query invalid or too long, returning empty results");
            return Ok(vec![]);
        }

        // Escape single quotes for SQL
        let escaped_query = sanitized_query.replace("'", "''");

        let search_query = format!(
            r#"SELECT * FROM projects WHERE
               string::lower(name) CONTAINS string::lower('{}') OR
               string::lower(name_short) CONTAINS string::lower('{}') OR
               string::lower(number.id) CONTAINS string::lower('{}') OR
               string::lower(city) CONTAINS string::lower('{}') OR
               string::lower(area) CONTAINS string::lower('{}') OR
               string::lower(country) CONTAINS string::lower('{}') OR
               string::lower(folder) CONTAINS string::lower('{}')
               ORDER BY time.created_at DESC"#,
            escaped_query,
            escaped_query,
            escaped_query,
            escaped_query,
            escaped_query,
            escaped_query,
            escaped_query
        );

        let mut response = self.query(&search_query).await?;
        response.take(0)
    }

    // ==================== Company Operations ====================

    pub async fn create_company(&self, company: CompanyCreate) -> Result<Option<Company>, Error> {
        // Normalize country name via fn::resolve_country; fall back to raw input if unresolved.
        let resolved_country = self
            .resolve_country(&company.country)
            .await
            .ok()
            .flatten()
            .and_then(|v| {
                v.get("name")
                    .and_then(|n| n.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| company.country.clone());

        let query = format!(
            "CREATE company:{} SET name = '{}', name_short = '{}', abbreviation = '{}', city = '{}', country = '{}', reg_no = {}, tax_no = {}, time = {{ created_at: time::now(), updated_at: time::now() }}",
            company.abbreviation,
            company.name.replace("'", "''"),
            company.name_short.replace("'", "''"),
            company.abbreviation.replace("'", "''"),
            company.city.replace("'", "''"),
            resolved_country.replace("'", "''"),
            company.reg_no.map_or("NONE".to_string(), |v| format!("'{}'", v.replace("'", "''"))),
            company.tax_no.map_or("NONE".to_string(), |v| format!("'{}'", v.replace("'", "''")))
        );

        let mut response = self.query(&query).await?;
        let result: Result<Vec<Company>, _> = response.take(0);
        match result {
            Ok(mut companies) => Ok(companies.pop()),
            Err(e) => Err(e),
        }
    }

    pub async fn update_company_partial(
        &self,
        id: &str,
        company_update: CompanyUpdate,
    ) -> Result<Option<Company>, Error> {
        // SET only the fields the caller set; see company_update_to_merge.
        let fields = company_update_to_merge(&company_update);
        self.partial_update("company", id, fields).await
    }

    pub async fn delete_company(&self, id: &str) -> Result<Option<Company>, Error> {
        delegate_delete!(self, "company", id)
    }

    // ==================== Contact Operations ====================

    pub async fn create_contact(&self, contact: ContactCreate) -> Result<Option<Contact>, Error> {
        info!("Creating contact with company ID: {}", contact.company);

        let full_name = format!("{} {}", contact.first_name, contact.last_name);
        let query = format!(
            "CREATE contacts SET first_name = '{}', last_name = '{}', full_name = '{}', email = '{}', phone = '{}', position = '{}', company = company:{}, time = {{ created_at: time::now(), updated_at: time::now() }}",
            contact.first_name.replace("'", "''"),
            contact.last_name.replace("'", "''"),
            full_name.replace("'", "''"),
            contact.email.replace("'", "''"),
            contact.phone.replace("'", "''"),
            contact.position.replace("'", "''"),
            contact.company
        );

        info!("Executing contact creation query");

        let mut response = self.query(&query).await?;
        let result: Result<Vec<Contact>, _> = response.take(0);
        match result {
            Ok(mut contacts) => Ok(contacts.pop()),
            Err(e) => Err(e),
        }
    }

    pub async fn update_contact_partial(
        &self,
        id: &str,
        contact_update: ContactUpdate,
    ) -> Result<Option<Contact>, Error> {
        let mut set_clauses = Vec::new();

        if let Some(first_name) = &contact_update.first_name {
            set_clauses.push(format!("first_name = '{}'", first_name.replace("'", "''")));
        }
        if let Some(last_name) = &contact_update.last_name {
            set_clauses.push(format!("last_name = '{}'", last_name.replace("'", "''")));
        }
        if let Some(full_name) = &contact_update.full_name {
            set_clauses.push(format!("full_name = '{}'", full_name.replace("'", "''")));
        }
        if let Some(email) = &contact_update.email {
            set_clauses.push(format!("email = '{}'", email.replace("'", "''")));
        }
        if let Some(phone) = &contact_update.phone {
            set_clauses.push(format!("phone = '{}'", phone.replace("'", "''")));
        }
        if let Some(position) = &contact_update.position {
            set_clauses.push(format!("position = '{}'", position.replace("'", "''")));
        }
        if let Some(company) = &contact_update.company {
            set_clauses.push(format!("company = company:{}", company));
        }

        set_clauses.push("time.updated_at = time::now()".to_string());

        if set_clauses.len() == 1 {
            return Ok(None); // Nothing to update except timestamp
        }

        let query = format!(
            "UPDATE contacts:{} SET {} RETURN AFTER",
            id,
            set_clauses.join(", ")
        );

        info!("Executing contact update query");

        let mut response = self.query(&query).await?;
        let result: Result<Vec<Contact>, _> = response.take(0);
        match result {
            Ok(mut contacts) => {
                info!("Update query returned {} contacts", contacts.len());
                Ok(contacts.pop())
            }
            Err(e) => {
                info!("Update query failed with error: {:?}", e);
                Err(e)
            }
        }
    }

    pub async fn delete_contact(&self, id: &str) -> Result<Option<Contact>, Error> {
        delegate_delete!(self, "contacts", id)
    }

    // ==================== Fee Operations ====================

    pub async fn create_fee(&self, fee: FeeCreate) -> Result<Option<Fee>, Error> {
        let (query, bindings) = build_create_fee_query(fee)?;

        info!("Executing Fee creation query (parameterized)");

        let mut response = self.query_bind_map(&query, bindings).await?;
        let result: Result<Vec<Fee>, _> = response
            .take::<Vec<surrealdb::types::Value>>(0)
            .and_then(e_fees_core::models::tolerant::tolerant_vec);
        match result {
            Ok(mut fees) => Ok(fees.pop()),
            Err(e) => Err(e),
        }
    }

    /// Create a new fee revision and flip `source_key` to `Superseded` in ONE
    /// transaction: either both writes land or neither does.
    pub async fn create_fee_superseding(
        &self,
        fee: FeeCreate,
        source_key: &str,
    ) -> Result<Option<Fee>, Error> {
        let (query, bindings) = build_create_and_supersede_query(fee, source_key)?;

        info!("Executing fee revision create + supersede transaction");

        let mut response = self.query_bind_map(&query, bindings).await?;
        // A failed statement rolls the transaction back; every other
        // statement (and COMMIT) then reports a generic cancelled / not-executed
        // error. Surface the statement that actually failed, not the echo.
        let mut errors: Vec<(usize, Error)> = response.take_errors().into_iter().collect();
        if !errors.is_empty() {
            errors.sort_by_key(|(i, _)| *i);
            let root = errors
                .iter()
                .position(|(_, e)| {
                    let m = e.to_string();
                    !m.contains("cancelled transaction") && !m.contains("Cannot COMMIT")
                })
                .unwrap_or(0);
            return Err(errors.swap_remove(root).1);
        }
        let mut created: Vec<Fee> = response.take(2)?;
        Ok(created.pop())
    }

    pub async fn update_fee(&self, id: &str, fee: FeeUpdate) -> Result<Option<Fee>, Error> {
        info!("DatabaseClient::update_fee called with id: '{}'", id);

        // Validate all IDs
        validate_record_id(id, "fee_id")?;
        validate_record_id(&fee.project_id.replace("-", "_"), "project_id")?;
        validate_record_id(&fee.company_id, "company_id")?;
        validate_record_id(&fee.contact_id, "contact_id")?;

        // Kept whole for the stage-lock check: the fields are moved into `data` below.
        let fee_for_lock = fee.clone();

        // Build parameterized data map for string/number fields
        let mut data = serde_json::Map::new();
        data.insert("name".into(), serde_json::Value::String(fee.name));
        data.insert("number".into(), serde_json::Value::String(fee.number));
        data.insert("rev".into(), serde_json::json!(fee.rev));
        let fee_status_is_sent = fee.status == "Sent";
        let new_status = fee.status.clone();
        data.insert("status".into(), serde_json::Value::String(fee.status));
        data.insert(
            "issue_date".into(),
            serde_json::Value::String(fee.issue_date),
        );
        data.insert(
            "activity".into(),
            serde_json::Value::String(fee.activity.unwrap_or_default()),
        );
        data.insert(
            "package".into(),
            serde_json::Value::String(fee.package.unwrap_or_default()),
        );
        data.insert(
            "strap_line".into(),
            serde_json::Value::String(fee.strap_line.unwrap_or_default()),
        );
        data.insert(
            "staff_name".into(),
            serde_json::Value::String(fee.staff_name.unwrap_or_default()),
        );
        data.insert(
            "staff_email".into(),
            serde_json::Value::String(fee.staff_email.unwrap_or_default()),
        );
        data.insert(
            "staff_phone".into(),
            serde_json::Value::String(fee.staff_phone.unwrap_or_default()),
        );
        data.insert(
            "staff_position".into(),
            serde_json::Value::String(fee.staff_position.unwrap_or_default()),
        );
        data.insert(
            "revisions".into(),
            serde_json::to_value(&fee.revisions).unwrap_or(serde_json::json!([])),
        );

        e_fees_core::models::check_proposal_days(fee.validity_days, fee.payment_days)
            .map_err(Error::thrown)?;
        if let Some(days) = fee.validity_days {
            data.insert("validity_days".into(), serde_json::json!(days));
        }
        if let Some(days) = fee.payment_days {
            data.insert("payment_days".into(), serde_json::json!(days));
        }

        // Re-engage the stage lock when this edit moves the fee into
        // Sent/Accepted (same rule as PUT /fees/{id}): after an explicit
        // unlock, the next issue/acceptance locks it again. Status-only
        // moves are never blocked, so this path is not gated otherwise.
        let mut existing = self
            .query(&format!(
                "SELECT * OMIT import_source FROM fee:{id};",
                id = id
            ))
            .await?;
        let stored: Vec<Fee> = existing.take(0)?;
        let mut revision_log: Option<e_fees_core::models::RevisionEditLog> = None;
        let mut seen: Option<e_fees_core::models::SeenFeeState> = None;
        if let Some(prev) = stored.first() {
            seen = Some(e_fees_core::models::SeenFeeState::of(prev));
            // A locked fee only takes lifecycle (status) edits, or the next
            // revision; header text, links and revisions[] are locked like the
            // API (see db::stage_lock). The accepted revision edit writes the
            // server-rebuilt history, never the caller's revisions[], and an
            // activity_log row in the same query.
            let planned = super::stage_lock::plan_fee_update(prev, &fee_for_lock)
                .map_err(|m| Error::thrown(m.to_string()))?;
            if let Some(planned) = planned {
                data.insert(
                    "revisions".into(),
                    serde_json::to_value(&planned.edit.revisions).unwrap_or(serde_json::json!([])),
                );
                revision_log = Some(planned.log);
            }
            if e_fees_core::models::stage_lock_engages(&prev.status, &new_status) {
                data.insert("stage_locked".into(), serde_json::Value::Bool(true));
            }
            // Issuing or revising freezes the company and contact details on
            // the newest revision (same rule as the HTTP API).
            if e_fees_core::models::party_snapshot_needed(
                &prev.status,
                &new_status,
                revision_log.is_some(),
            ) {
                let mut lookup = serde_json::Map::new();
                lookup.insert(
                    "company_key".into(),
                    serde_json::Value::String(fee.company_id.clone()),
                );
                lookup.insert(
                    "contact_key".into(),
                    serde_json::Value::String(fee.contact_id.clone()),
                );
                let mut found = self
                    .query_bind_map(
                        "SELECT * FROM type::record('company', $company_key); \
                         SELECT * FROM type::record('contacts', $contact_key);",
                        lookup,
                    )
                    .await?;
                let company: Option<e_fees_core::models::Company> =
                    found.take::<Vec<Company>>(0)?.pop();
                let contact: Option<e_fees_core::models::Contact> =
                    found.take::<Vec<Contact>>(1)?.pop();
                let (Some(company), Some(contact)) = (company, contact) else {
                    return Err(Error::thrown(
                        "Cannot snapshot company/contact details: record not found".to_string(),
                    ));
                };
                let stamped = e_fees_core::models::revisions_with_party_snapshot(
                    &prev.revisions,
                    data.get("revisions"),
                    &e_fees_core::models::PartySnapshot::capture(&company, &contact),
                );
                data.insert("revisions".into(), stamped);
            }
        }

        let data_value = serde_json::Value::Object(data);

        // Record-id fields use type::record() with parameterized bindings.
        // String fields go through $data (parameterized, no injection risk).
        let project_key = fee.project_id.replace("-", "_");
        // Stamp sent_at on the transition INTO Sent (same rule as the HTTP
        // API). The statement reads the stored status, so it runs first, in
        // slot 0, before the MERGE overwrites it.
        let stamp_sent = fee_status_is_sent;
        let stamp = if stamp_sent {
            format!("{} ", e_fees_core::models::stamp_sent_at_statement(id))
        } else {
            String::new()
        };
        // The legacy-lock write runs before the MERGE moves the status, so a
        // legacy Sent/Accepted fee (no stored flag) keeps its lock.
        let legacy_lock = e_fees_core::models::lock_legacy_issued_statement(id);
        let log_stmt = if revision_log.is_some() {
            format!(
                "{} ",
                e_fees_core::models::LOCKED_REVISION_EDIT_LOG_STATEMENT
            )
        } else {
            String::new()
        };
        // The lock decision above used a read taken outside this transaction:
        // re-check it inside, and abort if another writer got in between.
        let seen_guard = if seen.is_some() {
            format!("{} ", e_fees_core::models::seen_state_guard_statement(id))
        } else {
            String::new()
        };
        let (query, select_slot) =
            build_update_fee_transaction(id, &seen_guard, &stamp, &legacy_lock, &log_stmt);

        let mut bindings = serde_json::Map::new();
        bindings.insert("data".into(), data_value);
        if let Some(seen) = &seen {
            for (name, value) in seen.bindings() {
                bindings.insert(name.into(), value);
            }
        }
        if let Some(log) = &revision_log {
            bindings.insert(
                "entity_id".into(),
                serde_json::Value::String(id.to_string()),
            );
            bindings.insert(
                "entity_name".into(),
                serde_json::Value::String(log.fee_number.clone()),
            );
            bindings.insert(
                "description".into(),
                serde_json::Value::String(log.description.clone()),
            );
            bindings.insert(
                "old_value".into(),
                serde_json::Value::String(log.old_value.clone()),
            );
            bindings.insert(
                "new_value".into(),
                serde_json::Value::String(log.new_value.clone()),
            );
            bindings.insert("user".into(), serde_json::Value::String("desktop".into()));
        }
        bindings.insert("project_key".into(), serde_json::Value::String(project_key));
        bindings.insert(
            "company_id".into(),
            serde_json::Value::String(fee.company_id),
        );
        bindings.insert(
            "contact_id".into(),
            serde_json::Value::String(fee.contact_id),
        );

        info!("Executing fee update query (parameterized)");

        if stamp_sent {
            bindings.insert(
                "sent_today".into(),
                serde_json::Value::String(e_fees_core::models::sent_today()),
            );
        }

        let mut response = self.query_bind_map(&query, bindings).await?;
        // Fail closed: ANY failed statement (lock write, stamp, merge, audit
        // row) aborts the transaction and surfaces here; the SDK only reports
        // per-statement errors when asked.
        if let Some(err) = first_statement_error(response.take_errors().into_iter().collect()) {
            error!("fee update failed: {}", err);
            return Err(map_fee_changed(err));
        }
        let result: Result<Vec<Fee>, _> = response.take(select_slot);
        match result {
            Ok(mut fees) => {
                info!("Update query returned {} records", fees.len());
                if fees.is_empty() {
                    warn!("Update query returned empty result set");
                }
                Ok(fees.pop())
            }
            Err(e) => {
                error!("Failed to parse update response: {}", e);
                Err(e)
            }
        }
    }

    pub async fn delete_fee(&self, id: &str) -> Result<Option<Fee>, Error> {
        // Custom delete: fetch first with OMIT, then delete.
        // Can't use delegate_delete! because the returned Fee may contain
        // import_source with native datetime that serde_json::Value can't handle.
        validate_record_id(id, "fee_id")?;
        let query = format!(
            "SELECT * OMIT import_source FROM fee:{id}; DELETE fee:{id};",
            id = id
        );
        let mut response = self.query(&query).await?;
        let result: Vec<Fee> = response.take(0)?;
        Ok(result.into_iter().next())
    }

    /// Refuse when the fee's stage lock is active. Every desktop path that
    /// writes `pricing`/`stages` outside `update_fee_pricing` calls this first.
    pub async fn ensure_fee_stage_unlocked(&self, id: &str) -> Result<(), Error> {
        let id = id.strip_prefix("fee:").unwrap_or(id);
        validate_record_id(id, "fee_id")?;
        let mut existing = self
            .query(&format!(
                "SELECT * OMIT import_source FROM fee:{id};",
                id = id
            ))
            .await?;
        let current: Vec<Fee> = existing.take(0)?;
        super::stage_lock::check_pricing_write(current.first())
            .map_err(|m| Error::thrown(m.to_string()))
    }

    /// Update only the pricing-related fields of a fee.
    /// Uses MERGE to update only specified fields without affecting others.
    pub async fn update_fee_pricing(
        &self,
        id: &str,
        pricing: super::PricingUpdate,
    ) -> Result<Option<Fee>, Error> {
        info!(
            "DatabaseClient::update_fee_pricing called with id: '{}'",
            id
        );

        let id = id.strip_prefix("fee:").unwrap_or(id);
        validate_record_id(id, "fee_id")?;

        // Stage lock: a fee that was issued or accepted rejects pricing edits.
        // Pricing edits never create a revision (that is `clone_fee_revision`),
        // so the only way through is an explicit, logged unlock.
        let mut existing = self
            .query(&format!(
                "SELECT * OMIT import_source FROM fee:{id};",
                id = id
            ))
            .await?;
        let current: Vec<Fee> = existing.take(0)?;
        // A locked fee takes only payment status changes (shared rule with the
        // HTTP API); everything else is refused until an explicit unlock.
        let planned = super::stage_lock::plan_pricing_update(current.first(), &pricing)
            .map_err(Error::thrown)?;
        if let (super::stage_lock::PricingWrite::PaymentStatusOnly(schedule), Some(stored)) =
            (&planned, current.first())
        {
            return self
                .write_locked_payment_status(id, stored, schedule.clone())
                .await;
        }

        // Build a dynamic update object with only non-None fields
        let mut update_obj = serde_json::Map::new();

        if let Some(ref p) = pricing.pricing {
            update_obj.insert(
                "pricing".to_string(),
                serde_json::to_value(p).unwrap_or(serde_json::Value::Null),
            );
        }
        if let Some(ref items) = pricing.post_contract_items {
            update_obj.insert(
                "post_contract_items".to_string(),
                serde_json::to_value(items).unwrap_or(serde_json::Value::Null),
            );
        }
        if let Some(ref costs) = pricing.reimbursable_costs {
            update_obj.insert(
                "reimbursable_costs".to_string(),
                serde_json::to_value(costs).unwrap_or(serde_json::Value::Null),
            );
        }
        if let Some(ref schedule) = pricing.payment_schedule {
            update_obj.insert(
                "payment_schedule".to_string(),
                serde_json::to_value(schedule).unwrap_or(serde_json::Value::Null),
            );
        }

        let update_value = serde_json::Value::Object(update_obj);

        // Two-step update: MERGE pricing data, then SET timestamp with native datetime
        // (MERGE with a JSON string for datetime fails SurrealDB schema validation)
        let query = format!(
            "UPDATE fee:{id} MERGE $data RETURN NONE; \
             UPDATE fee:{id} SET time.updated_at = time::now() RETURN NONE; \
             SELECT * OMIT import_source FROM fee:{id};",
            id = id
        );

        info!("Executing pricing update with MERGE + timestamp SET");

        let mut response = self.query_bind(&query, ("data", update_value)).await?;
        let result: Result<Vec<Fee>, _> = response.take(2);
        match result {
            Ok(mut fees) => {
                info!("Pricing update returned {} records", fees.len());
                Ok(fees.pop())
            }
            Err(e) => {
                error!("Failed to parse pricing update response: {}", e);
                Err(e)
            }
        }
    }

    /// Write a payment-status edit on a locked fee: one transaction with the
    /// lock re-check, the schedule, and one `activity_log` row per changed
    /// tracked field (the unlocked path is logged by the frontend instead).
    async fn write_locked_payment_status(
        &self,
        id: &str,
        stored: &Fee,
        schedule: serde_json::Value,
    ) -> Result<Option<Fee>, Error> {
        let mut data = serde_json::Map::new();
        data.insert("payment_schedule".into(), schedule);
        let changes = e_fees_core::models::fee_field_changes(stored, &data);
        let (query, select_slot) = build_locked_payment_transaction(id, !changes.is_empty());

        let mut bindings = locked_payment_bindings(
            &e_fees_core::models::SeenFeeState::of(stored).with_schedule_of(stored),
            data.remove("payment_schedule").unwrap_or_default(),
        );
        if !changes.is_empty() {
            bindings.insert(
                "change_entity_id".into(),
                serde_json::Value::String(id.to_string()),
            );
            bindings.insert(
                "change_entity_name".into(),
                serde_json::Value::String(stored.number.clone()),
            );
            bindings.insert(
                "change_user".into(),
                serde_json::Value::String("desktop".into()),
            );
            bindings.insert(
                "changes".into(),
                e_fees_core::models::field_changes_json(&changes),
            );
        }

        info!("Executing locked-fee payment status update (transaction)");
        let mut response = self.query_bind_map(&query, bindings).await?;
        if let Some(err) = first_statement_error(response.take_errors().into_iter().collect()) {
            error!("locked-fee payment status update failed: {}", err);
            return Err(map_fee_changed(err));
        }
        let mut fees: Vec<Fee> = response.take(select_slot)?;
        Ok(fees.pop())
    }

    /// Explicitly release a fee's stage lock and log it to `activity_log` in
    /// one transaction, so an unlock is never unlogged. Errors if the fee is
    /// not locked.
    pub async fn unlock_fee_stage(
        &self,
        id: &str,
        reason: &str,
        user: &str,
    ) -> Result<Option<Fee>, Error> {
        let id = id.strip_prefix("fee:").unwrap_or(id);
        validate_record_id(id, "fee_id")?;

        let mut existing = self
            .query(&format!(
                "SELECT * OMIT import_source FROM fee:{id};",
                id = id
            ))
            .await?;
        let current: Vec<Fee> = existing.take(0)?;
        let Some(fee) = current.into_iter().next() else {
            return Ok(None);
        };
        e_fees_core::models::stage_unlock_check(fee.is_stage_locked(), reason)
            .map_err(|m| Error::thrown(m.to_string()))?;

        let mut bindings = serde_json::Map::new();
        bindings.insert(
            "entity_id".into(),
            serde_json::Value::String(id.to_string()),
        );
        bindings.insert(
            "entity_name".into(),
            serde_json::Value::String(fee.number.clone()),
        );
        bindings.insert(
            "description".into(),
            serde_json::Value::String(e_fees_core::models::stage_unlock_description(
                &fee.number,
                reason,
            )),
        );
        bindings.insert("user".into(), serde_json::Value::String(user.to_string()));

        // Same transaction the HTTP API runs (shared in e-fees-core).
        let query = e_fees_core::models::stage_unlock_transaction(id);
        self.query_bind_map(&query, bindings).await?.check()?;

        let mut after = self
            .query(&format!(
                "SELECT * OMIT import_source FROM fee:{id};",
                id = id
            ))
            .await?;
        let updated: Vec<Fee> = after.take(0)?;
        Ok(updated.into_iter().next())
    }

    // ==================== Batch Operations ====================

    /// Delete multiple records from a table by their IDs.
    /// Table name is validated against an allowlist. IDs are parameterized.
    pub async fn batch_delete(
        &self,
        table: &str,
        ids: &[String],
    ) -> Result<Vec<serde_json::Value>, Error> {
        Self::validate_table_name(table)?;
        if ids.is_empty() {
            return Ok(vec![]);
        }

        let omit_clause = if table == "fee" {
            " OMIT import_source"
        } else {
            ""
        };
        let query = format!(
            "SELECT *{omit_clause} FROM {table} WHERE meta::id(id) IN $ids; \
             DELETE FROM {table} WHERE meta::id(id) IN $ids;",
            table = table,
            omit_clause = omit_clause,
        );

        let ids_value = serde_json::to_value(ids).unwrap_or(serde_json::json!([]));
        let mut response = self.query_bind(&query, ("ids", ids_value)).await?;
        let result: Vec<serde_json::Value> = response.take(0)?;
        Ok(result)
    }

    /// Update the status field of multiple records in a table.
    /// Table name is validated against an allowlist. Status is parameterized.
    pub async fn batch_update_status(
        &self,
        table: &str,
        ids: &[String],
        status: &str,
    ) -> Result<usize, Error> {
        Self::validate_table_name(table)?;
        if ids.is_empty() {
            return Ok(0);
        }

        let (query, slot) = build_batch_status_query(table, status);

        let mut bindings = serde_json::Map::new();
        bindings.insert(
            "status".into(),
            serde_json::Value::String(status.to_string()),
        );
        bindings.insert(
            "ids".into(),
            serde_json::to_value(ids).unwrap_or(serde_json::json!([])),
        );

        let mut response = self.query_bind_map(&query, bindings).await?;
        if let Some(err) = first_statement_error(response.take_errors().into_iter().collect()) {
            error!("batch status update failed: {}", err);
            return Err(err);
        }
        let result: Vec<serde_json::Value> = response.take(slot)?;
        Ok(result.len())
    }

    /// Validate table name against allowlist to prevent injection.
    fn validate_table_name(table: &str) -> Result<(), Error> {
        match table {
            "projects" | "company" | "contacts" | "fee" => Ok(()),
            _ => Err(Error::thrown(format!("Invalid table name: {}", table))),
        }
    }

    // ==================== Country/Reference Operations ====================

    /// Resolve a country name/code/alias to its canonical record using the fn::resolve_country function.
    /// Returns None if no match is found.
    pub async fn resolve_country(&self, input: &str) -> Result<Option<serde_json::Value>, Error> {
        let query = "RETURN fn::resolve_country($input);";
        let mut response = self.query_bind(query, ("input", input.to_string())).await?;
        let result: Option<serde_json::Value> = response.take(0)?;
        Ok(result)
    }

    pub async fn search_countries(&self, query_str: &str) -> Result<Vec<serde_json::Value>, Error> {
        // Validate input length
        if query_str.is_empty() || query_str.len() > 50 {
            info!("Country search query invalid or too long, returning empty results");
            return Ok(vec![]);
        }

        // Use parameterized query to prevent SQL injection
        let search_query = r#"
            SELECT name, name_formal, name_official, code, code_alt, dial_code
            FROM country
            WHERE (name IS NOT NONE AND string::lower(name) CONTAINS string::lower($search))
               OR (name_formal IS NOT NONE AND string::lower(name_formal) CONTAINS string::lower($search))
               OR (name_official IS NOT NONE AND string::lower(name_official) CONTAINS string::lower($search))
               OR (code IS NOT NONE AND string::lower(code) CONTAINS string::lower($search))
               OR (code_alt IS NOT NONE AND string::lower(code_alt) CONTAINS string::lower($search))
               OR (dial_code IS NOT NONE AND string::contains(dial_code, $search))
            ORDER BY name ASC
            LIMIT 15
        "#;

        info!("Executing country search query with parameterized binding");

        let mut response = self
            .query_bind(search_query, ("search", query_str.to_string()))
            .await?;
        response.take(0)
    }
}

#[cfg(test)]
mod batch_tests {
    use super::DatabaseClient;

    // validate_table_name() is the only injection guard between the frontend's
    // free-text `entityType` -> TABLE_MAP lookup (src/lib/api/batch.ts) and the
    // batch_delete/batch_update_status queries, which interpolate `table` directly
    // into the SQL string (ids and status are parameterized separately). It had
    // zero test coverage before this file.

    #[test]
    fn accepts_every_allowlisted_table() {
        for table in ["projects", "company", "contacts", "fee"] {
            assert!(
                DatabaseClient::validate_table_name(table).is_ok(),
                "{table} should be allowlisted"
            );
        }
    }

    #[test]
    fn rejects_a_table_not_on_the_allowlist() {
        let result = DatabaseClient::validate_table_name("activity_log");
        assert!(result.is_err(), "activity_log is not batch-operable");
    }

    #[test]
    fn rejects_sql_injection_attempts() {
        for attempt in [
            "projects; DROP TABLE projects;",
            "projects WHERE 1=1",
            "projects UNION SELECT * FROM company",
            "",
        ] {
            assert!(
                DatabaseClient::validate_table_name(attempt).is_err(),
                "{attempt:?} must be rejected"
            );
        }
    }

    #[test]
    fn rejects_case_variants_of_a_valid_table() {
        // The allowlist match is exact - "Projects"/"PROJECTS" must not slip
        // through as equivalent to "projects".
        assert!(DatabaseClient::validate_table_name("Projects").is_err());
        assert!(DatabaseClient::validate_table_name("PROJECTS").is_err());
    }

    #[test]
    fn fee_batch_status_persists_the_lock_before_the_status_moves() {
        use super::build_batch_status_query;
        // Move out of Sent: legacy lock write first, then the status UPDATE (slot 1).
        let (q, slot) = build_batch_status_query("fee", "Negotiation");
        let lock = q
            .find("SET stage_locked = true WHERE meta::id(id) IN $ids")
            .unwrap();
        let status = q.find("SET status = $status").unwrap();
        assert!(lock < status, "{q}");
        assert_eq!(slot, 2);
        // Move INTO Sent/Accepted: also re-engages the lock (slot 2).
        let (q, slot) = build_batch_status_query("fee", "Sent");
        assert_eq!(slot, 3, "{q}");
        assert!(q.contains("AND status != $status"), "{q}");
        // Other tables are untouched.
        let (q, slot) = build_batch_status_query("projects", "Sent");
        assert_eq!(slot, 1);
        assert!(!q.contains("stage_locked"), "{q}");
    }
}

#[cfg(test)]
mod lock_transaction_tests {
    use super::{build_batch_status_query, build_update_fee_transaction, first_statement_error};

    #[test]
    fn locked_payment_status_write_is_one_guarded_transaction() {
        let (q, slot) = super::build_locked_payment_transaction("k1", true);
        assert!(q.starts_with("BEGIN TRANSACTION;"), "{q}");
        assert!(q.trim_end().ends_with("COMMIT TRANSACTION;"), "{q}");
        let g = q.find("THROW").unwrap();
        let m = q.find("MERGE $data").unwrap();
        let l = q.find("CREATE activity_log").unwrap();
        assert!(g < m && m < l, "{q}");
        assert!(!q.contains("pricing"), "only the schedule is merged: {q}");
        assert_eq!(slot, 6);
        let (q, slot) = super::build_locked_payment_transaction("k1", false);
        assert!(!q.contains("activity_log"), "{q}");
        assert_eq!(slot, 5);
    }

    #[test]
    fn update_fee_is_one_transaction_with_the_lock_before_the_merge() {
        let lock = e_fees_core::models::lock_legacy_issued_statement("k1");
        let (q, slot) = build_update_fee_transaction("k1", "", "", &lock, "");
        assert!(q.starts_with("BEGIN TRANSACTION;"), "{q}");
        assert!(q.trim_end().ends_with("COMMIT TRANSACTION;"), "{q}");
        let l = q.find("SET stage_locked = true WHERE").unwrap();
        let m = q.find("MERGE $data").unwrap();
        assert!(l < m, "{q}");
        // BEGIN, lock, MERGE, relinks, SELECT.
        assert_eq!(slot, 4);
        let (_, with_both) = build_update_fee_transaction(
            "k1",
            "guard; ",
            "UPDATE fee:k1 SET a = 1; ",
            &lock,
            "CREATE x; ",
        );
        assert_eq!(with_both, 7);
    }

    #[test]
    fn fee_changed_marker_becomes_a_reload_message_and_other_errors_pass_through() {
        use super::map_fee_changed;
        let changed = surrealdb::Error::thrown(format!(
            "An error occurred: {}",
            e_fees_core::models::FEE_CHANGED_MARKER
        ));
        let msg = map_fee_changed(changed).to_string();
        assert!(msg.contains("Reload the fee"), "{msg}");
        assert!(!msg.contains("efees:"), "{msg}");
        let other = surrealdb::Error::thrown("something else".to_string());
        assert!(map_fee_changed(other)
            .to_string()
            .contains("something else"));
    }

    #[test]
    fn batch_status_is_one_transaction_and_the_status_update_is_the_last_statement() {
        let (q, slot) = build_batch_status_query("fee", "Negotiation");
        assert!(q.starts_with("BEGIN TRANSACTION;"), "{q}");
        assert!(q.trim_end().ends_with("COMMIT TRANSACTION;"), "{q}");
        assert_eq!(slot, 2);
    }

    #[test]
    fn first_statement_error_skips_the_cancelled_echo_and_is_none_when_clean() {
        assert!(first_statement_error(vec![]).is_none());
        let real = surrealdb::Error::thrown("lock statement failed".to_string());
        let echo = surrealdb::Error::thrown(
            "The query was not executed due to a cancelled transaction".to_string(),
        );
        let picked = first_statement_error(vec![(3, echo), (1, real)]).unwrap();
        assert!(
            picked.to_string().contains("lock statement failed"),
            "{picked}"
        );
    }

    #[test]
    fn first_statement_error_skips_the_failed_transaction_echo_on_earlier_statements() {
        // 4.1.0 reports the echo for statements before the THROW as well, so the
        // lowest-numbered error is not the root cause.
        let echo = || {
            surrealdb::Error::thrown(
                "The query was not executed due to a failed transaction".to_string(),
            )
        };
        let real = surrealdb::Error::thrown("efees:fee_changed".to_string());
        let picked = first_statement_error(vec![(1, echo()), (2, real), (4, echo())]).unwrap();
        assert!(picked.to_string().contains("efees:fee_changed"), "{picked}");
    }

    // --- scratch-instance tests (ignored): a THROWAWAY local SurrealDB only:
    //   ~/.surrealdb/surreal start memory -u root -p root --bind 127.0.0.1:18765
    //   EFEES_SCRATCH_SURREAL=127.0.0.1:18765 cargo test -p app --lib -- --ignored scratch_ --test-threads=1
    async fn scratch_db() -> surrealdb::Surreal<surrealdb::engine::remote::ws::Client> {
        use surrealdb::engine::remote::ws::Ws;
        use surrealdb::opt::auth::Root;
        let addr = std::env::var("EFEES_SCRATCH_SURREAL").expect("EFEES_SCRATCH_SURREAL");
        let db = surrealdb::Surreal::new::<Ws>(addr.as_str()).await.unwrap();
        db.signin(Root {
            username: "root".to_string(),
            password: "root".to_string(),
        })
        .await
        .unwrap();
        db.use_ns("scratch")
            .use_db("lockcheck_desktop")
            .await
            .unwrap();
        db.query("DEFINE TABLE IF NOT EXISTS fee SCHEMALESS;")
            .await
            .unwrap()
            .check()
            .unwrap();
        db
    }

    async fn seed(db: &surrealdb::Surreal<surrealdb::engine::remote::ws::Client>, key: &str) {
        db.query(format!(
            "DELETE fee:{key}; CREATE fee:{key} SET name = 'n', status = 'Sent', \
             project_id = type::record('projects', 'p'), company_id = type::record('company', 'c'), \
             contact_id = type::record('contacts', 'k');"
        ))
        .await
        .unwrap()
        .check()
        .unwrap();
    }

    async fn row(
        db: &surrealdb::Surreal<surrealdb::engine::remote::ws::Client>,
        key: &str,
    ) -> serde_json::Value {
        let mut r = db
            .query(format!("SELECT status, stage_locked FROM fee:{key};"))
            .await
            .unwrap();
        let rows: Vec<serde_json::Value> = r.take(0).unwrap();
        rows.into_iter().next().unwrap()
    }

    fn binds(
        q: surrealdb::method::Query<'_, surrealdb::engine::remote::ws::Client>,
    ) -> surrealdb::method::Query<'_, surrealdb::engine::remote::ws::Client> {
        q.bind(("data", serde_json::json!({ "status": "Negotiation" })))
            .bind(("project_key", "p".to_string()))
            .bind(("company_id", "c".to_string()))
            .bind(("contact_id", "k".to_string()))
    }

    #[tokio::test]
    #[ignore]
    async fn scratch_failing_lock_statement_aborts_the_desktop_update() {
        let db = scratch_db().await;
        seed(&db, "ft_fail").await;
        // Inject a lock statement that fails: the status MERGE must not run.
        let (q, _) =
            build_update_fee_transaction("ft_fail", "", "", "THROW 'injected lock failure';", "");
        let mut response = binds(db.query(q.as_str())).await.unwrap();
        let err = first_statement_error(response.take_errors().into_iter().collect())
            .expect("the failed lock statement is reported");
        assert!(err.to_string().contains("injected lock failure"), "{err}");
        let after = row(&db, "ft_fail").await;
        assert_eq!(after["status"], "Sent", "status did not change: {after}");
        assert!(after.get("stage_locked").is_none() || after["stage_locked"].is_null());

        // Control: with the real lock statement the same update commits, and the
        // legacy Sent fee keeps its lock as it moves to Negotiation.
        let lock = e_fees_core::models::lock_legacy_issued_statement("ft_fail");
        let (q, slot) = build_update_fee_transaction("ft_fail", "", "", &lock, "");
        let mut response = binds(db.query(q.as_str())).await.unwrap();
        assert!(first_statement_error(response.take_errors().into_iter().collect()).is_none());
        let rows: Vec<serde_json::Value> = response.take(slot).unwrap();
        assert_eq!(rows.len(), 1);
        let after = row(&db, "ft_fail").await;
        assert_eq!(after["status"], "Negotiation");
        assert_eq!(after["stage_locked"], true);
    }

    #[tokio::test]
    #[ignore]
    async fn scratch_batch_status_keeps_the_lock_on_legacy_fees() {
        let db = scratch_db().await;
        seed(&db, "ft_batch").await;
        let (q, slot) = build_batch_status_query("fee", "Rejected");
        let mut response = db
            .query(q.as_str())
            .bind(("status", "Rejected".to_string()))
            .bind(("ids", vec!["ft_batch".to_string()]))
            .await
            .unwrap();
        assert!(first_statement_error(response.take_errors().into_iter().collect()).is_none());
        let rows: Vec<serde_json::Value> = response.take(slot).unwrap();
        assert_eq!(rows.len(), 1);
        let after = row(&db, "ft_batch").await;
        assert_eq!(after["status"], "Rejected");
        assert_eq!(after["stage_locked"], true);
    }

    #[tokio::test]
    #[ignore]
    async fn scratch_desktop_second_writer_is_refused_and_stores_nothing() {
        use e_fees_core::models::{
            seen_state_guard_statement, Revision, SeenFeeState, LOCKED_REVISION_EDIT_LOG_STATEMENT,
        };
        let db = scratch_db().await;
        let key = "ft_race";
        db.query(format!(
            "DEFINE TABLE IF NOT EXISTS activity_log SCHEMALESS; \
             DELETE fee:{key}; DELETE activity_log WHERE entity_id = '{key}'; \
             CREATE fee:{key} SET name = 'orig', number = 'S-1', rev = 1, status = 'Sent', \
             time = {{ created_at: time::now(), updated_at: time::now() }}, revisions = [{{ revision_number: 1, revision_date: 'd', author_email: 'a@b.c', author_name: 'A', notes: 'n' }}], \
             project_id = type::record('projects', 'p'), company_id = type::record('company', 'c'), \
             contact_id = type::record('contacts', 'k');"
        ))
        .await
        .unwrap()
        .check()
        .unwrap();
        db.query("DEFINE TABLE IF NOT EXISTS activity_log SCHEMALESS;")
            .await
            .unwrap();

        // Both desktop writers read the same stored fee (1 revision) and plan
        // revision 2; each builds the same transaction the app builds.
        let seen_updated_at: String = {
            let mut r = db
                .query(format!(
                    "SELECT VALUE <string> time.updated_at FROM fee:{key};"
                ))
                .await
                .unwrap();
            let v: Vec<String> = r.take(0).unwrap();
            v[0].clone()
        };
        let seen = SeenFeeState {
            status: "Sent".into(),
            lock: serde_json::json!("unset"),
            revision_count: 1,
            revision_max: 1,
            updated_at: seen_updated_at.clone(),
            schedule: None,
        };
        let guard = format!("{} ", seen_state_guard_statement(key));
        let lock = e_fees_core::models::lock_legacy_issued_statement(key);
        let log = format!("{LOCKED_REVISION_EDIT_LOG_STATEMENT} ");
        let (q, slot) = build_update_fee_transaction(key, &guard, "", &lock, &log);

        let run = |marker: &'static str| {
            let db = db.clone();
            let q = q.clone();
            let seen = seen.clone();
            async move {
                let revisions = serde_json::json!([
                    { "revision_number": 1, "revision_date": "d", "author_email": "a@b.c", "author_name": "A", "notes": "n" },
                    { "revision_number": 2, "revision_date": "now", "author_email": "", "author_name": "", "notes": marker }
                ]);
                let _ = Revision::new(2, "", "", marker);
                let mut query = db
                    .query(q.as_str())
                    .bind((
                        "data",
                        serde_json::json!({ "name": marker, "revisions": revisions }),
                    ))
                    .bind(("project_key", "p".to_string()))
                    .bind(("company_id", "c".to_string()))
                    .bind(("contact_id", "k".to_string()))
                    .bind(("entity_id", key.to_string()))
                    .bind(("entity_name", "S-1".to_string()))
                    .bind(("description", format!("edit {marker}")))
                    .bind(("old_value", "revision 1".to_string()))
                    .bind(("new_value", "revision 2".to_string()))
                    .bind(("user", "desktop".to_string()));
                for (name, value) in seen.bindings() {
                    query = query.bind((name, value));
                }
                let mut response = query.await.unwrap();
                first_statement_error(response.take_errors().into_iter().collect())
            }
        };

        assert!(run("AAA").await.is_none(), "first writer commits");
        let err = run("BBB").await.expect("second writer is refused");
        assert!(super::map_fee_changed(err)
            .to_string()
            .contains("Reload the fee"));
        let _ = slot;

        let mut r = db
            .query(format!("SELECT name, revisions FROM fee:{key};"))
            .await
            .unwrap();
        let rows: Vec<serde_json::Value> = r.take(0).unwrap();
        let dump = rows[0].to_string();
        assert!(dump.contains("AAA"), "{dump}");
        assert!(
            !dump.contains("BBB"),
            "nothing of the loser's payload: {dump}"
        );
        assert_eq!(rows[0]["revisions"].as_array().unwrap().len(), 2);
        let mut r = db
            .query("SELECT count() AS n FROM activity_log WHERE entity_id = $k GROUP ALL;")
            .bind(("k", key.to_string()))
            .await
            .unwrap();
        let rows: Vec<serde_json::Value> = r.take(0).unwrap();
        assert_eq!(rows[0]["n"], 1, "exactly one audit row");
    }

    /// Seed a locked (Sent) fee with two pending payment lines.
    async fn seed_locked_with_schedule(
        db: &surrealdb::Surreal<surrealdb::engine::remote::ws::Client>,
        key: &str,
    ) {
        db.query(format!(
            "DELETE fee:{key}; \
             CREATE fee:{key} SET name = 'n', number = 'S-9', status = 'Sent', stage_locked = true, \
             revisions = [], \
             time = {{ created_at: time::now(), updated_at: time::now() }}, \
             payment_schedule = {{ entries: [ \
               {{ id: 'p1', amount: 1000.0, status: 'pending' }}, \
               {{ id: 'p2', amount: 9000.0, status: 'pending' }} ], \
               total_invoiced: 0.0, total_paid: 0.0, total_outstanding: 10000.0 }};"
        ))
        .await
        .unwrap()
        .check()
        .unwrap();
    }

    /// What a desktop writer holds after reading the fee: the seen state with
    /// the schedule and row version, exactly as `write_locked_payment_status`
    /// builds it (from a stored row instead of a typed Fee).
    async fn read_seen(
        db: &surrealdb::Surreal<surrealdb::engine::remote::ws::Client>,
        key: &str,
    ) -> e_fees_core::models::SeenFeeState {
        let mut r = db
            .query(format!(
                "SELECT VALUE <string> time.updated_at FROM fee:{key}; \
                 SELECT VALUE payment_schedule FROM fee:{key};"
            ))
            .await
            .unwrap();
        let updated: Vec<String> = r.take(0).unwrap();
        let schedule: Vec<serde_json::Value> = r.take(1).unwrap();
        e_fees_core::models::SeenFeeState {
            status: "Sent".into(),
            lock: serde_json::json!(true),
            revision_count: 0,
            revision_max: 0,
            updated_at: updated[0].clone(),
            schedule: Some(schedule[0].clone()),
        }
    }

    /// Run a desktop locked-payment write; Some(err) when the transaction failed.
    async fn desktop_payment_write(
        db: &surrealdb::Surreal<surrealdb::engine::remote::ws::Client>,
        key: &str,
        seen: &e_fees_core::models::SeenFeeState,
        schedule: serde_json::Value,
    ) -> Option<surrealdb::Error> {
        let (q, _slot) = super::build_locked_payment_transaction(key, false);
        let mut query = db.query(q.as_str());
        for (k, v) in super::locked_payment_bindings(seen, schedule) {
            query = query.bind((k, v));
        }
        let mut response = query.await.unwrap();
        first_statement_error(response.take_errors().into_iter().collect())
    }

    fn schedule_with(p1: &str, p2: &str, p2_amount: f64) -> serde_json::Value {
        serde_json::json!({ "entries": [
            { "id": "p1", "amount": 1000.0, "status": p1 },
            { "id": "p2", "amount": p2_amount, "status": p2 } ],
            "total_invoiced": 0.0, "total_paid": 0.0, "total_outstanding": 10000.0 })
    }

    async fn schedule_row(
        db: &surrealdb::Surreal<surrealdb::engine::remote::ws::Client>,
        key: &str,
    ) -> serde_json::Value {
        let mut r = db
            .query(format!("SELECT VALUE payment_schedule FROM fee:{key};"))
            .await
            .unwrap();
        let v: Vec<serde_json::Value> = r.take(0).unwrap();
        v[0].clone()
    }

    // B1: two writers read the same schedule; the first marks p2 paid and
    // commits; the second (planned from the old read: p1 paid, p2 pending)
    // must be refused, and p2 stays paid.
    #[tokio::test]
    #[ignore]
    async fn scratch_desktop_locked_payment_second_writer_is_refused() {
        let db = scratch_db().await;
        let key = "ft_pay_b1";
        seed_locked_with_schedule(&db, key).await;
        let seen_a = read_seen(&db, key).await;
        let seen_b = read_seen(&db, key).await;

        assert!(
            desktop_payment_write(&db, key, &seen_b, schedule_with("pending", "paid", 9000.0))
                .await
                .is_none(),
            "first writer commits"
        );
        let err =
            desktop_payment_write(&db, key, &seen_a, schedule_with("paid", "pending", 9000.0))
                .await
                .expect("second writer is refused");
        assert!(super::map_fee_changed(err)
            .to_string()
            .contains("Reload the fee"));
        let row = schedule_row(&db, key).await;
        assert_eq!(row["entries"][1]["status"], "paid", "{row}");
        assert_eq!(row["entries"][0]["status"], "pending", "{row}");
    }

    // B2: a writer reads, then someone unlocks, changes p2's amount and
    // re-locks (Draft then Sent). The old amount must not come back.
    #[tokio::test]
    #[ignore]
    async fn scratch_desktop_locked_payment_old_amount_does_not_come_back() {
        for bump_updated_at in [true, false] {
            let db = scratch_db().await;
            let key = format!("ft_pay_b2_{bump_updated_at}");
            seed_locked_with_schedule(&db, &key).await;
            let seen = read_seen(&db, &key).await;

            let bump = if bump_updated_at {
                ", time.updated_at = time::now()"
            } else {
                ""
            };
            db.query(format!(
                "UPDATE fee:{key} SET stage_locked = false, status = 'Draft'{bump}; \
                 UPDATE fee:{key} SET payment_schedule.entries[1].amount = 9500.0{bump}; \
                 UPDATE fee:{key} SET status = 'Sent', stage_locked = true{bump};"
            ))
            .await
            .unwrap()
            .check()
            .unwrap();

            let err =
                desktop_payment_write(&db, &key, &seen, schedule_with("paid", "pending", 9000.0))
                    .await
                    .unwrap_or_else(|| {
                        panic!("stale write must be refused (bump={bump_updated_at})")
                    });
            let raw = format!("{err:?}");
            assert!(
                super::map_fee_changed(err)
                    .to_string()
                    .contains("Reload the fee"),
                "bump={bump_updated_at}: refused, but with: {raw}"
            );
            let row = schedule_row(&db, &key).await;
            assert_eq!(
                row["entries"][1]["amount"], 9500.0,
                "bump={bump_updated_at}: {row}"
            );
            assert_eq!(
                row["entries"][0]["status"], "pending",
                "bump={bump_updated_at}: {row}"
            );
        }
    }
}
