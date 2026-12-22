//! Minimal axum server using emittiv_container_utils for contract testing.
//!
//! Usage: cargo run --no-default-features --features axum --example contract_server_axum [port] [config_path]

use emittiv_container_utils::config_manager::ConfigManager;
use emittiv_container_utils::health::EndpointInfo;
use emittiv_container_utils::routes_axum::{AxumHealthState, HelpMeta, health_router_with_meta};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let port: u16 = args.get(1).and_then(|p| p.parse().ok()).unwrap_or(9904);
    let config_path = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| "contract-tests/fixtures/test-config.yaml".to_string());

    let config = ConfigManager::new(config_path.clone(), HashMap::new(), HashMap::new(), 60);

    let state = Arc::new(AxumHealthState {
        started_at: Instant::now(),
        version: config
            .get_str("service.version")
            .unwrap_or_else(|| "0.1.0".to_string()),
        service_name: config
            .get_str("service.name")
            .unwrap_or_else(|| "contract-test".to_string()),
        dep_checkers: vec![],
        endpoints: ["/health", "/api/health", "/help", "/openapi.json"]
            .into_iter()
            .map(|path| EndpointInfo {
                method: "GET".to_string(),
                path: path.to_string(),
                description: format!("{path} endpoint"),
                auth_required: false,
            })
            .collect(),
    });

    eprintln!("Axum contract server on :{port}");

    let app = health_router_with_meta(HelpMeta {
        description: "Contract test service".to_string(),
        config_file: config_path,
        config_schema: None,
    })
    .with_state(state);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    axum::serve(listener, app).await
}
