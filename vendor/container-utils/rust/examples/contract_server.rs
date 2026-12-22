//! Minimal Actix-web server using emittiv_container_utils for contract testing.
//!
//! Usage: cargo run --example contract_server [port] [config_path]

use actix_web::{App, HttpServer, web};
use emittiv_container_utils::config_manager::ConfigManager;
use emittiv_container_utils::health_routes::{AppState, configure_health_routes};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Instant;

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let port: u16 = args.get(1).and_then(|p| p.parse().ok()).unwrap_or(9903);
    let config_path = args
        .get(2)
        .cloned()
        .unwrap_or_else(|| "contract-tests/fixtures/test-config.yaml".to_string());

    let config = ConfigManager::new(config_path.clone(), HashMap::new(), HashMap::new(), 60);

    let service_name = config
        .get_str("service.name")
        .unwrap_or_else(|| "contract-test".to_string());
    let version = config
        .get_str("service.version")
        .unwrap_or_else(|| "0.1.0".to_string());
    let description = config
        .get_str("service.description")
        .unwrap_or_else(|| "Contract test service".to_string());

    let checked_at = chrono::Utc::now().to_rfc3339();

    let state = web::Data::new(AppState {
        service_name,
        version,
        description,
        config_file: config_path,
        config_schema: None,
        start_time: Instant::now(),
        dep_results: Arc::new(RwLock::new(HashMap::new())),
        checked_at: Arc::new(RwLock::new(checked_at)),
        critical_deps: vec![],
    });

    eprintln!("Rust contract server on :{port}");

    HttpServer::new(move || {
        App::new()
            .app_data(state.clone())
            .configure(configure_health_routes)
    })
    .bind(("0.0.0.0", port))?
    .run()
    .await
}
