use serde::Serialize;
use std::collections::HashMap;

/// Health check response — shared across actix and axum routes.
#[derive(Serialize, Clone, Debug)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub uptime: f64,
    pub checked_at: String,
    pub dependencies: HashMap<String, DependencyStatus>,
}

/// Status of a single dependency.
#[derive(Serialize, Clone, Debug)]
pub struct DependencyStatus {
    pub status: String,
    pub latency_ms: f64,
}

/// Help endpoint response.
#[derive(Serialize, Clone, Debug)]
pub struct HelpResponse {
    pub service: String,
    pub version: String,
    pub endpoints: Vec<EndpointInfo>,
}

/// Single endpoint description for /help.
#[derive(Serialize, Clone, Debug)]
pub struct EndpointInfo {
    pub method: String,
    pub path: String,
    pub description: String,
    pub auth_required: bool,
}

/// Compute health status from dependency results.
///
/// Returns ("error", true) if any critical dependency is down.
/// Returns ("degraded", false) if only non-critical deps are down.
/// Returns ("ok", false) if all deps are up.
pub fn compute_status(
    deps: &HashMap<String, DependencyStatus>,
    critical_deps: &[&str],
) -> (String, bool) {
    let any_critical_down = critical_deps
        .iter()
        .any(|name| deps.get(*name).is_none_or(|d| d.status != "ok"));
    if any_critical_down {
        return ("error".to_string(), true);
    }
    let any_down = deps.values().any(|d| d.status != "ok");
    if any_down {
        return ("degraded".to_string(), false);
    }
    ("ok".to_string(), false)
}
