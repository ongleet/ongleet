mod external;
pub use external::Catalog;
// Declarative registration for trusted JavaScript plugins.
pub mod catalog;

include!(concat!(env!("OUT_DIR"), "/plugin_manifests.rs"));
pub fn manifests() -> Vec<serde_json::Value> {
    MANIFESTS
        .iter()
        .map(|text| serde_json::from_str(text).expect("bundled manifest"))
        .collect()
}
pub fn validate_schema(
    value: &serde_json::Value,
    schema: &serde_json::Value,
) -> Result<(), String> {
    use serde_json::Value;
    let matches = |name: &str| match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        _ => false,
    };
    let valid = match &schema["type"] {
        Value::String(t) => matches(t),
        Value::Array(ts) => ts.iter().any(|t| t.as_str().is_some_and(matches)),
        Value::Null => true,
        _ => false,
    };
    if !valid {
        return Err("Invalid configuration value type".into());
    }
    if let Some(required) = schema["required"].as_array().filter(|_| value.is_object()) {
        for key in required {
            if value
                .get(key.as_str().ok_or("Invalid required field")?)
                .is_none()
            {
                return Err(format!("Missing required field: {key}"));
            }
        }
    }
    if let Some(n) = value.as_f64() {
        if schema["minimum"].as_f64().is_some_and(|min| n < min)
            || schema["maximum"].as_f64().is_some_and(|max| n > max)
        {
            return Err("Number outside allowed range".into());
        }
    }
    if let Some(options) = schema["enum"].as_array() {
        if !options.contains(value) {
            return Err("Value outside allowed choices".into());
        }
    }
    if let Some(object) = value.as_object() {
        for (key, child) in object {
            if let Some(property) = schema["properties"].get(key) {
                validate_schema(child, property).map_err(|e| format!("{key}: {e}"))?;
            } else if schema["additionalProperties"] == false {
                return Err(format!("Unknown configuration field: {key}"));
            } else if schema["additionalProperties"].is_object() {
                validate_schema(child, &schema["additionalProperties"])?;
            }
        }
    }
    if let Some(items) = value.as_array() {
        for child in items {
            validate_schema(child, &schema["items"])?;
        }
    }
    if let Some(text) = value.as_str() {
        if schema["absolutePath"] == true
            && (!std::path::Path::new(text).is_absolute() || text.contains('\0'))
        {
            return Err("Expected an absolute path without NUL".into());
        }
        if schema["maxBytes"]
            .as_u64()
            .is_some_and(|n| text.len() as u64 > n)
        {
            return Err("Configuration string exceeds byte limit".into());
        }
    }
    Ok(())
}
#[derive(Default)]
pub struct Job {
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub finished: std::sync::atomic::AtomicBool,
}

#[cfg(test)]
mod settings_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn terminal_agent_receiver_requires_explicit_boolean_opt_in() {
        let default: crate::core::pty::TabConfig = serde_json::from_value(json!({})).unwrap();
        assert!(!default.agent_receiver);
        validate("terminal", 1, &json!({"agentReceiver": true})).unwrap();
        assert!(validate("terminal", 1, &json!({"agentReceiver": "true"})).is_err());
        let config: crate::core::pty::TabConfig =
            serde_json::from_value(json!({"agentReceiver": true})).unwrap();
        assert!(config.agent_receiver);
        assert_eq!(serde_json::to_value(config).unwrap()["agentReceiver"], true);
    }

    #[test]
    fn terminal_on_demand_is_optional_boolean_configuration() {
        validate("terminal", 1, &json!({})).unwrap();
        validate("terminal", 1, &json!({"loadOnDemand": true})).unwrap();
        assert!(validate("terminal", 1, &json!({"loadOnDemand": "true"})).is_err());
        let config: crate::core::pty::TabConfig =
            serde_json::from_value(json!({"loadOnDemand":true})).unwrap();
        assert!(config.load_on_demand);
        assert_eq!(serde_json::to_value(config).unwrap()["loadOnDemand"], true);
    }
    #[test]
    fn local_pr_reset_inherits_without_allowing_incomplete_associations() {
        validate(
            "pull-request",
            1,
            &json!({"pullRequest": null, "refreshIntervalSeconds": null}),
        )
        .unwrap();
        validate("pull-request", 1, &json!({"pullRequest": {"repository": "example/repo", "number": 42}, "connection": "tab"})).unwrap();
        assert!(validate(
            "pull-request",
            1,
            &json!({"pullRequest": {"repository": "example/repo"}})
        )
        .is_err());
        assert!(validate(
            "pull-request",
            1,
            &json!({"pullRequest": {"repository": "example/repo", "number": 0}})
        )
        .is_err());
        validate("files", 1, &json!({"browserPreferences": null})).unwrap();
    }
}

impl Catalog {
    pub fn manifest(&self, kind: &str) -> Option<serde_json::Value> {
        self.manifests()
            .into_iter()
            .find(|m| m["id"] == kind && m["sdkVersion"] == 1)
    }
    pub fn available(&self, kind: &str, version: u32) -> bool {
        self.manifest(kind)
            .is_some_and(|m| m["configVersion"] == version)
    }
    pub fn has_runtime(&self, kind: &str) -> bool {
        self.manifest(kind).is_some_and(|m| m["runtime"] == "pty")
    }
    pub fn validate(
        &self,
        kind: &str,
        version: u32,
        config: &serde_json::Value,
    ) -> Result<(), String> {
        let manifest = self
            .manifest(kind)
            .ok_or_else(|| format!("Plugin unavailable: {kind}"))?;
        if manifest["configVersion"] != version {
            return Err(format!(
                "Unsupported {kind} configuration version {version}"
            ));
        }
        if serde_json::to_vec(config).map_err(|e| e.to_string())?.len() > 65_536 {
            return Err("Plugin configuration exceeds 64 KiB".into());
        }
        validate_schema(config, &manifest["configSchema"])?;
        // Runtime launch requests always receive the core's full semantic validation.
        if self.has_runtime(kind) {
            serde_json::from_value::<crate::core::pty::TabConfig>(config.clone())
                .map_err(|e| e.to_string())?
                .validate()?;
        }
        Ok(())
    }
    pub fn initialize(
        &self,
        kind: &str,
        mut config: serde_json::Value,
        directory: &str,
    ) -> Result<serde_json::Value, String> {
        let manifest = self.manifest(kind).ok_or("Plugin unavailable")?;
        if let Some(defaults) = manifest["defaults"].as_object() {
            let object = config
                .as_object_mut()
                .ok_or("Plugin configuration must be an object")?;
            for (key, value) in defaults {
                object.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        if let Some(defaults) = manifest["contextDefaults"].as_object() {
            for (key, source) in defaults {
                if config[key].is_null() && source == "session.directory" {
                    config[key] = directory.into();
                }
            }
        }
        Ok(config)
    }
}

#[cfg(test)]
pub fn manifest(kind: &str) -> Option<serde_json::Value> {
    Catalog::default().manifest(kind)
}
#[cfg(test)]
pub fn validate(kind: &str, version: u32, config: &serde_json::Value) -> Result<(), String> {
    Catalog::default().validate(kind, version, config)
}
