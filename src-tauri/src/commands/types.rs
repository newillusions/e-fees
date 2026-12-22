//! Shared type definitions for Tauri commands.
//!
//! This module contains all update and configuration structs used across
//! multiple command modules, eliminating duplicate definitions.

use serde::{Deserialize, Serialize};
use surrealdb::types::SurrealValue;

/// Partial company update structure for modifying existing companies.
///
/// This struct allows updating specific fields of a company without affecting
/// other fields. All fields are optional to support partial updates via the
/// database merge operation.
///
/// # Fields
/// - `name`: Full company name (e.g., "Sample Hotels Company")
/// - `name_short`: Abbreviated name (e.g., "Sample Hotels")
/// - `abbreviation`: Short code (e.g., "CHE")
/// - `city`: Company headquarters city
/// - `country`: Company headquarters country
/// - `reg_no`: Company registration number (optional)
/// - `tax_no`: Tax identification number (optional)
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
pub struct CompanyUpdate {
    pub name: Option<String>,
    pub name_short: Option<String>,
    pub abbreviation: Option<String>,
    pub city: Option<String>,
    pub country: Option<String>,
    pub reg_no: Option<String>,
    pub tax_no: Option<String>,
}

/// Partial contact update structure for modifying existing contacts.
///
/// Similar to CompanyUpdate, this struct allows updating specific fields
/// of a contact without affecting other fields. All fields are optional
/// to support partial updates via the database merge operation.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
pub struct ContactUpdate {
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub full_name: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub position: Option<String>,
    pub company: Option<String>, // Company ID as string
}

/// Partial project update structure for modifying existing projects.
///
/// This struct allows updating specific fields of a project without affecting
/// other fields. All fields are optional to support partial updates via the
/// database merge operation.
#[derive(Debug, Clone, Serialize, Deserialize, SurrealValue)]
pub struct ProjectUpdate {
    pub name: Option<String>,
    pub name_short: Option<String>,
    pub status: Option<String>, // ProjectStatus as string
    pub area: Option<String>,
    pub city: Option<String>,
    pub country: Option<String>,
    pub folder: Option<String>,
    /// Reason captured when a project moves to Lost / No Response.
    #[serde(default)]
    pub loss_reason: Option<String>,
}

/// Application settings structure for environment configuration (internal use).
///
/// This struct represents all configurable settings that can be modified
/// through the application's settings interface. Settings are persisted
/// to the `e-fees.config` file in the app data directory.
///
/// **SECURITY NOTE:** This struct contains sensitive data (password) and should
/// only be used internally. Use `AppSettingsPublic` when returning data to frontend.
///
/// # Database Configuration
/// - `surrealdb_url`: WebSocket URL for SurrealDB connection
/// - `surrealdb_ns`: Database namespace (typically "emittiv")
/// - `surrealdb_db`: Database name (typically "projects")
/// - `surrealdb_user`: Authentication username
/// - `surrealdb_pass`: Authentication password (SENSITIVE)
///
/// # Staff Information
/// - `staff_name`: Default staff member name for proposals
/// - `staff_email`: Default email address
/// - `staff_phone`: Default phone number
/// - `staff_position`: Default position/title
///
/// # File System
/// - `project_folder_path`: Base path for project template folders
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppSettings {
    pub surrealdb_url: Option<String>,
    pub surrealdb_ns: Option<String>,
    pub surrealdb_db: Option<String>,
    pub surrealdb_user: Option<String>,
    pub surrealdb_pass: Option<String>,
    pub staff_name: Option<String>,
    pub staff_email: Option<String>,
    pub staff_phone: Option<String>,
    pub staff_position: Option<String>,
    pub project_folder_path: Option<String>,
    /// Development mode flag - enables verbose logging when true
    #[serde(default)]
    pub dev_mode: Option<bool>,
    /// Log level setting - "off", "error", "warn", "info", "debug", "trace"
    #[serde(default)]
    pub log_level: Option<String>,
    /// Scope service API URL for clause/scope generation
    pub scope_api_url: Option<String>,
    /// Scope service API key for authentication
    pub scope_api_key: Option<String>,
    /// e-fees-api base URL, used to trigger a best-effort Nextcloud groupfolders
    /// rescan after a direct filesystem folder move (see folder_management.rs).
    /// Optional: the rescan is skipped (not an error) when unset.
    pub efees_api_url: Option<String>,
    /// e-fees-api API key (sent as `X-API-Key`, same header e-fees-api's own
    /// scope-service client uses).
    pub efees_api_key: Option<String>,
    /// Days after a proposal is sent before it needs a follow-up (1-365).
    /// Unset means the frontend default (14) applies.
    #[serde(default)]
    pub follow_up_days: Option<u32>,
    /// Days a proposal stays valid after issue (1-365). Unset means the
    /// frontend default (30) applies.
    #[serde(default)]
    pub validity_days: Option<u32>,
    /// Named role rates (rate card) used to fill post-contract item rates.
    #[serde(default)]
    pub role_rates: Option<Vec<RoleRate>>,
}

/// A named role rate (e.g. "Senior Engineer" at 1,200 per unit).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleRate {
    pub name: String,
    pub rate: f64,
}

/// Public application settings structure for frontend consumption.
///
/// This struct is a security-safe version of `AppSettings` that replaces
/// the actual password with a boolean `has_password` flag. This prevents
/// sensitive credentials from being exposed to the frontend.
///
/// # Security
/// - Password is NEVER sent to frontend
/// - `has_password` indicates whether a password is configured
/// - Frontend can prompt for password entry when saving settings
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettingsPublic {
    pub surrealdb_url: Option<String>,
    pub surrealdb_ns: Option<String>,
    pub surrealdb_db: Option<String>,
    pub surrealdb_user: Option<String>,
    /// Indicates whether a password is configured (password value is never exposed)
    pub has_password: bool,
    pub staff_name: Option<String>,
    pub staff_email: Option<String>,
    pub staff_phone: Option<String>,
    pub staff_position: Option<String>,
    pub project_folder_path: Option<String>,
    #[serde(default)]
    pub dev_mode: Option<bool>,
    /// Log level setting - "off", "error", "warn", "info", "debug", "trace"
    #[serde(default)]
    pub log_level: Option<String>,
    pub scope_api_url: Option<String>,
    pub scope_api_key: Option<String>,
    pub efees_api_url: Option<String>,
    pub efees_api_key: Option<String>,
    #[serde(default)]
    pub follow_up_days: Option<u32>,
    #[serde(default)]
    pub validity_days: Option<u32>,
    #[serde(default)]
    pub role_rates: Option<Vec<RoleRate>>,
}

impl From<&AppSettings> for AppSettingsPublic {
    fn from(settings: &AppSettings) -> Self {
        AppSettingsPublic {
            surrealdb_url: settings.surrealdb_url.clone(),
            surrealdb_ns: settings.surrealdb_ns.clone(),
            surrealdb_db: settings.surrealdb_db.clone(),
            surrealdb_user: settings.surrealdb_user.clone(),
            has_password: settings
                .surrealdb_pass
                .as_ref()
                .map_or(false, |p| !p.is_empty()),
            staff_name: settings.staff_name.clone(),
            staff_email: settings.staff_email.clone(),
            staff_phone: settings.staff_phone.clone(),
            staff_position: settings.staff_position.clone(),
            project_folder_path: settings.project_folder_path.clone(),
            dev_mode: settings.dev_mode,
            log_level: settings.log_level.clone(),
            scope_api_url: settings.scope_api_url.clone(),
            scope_api_key: settings.scope_api_key.clone(),
            efees_api_url: settings.efees_api_url.clone(),
            efees_api_key: settings.efees_api_key.clone(),
            follow_up_days: settings.follow_up_days,
            validity_days: settings.validity_days,
            role_rates: settings.role_rates.clone(),
        }
    }
}
