//! Installed trusted tab packages. Only an atomically published index is loaded.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

const PACKAGE_LIMIT: u64 = 16 * 1024 * 1024;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Installed {
    pub manifest: Value,
    pub revision: String,
    pub files: Vec<String>,
}
#[derive(Default)]
pub struct Catalog {
    root: Option<PathBuf>,
    files: Option<std::sync::Arc<dyn crate::system::SystemFiles>>,
    installed: BTreeMap<String, Installed>,
}
fn regular(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("Expected a regular file without symbolic links".into());
    }
    Ok(())
}
fn relative(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.contains(['\\', '\0', '?', '#', '%', ':'])
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
        || Path::new(name)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || name
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err("Invalid package resource path".into());
    }
    Ok(())
}
fn identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn schema(schema: &Value, depth: usize) -> Result<(), String> {
    if depth > 32 || !schema.is_object() {
        return Err("Invalid configuration schema".into());
    }
    let supported = [
        "type",
        "properties",
        "required",
        "additionalProperties",
        "items",
        "minimum",
        "maximum",
        "enum",
        "absolutePath",
        "maxBytes",
        "description",
    ];
    if schema
        .as_object()
        .unwrap()
        .keys()
        .any(|k| !supported.contains(&k.as_str()))
    {
        return Err("Unsupported schema keyword".into());
    }
    let types = [
        "object", "array", "string", "null", "boolean", "integer", "number",
    ];
    if let Some(t) = schema.get("type") {
        let valid = t.as_str().is_some_and(|s| types.contains(&s))
            || t.as_array().is_some_and(|a| {
                !a.is_empty()
                    && a.iter()
                        .all(|v| v.as_str().is_some_and(|s| types.contains(&s)))
            });
        if !valid {
            return Err("Invalid schema type".into());
        }
    }
    if let Some(p) = schema.get("properties") {
        for child in p.as_object().ok_or("Invalid schema properties")?.values() {
            self::schema(child, depth + 1)?;
        }
    }
    for key in ["items", "additionalProperties"] {
        if let Some(child) = schema.get(key) {
            if key == "additionalProperties" && child.is_boolean() {
                continue;
            }
            self::schema(child, depth + 1)?;
        }
    }
    if let Some(required) = schema.get("required") {
        if !required
            .as_array()
            .is_some_and(|a| a.iter().all(Value::is_string))
        {
            return Err("Invalid required schema fields".into());
        }
    }
    for key in ["minimum", "maximum"] {
        if schema.get(key).is_some_and(|v| !v.is_number()) {
            return Err("Invalid numeric schema bound".into());
        }
    }
    if schema.get("maxBytes").is_some_and(|v| v.as_u64().is_none())
        || schema.get("absolutePath").is_some_and(|v| !v.is_boolean())
        || schema.get("enum").is_some_and(|v| !v.is_array())
    {
        return Err("Invalid schema constraint".into());
    }
    Ok(())
}
fn validate_manifest(m: &Value) -> Result<Vec<String>, String> {
    let fields = [
        "packageVersion",
        "id",
        "label",
        "description",
        "sdkVersion",
        "configVersion",
        "entrypoint",
        "icon",
        "stylesheet",
        "capabilities",
        "defaults",
        "contextDefaults",
        "configSchema",
        "examples",
        "interactions",
        "background",
    ];
    if m.as_object()
        .ok_or("Manifest must be an object")?
        .keys()
        .any(|key| !fields.contains(&key.as_str()))
    {
        return Err("Unsupported manifest field".into());
    }
    let id = m["id"].as_str().ok_or("Missing plugin ID")?;
    if !identifier(id) || super::manifests().iter().any(|b| b["id"] == id) {
        return Err("Invalid or bundled plugin ID".into());
    }
    if m["packageVersion"] != 1
        || m["sdkVersion"] != 1
        || !m["configVersion"]
            .as_u64()
            .is_some_and(|v| v > 0 && v <= u32::MAX as u64)
        || m.get("runtime").is_some()
    {
        return Err("Unsupported package, SDK, configuration or runtime version".into());
    }
    if !m["label"]
        .as_str()
        .is_some_and(|s| !s.trim().is_empty() && s.len() <= 256)
    {
        return Err("Invalid plugin label".into());
    }
    let capabilities = m["capabilities"].as_array().ok_or("Missing capabilities")?;
    if capabilities.len() > 9
        || capabilities.iter().any(|v| {
            !v.as_str().is_some_and(|s| {
                [
                    "storage",
                    "fs",
                    "process",
                    "desktop",
                    "env",
                    "credentials",
                    "http",
                    "tabs",
                ]
                .contains(&s)
            })
        })
    {
        return Err("Unsupported capability".into());
    }
    if let Some(interactions) = m.get("interactions") {
        if interactions["version"] != 1 || !interactions["actions"].is_object() {
            return Err("Invalid interaction descriptor".into());
        }
        let mut operations: Vec<&Value> = interactions["actions"]
            .as_object()
            .unwrap()
            .values()
            .collect();
        if let Some(state) = interactions.get("state") {
            operations.push(state);
        }
        if operations.len() > 64 {
            return Err("Too many interaction operations".into());
        }
        for operation in operations {
            schema(&operation["inputSchema"], 0)?;
            schema(&operation["outputSchema"], 0)?;
        }
    }
    schema(&m["configSchema"], 0)?;
    if m["configSchema"]["type"] != "object" {
        return Err("Configuration schema must describe an object".into());
    }
    if m.get("background").is_some_and(|v| !v.is_boolean()) {
        return Err("Invalid background flag".into());
    }
    if let Some(defaults) = m.get("defaults") {
        if !defaults.is_object() {
            return Err("Defaults must be an object".into());
        }
        let mut partial = m["configSchema"].clone();
        partial.as_object_mut().unwrap().remove("required");
        super::validate_schema(defaults, &partial)?;
    }
    if let Some(context) = m.get("contextDefaults") {
        for (key, source) in context.as_object().ok_or("Invalid context defaults")? {
            if source != "session.directory" || m["configSchema"]["properties"].get(key).is_none() {
                return Err("Invalid context default".into());
            }
        }
    }
    if let Some(examples) = m.get("examples") {
        for example in examples.as_array().ok_or("Invalid examples")? {
            super::validate_schema(example, &m["configSchema"])?;
        }
    }
    let mut files = vec!["manifest.json".to_string()];
    for (field, suffix) in [
        ("entrypoint", ".js"),
        ("icon", ".svg"),
        ("stylesheet", ".css"),
    ] {
        if field == "stylesheet" && m.get(field).is_none() {
            continue;
        }
        let name = m[field]
            .as_str()
            .ok_or_else(|| format!("Missing {field}"))?;
        relative(name)?;
        if !name.ends_with(suffix) {
            return Err(format!("Expected {suffix} resource"));
        }
        files.push(name.into());
    }
    files.sort();
    files.dedup();
    Ok(files)
}
fn read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    regular(path)?;
    let mut bytes = vec![];
    fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("Package size limit exceeded".into());
    }
    Ok(bytes)
}
// Check every source ancestor rather than following an escaping directory symlink.
fn resource(root: &Path, name: &str) -> Result<PathBuf, String> {
    relative(name)?;
    let metadata = fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("Package root must be a directory without symbolic links".into());
    }
    let mut path = root.to_path_buf();
    for part in Path::new(name).components() {
        path.push(part);
        if fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("Symbolic links are not allowed".into());
        }
    }
    Ok(path)
}
impl Catalog {
    pub fn open(
        root: &Path,
        files: std::sync::Arc<dyn crate::system::SystemFiles>,
    ) -> Result<Self, String> {
        files
            .private_directory(root, true)
            .map_err(|e| e.to_string())?;
        let metadata = fs::symlink_metadata(root).map_err(|e| e.to_string())?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err("Package storage must be a directory without symbolic links".into());
        }
        files
            .private_permissions(root, true)
            .map_err(|e| e.to_string())?;
        let mut catalog = Self {
            root: Some(root.into()),
            files: Some(files),
            installed: BTreeMap::new(),
        };
        let index = root.join("active.json");
        if index.exists() {
            let records: BTreeMap<String, Installed> =
                serde_json::from_slice(&read(&index, 1024 * 1024)?).map_err(|e| e.to_string())?;
            for (id, record) in records {
                // Corrupt revisions remain unavailable; never expose arbitrary paths.
                let valid = (|| {
                    if !identifier(&record.revision) || record.manifest["id"] != id {
                        return Err("Invalid revision".to_string());
                    }
                    let files = validate_manifest(&record.manifest)?;
                    if files != record.files {
                        return Err("Invalid resource list".into());
                    }
                    let directory = root.join(&record.revision);
                    let mut size = 0;
                    for file in &files {
                        size +=
                            read(&resource(&directory, file)?, PACKAGE_LIMIT - size)?.len() as u64;
                    }
                    let disk: Value = serde_json::from_slice(&read(
                        &resource(&directory, "manifest.json")?,
                        65536,
                    )?)
                    .map_err(|e| e.to_string())?;
                    if disk != record.manifest {
                        return Err("Manifest mismatch".into());
                    }
                    Ok(())
                })();
                if valid.is_ok() {
                    catalog.installed.insert(id, record);
                }
            }
        }
        Ok(catalog)
    }
    pub fn manifests(&self) -> Vec<Value> {
        super::manifests()
            .into_iter()
            .chain(self.installed.values().map(|r| r.manifest.clone()))
            .collect()
    }
    pub fn installed(&self) -> Vec<Installed> {
        self.installed.values().cloned().collect()
    }
    pub fn inspect(&self, id: &str) -> Option<Installed> {
        self.installed.get(id).cloned()
    }
    fn publish(&self, records: &BTreeMap<String, Installed>) -> Result<(), String> {
        let root = self.root.clone().ok_or("Package storage unavailable")?;
        let temporary = root.join("active.json.tmp");
        let mut file = self
            .files
            .as_ref()
            .ok_or("Storage unavailable")?
            .open_private(&temporary, crate::system::PrivateOpen::Replace)
            .map_err(|e| e.to_string())?;
        let encoded = serde_json::to_vec(records).map_err(|e| e.to_string())?;
        if encoded.len() > 512 * 1024 {
            return Err("Installed catalog exceeds 512 KiB".into());
        }
        file.write_all(&encoded).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        self.files
            .as_ref()
            .ok_or("Storage unavailable")?
            .sync_directory(&root)
            .map_err(|e| e.to_string())?;
        self.files
            .as_ref()
            .ok_or("Storage unavailable")?
            .atomic_replace(&temporary, &root.join("active.json"))
            .map_err(|e| e.to_string())?;
        // The reference is committed. A failed final durability flush cannot undo
        // that rename; keep the in-memory catalog consistent with the visible index.
        if let Err(error) = self
            .files
            .as_ref()
            .ok_or("Storage unavailable")?
            .sync_directory(&root)
        {
            crate::diagnostics::record(format_args!("plugin index directory sync failed: {error}"));
        }
        Ok(())
    }
    /// Call while holding the session registry lock: opening cannot race publication.
    pub fn install(
        &mut self,
        source: &Path,
        replace: bool,
        tabs: &[crate::session::PluginTab],
    ) -> Result<Installed, String> {
        if !source.is_absolute()
            || source
                .components()
                .any(|c| matches!(c, Component::ParentDir))
        {
            return Err("Package path must be absolute".into());
        }
        for ancestor in source.ancestors() {
            if fs::symlink_metadata(ancestor)
                .map_err(|e| e.to_string())?
                .file_type()
                .is_symlink()
            {
                return Err("Symbolic links are not allowed".into());
            }
        }
        let manifest_bytes = read(&source.join("manifest.json"), 65536)?;
        let manifest: Value = serde_json::from_slice(&manifest_bytes).map_err(|e| e.to_string())?;
        let files = validate_manifest(&manifest)?;
        let id = manifest["id"].as_str().unwrap().to_string();
        if tabs.iter().any(|t| t.kind == id && t.is_open) {
            return Err("busy: Close every tab of this plugin first".into());
        }
        if let Some(previous) = self.installed.get(&id) {
            if !replace {
                return Err("Plugin already installed; use --replace".into());
            }
            if previous.manifest["configVersion"] != manifest["configVersion"] {
                return Err("Replacement must preserve configVersion".into());
            }
        }
        for tab in tabs.iter().filter(|t| t.kind == id) {
            if manifest["configVersion"] != tab.config_version {
                return Err("Saved configuration version is incompatible".into());
            }
            super::validate_schema(&tab.config, &manifest["configSchema"])?;
        }
        let root = self.root.clone().ok_or("Package storage unavailable")?;
        let revision = format!(
            "r{}",
            format!(
                "{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_err(|e| e.to_string())?
                    .as_nanos()
            )
        );
        let staging = root.join(format!(".{revision}"));
        self.files
            .as_ref()
            .ok_or("Storage unavailable")?
            .private_directory(&staging, false)
            .map_err(|e| e.to_string())?;
        let staged = (|| {
            let mut size = 0;
            for name in &files {
                let bytes = if name == "manifest.json" {
                    manifest_bytes.clone()
                } else {
                    read(&resource(source, name)?, PACKAGE_LIMIT - size)?
                };
                size += bytes.len() as u64;
                if size > PACKAGE_LIMIT {
                    return Err("Package size limit exceeded".into());
                }
                let target = staging.join(name);
                fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
                let mut file = self
                    .files
                    .as_ref()
                    .ok_or("Storage unavailable")?
                    .open_private(&target, crate::system::PrivateOpen::New)
                    .map_err(|e| e.to_string())?;
                file.write_all(&bytes)
                    .and_then(|_| file.sync_all())
                    .map_err(|e| e.to_string())?;
            }
            for name in &files {
                let mut parent = staging.join(name).parent().unwrap().to_path_buf();
                while parent.starts_with(&staging) {
                    self.files
                        .as_ref()
                        .ok_or("Storage unavailable")?
                        .sync_directory(&parent)
                        .map_err(|e| e.to_string())?;
                    if parent == staging {
                        break;
                    }
                    parent.pop();
                }
            }
            fs::rename(&staging, root.join(&revision)).map_err(|e| e.to_string())?;
            let record = Installed {
                manifest,
                revision: revision.clone(),
                files,
            };
            let mut next = self.installed.clone();
            next.insert(id.to_string(), record.clone());
            self.publish(&next)?;
            self.installed = next;
            Ok(record)
        })();
        let _ = fs::remove_dir_all(staging);
        staged
    }
    pub fn remove(&mut self, id: &str, tabs: &[crate::session::PluginTab]) -> Result<(), String> {
        if tabs.iter().any(|t| t.kind == id && t.is_open) {
            return Err("busy: Close every tab of this plugin first".into());
        }
        if !self.installed.contains_key(id) {
            return Err("Installed plugin not found".into());
        }
        let mut next = self.installed.clone();
        next.remove(id);
        self.publish(&next)?;
        self.installed = next;
        Ok(())
    }
    pub fn asset(&self, path: &str) -> Result<(Vec<u8>, &'static str), String> {
        let (revision, name) = path
            .trim_start_matches('/')
            .split_once('/')
            .ok_or("Invalid resource URL")?;
        let record = self
            .installed
            .values()
            .find(|r| r.revision == revision && r.files.iter().any(|f| f == name))
            .ok_or("Resource unavailable")?;
        let path = resource(
            &self
                .root
                .as_ref()
                .ok_or("Storage unavailable")?
                .join(&record.revision),
            name,
        )?;
        let mime = if name.ends_with(".js") {
            "text/javascript"
        } else if name.ends_with(".css") {
            "text/css"
        } else if name.ends_with(".svg") {
            "image/svg+xml"
        } else {
            "application/json"
        };
        Ok((read(&path, PACKAGE_LIMIT)?, mime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "ongleet-package-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            fs::create_dir_all(root.join("source")).unwrap();
            let fixture = Self(root);
            fixture.manifest(json!({}));
            fs::write(
                fixture.source().join("module.js"),
                "export default () => ({})",
            )
            .unwrap();
            fs::write(fixture.source().join("icon.svg"), "<svg/>").unwrap();
            fixture
        }
        fn source(&self) -> PathBuf {
            self.0.join("source")
        }
        fn catalog(&self) -> Catalog {
            Catalog::open(
                &self.0.join("installed"),
                crate::system::services().files.clone(),
            )
            .unwrap()
        }
        fn manifest(&self, patch: Value) {
            let mut manifest = json!({"packageVersion":1,"id":"external-test","label":"External test","sdkVersion":1,"configVersion":1,"entrypoint":"module.js","icon":"icon.svg","capabilities":["storage"],"configSchema":{"type":"object","additionalProperties":false,"properties":{"count":{"type":"integer"}}}});
            for (key, value) in patch.as_object().unwrap() {
                manifest[key] = value.clone();
            }
            fs::write(
                self.source().join("manifest.json"),
                serde_json::to_vec(&manifest).unwrap(),
            )
            .unwrap();
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn copies_and_recovers_only_published_revisions() {
        let f = Fixture::new();
        let mut c = f.catalog();
        let old = c.install(&f.source(), false, &[]).unwrap();
        fs::write(f.source().join("module.js"), "changed source").unwrap();
        assert_eq!(
            c.asset(&format!("{}/module.js", old.revision)).unwrap().0,
            b"export default () => ({})"
        );
        let root = f.0.join("installed");
        fs::create_dir(root.join(".interrupted-revision")).unwrap();
        fs::write(root.join("active.json.tmp"), b"interrupted pointer").unwrap();
        let recovered = f.catalog();
        assert_eq!(
            recovered.inspect("external-test").unwrap().revision,
            old.revision
        );
        assert_eq!(recovered.installed().len(), 1);
        assert!(recovered.asset("../source/module.js").is_err());
        assert!(recovered
            .asset(&format!("{}/unlisted.js", old.revision))
            .is_err());
    }
    #[test]
    fn failed_replacement_retains_previous_revision_and_schema() {
        let f = Fixture::new();
        let mut c = f.catalog();
        let old = c.install(&f.source(), false, &[]).unwrap();
        assert!(c.install(&f.source(), false, &[]).is_err());
        f.manifest(json!({"configVersion":2}));
        assert!(c.install(&f.source(), true, &[]).is_err());
        f.manifest(json!({"entrypoint":"missing.js"}));
        assert!(c.install(&f.source(), true, &[]).is_err());
        assert_eq!(
            f.catalog().inspect("external-test").unwrap().revision,
            old.revision
        );
        f.manifest(json!({}));
        // Force index publication to fail after copying a complete revision.
        fs::create_dir(f.0.join("installed/active.json.tmp")).unwrap();
        assert!(c.install(&f.source(), true, &[]).is_err());
        assert_eq!(c.inspect("external-test").unwrap().revision, old.revision);
        assert_eq!(
            f.catalog().inspect("external-test").unwrap().revision,
            old.revision
        );
    }
    #[test]
    fn rejects_collisions_versions_paths_schemas_and_limits() {
        let f = Fixture::new();
        let mut c = f.catalog();
        for patch in [
            json!({"id":"terminal"}),
            json!({"packageVersion":2}),
            json!({"sdkVersion":2}),
            json!({"runtime":"pty"}),
            json!({"capabilities":["unknown"]}),
            json!({"entrypoint":"../module.js"}),
            json!({"icon":"/tmp/icon.svg"}),
            json!({"configSchema":{"type":"object","oneOf":[]}}),
            json!({"interactions":{"version":2,"actions":{}}}),
        ] {
            f.manifest(patch);
            assert!(c.install(&f.source(), false, &[]).is_err());
        }
        f.manifest(json!({"description":"x".repeat(65536)}));
        assert!(c.install(&f.source(), false, &[]).is_err());
        f.manifest(json!({}));
        fs::File::create(f.source().join("module.js"))
            .unwrap()
            .set_len(PACKAGE_LIMIT)
            .unwrap();
        assert!(c.install(&f.source(), false, &[]).is_err());
        // A large icon before the manifest must not overflow the accumulated budget.
        fs::write(f.source().join("module.js"), "export default () => ({})").unwrap();
        fs::File::create(f.source().join("icon.svg"))
            .unwrap()
            .set_len(PACKAGE_LIMIT)
            .unwrap();
        assert!(c.install(&f.source(), false, &[]).is_err());
        assert!(f.catalog().installed().is_empty());
    }
    #[cfg(unix)]
    #[test]
    fn rejects_symlink_files_and_directories() {
        let f = Fixture::new();
        let mut c = f.catalog();
        fs::rename(f.source().join("module.js"), f.0.join("original.js")).unwrap();
        std::os::unix::fs::symlink(f.0.join("original.js"), f.source().join("module.js")).unwrap();
        assert!(c.install(&f.source(), false, &[]).is_err());
        fs::remove_file(f.source().join("module.js")).unwrap();
        std::os::unix::fs::symlink(&f.0, f.source().join("linked")).unwrap();
        f.manifest(json!({"entrypoint":"linked/original.js"}));
        assert!(c.install(&f.source(), false, &[]).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn installed_revision_directory_cannot_redirect_resource_reads() {
        let f = Fixture::new();
        let mut c = f.catalog();
        let record = c.install(&f.source(), false, &[]).unwrap();
        let directory = f.0.join("installed").join(&record.revision);
        fs::remove_dir_all(&directory).unwrap();
        std::os::unix::fs::symlink(f.source(), &directory).unwrap();
        assert!(c.asset(&format!("{}/module.js", record.revision)).is_err());
        assert!(f.catalog().installed().is_empty());
    }
    #[test]
    fn busy_and_schema_checks_preserve_saved_data_through_reinstallation() {
        let f = Fixture::new();
        let mut registry = crate::session::SessionRegistry::default();
        registry.plugins = f.catalog();
        registry.plugins.install(&f.source(), false, &[]).unwrap();
        registry
            .create("Owner".into(), f.0.to_string_lossy().to_string())
            .unwrap();
        let session = registry.snapshot().sessions[0].id;
        let snapshot = registry
            .create_plugin_tab(
                session,
                "Counter".into(),
                "external-test".into(),
                1,
                json!({"count":3}),
            )
            .unwrap();
        let id = snapshot.sessions[0].tabs.last().unwrap().id;
        let tab = registry.workspace.sessions[0]
            .tabs
            .iter_mut()
            .find(|t| t.id == id)
            .unwrap();
        tab.plugin_data.insert(
            "external-test.counter".into(),
            crate::session::Namespace {
                version: 1,
                revision: 1,
                value: json!({"saved":42}),
            },
        );
        let mut tab = tab.clone();
        assert!(registry
            .plugins
            .remove("external-test", &[tab.clone()])
            .unwrap_err()
            .starts_with("busy:"));
        assert!(registry
            .plugins
            .install(&f.source(), true, &[tab.clone()])
            .unwrap_err()
            .starts_with("busy:"));
        registry.close_tab(id, false).unwrap();
        tab = registry.snapshot().sessions[0]
            .tabs
            .iter()
            .find(|t| t.id == id)
            .unwrap()
            .clone();
        let saved = serde_json::to_value(registry.snapshot()).unwrap();
        f.manifest(json!({"configSchema":{"type":"object","additionalProperties":false,"properties":{"count":{"type":"string"}}}}));
        assert!(registry
            .plugins
            .install(&f.source(), true, &[tab.clone()])
            .is_err());
        registry
            .plugins
            .remove("external-test", &[tab.clone()])
            .unwrap();
        assert!(registry.plugins.manifest("external-test").is_none());
        assert_eq!(tab.plugin_data["external-test.counter"].value["saved"], 42);
        f.manifest(json!({}));
        registry
            .plugins
            .install(&f.source(), false, &[tab.clone()])
            .unwrap();
        assert_eq!(serde_json::to_value(registry.snapshot()).unwrap(), saved);
        registry.open_tab(id).unwrap();
        let reopened = registry.snapshot();
        let tab = reopened.sessions[0]
            .tabs
            .iter()
            .find(|t| t.id == id)
            .unwrap();
        assert_eq!(tab.config["count"], 3);
        assert_eq!(tab.plugin_data["external-test.counter"].revision, 1);
        let config =
            "actions:\n- id: custom\n  name: Custom\n  kind: external-test\n  config: {count: 1}\n";
        crate::actions::parse_config_with_catalog(config, &registry.plugins).unwrap();
        assert!(crate::actions::parse_config_with_catalog(
            &config.replace("count: 1", "count: wrong"),
            &registry.plugins
        )
        .is_err());
    }
    #[test]
    fn concurrent_removal_and_opening_have_one_consistent_winner() {
        for _ in 0..8 {
            let f = Fixture::new();
            let mut registry = crate::session::SessionRegistry::default();
            registry.plugins = f.catalog();
            registry.plugins.install(&f.source(), false, &[]).unwrap();
            registry
                .create("Owner".into(), f.0.to_string_lossy().to_string())
                .unwrap();
            let session = registry.snapshot().sessions[0].id;
            let snapshot = registry
                .create_plugin_tab(
                    session,
                    "Counter".into(),
                    "external-test".into(),
                    1,
                    json!({}),
                )
                .unwrap();
            let id = snapshot.sessions[0].tabs.last().unwrap().id;
            registry.close_tab(id, false).unwrap();
            let shared = std::sync::Arc::new(std::sync::Mutex::new(registry));
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
            let other = shared.clone();
            let ready = barrier.clone();
            let opening = std::thread::spawn(move || {
                ready.wait();
                other.lock().unwrap().open_tab(id).is_ok()
            });
            barrier.wait();
            let removed = {
                let mut registry = shared.lock().unwrap();
                let tabs = registry.snapshot().sessions[0].tabs.clone();
                registry.plugins.remove("external-test", &tabs).is_ok()
            };
            let opened = opening.join().unwrap();
            assert_ne!(opened, removed);
            let registry = shared.lock().unwrap();
            assert_eq!(registry.plugins.manifest("external-test").is_some(), opened);
            assert_eq!(
                registry.snapshot().sessions[0]
                    .tabs
                    .iter()
                    .find(|t| t.id == id)
                    .unwrap()
                    .is_open,
                opened
            );
        }
    }
    #[test]
    fn instance_catalogs_do_not_share_external_manifests() {
        let f = Fixture::new();
        let mut c = f.catalog();
        c.install(&f.source(), false, &[]).unwrap();
        assert!(Catalog::default().manifest("external-test").is_none());
        assert!(c.manifest("terminal").is_some());
    }
}
