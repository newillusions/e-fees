//! Settings and configuration commands for E-Fees application
//!
//! This module handles application settings, database configuration,
//! folder selection, and file explorer integration.

use log::{error, info, warn};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use super::{AppSettings, AppSettingsPublic, AppState, RoleRate};

/// Bounds for the follow-up and validity day settings.
const MIN_DAY_SETTING: u32 = 1;
const MAX_DAY_SETTING: u32 = 365;

/// Parse a day-count config value; `None` when not a whole number in 1-365.
fn parse_day_setting(value: &str) -> Option<u32> {
    value
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|d| (MIN_DAY_SETTING..=MAX_DAY_SETTING).contains(d))
}

/// Parse `Name:rate;Name:rate` into role rates; malformed entries are skipped.
fn parse_role_rates(value: &str) -> Option<Vec<RoleRate>> {
    let mut rates: Vec<RoleRate> = Vec::new();
    for entry in value.split(';').filter(|e| !e.trim().is_empty()) {
        let parsed = entry.rsplit_once(':').and_then(|(name, rate)| {
            let name = name.trim();
            let rate = rate.trim().parse::<f64>().ok()?;
            let duplicate = rates.iter().any(|r| r.name.eq_ignore_ascii_case(name));
            if name.is_empty() || !rate.is_finite() || rate < 0.0 || duplicate {
                return None;
            }
            Some(RoleRate {
                name: name.to_string(),
                rate,
            })
        });
        match parsed {
            Some(r) => rates.push(r),
            None => warn!("Ignoring malformed ROLE_RATES entry: {:?}", entry),
        }
    }
    if rates.is_empty() {
        None
    } else {
        Some(rates)
    }
}

fn format_role_rates(rates: &[RoleRate]) -> String {
    rates
        .iter()
        .map(|r| format!("{}:{}", r.name, r.rate))
        .collect::<Vec<_>>()
        .join(";")
}

/// Lines of an existing config file that this app does not manage, in order.
/// Managed keys and section headers are left out because a save writes them again.
fn unmanaged_lines(content: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            lines.push(line.to_string());
            continue;
        }

        // Skip our managed section headers to avoid duplicates
        if line.starts_with('#') {
            match line {
                "# SurrealDB Configuration"
                | "# TLS Configuration"
                | "# Staff Information"
                | "# Project Configuration"
                | "# Proposal Follow-up"
                | "# Rate Card"
                | "# Developer Options" => continue,
                _ => {
                    lines.push(line.to_string());
                    continue;
                }
            }
        }

        if let Some((key, _)) = line.split_once('=') {
            let key = key.trim();

            // Skip our managed settings - we'll add them back
            match key {
                "SURREALDB_URL"
                | "SURREALDB_NS"
                | "SURREALDB_DB"
                | "SURREALDB_USER"
                | "SURREALDB_PASS"
                | "SURREALDB_VERIFY_CERTS"
                | "SURREALDB_ACCEPT_INVALID_HOSTNAMES"
                | "STAFF_NAME"
                | "STAFF_EMAIL"
                | "STAFF_PHONE"
                | "STAFF_POSITION"
                | "PROJECT_FOLDER_PATH"
                | "DEV_MODE"
                | "LOG_LEVEL"
                | "SCOPE_API_URL"
                | "SCOPE_API_KEY"
                | "EFEES_API_URL"
                | "EFEES_API_KEY"
                | "FOLLOW_UP_DAYS"
                | "VALIDITY_DAYS"
                | "ROLE_RATES" => continue,
                _ => lines.push(line.to_string()),
            }
        } else {
            lines.push(line.to_string());
        }
    }
    lines
}

/// Service addresses and keys that the caller did not send keep their stored value; an empty value
/// clears them. The Settings form sends only the fields it shows, and a save rewrites the file.
fn keep_unsent_service_settings(
    mut settings: AppSettings,
    existing: Option<&AppSettings>,
) -> AppSettings {
    let resolve = |sent: Option<String>, stored: Option<String>| match sent {
        Some(value) => Some(value.trim().to_string()).filter(|v| !v.is_empty()),
        None => stored,
    };
    let old = existing.cloned().unwrap_or_default();
    settings.scope_api_url = resolve(settings.scope_api_url, old.scope_api_url);
    settings.scope_api_key = resolve(settings.scope_api_key, old.scope_api_key);
    settings.efees_api_url = resolve(settings.efees_api_url, old.efees_api_url);
    settings.efees_api_key = resolve(settings.efees_api_key, old.efees_api_key);
    settings
}

/// Reject a value that would end its quoted line in the config file.
fn validate_service_setting(name: &str, value: Option<&str>) -> Result<(), String> {
    match value {
        Some(v) if v.trim().contains(['"', '\n', '\r']) => {
            Err(format!("{} contains an invalid character", name))
        }
        _ => Ok(()),
    }
}

/// Reject role rates that cannot round-trip through the config file.
fn validate_role_rates(rates: Option<&[RoleRate]>) -> Result<(), String> {
    let Some(rates) = rates else { return Ok(()) };
    let mut seen: Vec<String> = Vec::new();
    for r in rates {
        let name = r.name.trim();
        if name.is_empty() {
            return Err("Role rate name must not be empty".to_string());
        }
        if name.contains([';', ':', '"', '\n', '\r']) {
            return Err(format!(
                "Role rate name '{}' contains an invalid character",
                name
            ));
        }
        if !r.rate.is_finite() || r.rate < 0.0 {
            return Err(format!("Role rate for '{}' must be zero or more", name));
        }
        let key = name.to_lowercase();
        if seen.contains(&key) {
            return Err(format!("Role rate '{}' is listed twice", name));
        }
        seen.push(key);
    }
    Ok(())
}

/// Reject a day-count setting outside 1-365 (`None` is allowed: default applies).
fn validate_day_setting(name: &str, value: Option<u32>) -> Result<(), String> {
    match value {
        Some(d) if !(MIN_DAY_SETTING..=MAX_DAY_SETTING).contains(&d) => Err(format!(
            "{} must be a whole number of days between {} and {}",
            name, MIN_DAY_SETTING, MAX_DAY_SETTING
        )),
        _ => Ok(()),
    }
}

/// Internal function to read full application settings from config file.
///
/// This function returns the complete settings including sensitive data
/// like passwords. It should only be used internally by other Rust code
/// that needs full access to credentials (e.g., database initialization).
///
/// **SECURITY:** This is NOT a Tauri command - never expose directly to frontend.
/// For frontend access, use the `get_settings` command which returns `AppSettingsPublic`.
pub async fn get_settings_internal(app_handle: &AppHandle) -> Result<AppSettings, String> {
    info!("Reading settings from config file (internal)");

    // Log the current working directory
    if let Ok(cwd) = std::env::current_dir() {
        info!("Current working directory: {:?}", cwd);
    }

    // Use app data directory for config file when running from app bundle
    // In debug mode, use e-fees.config.dev to separate dev and production configs
    let env_filename = if cfg!(debug_assertions) {
        "e-fees.config.dev"
    } else {
        "e-fees.config"
    };

    let env_path = if let Ok(app_data_dir) = app_handle.path().app_data_dir() {
        app_data_dir.join(env_filename)
    } else {
        // Fallback to current directory for development
        PathBuf::from(env_filename)
    };

    // Log which config file is being loaded
    info!("Loading configuration from: {:?}", env_path);
    if cfg!(debug_assertions) {
        info!("Running in DEBUG mode - using e-fees.config.dev");
    } else {
        info!("Running in RELEASE mode - using e-fees.config");
    }

    let mut settings = AppSettings {
        surrealdb_url: None,
        surrealdb_ns: None,
        surrealdb_db: None,
        surrealdb_user: None,
        surrealdb_pass: None,
        staff_name: None,
        staff_email: None,
        staff_phone: None,
        staff_position: None,
        project_folder_path: None,
        dev_mode: None,
        log_level: None,
        scope_api_url: None,
        scope_api_key: None,
        efees_api_url: None,
        efees_api_key: None,
        follow_up_days: None,
        validity_days: None,
        role_rates: None,
    };

    info!("Looking for config file at: {:?}", env_path);

    if env_path.exists() {
        info!("Config file found, reading contents");
        match fs::read_to_string(&env_path) {
            Ok(content) => {
                info!(
                    "Successfully read config file, parsing {} lines",
                    content.lines().count()
                );
                // Parse config file line by line
                for line in content.lines() {
                    let line = line.trim();
                    if line.is_empty() || line.starts_with('#') {
                        continue; // Skip empty lines and comments
                    }

                    if let Some((key, value)) = line.split_once('=') {
                        let key = key.trim();
                        let value = value.trim().trim_matches('"'); // Remove quotes

                        // Map environment variables to settings fields
                        match key {
                            "SURREALDB_URL" => settings.surrealdb_url = Some(value.to_string()),
                            "SURREALDB_NS" => settings.surrealdb_ns = Some(value.to_string()),
                            "SURREALDB_DB" => settings.surrealdb_db = Some(value.to_string()),
                            "SURREALDB_USER" => settings.surrealdb_user = Some(value.to_string()),
                            "SURREALDB_PASS" => settings.surrealdb_pass = Some(value.to_string()),
                            "STAFF_NAME" => settings.staff_name = Some(value.to_string()),
                            "STAFF_EMAIL" => settings.staff_email = Some(value.to_string()),
                            "STAFF_PHONE" => settings.staff_phone = Some(value.to_string()),
                            "STAFF_POSITION" => settings.staff_position = Some(value.to_string()),
                            "PROJECT_FOLDER_PATH" => {
                                settings.project_folder_path = Some(value.to_string())
                            }
                            "DEV_MODE" => settings.dev_mode = Some(value.to_lowercase() == "true"),
                            "LOG_LEVEL" => settings.log_level = Some(value.to_lowercase()),
                            "SCOPE_API_URL" => settings.scope_api_url = Some(value.to_string()),
                            "SCOPE_API_KEY" => settings.scope_api_key = Some(value.to_string()),
                            "EFEES_API_URL" => settings.efees_api_url = Some(value.to_string()),
                            "EFEES_API_KEY" => settings.efees_api_key = Some(value.to_string()),
                            // An out-of-range value in a hand-edited file is ignored (default applies).
                            "FOLLOW_UP_DAYS" => settings.follow_up_days = parse_day_setting(value),
                            "VALIDITY_DAYS" => settings.validity_days = parse_day_setting(value),
                            "ROLE_RATES" => settings.role_rates = parse_role_rates(value),
                            _ => {} // Ignore unknown variables
                        }
                    }
                }
                info!("Successfully loaded settings from config file");
                if let Some(ref url) = settings.surrealdb_url {
                    info!("Database URL loaded: {}", url);
                }
            }
            Err(e) => {
                error!("Failed to read config file: {}", e);
                return Err(format!("Failed to read config file: {}", e));
            }
        }
    } else {
        info!("No config file found, returning empty settings");
    }

    info!("Returning internal settings: staff_name={:?}, staff_email={:?}, staff_phone={:?}, staff_position={:?}",
          settings.staff_name, settings.staff_email, settings.staff_phone, settings.staff_position);

    Ok(settings)
}

/// Read current application settings from config file (public/safe version).
///
/// This command loads all configurable application settings from the
/// `e-fees.config` file located in the app data directory. Settings include
/// database configuration, staff information, and file system paths.
///
/// # Returns
/// - `Ok(AppSettingsPublic)`: Current settings with sensitive data redacted
/// - `Err(String)`: File read error or parsing failure
///
/// # Security
/// **Password is NEVER returned to the frontend.** Instead, a `has_password`
/// boolean indicates whether a password is configured. This prevents
/// credential exposure through the IPC layer.
///
/// # Frontend Usage
/// ```typescript
/// const settings = await invoke('get_settings');
/// if (settings.has_password) {
///   console.log('Password is configured');
/// }
/// ```
#[tauri::command]
pub async fn get_settings(app_handle: AppHandle) -> Result<AppSettingsPublic, String> {
    info!("Reading settings from config file (public)");
    let settings = get_settings_internal(&app_handle).await?;
    Ok(AppSettingsPublic::from(&settings))
}

/// Save application settings to config file.
///
/// This command writes application settings to the `e-fees.config` file, preserving
/// existing variables that are not managed by the application.
/// The settings are organized into logical sections with comments.
///
/// # Parameters
/// - `settings`: Complete settings object with values to save
///
/// # Returns
/// - `Ok(String)`: Success message
/// - `Err(String)`: File write error or permission issue
///
/// # File Management Strategy
/// 1. Read existing config file to preserve other variables
/// 2. Remove old application-managed variables
/// 3. Add new settings in organized sections
/// 4. Write complete file atomically
///
/// # Frontend Usage
/// ```typescript
/// const settings = {
///   surrealdb_url: "ws://192.0.2.10:8000",
///   surrealdb_ns: "emittiv",
///   staff_name: "John Smith"
/// };
/// await invoke('save_settings', { settings });
/// ```
#[tauri::command]
pub async fn save_settings(settings: AppSettings, app_handle: AppHandle) -> Result<String, String> {
    info!("Saving settings to config file");

    validate_day_setting("follow_up_days", settings.follow_up_days)?;
    validate_day_setting("validity_days", settings.validity_days)?;
    validate_role_rates(settings.role_rates.as_deref())?;
    validate_service_setting("Clause library address", settings.scope_api_url.as_deref())?;
    validate_service_setting("Clause library key", settings.scope_api_key.as_deref())?;

    // Preserve existing password when frontend omits it (security: password never sent to frontend)
    let existing = get_settings_internal(&app_handle).await.ok();
    let mut settings = keep_unsent_service_settings(settings, existing.as_ref());
    if settings.surrealdb_pass.is_none() {
        settings.surrealdb_pass = existing.and_then(|e| e.surrealdb_pass);
    }

    // Use same filename logic as get_settings for consistency
    // In debug mode, use e-fees.config.dev to separate dev and production configs
    let env_filename = if cfg!(debug_assertions) {
        "e-fees.config.dev"
    } else {
        "e-fees.config"
    };

    // Use app data directory for config file when running from app bundle
    let env_path = if let Ok(app_data_dir) = app_handle.path().app_data_dir() {
        let env_file_path = app_data_dir.join(env_filename);

        // Create app data directory if it doesn't exist
        if let Some(parent_dir) = env_file_path.parent() {
            if let Err(e) = fs::create_dir_all(parent_dir) {
                return Err(format!("Failed to create app data directory: {}", e));
            }
        }

        env_file_path
    } else {
        // Fallback to current directory for development
        PathBuf::from(env_filename)
    };

    info!("Using config file path: {:?}", env_path);
    let mut lines = Vec::new();

    // Read existing config file to preserve other variables
    if env_path.exists() {
        match fs::read_to_string(&env_path) {
            Ok(content) => {
                lines.extend(unmanaged_lines(&content));
            }
            Err(e) => {
                error!("Failed to read existing config file: {}", e);
                return Err(format!("Failed to read existing config file: {}", e));
            }
        }
    }

    // Add our settings in organized sections
    lines.push("".to_string()); // Empty line for separation
    lines.push("# SurrealDB Configuration".to_string());

    if let Some(url) = &settings.surrealdb_url {
        lines.push(format!("SURREALDB_URL=\"{}\"", url));
    }
    if let Some(ns) = &settings.surrealdb_ns {
        lines.push(format!("SURREALDB_NS=\"{}\"", ns));
    }
    if let Some(db) = &settings.surrealdb_db {
        lines.push(format!("SURREALDB_DB=\"{}\"", db));
    }
    if let Some(user) = &settings.surrealdb_user {
        lines.push(format!("SURREALDB_USER=\"{}\"", user));
    }
    if let Some(pass) = &settings.surrealdb_pass {
        lines.push(format!("SURREALDB_PASS=\"{}\"", pass));
    }

    // Add TLS configuration
    lines.push("".to_string());
    lines.push("# TLS Configuration".to_string());
    lines.push("SURREALDB_VERIFY_CERTS=true".to_string());
    lines.push("SURREALDB_ACCEPT_INVALID_HOSTNAMES=false".to_string());

    lines.push("".to_string());
    lines.push("# Staff Information".to_string());

    if let Some(name) = &settings.staff_name {
        lines.push(format!("STAFF_NAME=\"{}\"", name));
    }
    if let Some(email) = &settings.staff_email {
        lines.push(format!("STAFF_EMAIL=\"{}\"", email));
    }
    if let Some(phone) = &settings.staff_phone {
        lines.push(format!("STAFF_PHONE=\"{}\"", phone));
    }
    if let Some(position) = &settings.staff_position {
        lines.push(format!("STAFF_POSITION=\"{}\"", position));
    }

    lines.push("".to_string());
    lines.push("# Project Configuration".to_string());

    if let Some(folder_path) = &settings.project_folder_path {
        lines.push(format!("PROJECT_FOLDER_PATH=\"{}\"", folder_path));
    }

    lines.push("".to_string());
    lines.push("# Proposal Follow-up".to_string());

    if let Some(days) = settings.follow_up_days {
        lines.push(format!("FOLLOW_UP_DAYS=\"{}\"", days));
    }
    if let Some(days) = settings.validity_days {
        lines.push(format!("VALIDITY_DAYS=\"{}\"", days));
    }

    lines.push("".to_string());
    lines.push("# Rate Card".to_string());
    if let Some(rates) = &settings.role_rates {
        if !rates.is_empty() {
            lines.push(format!("ROLE_RATES=\"{}\"", format_role_rates(rates)));
        }
    }

    lines.push("".to_string());
    lines.push("# Developer Options".to_string());

    // Write dev_mode setting (defaults to false if not set)
    let dev_mode_value = settings.dev_mode.unwrap_or(false);
    lines.push(format!("DEV_MODE=\"{}\"", dev_mode_value));

    // Write log_level setting (defaults to "info" if not set)
    let log_level_value = settings.log_level.as_deref().unwrap_or("info");
    lines.push(format!("LOG_LEVEL=\"{}\"", log_level_value));

    lines.push("".to_string());
    lines.push("# Scope Service".to_string());

    if let Some(scope_url) = &settings.scope_api_url {
        lines.push(format!("SCOPE_API_URL=\"{}\"", scope_url));
    }

    if let Some(scope_key) = &settings.scope_api_key {
        lines.push(format!("SCOPE_API_KEY=\"{}\"", scope_key));
    }

    lines.push("".to_string());
    lines.push("# E-Fees API (Nextcloud rescan trigger)".to_string());

    if let Some(efees_url) = &settings.efees_api_url {
        lines.push(format!("EFEES_API_URL=\"{}\"", efees_url));
    }

    if let Some(efees_key) = &settings.efees_api_key {
        lines.push(format!("EFEES_API_KEY=\"{}\"", efees_key));
    }

    // Write to file atomically (temp file + rename, 0600 on unix)
    let content = lines.join("\n");
    match write_atomic(&env_path, content.as_bytes()) {
        Ok(_) => {
            info!("Successfully saved settings to config file");
            Ok("Settings saved successfully".to_string())
        }
        Err(e) => {
            error!("Failed to write config file: {}", e);
            Err(format!("Failed to write config file: {}", e))
        }
    }
}

/// Get the current dev mode setting.
///
/// This command retrieves the development mode flag from settings. When dev mode
/// is enabled, the application will output verbose logging for debugging purposes,
/// particularly for the auto-updater functionality.
///
/// # Returns
/// - `Ok(bool)`: true if dev mode is enabled, false otherwise
/// - `Err(String)`: Error occurred while reading settings
///
/// # Frontend Usage
/// ```typescript
/// const devMode = await invoke<boolean>('get_dev_mode');
/// if (devMode) {
///   console.log('Development mode is enabled');
/// }
/// ```
#[tauri::command]
pub async fn get_dev_mode(app_handle: AppHandle) -> Result<bool, String> {
    let settings = get_settings_internal(&app_handle).await?;
    Ok(settings.dev_mode.unwrap_or(false))
}

/// Reload database configuration from the config file and reinitialize connection.
///
/// This command allows the application to pick up new database settings without
/// requiring a restart. It reloads settings from the config file and reconfigures
/// the database manager with the new connection parameters.
///
/// # Returns
/// - `Ok(String)`: Success message indicating the database was reconfigured
/// - `Err(String)`: Error message if reconfiguration failed
///
/// # Frontend Usage
/// ```typescript
/// try {
///   await invoke('reload_database_config');
///   console.log('Database configuration reloaded successfully');
/// } catch (error) {
///   console.error('Failed to reload database config:', error);
/// }
/// ```
#[tauri::command]
pub async fn reload_database_config(
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<String, String> {
    info!("Reloading database configuration from config file");

    // Load fresh settings from the config file (using internal function for password access)
    let settings = get_settings_internal(&app_handle).await?;

    // Extract database configuration
    let url = settings
        .surrealdb_url
        .ok_or("Missing SurrealDB URL in settings")?;
    let namespace = settings
        .surrealdb_ns
        .ok_or("Missing SurrealDB namespace in settings")?;
    let database = settings
        .surrealdb_db
        .ok_or("Missing SurrealDB database in settings")?;
    let username = settings
        .surrealdb_user
        .ok_or("Missing SurrealDB username in settings")?;
    let password = settings
        .surrealdb_pass
        .ok_or("Missing SurrealDB password in settings")?;

    // Reconfigure the database manager and reconnect
    {
        let mut manager = state.write().await;
        manager
            .reconfigure(url, namespace, database, username, password)
            .await?;

        match manager.reconnect().await {
            Ok(_) => {
                info!("Database reconfiguration successful - connection established");
            }
            Err(e) => {
                warn!("Database reconfigured but reconnection failed: {}", e);
                return Ok(format!(
                    "Database configuration reloaded but connection failed: {}",
                    e
                ));
            }
        }
    }

    Ok("Database configuration reloaded and connected successfully".to_string())
}

/// Open folder picker dialog for user selection.
///
/// This command displays a native folder picker dialog allowing users to
/// select directories. It's commonly used for selecting project template
/// directories or output locations.
///
/// # Parameters
/// - `app_handle`: Tauri app handle (automatically provided)
///
/// # Returns
/// - `Ok(Some(String))`: Selected folder path
/// - `Ok(None)`: User cancelled selection
/// - `Err(String)`: Dialog error or timeout
///
/// # Dialog Configuration
/// - **Title**: "Select Project Folder"
/// - **Timeout**: 30 seconds for user interaction
/// - **Platform**: Native OS dialog (Windows Explorer, macOS Finder, etc.)
///
/// # Frontend Usage
/// ```typescript
/// const folderPath = await invoke('select_folder');
/// if (folderPath) {
///   console.log(`Selected: ${folderPath}`);
/// } else {
///   console.log('User cancelled selection');
/// }
/// ```
#[tauri::command]
pub async fn select_folder(app_handle: tauri::AppHandle) -> Result<Option<String>, String> {
    info!("Opening folder picker dialog");

    use std::sync::mpsc;
    use std::time::Duration;

    let (tx, rx) = mpsc::channel();

    // Open native folder picker dialog
    app_handle
        .dialog()
        .file()
        .set_title("Select Project Folder")
        .pick_folder(move |folder_path| {
            let _ = tx.send(folder_path);
        });

    // Wait for the dialog result with a timeout
    match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Some(path)) => {
            let path_str = path.to_string();
            info!("Selected folder: {}", path_str);
            Ok(Some(path_str))
        }
        Ok(None) => {
            info!("No folder selected");
            Ok(None)
        }
        Err(_) => {
            error!("Folder selection timed out");
            Err("Folder selection timed out".to_string())
        }
    }
}

/// Open folder in native file explorer.
///
/// This command opens the specified folder path in the system's default
/// file manager (Windows Explorer, macOS Finder, Linux file manager).
/// It's used to provide quick access to project folders.
///
/// # Parameters
/// - `folder_path`: Absolute path to folder to open
///
/// # Returns
/// - `Ok(String)`: Success message
/// - `Err(String)`: Path not found, permission error, or security violation
///
/// # Platform Support
/// - **Windows**: Uses `explorer` command
/// - **macOS**: Uses `open` command
/// - **Linux**: Uses `xdg-open` command
///
/// # Security
/// Path traversal protection is enforced:
/// - Paths containing `..` are rejected
/// - Paths must be absolute
/// - Paths are canonicalized to prevent symlink attacks
///
/// # Frontend Usage
/// ```typescript
/// await invoke('open_folder_in_explorer', {
///   folder_path: 'E:\\Projects\\25-97195 Hotel Project'
/// });
/// // Opens folder in system file manager
/// ```
#[tauri::command]
pub async fn open_folder_in_explorer(folder_path: String) -> Result<String, String> {
    info!("Opening folder in explorer: {}", folder_path);

    use std::path::Path;

    // Security: Reject paths with path traversal sequences
    if folder_path.contains("..") {
        error!("Path traversal attempt detected: {}", folder_path);
        return Err("Invalid path: path traversal not allowed".to_string());
    }

    // Security: Reject relative paths
    let path = Path::new(&folder_path);
    if !path.is_absolute() {
        error!("Relative path rejected: {}", folder_path);
        return Err("Invalid path: must be an absolute path".to_string());
    }

    // Check if the folder exists first
    if !path.exists() {
        error!("Folder does not exist: {}", folder_path);
        return Err(format!("Folder does not exist: {}", folder_path));
    }

    // Security: Canonicalize path to resolve any symlinks and normalize
    let canonical_path = path
        .canonicalize()
        .map_err(|e| format!("Failed to resolve path: {}", e))?;

    // Ensure it's still a directory after canonicalization
    if !canonical_path.is_dir() {
        error!("Path is not a directory: {}", folder_path);
        return Err("Path is not a directory".to_string());
    }

    let canonical_str = canonical_path.to_string_lossy().to_string();
    info!("Opening canonicalized path: {}", canonical_str);

    // Use platform-specific command to open folder
    let result = if cfg!(target_os = "windows") {
        Command::new("explorer").arg(&canonical_str).spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg(&canonical_str).spawn()
    } else {
        // Linux and other Unix-like systems
        Command::new("xdg-open").arg(&canonical_str).spawn()
    };

    match result {
        Ok(_) => {
            info!("Successfully opened folder: {}", canonical_str);
            Ok("Folder opened successfully".to_string())
        }
        Err(e) => {
            error!("Failed to open folder {}: {}", canonical_str, e);
            Err(format!("Failed to open folder: {}", e))
        }
    }
}

/// Write `bytes` to `path` atomically: write a sibling temp file, fsync, then
/// rename over the target. A failure at any step leaves the existing file intact.
/// The file holds DB credentials, so on unix it is created with mode 0600.
fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let file_name = path.file_name().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "path has no file name")
    })?;
    let mut tmp_name = file_name.to_os_string();
    tmp_name.push(format!(".tmp.{}", std::process::id()));
    let tmp_path = path.with_file_name(tmp_name);

    let result = (|| {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp_path, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service_settings(url: Option<&str>, key: Option<&str>) -> AppSettings {
        AppSettings {
            scope_api_url: url.map(str::to_string),
            scope_api_key: key.map(str::to_string),
            efees_api_key: key.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn a_save_keeps_service_settings_it_did_not_receive() {
        let old = service_settings(Some("http://scope"), Some("old"));
        let saved = keep_unsent_service_settings(service_settings(None, None), Some(&old));
        assert_eq!(saved.scope_api_url.as_deref(), Some("http://scope"));
        assert_eq!(saved.scope_api_key.as_deref(), Some("old"));
        assert_eq!(saved.efees_api_key.as_deref(), Some("old"));
    }

    #[test]
    fn a_save_replaces_trims_and_clears_service_settings() {
        let old = service_settings(Some("http://scope"), Some("old"));
        let saved =
            keep_unsent_service_settings(service_settings(Some(""), Some(" new\n")), Some(&old));
        assert_eq!(
            saved.scope_api_url, None,
            "an emptied field clears the value"
        );
        assert_eq!(saved.scope_api_key.as_deref(), Some("new"));
    }

    #[test]
    fn a_service_setting_cannot_break_the_config_file() {
        assert!(validate_service_setting("Key", Some("ab\"c")).is_err());
        assert!(validate_service_setting("Key", Some("ab\nDEV_MODE=true")).is_err());
        assert!(validate_service_setting("Key", Some("abc-123")).is_ok());
        assert!(validate_service_setting("Key", None).is_ok());
    }

    #[test]
    fn a_save_does_not_carry_over_the_old_rate_card() {
        let old = "MY_OWN=1\n# my note\n# Proposal Follow-up\nFOLLOW_UP_DAYS=\"14\"\n\
                   # Rate Card\nROLE_RATES=\"Designer:450\"\n";
        assert_eq!(unmanaged_lines(old), ["MY_OWN=1", "# my note"]);
    }

    #[test]
    fn write_atomic_replaces_content_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("efees-atomic-ok-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join(".env");
        fs::write(&target, "OLD").unwrap();
        write_atomic(&target, b"NEW").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "NEW");
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name() != ".env")
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_atomic_failure_keeps_old_file() {
        let dir = std::env::temp_dir().join(format!("efees-atomic-fail-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join(".env");
        fs::write(&target, "OLD").unwrap();
        // Rename failure: a non-empty directory occupies the destination.
        let blocked = dir.join("blocked");
        fs::create_dir_all(blocked.join("child")).unwrap();
        assert!(write_atomic(&blocked, b"NEW").is_err());
        assert!(blocked.is_dir(), "directory target untouched");
        // Temp write failure: parent does not exist.
        assert!(write_atomic(&dir.join("nope").join(".env"), b"NEW").is_err());
        // Original file still intact, no temp litter.
        assert_eq!(fs::read_to_string(&target).unwrap(), "OLD");
        let litter = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .count();
        assert_eq!(litter, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_day_setting_accepts_1_to_365() {
        assert_eq!(parse_day_setting("1"), Some(1));
        assert_eq!(parse_day_setting(" 14 "), Some(14));
        assert_eq!(parse_day_setting("365"), Some(365));
    }

    #[test]
    fn parse_day_setting_rejects_out_of_range_and_junk() {
        for v in ["0", "366", "-1", "1.5", "abc", ""] {
            assert_eq!(parse_day_setting(v), None, "{v}");
        }
    }

    #[test]
    fn validate_day_setting_bounds() {
        assert!(validate_day_setting("follow_up_days", None).is_ok());
        assert!(validate_day_setting("follow_up_days", Some(1)).is_ok());
        assert!(validate_day_setting("validity_days", Some(365)).is_ok());
        let e = validate_day_setting("validity_days", Some(0)).unwrap_err();
        assert!(
            e.contains("validity_days") && e.contains("1 and 365"),
            "{e}"
        );
        assert!(validate_day_setting("follow_up_days", Some(366)).is_err());
    }

    #[test]
    fn role_rates_round_trip() {
        let rates = vec![
            RoleRate {
                name: "Senior Engineer".into(),
                rate: 1200.0,
            },
            RoleRate {
                name: "Technician".into(),
                rate: 450.5,
            },
        ];
        assert_eq!(parse_role_rates(&format_role_rates(&rates)), Some(rates));
        assert_eq!(parse_role_rates("junk;:5;A:-1"), None);
        // Duplicate names (case-insensitive): first wins
        assert_eq!(
            parse_role_rates("A:1;a:2"),
            Some(vec![RoleRate {
                name: "A".into(),
                rate: 1.0
            }])
        );
    }

    #[test]
    fn validate_role_rates_rejects_bad_input() {
        assert!(validate_role_rates(None).is_ok());
        let bad = |n: &str, r: f64| {
            vec![RoleRate {
                name: n.into(),
                rate: r,
            }]
        };
        assert!(validate_role_rates(Some(&bad("A", 1.0))).is_ok());
        assert!(validate_role_rates(Some(&bad("", 1.0))).is_err());
        assert!(validate_role_rates(Some(&bad("A;B", 1.0))).is_err());
        assert!(validate_role_rates(Some(&bad("A", -1.0))).is_err());
        let dup = vec![
            RoleRate {
                name: "A".into(),
                rate: 1.0,
            },
            RoleRate {
                name: "a".into(),
                rate: 2.0,
            },
        ];
        assert!(validate_role_rates(Some(&dup)).is_err());
    }
}
