//! Health routes for axum — /health, /api/health, /help, /openapi.json
//!
//! Provides `health_router()` returning a `Router<Arc<AxumHealthState>>`.
//! `health_router_with_meta()` adds optional `/help` metadata (description,
//! config_file, config_schema) without changing [`AxumHealthState`].
//! Dependencies are checked on-request (async), not via a background thread.

use axum::{Router, extract::State, http::StatusCode, response::Json, routing::get};
use chrono::Utc;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use crate::health::{DependencyStatus, EndpointInfo, HelpResponse, compute_status};

// ------------------------------------------------------------------
// State
// ------------------------------------------------------------------

/// Checker signature: async fn returning (is_ok: bool, latency_ms: f64)
type CheckerFn = Box<dyn Fn() -> Pin<Box<dyn Future<Output = (bool, f64)> + Send>> + Send + Sync>;

/// Shared state for axum health routes.
pub struct AxumHealthState {
    pub started_at: Instant,
    pub version: String,
    pub service_name: String,
    /// (name, is_critical, checker_fn)
    pub dep_checkers: Vec<(String, bool, CheckerFn)>,
    pub endpoints: Vec<EndpointInfo>,
}

// ------------------------------------------------------------------
// Router
// ------------------------------------------------------------------

/// Build the health router. Caller provides `Arc<AxumHealthState>` via `.with_state(...)`.
pub fn health_router() -> Router<Arc<AxumHealthState>> {
    build_router(None)
}

/// Optional service metadata for `/help` and `/openapi.json`, matching the actix
/// adapter's `AppState` fields. Supplying it via [`health_router_with_meta`] adds
/// `description`, `config_file` and `config_schema` to `/help`.
#[derive(Clone, Debug, Default)]
pub struct HelpMeta {
    pub description: String,
    /// Path of the active config file.
    pub config_file: String,
    /// Config schema; `/help` returns null when absent.
    pub config_schema: Option<Value>,
}

/// Like [`health_router`], with `/help` and `/openapi.json` carrying `meta`.
pub fn health_router_with_meta(meta: HelpMeta) -> Router<Arc<AxumHealthState>> {
    build_router(Some(Arc::new(meta)))
}

fn build_router(meta: Option<Arc<HelpMeta>>) -> Router<Arc<AxumHealthState>> {
    let help_meta = meta.clone();
    Router::new()
        .route("/health", get(health_handler))
        .route("/api/health", get(health_handler))
        .route(
            "/help",
            get(move |State(state): State<Arc<AxumHealthState>>| {
                let meta = help_meta.clone();
                async move { help_handler(&state, meta.as_deref()) }
            }),
        )
        .route(
            "/openapi.json",
            get(move |State(state): State<Arc<AxumHealthState>>| {
                let meta = meta.clone();
                async move { openapi_handler(&state, meta.as_deref()) }
            }),
        )
}

// ------------------------------------------------------------------
// Handlers
// ------------------------------------------------------------------

async fn health_handler(State(state): State<Arc<AxumHealthState>>) -> (StatusCode, Json<Value>) {
    // Run all dep checkers concurrently
    let futures: Vec<_> = state
        .dep_checkers
        .iter()
        .map(|(name, critical, checker)| {
            let name = name.clone();
            let critical = *critical;
            let fut = checker();
            async move {
                let (ok, latency_ms) = fut.await;
                (
                    name,
                    critical,
                    DependencyStatus {
                        status: if ok {
                            "ok".to_string()
                        } else {
                            "error".to_string()
                        },
                        latency_ms,
                    },
                )
            }
        })
        .collect();

    let results = futures::future::join_all(futures).await;

    // Build deps map and critical-names slice
    let mut deps: HashMap<String, DependencyStatus> = HashMap::new();
    let mut critical_names: Vec<String> = Vec::new();
    for (name, critical, status) in results {
        if critical {
            critical_names.push(name.clone());
        }
        deps.insert(name, status);
    }

    let critical_refs: Vec<&str> = critical_names.iter().map(String::as_str).collect();
    let (status_str, is_error) = compute_status(&deps, &critical_refs);

    let uptime = state.started_at.elapsed().as_secs_f64();
    let checked_at = Utc::now().to_rfc3339();

    let dependencies_json: HashMap<String, Value> = deps
        .into_iter()
        .map(|(name, ds)| {
            (
                name,
                json!({ "status": ds.status, "latency_ms": ds.latency_ms }),
            )
        })
        .collect();

    let body = json!({
        "status": status_str,
        "version": state.version,
        "uptime": uptime,
        "checked_at": checked_at,
        "dependencies": dependencies_json,
    });

    let http_status = if is_error {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::OK
    };

    (http_status, Json(body))
}

fn help_handler(state: &AxumHealthState, meta: Option<&HelpMeta>) -> Json<Value> {
    let response = HelpResponse {
        service: state.service_name.clone(),
        version: state.version.clone(),
        endpoints: state.endpoints.clone(),
    };
    let mut body = json!(response);
    if let Some(meta) = meta {
        body["description"] = json!(meta.description);
        body["config_file"] = json!(meta.config_file);
        body["config_schema"] = meta.config_schema.clone().unwrap_or(Value::Null);
    }
    Json(body)
}

fn openapi_handler(state: &AxumHealthState, meta: Option<&HelpMeta>) -> Json<Value> {
    let description = meta.map_or("", |m| m.description.as_str());
    Json(json!({
        "openapi": "3.0.0",
        "info": {
            "title": state.service_name,
            "version": state.version,
            "description": description,
        },
        "paths": {
            "/health": {
                "get": {
                    "summary": "Health check",
                    "tags": ["health"],
                    "responses": {
                        "200": {
                            "description": "Service healthy or degraded",
                            "content": {"application/json": {"schema": health_response_schema()}}
                        },
                        "503": {
                            "description": "Critical dependency down",
                            "content": {"application/json": {"schema": health_response_schema()}}
                        }
                    }
                }
            },
            "/api/health": {
                "get": {
                    "summary": "Health check (alias)",
                    "tags": ["health"],
                    "responses": {
                        "200": {"description": "Service healthy or degraded"},
                        "503": {"description": "Critical dependency down"}
                    }
                }
            },
            "/help": {
                "get": {
                    "summary": "API documentation",
                    "tags": ["help"],
                    "responses": {
                        "200": {"description": "Service info and endpoint listing"}
                    }
                }
            },
            "/openapi.json": {
                "get": {
                    "summary": "OpenAPI specification",
                    "tags": ["docs"],
                    "responses": {
                        "200": {"description": "OpenAPI 3.0 JSON spec"}
                    }
                }
            }
        }
    }))
}

fn health_response_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "status": {"type": "string", "enum": ["ok", "degraded", "error"]},
            "version": {"type": "string"},
            "uptime": {"type": "number"},
            "checked_at": {"type": "string", "format": "date-time"},
            "dependencies": {
                "type": "object",
                "additionalProperties": {
                    "type": "object",
                    "properties": {
                        "status": {"type": "string"},
                        "latency_ms": {"type": "number"}
                    }
                }
            }
        }
    })
}
