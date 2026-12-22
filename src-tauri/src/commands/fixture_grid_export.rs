use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

/// ZIP local-file-header magic; every .xlsx starts with it.
const ZIP_MAGIC: &[u8; 4] = b"PK\x03\x04";
const DEFAULT_NAME: &str = "fixture-schedule.xlsx";

/// Reject anything that is not an .xlsx (ZIP container) payload.
pub fn validate_xlsx_bytes(data: &[u8]) -> Result<(), String> {
    if data.len() < ZIP_MAGIC.len() || &data[..ZIP_MAGIC.len()] != ZIP_MAGIC {
        return Err("Refusing to save: data is not an .xlsx (ZIP) workbook".to_string());
    }
    Ok(())
}

/// The path the user picked must end in .xlsx; a missing extension gets it appended.
pub fn ensure_xlsx_path(path: PathBuf) -> Result<PathBuf, String> {
    match path.extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case("xlsx") => Ok(path),
        None => {
            let mut s = path.into_os_string();
            s.push(".xlsx");
            Ok(PathBuf::from(s))
        }
        Some(_) => Err(format!(
            "Refusing to save: {} must have the .xlsx extension",
            path.display()
        )),
    }
}

/// Suggested file name for the dialog: a bare file name only, never a path.
pub fn sanitize_suggested_name(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    if base.is_empty() {
        DEFAULT_NAME.to_string()
    } else {
        base.to_string()
    }
}

/// Write bytes to a brand-new file. Refuses to touch an existing path, so a
/// fixture-grid export can never overwrite a workbook (formulas included).
pub fn write_new_file_at(path: &Path, data: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                format!("File exists - choose a new name ({})", path.display())
            } else {
                format!("Could not create {}: {}", path.display(), e)
            }
        })?;
    file.write_all(data)
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("Could not write {}: {}", path.display(), e))
}

/// Save a fixture-grid export (.xlsx bytes built in the webview).
///
/// The renderer supplies bytes and a suggested file name only. The save dialog
/// is opened here on the Rust side and the file is written only to the path the
/// dialog returns, so the webview can never choose where bytes land. Bytes must
/// be a ZIP/.xlsx payload, the path must end in .xlsx, and an existing file is
/// never overwritten. Returns the saved path, or None when the user cancels.
#[tauri::command]
pub async fn save_fixture_xlsx(
    app: AppHandle,
    data: Vec<u8>,
    suggested_name: String,
) -> Result<Option<String>, String> {
    validate_xlsx_bytes(&data)?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Export fixture schedule")
        .set_file_name(sanitize_suggested_name(&suggested_name))
        .add_filter("Excel workbook", &["xlsx"])
        .save_file(move |picked| {
            let _ = tx.send(picked);
        });
    let picked = rx.await.map_err(|_| "Save dialog closed unexpectedly".to_string())?;
    let Some(picked) = picked else {
        return Ok(None);
    };
    let path = ensure_xlsx_path(picked.into_path().map_err(|e| e.to_string())?)?;
    write_new_file_at(&path, &data)?;
    Ok(Some(path.display().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("efees-fixture-grid-{}-{}", std::process::id(), name))
    }

    #[test]
    fn rejects_non_zip_bytes() {
        assert!(validate_xlsx_bytes(b"").is_err());
        assert!(validate_xlsx_bytes(b"PK").is_err());
        assert!(validate_xlsx_bytes(b"#!/bin/sh\necho pwned\n").is_err());
        assert!(validate_xlsx_bytes(b"%PDF-1.7").is_err());
    }

    #[test]
    fn accepts_zip_magic() {
        assert!(validate_xlsx_bytes(b"PK\x03\x04rest-of-zip").is_ok());
    }

    #[test]
    fn requires_xlsx_extension() {
        assert!(ensure_xlsx_path(PathBuf::from("/tmp/a.xlsx")).is_ok());
        assert!(ensure_xlsx_path(PathBuf::from("/tmp/a.XLSX")).is_ok());
        assert_eq!(
            ensure_xlsx_path(PathBuf::from("/tmp/a")).unwrap(),
            PathBuf::from("/tmp/a.xlsx")
        );
        assert!(ensure_xlsx_path(PathBuf::from("/tmp/a.sh")).is_err());
        assert!(ensure_xlsx_path(PathBuf::from("/tmp/a.xlsx.sh")).is_err());
    }

    #[test]
    fn suggested_name_is_a_bare_file_name() {
        assert_eq!(sanitize_suggested_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_suggested_name("/tmp/x.xlsx"), "x.xlsx");
        assert_eq!(sanitize_suggested_name(""), DEFAULT_NAME);
        assert_eq!(sanitize_suggested_name(".."), DEFAULT_NAME);
    }

    #[test]
    fn writes_a_new_file() {
        let p = scratch("new.xlsx");
        let _ = std::fs::remove_file(&p);
        write_new_file_at(&p, b"abc").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"abc");
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn refuses_to_overwrite_an_existing_file() {
        let p = scratch("existing.xlsx");
        std::fs::write(&p, b"original").unwrap();
        let err = write_new_file_at(&p, b"changed").unwrap_err();
        assert!(err.contains("File exists"), "{err}");
        assert_eq!(std::fs::read(&p).unwrap(), b"original");
        std::fs::remove_file(&p).unwrap();
    }
}
