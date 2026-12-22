//! Shared container utilities for Emittiv services: `ConfigManager` (YAML config with
//! hot-reload, schema validation, per-key change callbacks) and health-check routes
//! (`/health`, `/api/health`, `/help`) with framework-specific bindings selected via
//! Cargo features.
//!
//! - `actix` (default): [`routes_actix`] - Actix-web `HttpResponse` handlers.
//! - `axum`: [`routes_axum`] - Axum `Router<Arc<AxumHealthState>>` builder.
//!
//! Response shapes are defined once in [`health`] and shared by both framework bindings,
//! so `/health` output is identical regardless of which feature is enabled. See the
//! repo's `CLAUDE.md` and `contract-tests/` for the cross-language (Python/Node/Rust)
//! contract this crate must stay in sync with.

pub mod config_manager;
pub mod health;

#[cfg(feature = "actix")]
pub mod routes_actix;

#[cfg(feature = "axum")]
pub mod routes_axum;

// Backwards compatibility re-export (deprecated)
#[cfg(feature = "actix")]
#[deprecated(note = "Use routes_actix instead")]
pub mod health_routes {
    pub use crate::routes_actix::*;
}
