//! ConfigManager — YAML config with hot-reload, schema validation, and callbacks.
//!
//! Thread-safe via Arc<RwLock<>>. Supports dot-notation key access, typed getters,
//! defaults merging, filesystem watching (notify v6), polling fallback, and per-key
//! change callbacks.

use notify::{Config as NotifyConfig, Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime};

/// Schema entry describing expected type and hot-reload behavior.
#[derive(Clone, Debug)]
pub struct SchemaEntry {
    /// Expected type name: "str", "i64", "f64", "bool"
    pub type_name: String,
    /// Whether the value can be reloaded without restart (default true)
    pub hot: bool,
}

type Callback = Box<dyn Fn(Option<serde_yaml::Value>, Option<serde_yaml::Value>) + Send + Sync>;

struct Inner {
    data: HashMap<String, serde_yaml::Value>,
}

/// YAML config manager with hot-reload, schema validation, and change callbacks.
pub struct ConfigManager {
    path: String,
    defaults: HashMap<String, serde_yaml::Value>,
    schema: HashMap<String, SchemaEntry>,
    poll_interval_secs: u64,
    inner: Arc<RwLock<Inner>>,
    callbacks: Arc<Mutex<HashMap<String, Vec<Callback>>>>,
    last_mtime: Arc<Mutex<Option<SystemTime>>>,
    stop_tx: Arc<Mutex<Option<std::sync::mpsc::Sender<()>>>>,
    _watcher: Arc<Mutex<Option<RecommendedWatcher>>>,
}

impl ConfigManager {
    /// Create a new ConfigManager.
    ///
    /// - `path`: path to YAML config file (may not exist yet)
    /// - `defaults`: flat dot-notation key → value defaults
    /// - `schema`: flat dot-notation key → SchemaEntry for validation
    /// - `poll_interval_secs`: polling fallback interval in seconds
    pub fn new(
        path: String,
        defaults: HashMap<String, serde_yaml::Value>,
        schema: HashMap<String, SchemaEntry>,
        poll_interval_secs: u64,
    ) -> Self {
        let inner = Arc::new(RwLock::new(Inner {
            data: HashMap::new(),
        }));

        let mgr = Self {
            path,
            defaults,
            schema,
            poll_interval_secs,
            inner,
            callbacks: Arc::new(Mutex::new(HashMap::new())),
            last_mtime: Arc::new(Mutex::new(None)),
            stop_tx: Arc::new(Mutex::new(None)),
            _watcher: Arc::new(Mutex::new(None)),
        };

        mgr.load_initial();
        mgr
    }

    // ------------------------------------------------------------------
    // Public API
    // ------------------------------------------------------------------

    /// Get a value by dot-notation key. Returns None if not found.
    pub fn get(&self, key: &str) -> Option<serde_yaml::Value> {
        let inner = self.inner.read().unwrap();
        get_nested(&inner.data, key)
    }

    /// Get a string value by dot-notation key.
    pub fn get_str(&self, key: &str) -> Option<String> {
        self.get(key)
            .and_then(|v| v.as_str().map(|s| s.to_string()))
    }

    /// Get an i64 value by dot-notation key.
    pub fn get_i64(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(|v| v.as_i64())
    }

    /// Get an f64 value by dot-notation key.
    pub fn get_f64(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(|v| v.as_f64())
    }

    /// Get a bool value by dot-notation key.
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(|v| v.as_bool())
    }

    /// Register a callback that fires when the value at `key` changes.
    /// Callback signature: `fn(old_value, new_value)`.
    pub fn on_change<F>(&self, key: &str, callback: F)
    where
        F: Fn(Option<serde_yaml::Value>, Option<serde_yaml::Value>) + Send + Sync + 'static,
    {
        let mut cbs = self.callbacks.lock().unwrap();
        cbs.entry(key.to_string())
            .or_default()
            .push(Box::new(callback));
    }

    /// Start filesystem watcher and polling fallback.
    pub fn start_watching(self: &Arc<Self>) {
        let path = self.path.clone();
        let this = Arc::clone(self);

        // Debounce state: last event time
        let debounce_deadline: Arc<Mutex<Option<std::time::Instant>>> = Arc::new(Mutex::new(None));
        let debounce_clone = Arc::clone(&debounce_deadline);
        let this_notify = Arc::clone(&this);

        // notify v6 watcher
        let watcher_result = RecommendedWatcher::new(
            move |res: Result<Event, notify::Error>| {
                if let Ok(event) = res {
                    use notify::EventKind::*;
                    match event.kind {
                        Modify(_) | Create(_) | Remove(_) => {
                            // Check if event concerns our config file
                            let our_path = PathBuf::from(&this_notify.path);
                            let relevant = event.paths.iter().any(|p| {
                                p == &our_path
                                    || p.canonicalize().ok() == our_path.canonicalize().ok()
                            });
                            if relevant {
                                let mut dl = debounce_clone.lock().unwrap();
                                *dl = Some(std::time::Instant::now() + Duration::from_millis(500));
                            }
                        }
                        _ => {}
                    }
                }
            },
            NotifyConfig::default(),
        );

        match watcher_result {
            Ok(mut watcher) => {
                let watch_dir = PathBuf::from(&path)
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .to_path_buf();

                let _ = watcher.watch(&watch_dir, RecursiveMode::NonRecursive);
                *self._watcher.lock().unwrap() = Some(watcher);
                log::debug!("notify watcher started for {:?}", watch_dir);
            }
            Err(e) => {
                log::warn!(
                    "Failed to start notify watcher: {}. Using poll-only mode.",
                    e
                );
            }
        }

        // Background thread: drives debounce + polling fallback
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        *self.stop_tx.lock().unwrap() = Some(stop_tx);

        let this_bg = Arc::clone(self);
        let poll_interval = self.poll_interval_secs;

        std::thread::Builder::new()
            .name("config-watcher".to_string())
            .spawn(move || {
                let mut last_poll = std::time::Instant::now();

                loop {
                    // Check for stop signal (non-blocking)
                    if stop_rx.try_recv().is_ok() {
                        break;
                    }

                    // Drive debounce: if deadline passed, reload
                    {
                        let mut dl = debounce_deadline.lock().unwrap();
                        if let Some(deadline) = *dl
                            && std::time::Instant::now() >= deadline
                        {
                            *dl = None;
                            drop(dl);
                            this_bg.reload();
                        }
                    }

                    // Polling fallback: check mtime every poll_interval
                    if last_poll.elapsed().as_secs() >= poll_interval {
                        last_poll = std::time::Instant::now();
                        if this_bg.mtime_changed() {
                            log::debug!("Poll detected change in {}", this_bg.path);
                            this_bg.reload();
                        }
                    }

                    std::thread::sleep(Duration::from_millis(50));
                }
                log::debug!("config-watcher thread exiting");
            })
            .unwrap();
    }

    /// Stop filesystem watcher and polling thread.
    pub fn stop_watching(&self) {
        if let Some(tx) = self.stop_tx.lock().unwrap().take() {
            let _ = tx.send(());
        }
        *self._watcher.lock().unwrap() = None;
        log::debug!("config watchers stopped");
    }

    // ------------------------------------------------------------------
    // Internal
    // ------------------------------------------------------------------

    fn load_initial(&self) {
        if !std::path::Path::new(&self.path).exists() {
            log::info!("Config file not found, using defaults: {}", self.path);
            let mut inner = self.inner.write().unwrap();
            inner.data = expand_defaults(&self.defaults);
            return;
        }

        match parse_yaml_file(&self.path) {
            Ok(raw) => {
                let merged = deep_merge_flat_defaults(&self.defaults, raw);
                if let Some(errors) = validate_schema(&merged, &self.schema) {
                    log::warn!(
                        "Config validation failed on load, using defaults. Errors: {:?}",
                        errors
                    );
                    let mut inner = self.inner.write().unwrap();
                    inner.data = expand_defaults(&self.defaults);
                    return;
                }
                let mtime = get_mtime(&self.path);
                *self.last_mtime.lock().unwrap() = mtime;
                let mut inner = self.inner.write().unwrap();
                inner.data = merged;
                log::info!("Config loaded from {}", self.path);
            }
            Err(e) => {
                log::warn!(
                    "Failed to parse config on load ({}), using defaults: {}",
                    self.path,
                    e
                );
                let mut inner = self.inner.write().unwrap();
                inner.data = expand_defaults(&self.defaults);
            }
        }
    }

    fn reload(&self) {
        if !std::path::Path::new(&self.path).exists() {
            log::debug!("Config file gone during reload: {}", self.path);
            return;
        }

        let raw = match parse_yaml_file(&self.path) {
            Ok(r) => r,
            Err(e) => {
                log::warn!("Reload parse error ({}): {}", self.path, e);
                return;
            }
        };

        let merged = deep_merge_flat_defaults(&self.defaults, raw);

        if let Some(errors) = validate_schema(&merged, &self.schema) {
            log::error!(
                "Reload rejected (schema mismatch), keeping previous values. Errors: {:?}",
                errors
            );
            return;
        }

        let old_data = {
            let inner = self.inner.read().unwrap();
            inner.data.clone()
        };

        // Log changes and warn on non-hot keys
        log_changes(&old_data, &merged, &self.schema);

        {
            let mut inner = self.inner.write().unwrap();
            inner.data = merged.clone();
        }

        *self.last_mtime.lock().unwrap() = get_mtime(&self.path);

        self.fire_callbacks(&old_data, &merged);
    }

    fn mtime_changed(&self) -> bool {
        let current = get_mtime(&self.path);
        let last = *self.last_mtime.lock().unwrap();
        current != last && current.is_some()
    }

    fn fire_callbacks(
        &self,
        old_data: &HashMap<String, serde_yaml::Value>,
        new_data: &HashMap<String, serde_yaml::Value>,
    ) {
        let cbs = self.callbacks.lock().unwrap();
        for (key, handlers) in cbs.iter() {
            let old_val = get_nested(old_data, key);
            let new_val = get_nested(new_data, key);
            if old_val != new_val {
                for handler in handlers {
                    handler(old_val.clone(), new_val.clone());
                }
            }
        }
    }
}

// ------------------------------------------------------------------
// Free functions
// ------------------------------------------------------------------

/// Parse a YAML file into a nested HashMap.
fn parse_yaml_file(path: &str) -> Result<HashMap<String, serde_yaml::Value>, String> {
    let content = std::fs::read_to_string(path).map_err(|e| format!("read error: {}", e))?;
    let value: serde_yaml::Value =
        serde_yaml::from_str(&content).map_err(|e| format!("yaml parse error: {}", e))?;
    match value {
        serde_yaml::Value::Mapping(m) => {
            let mut map = HashMap::new();
            for (k, v) in m {
                if let Some(key) = k.as_str() {
                    map.insert(key.to_string(), v);
                }
            }
            Ok(map)
        }
        // A non-mapping root (list, scalar, empty file) is an error, never an
        // empty map: that would silently reset every value to defaults.
        serde_yaml::Value::Null => Err("config root must be a mapping, got empty document".to_string()),
        serde_yaml::Value::Sequence(_) => Err("config root must be a mapping, got list".to_string()),
        _ => Err("config root must be a mapping, got scalar".to_string()),
    }
}

/// Resolve a dot-notation key against a nested YAML map.
/// The top-level data is a `HashMap<String, serde_yaml::Value>` where values may be mappings.
fn get_nested(data: &HashMap<String, serde_yaml::Value>, key: &str) -> Option<serde_yaml::Value> {
    let parts: Vec<&str> = key.splitn(2, '.').collect();
    let first = parts[0];
    let value = data.get(first)?;

    if parts.len() == 1 {
        return Some(value.clone());
    }

    // Recurse into nested mapping
    let rest = parts[1];
    match value {
        serde_yaml::Value::Mapping(m) => {
            let nested_map: HashMap<String, serde_yaml::Value> = m
                .iter()
                .filter_map(|(k, v)| k.as_str().map(|s| (s.to_string(), v.clone())))
                .collect();
            get_nested(&nested_map, rest)
        }
        _ => None,
    }
}

/// Expand flat dot-notation defaults into a nested HashMap.
/// e.g. `{"service.name": "foo"}` → `{"service": {"name": "foo"}}`
fn expand_defaults(
    defaults: &HashMap<String, serde_yaml::Value>,
) -> HashMap<String, serde_yaml::Value> {
    let mut result: HashMap<String, serde_yaml::Value> = HashMap::new();
    for (key, value) in defaults {
        set_nested(&mut result, key, value.clone());
    }
    result
}

/// Set a dot-notation key in a nested HashMap, creating intermediate mappings as needed.
fn set_nested(data: &mut HashMap<String, serde_yaml::Value>, key: &str, value: serde_yaml::Value) {
    let parts: Vec<&str> = key.splitn(2, '.').collect();
    if parts.len() == 1 {
        data.insert(parts[0].to_string(), value);
        return;
    }

    let entry = data
        .entry(parts[0].to_string())
        .or_insert_with(|| serde_yaml::Value::Mapping(serde_yaml::Mapping::new()));

    match entry {
        serde_yaml::Value::Mapping(m) => {
            let mut sub: HashMap<String, serde_yaml::Value> = m
                .iter()
                .filter_map(|(k, v)| k.as_str().map(|s| (s.to_string(), v.clone())))
                .collect();
            set_nested(&mut sub, parts[1], value);
            *m = sub
                .into_iter()
                .map(|(k, v)| (serde_yaml::Value::String(k), v))
                .collect();
        }
        _ => {
            // Overwrite non-mapping with mapping
            let mut sub = HashMap::new();
            set_nested(&mut sub, parts[1], value);
            *entry = serde_yaml::Value::Mapping(
                sub.into_iter()
                    .map(|(k, v)| (serde_yaml::Value::String(k), v))
                    .collect(),
            );
        }
    }
}

/// Deep merge flat defaults (expanded) with a file-loaded nested map. File wins on conflicts.
fn deep_merge_flat_defaults(
    defaults: &HashMap<String, serde_yaml::Value>,
    file_data: HashMap<String, serde_yaml::Value>,
) -> HashMap<String, serde_yaml::Value> {
    let expanded = expand_defaults(defaults);
    deep_merge(expanded, file_data)
}

/// Recursively merge `override_map` into `base`. Override wins on leaf conflicts.
fn deep_merge(
    base: HashMap<String, serde_yaml::Value>,
    override_map: HashMap<String, serde_yaml::Value>,
) -> HashMap<String, serde_yaml::Value> {
    let mut result = base;
    for (key, over_val) in override_map {
        let entry = result.entry(key).or_insert(serde_yaml::Value::Null);
        match (entry.clone(), over_val.clone()) {
            (serde_yaml::Value::Mapping(base_m), serde_yaml::Value::Mapping(over_m)) => {
                let base_nested: HashMap<String, serde_yaml::Value> = base_m
                    .iter()
                    .filter_map(|(k, v)| k.as_str().map(|s| (s.to_string(), v.clone())))
                    .collect();
                let over_nested: HashMap<String, serde_yaml::Value> = over_m
                    .iter()
                    .filter_map(|(k, v)| k.as_str().map(|s| (s.to_string(), v.clone())))
                    .collect();
                let merged = deep_merge(base_nested, over_nested);
                *entry = serde_yaml::Value::Mapping(
                    merged
                        .into_iter()
                        .map(|(k, v)| (serde_yaml::Value::String(k), v))
                        .collect(),
                );
            }
            _ => {
                *entry = over_val;
            }
        }
    }
    result
}

/// Validate the config data against the schema. Returns Some(errors) if invalid, None if valid.
fn validate_schema(
    data: &HashMap<String, serde_yaml::Value>,
    schema: &HashMap<String, SchemaEntry>,
) -> Option<Vec<String>> {
    if schema.is_empty() {
        return None;
    }

    let mut errors = Vec::new();
    for (key, entry) in schema {
        if let Some(value) = get_nested(data, key) {
            let type_ok = match entry.type_name.as_str() {
                "str" | "string" => value.is_string(),
                "i64" | "int" | "integer" => value.is_i64() || value.is_u64(),
                "f64" | "float" => value.is_f64() || value.is_i64() || value.is_u64(),
                "bool" | "boolean" => value.is_bool(),
                _ => true, // Unknown type — skip validation
            };
            if !type_ok {
                errors.push(format!(
                    "{}: expected {}, got {:?}",
                    key, entry.type_name, value
                ));
            }

            // Warn on non-hot keys (logged only; not an error)
            if !entry.hot {
                log::warn!("{}: hot=false (requires restart)", key);
            }
        }
    }

    if errors.is_empty() {
        None
    } else {
        Some(errors)
    }
}

/// Log changed keys; warn on non-hot ones.
fn log_changes(
    old: &HashMap<String, serde_yaml::Value>,
    new: &HashMap<String, serde_yaml::Value>,
    schema: &HashMap<String, SchemaEntry>,
) {
    let all_keys = collect_all_leaf_keys(old, new, "");
    for key in all_keys {
        let old_val = get_nested(old, &key);
        let new_val = get_nested(new, &key);
        if old_val != new_val {
            if let Some(entry) = schema.get(&key)
                && !entry.hot
            {
                log::warn!(
                    "Changed {}: {:?} → {:?} (requires restart)",
                    key,
                    old_val,
                    new_val
                );
                continue;
            }
            log::info!("Reloaded: {}: {:?} → {:?}", key, old_val, new_val);
        }
    }
}

/// Collect all dot-notation leaf keys present in either old or new data.
fn collect_all_leaf_keys(
    old: &HashMap<String, serde_yaml::Value>,
    new: &HashMap<String, serde_yaml::Value>,
    prefix: &str,
) -> Vec<String> {
    let mut keys = Vec::new();
    let all_top: std::collections::HashSet<&String> = old.keys().chain(new.keys()).collect();

    for k in all_top {
        let full = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{}.{}", prefix, k)
        };

        let old_v = old.get(k);
        let new_v = new.get(k);

        let old_is_map = old_v.map(|v| v.is_mapping()).unwrap_or(false);
        let new_is_map = new_v.map(|v| v.is_mapping()).unwrap_or(false);

        if old_is_map || new_is_map {
            let empty = HashMap::new();
            let old_nested: HashMap<String, serde_yaml::Value> = old_v
                .and_then(|v| v.as_mapping())
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| k.as_str().map(|s| (s.to_string(), v.clone())))
                        .collect()
                })
                .unwrap_or(empty.clone());
            let new_nested: HashMap<String, serde_yaml::Value> = new_v
                .and_then(|v| v.as_mapping())
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| k.as_str().map(|s| (s.to_string(), v.clone())))
                        .collect()
                })
                .unwrap_or(empty);
            keys.extend(collect_all_leaf_keys(&old_nested, &new_nested, &full));
        } else {
            keys.push(full);
        }
    }
    keys
}

/// Get the mtime of a file, returning None if the file doesn't exist.
fn get_mtime(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}
