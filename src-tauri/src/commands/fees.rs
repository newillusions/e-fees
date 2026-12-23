//! Fee proposal management commands.
//!
//! This module provides Tauri commands for managing fee proposals (RFPs)
//! including CRUD operations, pagination, and JSON export for InDesign.

use super::AppState;
use crate::commands::fee_json;
use crate::commands::settings::get_settings_internal;
use crate::commands::utils::execute_with_manager;
use crate::crud_command;
use crate::db::types::record_key_string;
use crate::db::{Fee, FeeCreate, FeeUpdate, PaginatedResponse, PricingUpdate};

use log::{error, info, warn};
use std::path::Path;
use tauri::{AppHandle, Manager, State};

// ============================================================================
// FEE CRUD COMMANDS
// ============================================================================

/// Retrieve all fee proposals from the database.
crud_command!(get_fees, Vec<Fee>, get_fees, "fetch", "fee proposals");

/// Retrieve a paginated page of fees.
crud_command!(
    get_fees_page,
    PaginatedResponse<Fee>,
    get_fees_page,
    "fetch page",
    "fees",
    paginated
);

/// Create a new fee proposal in the database.
crud_command!(
    create_fee,
    Fee,
    FeeCreate,
    create_fee,
    "create",
    "fee proposal",
    data: fee
);

/// Delete a fee proposal from the database.
crud_command!(
    delete_fee,
    Fee,
    delete_fee,
    "delete",
    "fee proposal",
    id: String
);

/// Update an existing fee proposal in the database.
#[tauri::command]
pub async fn update_fee(
    id: String,
    fee: FeeUpdate,
    state: State<'_, AppState>,
) -> Result<Fee, String> {
    let fee_name = format!("fee proposal '{}'", id);
    execute_with_manager(
        &state,
        |manager| {
            let id_clone = id.clone();
            Box::pin(async move { manager.update_fee(&id_clone, fee).await })
        },
        "update",
        &fee_name,
    )
    .await
}

/// Update only the pricing-related fields of a fee proposal.
/// This is more efficient than update_fee when only pricing data changes.
#[tauri::command]
pub async fn update_fee_pricing(
    id: String,
    pricing: PricingUpdate,
    state: State<'_, AppState>,
) -> Result<Fee, String> {
    let fee_name = format!("fee pricing for '{}'", id);
    execute_with_manager(
        &state,
        |manager| {
            let id_clone = id.clone();
            Box::pin(async move { manager.update_fee_pricing(&id_clone, pricing).await })
        },
        "update",
        &fee_name,
    )
    .await
}

/// Explicitly release a fee's stage lock (set on issue/acceptance). The unlock
/// and its `activity_log` entry are written in one transaction.
#[tauri::command]
pub async fn unlock_fee_stage(
    id: String,
    reason: String,
    user: Option<String>,
    state: State<'_, AppState>,
) -> Result<Fee, String> {
    let fee_name = format!("fee stage lock for '{}'", id);
    let user = user
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| "system".to_string());
    execute_with_manager(
        &state,
        |manager| {
            let id_clone = id.clone();
            Box::pin(async move { manager.unlock_fee_stage(&id_clone, &reason, &user).await })
        },
        "unlock",
        &fee_name,
    )
    .await
}

// ============================================================================
// FEE VERSIONING COMMANDS
// ============================================================================

/// Clone a fee as a new revision with incremented rev number.
///
/// `author_email`/`author_name`/`notes` populate the new revision's audit
/// trail entry (`fee.revisions[]`) - see `Revision::new`'s doc comment for
/// why this must be populated for the DB-computed `rev` field and the
/// `fee_project_rev` unique index to work at all.
#[tauri::command]
pub async fn clone_fee_revision(
    fee_id: String,
    author_email: String,
    author_name: String,
    notes: String,
    state: State<'_, AppState>,
) -> Result<Fee, String> {
    let fee_name = format!("fee revision from '{}'", fee_id);
    execute_with_manager(
        &state,
        |manager| {
            let id = fee_id.clone();
            let author_email = author_email.clone();
            let author_name = author_name.clone();
            let notes = notes.clone();
            Box::pin(async move {
                manager
                    .clone_fee_as_revision(&id, &author_email, &author_name, &notes)
                    .await
            })
        },
        "clone revision",
        &fee_name,
    )
    .await
}

/// Get all fee revisions for a specific project.
#[tauri::command]
pub async fn get_fees_for_project(
    project_id: String,
    state: State<'_, AppState>,
) -> Result<Vec<Fee>, String> {
    let desc = format!("fees for project '{}'", project_id);
    execute_with_manager(
        &state,
        |manager| {
            let pid = project_id.clone();
            Box::pin(async move { manager.get_fees_for_project(&pid).await })
        },
        "fetch",
        &desc,
    )
    .await
}

// ============================================================================
// FEE JSON EXPORT COMMANDS
// ============================================================================

/// Write fee proposal data to JSON file in project folder.
///
/// This command fetches complete fee data including all linked records
/// and writes it to the project's JSON template file for InDesign integration.
/// Uses targeted queries for efficiency instead of fetching all records.
#[tauri::command]
pub async fn write_fee_to_json(
    rfp_id: String,
    state: State<'_, AppState>,
    app_handle: AppHandle,
    keep_old: Option<bool>,
) -> Result<String, String> {
    info!("Writing fee {} to JSON file", rfp_id);

    // Get fee and related records using targeted queries (not fetch-all)
    let (fee, project, company, contact, project_folder_path) = {
        let manager = state.read().await;

        // Get the fee by ID directly
        let fee = manager
            .get_fee_by_id(&rfp_id)
            .await
            .map_err(|e| format!("Failed to fetch fee: {}", e))?
            .ok_or_else(|| format!("Fee not found: {}", rfp_id))?;

        // Extract IDs from fee and fetch related records directly
        let project_id = record_key_string(&fee.project_id.key);
        let company_id = record_key_string(&fee.company_id.key);
        let contact_id = record_key_string(&fee.contact_id.key);

        let project = manager
            .get_project_by_id(&project_id)
            .await
            .map_err(|e| format!("Failed to fetch project: {}", e))?
            .ok_or_else(|| "Project not found for fee".to_string())?;

        let company = manager
            .get_company_by_id(&company_id)
            .await
            .map_err(|e| format!("Failed to fetch company: {}", e))?
            .ok_or_else(|| "Company not found for fee".to_string())?;

        let contact = manager
            .get_contact_by_id(&contact_id)
            .await
            .map_err(|e| format!("Failed to fetch contact: {}", e))?
            .ok_or_else(|| "Contact not found for fee".to_string())?;

        // Get project folder path from settings (config file)
        let app_settings = get_settings_internal(&app_handle).await?;
        let project_folder_path = app_settings.project_folder_path.unwrap_or_default();

        (fee, project, company, contact, project_folder_path)
    };

    if project_folder_path.is_empty() {
        return Err(
            "Configuration error: Project folder path not set. Please configure in Settings."
                .to_string(),
        );
    }

    let path = fee_json::export_fee_json_files(
        &project_folder_path,
        &fee,
        &project,
        &company,
        &contact,
        keep_old.unwrap_or(false),
    )?;

    Ok(format!("Successfully wrote fee data to: {}", path))
}

/// Refuse, before the desktop creates or renames anything, a fee whose values no client output can
/// print.
#[tauri::command]
pub async fn check_fee_export(fee_id: String, state: State<'_, AppState>) -> Result<(), String> {
    let manager = state.read().await;
    let fee = manager
        .get_fee_by_id(&fee_id)
        .await
        .map_err(|e| format!("Failed to fetch fee: {}", e))?
        .ok_or_else(|| format!("Fee not found: {}", fee_id))?;
    e_fees_core::export::check_printable_periods(&fee).map_err(|e| e.to_string())
}

/// Write fee proposal data to JSON file with enhanced error handling.
///
/// This is a safer version of write_fee_to_json that provides more detailed
/// error messages and handles edge cases more gracefully.
/// Uses targeted queries for efficiency instead of fetching all records.
#[tauri::command]
pub async fn write_fee_to_json_safe(
    fee_id: String,
    state: State<'_, AppState>,
    app_handle: AppHandle,
) -> Result<String, String> {
    use fee_json::{build_fee_json_paths, rename_template_file_if_needed, write_json_to_file};

    info!("Writing fee {} to JSON file (safe mode)", fee_id);

    // Validate fee_id format
    if fee_id.is_empty() {
        return Err("Fee ID cannot be empty".to_string());
    }

    // Get fee and related records using targeted queries (not fetch-all)
    let (fee, project, company, contact, project_folder_path) = {
        let manager = state.read().await;

        // Get the fee by ID directly
        let fee = manager
            .get_fee_by_id(&fee_id)
            .await
            .map_err(|e| {
                error!("Failed to fetch fee: {}", e);
                format!("Database error: Failed to fetch fee - {}", e)
            })?
            .ok_or_else(|| {
                error!("Fee not found: {}", fee_id);
                format!(
                    "Fee not found with ID: {}. It may have been deleted.",
                    fee_id
                )
            })?;

        // Extract IDs from fee and fetch related records directly
        let project_id = record_key_string(&fee.project_id.key);
        let company_id = record_key_string(&fee.company_id.key);
        let contact_id = record_key_string(&fee.contact_id.key);

        let project = manager
            .get_project_by_id(&project_id)
            .await
            .map_err(|e| {
                error!("Failed to fetch project: {}", e);
                format!("Database error: Failed to fetch project - {}", e)
            })?
            .ok_or_else(|| {
                error!("Project not found for fee: {}", fee_id);
                "Data integrity error: The project linked to this fee no longer exists.".to_string()
            })?;

        let company = manager
            .get_company_by_id(&company_id)
            .await
            .map_err(|e| {
                error!("Failed to fetch company: {}", e);
                format!("Database error: Failed to fetch company - {}", e)
            })?
            .ok_or_else(|| {
                error!("Company not found for fee: {}", fee_id);
                "Data integrity error: The company linked to this fee no longer exists.".to_string()
            })?;

        let contact = manager
            .get_contact_by_id(&contact_id)
            .await
            .map_err(|e| {
                error!("Failed to fetch contact: {}", e);
                format!("Database error: Failed to fetch contact - {}", e)
            })?
            .ok_or_else(|| {
                error!("Contact not found for fee: {}", fee_id);
                "Data integrity error: The contact linked to this fee no longer exists.".to_string()
            })?;

        // Get project folder path from settings (config file)
        let app_settings = get_settings_internal(&app_handle).await?;
        let project_folder_path = app_settings.project_folder_path.unwrap_or_default();

        (fee, project, company, contact, project_folder_path)
    };

    if project_folder_path.is_empty() {
        return Err(
            "Configuration error: Project folder path not set. Please configure in Settings."
                .to_string(),
        );
    }

    // Verify project folder exists
    if !Path::new(&project_folder_path).exists() {
        return Err(format!(
            "Configuration error: Project folder does not exist: {}",
            project_folder_path
        ));
    }

    // Build paths
    let paths = build_fee_json_paths(&project_folder_path, &project);

    // Check if project directory exists
    if !Path::new(&paths.old_json_path)
        .parent()
        .map(|p| p.exists())
        .unwrap_or(false)
    {
        warn!(
            "Project directory does not exist, attempting to create: {}",
            paths.old_json_path
        );
    }

    // Build JSON data
    let json_data = fee_json::client_fee_json_for(&fee, &project, &company, &contact, &paths)?;

    // Check for placeholder content
    if check_placeholder_content(&json_data) {
        warn!("Fee data contains placeholder content that should be updated");
    }

    // Rename template file if needed
    if let Err(e) = rename_template_file_if_needed(&paths.old_json_path, &paths.new_json_path) {
        warn!("Could not rename template file (may not exist): {}", e);
    }

    // Write JSON file
    write_json_to_file(&paths.new_json_path, &json_data)?;

    info!("Successfully wrote fee data to: {}", paths.new_json_path);
    Ok(format!(
        "Fee data exported successfully to:\n{}",
        paths.new_json_path
    ))
}

/// Check if JSON data contains placeholder content that should be updated.
fn check_placeholder_content(data: &serde_json::Value) -> bool {
    let placeholder_indicators = [
        "TBD",
        "TBC",
        "XXX",
        "TODO",
        "PLACEHOLDER",
        "[Project Name]",
        "[Company]",
        "[Contact]",
    ];

    if let Some(obj) = data.as_object() {
        for (_, value) in obj {
            if let Some(s) = value.as_str() {
                let upper = s.to_uppercase();
                for indicator in &placeholder_indicators {
                    if upper.contains(indicator) {
                        return true;
                    }
                }
            }
        }
    }
    false
}
