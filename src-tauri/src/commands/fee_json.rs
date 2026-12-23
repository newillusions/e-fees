//! Fee JSON export operations.
//!
//! This module provides helper functions for exporting fee proposal data to JSON files.
//! Extracted from mod.rs to improve code organization and testability.

use log::{error, info};
use std::fs;
use std::path::Path;
use surrealdb::types::RecordId;

use crate::db::types::record_key_string;
use crate::db::{Company, Contact, Fee, Project};
pub use e_fees_core::export::build_fee_json;
use e_fees_core::export::clean_record_key;

/// Find a fee record by ID from a list of fees.
///
/// Handles SurrealDB RecordId format variations including angle bracket wrappers.
pub fn find_fee_by_id<'a>(fees: &'a [Fee], rfp_id: &str) -> Option<&'a Fee> {
    fees.iter().find(|f| {
        if let Some(id) = &f.id {
            let db_id_clean = record_key_string(&id.key)
                .trim_start_matches('⟨')
                .trim_end_matches('⟩')
                .to_string();
            let input_id_clean = rfp_id.trim_start_matches("fee:").to_string();
            db_id_clean == input_id_clean
        } else {
            false
        }
    })
}

/// Find an entity by matching its RecordId key against a reference RecordId.
fn find_by_record_id<'a, T, F>(items: &'a [T], reference: &RecordId, get_id: F) -> Option<&'a T>
where
    F: Fn(&'a T) -> Option<&'a RecordId>,
{
    items.iter().find(|item| {
        if let Some(id) = get_id(item) {
            record_key_string(&reference.key) == record_key_string(&id.key)
        } else {
            false
        }
    })
}

/// Find a project by matching its ID against a fee's project_id.
pub fn find_project_for_fee<'a>(projects: &'a [Project], fee: &Fee) -> Option<&'a Project> {
    find_by_record_id(projects, &fee.project_id, |p| p.id.as_ref())
}

/// Find a company by matching its ID against a fee's company_id.
pub fn find_company_for_fee<'a>(companies: &'a [Company], fee: &Fee) -> Option<&'a Company> {
    find_by_record_id(companies, &fee.company_id, |c| c.id.as_ref())
}

/// Find a contact by matching its ID against a fee's contact_id.
pub fn find_contact_for_fee<'a>(contacts: &'a [Contact], fee: &Fee) -> Option<&'a Contact> {
    find_by_record_id(contacts, &fee.contact_id, |c| c.id.as_ref())
}

/// Build the file paths for fee JSON export.
pub struct FeeJsonPaths {
    pub project_dir: String,
    pub old_json_path: String,
    pub new_json_path: String,
}

/// Calculate the file paths for fee JSON export.
pub fn build_fee_json_paths(project_folder_path: &str, project: &Project) -> FeeJsonPaths {
    let project_number = clean_record_key(&project.number.id);

    let project_dir = format!(
        "{}/01 RFPs/{} {}",
        project_folder_path, project_number, project.name_short
    );
    let old_json_path = format!(
        "{}/02 Proposal/{}-var Default Values.json",
        project_dir, project_number
    );
    let new_json_path = format!("{}/02 Proposal/{}-var.json", project_dir, project_number);

    FeeJsonPaths {
        project_dir,
        old_json_path,
        new_json_path,
    }
}

/// Rename template file if needed (removes "Default Values" from filename).
///
/// Returns Ok(()) if rename succeeded or wasn't needed, Err on failure.
pub fn rename_template_file_if_needed(old_path: &str, new_path: &str) -> Result<(), String> {
    if Path::new(old_path).exists() && !Path::new(new_path).exists() {
        info!(
            "Renaming template file from '{}' to '{}'",
            old_path, new_path
        );

        // Check if file might be syncing
        if let Ok(metadata) = fs::metadata(old_path) {
            if let Ok(modified) = metadata.modified() {
                if let Ok(elapsed) = modified.elapsed() {
                    if elapsed.as_secs() < 30 {
                        info!("File was recently modified, waiting for potential sync...");
                        std::thread::sleep(std::time::Duration::from_secs(2));
                    }
                }
            }
        }

        fs::rename(old_path, new_path).map_err(|e| {
            error!("Failed to rename file: {}", e);
            format!(
                "Failed to rename file from '{}' to '{}': {}",
                old_path, new_path, e
            )
        })?;
    }
    Ok(())
}

/// Write JSON data to a file, creating parent directories if needed.
pub fn write_json_to_file(
    json_file_path: &str,
    json_data: &serde_json::Value,
) -> Result<(), String> {
    // Ensure directory exists
    if let Some(parent) = Path::new(json_file_path).parent() {
        fs::create_dir_all(parent).map_err(|e| {
            error!("Failed to create directory: {}", e);
            format!("Failed to create directory: {}", e)
        })?;
    }

    // Write JSON file
    let json_string = serde_json::to_string_pretty(json_data).map_err(|e| {
        error!("Failed to serialize JSON: {}", e);
        format!("Failed to serialize JSON: {}", e)
    })?;

    fs::write(json_file_path, json_string).map_err(|e| {
        error!("Failed to write file: {}", e);
        format!("Failed to write file: {}", e)
    })?;

    info!("Successfully wrote fee data to: {}", json_file_path);
    Ok(())
}

/// Write the fee's `var.json` into its project folder. The fee is checked before any file is
/// touched, so a refusal leaves the folder as it was. With `keep_old`, an existing file is first
/// renamed with an `_old` suffix. Returns the path written.
pub fn export_fee_json_files(
    project_folder_path: &str,
    fee: &Fee,
    project: &Project,
    company: &Company,
    contact: &Contact,
    keep_old: bool,
) -> Result<String, String> {
    let paths = build_fee_json_paths(project_folder_path, project);
    let data = client_fee_json_for(fee, project, company, contact, &paths)?;
    if keep_old {
        keep_as_old(Path::new(&paths.new_json_path))?;
    }
    rename_template_file_if_needed(&paths.old_json_path, &paths.new_json_path)?;
    write_json_to_file(&paths.new_json_path, &data)?;
    Ok(paths.new_json_path)
}

/// The data for `var.json`. A refusal names an older file that stays in the folder, because it
/// now says something else than the proposal does.
pub fn client_fee_json_for(
    fee: &Fee,
    project: &Project,
    company: &Company,
    contact: &Contact,
    paths: &FeeJsonPaths,
) -> Result<serde_json::Value, String> {
    e_fees_core::export::client_fee_json(fee, project, company, contact).map_err(|error| {
        let file = Path::new(&paths.new_json_path);
        match file.file_name().filter(|_| file.exists()) {
            Some(name) => format!(
                "{error} An older {} is still in the project folder and does not match this \
                 proposal.",
                name.to_string_lossy()
            ),
            None => error,
        }
    })
}

/// Rename `<name>.json` to the first free `<name>_old.json`, `<name>_old2.json`, ...
fn keep_as_old(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    let stem = path.with_extension("");
    let free = std::iter::once("_old".to_string())
        .chain((2..).map(|n| format!("_old{n}")))
        .map(|suffix| std::path::PathBuf::from(format!("{}{suffix}.json", stem.display())))
        .find(|candidate| !candidate.exists())
        .ok_or_else(|| "No free name for the old file".to_string())?;
    fs::rename(path, free).map_err(|e| format!("Failed to rename the existing file: {e}"))
}

#[cfg(test)]
mod export_tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn records(validity_days: i64) -> (Fee, Project, Company, Contact) {
        let time = serde_json::json!({
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
        });
        let mut fee: Fee = serde_json::from_value(serde_json::json!({
            "name": "Fee", "number": "25-96501-FP-01", "status": "Draft",
            "project_id": RecordId::new("projects", "25_96501"),
            "company_id": RecordId::new("company", "c1"),
            "contact_id": RecordId::new("contacts", "k1"), "time": time
        }))
        .unwrap();
        fee.validity_days = Some(validity_days);
        fee.payment_days = Some(14);
        let project: Project = serde_json::from_value(serde_json::json!({
            "name": "Sample Centre", "name_short": "Sample", "status": "RFP", "area": "a",
            "city": "c", "country": "U.A.E.", "folder": "f", "time": time,
            "number": { "year": 25, "country": 965, "seq": 1, "id": "25-96501" }
        }))
        .unwrap();
        let company: Company = serde_json::from_value(serde_json::json!({
            "name": "Sample LLC", "name_short": "SL", "abbreviation": "SL",
            "city": "c", "country": "U.A.E.", "time": time
        }))
        .unwrap();
        let contact: Contact = serde_json::from_value(serde_json::json!({})).unwrap();
        (fee, project, company, contact)
    }

    /// A project folder that already holds a var.json and the template file.
    fn folder(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("efees-json-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let proposal = root.join("01 RFPs/25-96501 Sample/02 Proposal");
        fs::create_dir_all(&proposal).unwrap();
        fs::write(proposal.join("25-96501-var.json"), "{\"hand\": \"edited\"}").unwrap();
        fs::write(proposal.join("25-96501-var Default Values.json"), "{}").unwrap();
        root
    }

    fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    files.insert(path.clone(), Vec::new());
                    pending.push(path);
                } else {
                    files.insert(path.clone(), fs::read(&path).unwrap());
                }
            }
        }
        files
    }

    #[test]
    fn a_refused_overwrite_leaves_the_folder_byte_for_byte_as_before() {
        let root = folder("refused");
        let before = snapshot(&root);
        let (fee, project, company, contact) = records(30);
        let base = root.to_str().unwrap();
        for keep_old in [true, false] {
            let error = export_fee_json_files(base, &fee, &project, &company, &contact, keep_old)
                .unwrap_err();
            assert!(error.contains("validity"), "{error}");
            assert!(
                error.contains("older 25-96501-var.json is still in the project folder"),
                "{error}"
            );
            assert_eq!(snapshot(&root), before);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_overwrite_keeps_the_old_file_beside_the_new_one() {
        let root = folder("kept");
        let proposal = root.join("01 RFPs/25-96501 Sample/02 Proposal");
        fs::write(proposal.join("25-96501-var_old.json"), "older").unwrap();
        let (fee, project, company, contact) = records(60);
        let base = root.to_str().unwrap();
        export_fee_json_files(base, &fee, &project, &company, &contact, true).unwrap();
        assert_eq!(
            fs::read_to_string(proposal.join("25-96501-var_old2.json")).unwrap(),
            "{\"hand\": \"edited\"}"
        );
        assert_eq!(
            fs::read_to_string(proposal.join("25-96501-var_old.json")).unwrap(),
            "older"
        );
        assert!(fs::read_to_string(proposal.join("25-96501-var.json"))
            .unwrap()
            .contains("02 Document Number"));
        let _ = fs::remove_dir_all(&root);
    }
}
