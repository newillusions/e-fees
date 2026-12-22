//! Health routes for Actix-web — /health, /api/health, /help, /openapi.json
//!
//! Provides a `configure_health_routes` function to register routes on an
//! Actix `ServiceConfig`. Shared state is passed via `web::Data<AppState>`.

use actix_web::{HttpResponse, web};
use chrono::Utc;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Instant;

/// Shared application state for health routes.
pub struct AppState {
    pub service_name: String,
    pub version: String,
    pub description: String,
    pub config_file: String,
    pub config_schema: Option<Value>,
    pub start_time: Instant,
    /// Current dependency check results: name → {status, latency_ms}
    pub dep_results: Arc<RwLock<HashMap<String, Value>>>,
    /// ISO-8601 timestamp of the last dependency check
    pub checked_at: Arc<RwLock<String>>,
    /// Names of critical dependencies (their failure → "error" status + 503)
    pub critical_deps: Vec<String>,
}

/// Register health routes on the given `ServiceConfig`.
pub fn configure_health_routes(cfg: &mut web::ServiceConfig) {
    cfg.service(web::resource("/health").route(web::get().to(health_handler)))
        .service(web::resource("/api/health").route(web::get().to(health_handler)))
        .service(web::resource("/help").route(web::get().to(help_handler)))
        .service(web::resource("/openapi.json").route(web::get().to(openapi_handler)));
}

/// GET /health and GET /api/health
async fn health_handler(state: web::Data<AppState>) -> HttpResponse {
    let (body, status_code) = build_health_response(&state);
    if status_code == 503 {
        HttpResponse::ServiceUnavailable().json(body)
    } else {
        HttpResponse::Ok().json(body)
    }
}

/// GET /help
async fn help_handler(state: web::Data<AppState>) -> HttpResponse {
    let endpoints = vec![
        json!({"method": "GET", "path": "/health", "description": "Health check with dependency status"}),
        json!({"method": "GET", "path": "/api/health", "description": "Health check alias"}),
        json!({"method": "GET", "path": "/help", "description": "API documentation and service info"}),
        json!({"method": "GET", "path": "/openapi.json", "description": "OpenAPI 3.0 specification"}),
    ];

    let mut body = json!({
        "service": state.service_name,
        "version": state.version,
        "description": state.description,
        "config_file": state.config_file,
        "endpoints": endpoints,
    });

    if let Some(schema) = &state.config_schema {
        body["config_schema"] = schema.clone();
    } else {
        body["config_schema"] = Value::Null;
    }

    HttpResponse::Ok().json(body)
}

/// GET /openapi.json
async fn openapi_handler(state: web::Data<AppState>) -> HttpResponse {
    let spec = json!({
        "openapi": "3.0.0",
        "info": {
            "title": state.service_name,
            "version": state.version,
            "description": state.description,
        },
        "paths": {
            "/health": {
                "get": {
                    "summary": "Health check",
                    "tags": ["health"],
                    "responses": {
                        "200": {
                            "description": "Service healthy or degraded",
                            "content": {
                                "application/json": {
                                    "schema": health_response_schema()
                                }
                            }
                        },
                        "503": {
                            "description": "Critical dependency down",
                            "content": {
                                "application/json": {
                                    "schema": health_response_schema()
                                }
                            }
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
    });

    HttpResponse::Ok().json(spec)
}

// ------------------------------------------------------------------
// Internal helpers
// ------------------------------------------------------------------

fn build_health_response(state: &AppState) -> (Value, u16) {
    let dep_snapshot = state.dep_results.read().unwrap().clone();
    let checked_at = state.checked_at.read().unwrap().clone();
    let uptime = state.start_time.elapsed().as_secs_f64();

    let status = compute_status(&dep_snapshot, &state.critical_deps);

    let dependencies: Value = json!(dep_snapshot
        .iter()
        .map(|(name, result)| {
            (
                name.clone(),
                json!({
                    "status": result.get("status").and_then(|s| s.as_str()).unwrap_or("unknown"),
                    "latency_ms": result.get("latency_ms").and_then(|l| l.as_f64()).unwrap_or(0.0),
                }),
            )
        })
        .collect::<HashMap<_, _>>());

    let body = json!({
        "status": status,
        "version": state.version,
        "uptime": uptime,
        "checked_at": checked_at,
        "dependencies": dependencies,
    });

    let http_status = if status == "error" { 503 } else { 200 };
    (body, http_status)
}

fn compute_status(dep_results: &HashMap<String, Value>, critical_deps: &[String]) -> &'static str {
    let mut all_ok = true;
    for (name, result) in dep_results {
        let dep_status = result
            .get("status")
            .and_then(|s| s.as_str())
            .unwrap_or("unknown");
        if dep_status != "ok" {
            if critical_deps.contains(name) {
                return "error";
            }
            all_ok = false;
        }
    }
    if all_ok { "ok" } else { "degraded" }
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

// ------------------------------------------------------------------
// Background dependency checker (used by application code, not tests)
// ------------------------------------------------------------------

/// Spawn a background task that runs dependency checks on the given interval.
/// Each checker is a `Box<dyn Fn() -> Value + Send + Sync>` returning `{status, latency_ms}`.
pub fn start_background_dep_checks(
    dep_results: Arc<RwLock<HashMap<String, Value>>>,
    checked_at: Arc<RwLock<String>>,
    checkers: HashMap<String, Arc<dyn Fn() -> Value + Send + Sync>>,
    interval_secs: u64,
) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(interval_secs));
            run_dep_checks(&dep_results, &checked_at, &checkers);
        }
    });
}

fn run_dep_checks(
    dep_results: &Arc<RwLock<HashMap<String, Value>>>,
    checked_at: &Arc<RwLock<String>>,
    checkers: &HashMap<String, Arc<dyn Fn() -> Value + Send + Sync>>,
) {
    let mut results = HashMap::new();
    for (name, checker) in checkers {
        // Run with 2s timeout via a spawned thread
        let checker_clone = Arc::clone(checker);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| checker_clone()))
                .unwrap_or_else(|_| json!({"status": "error", "latency_ms": 0}));
            let _ = tx.send(result);
        });
        let result = rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap_or_else(|_| json!({"status": "error", "latency_ms": 0}));
        results.insert(name.clone(), result);
    }

    *dep_results.write().unwrap() = results;
    *checked_at.write().unwrap() = Utc::now().to_rfc3339();
}
