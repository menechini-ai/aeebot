//! Tool trait — the abstract interface every agent tool must implement.
//!
//! Port of nanobot's `agent/tools/base.py` `Tool` ABC.

use async_trait::async_trait;
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;

use aeebot_core::types::ToolDefinition;

// ─────────────────────────────────────────────
// Tool effect (drives concurrency control in the registry)
// ─────────────────────────────────────────────

/// What a tool touches. The registry uses it to decide which calls may run
/// concurrently: read-only calls are never serialized, writes are serialized
/// per path, shell/scheduler/external calls per category, messages per target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolEffect {
    ReadOnly,
    FileWrite,
    Shell,
    Message,
    Scheduler,
    External,
}

// ─────────────────────────────────────────────
// Tool trait
// ─────────────────────────────────────────────

/// Every agent tool implements this trait.
///
/// The agent loop discovers tools via `name()`, sends their schemas to the LLM
/// via `to_definition()`, and dispatches calls via `execute()`.
#[async_trait]
pub trait Tool: Send + Sync {
    /// Unique name used by the LLM to call this tool (e.g. `"read_file"`).
    fn name(&self) -> &str;

    /// Human-readable description shown to the LLM.
    fn description(&self) -> &str;

    /// JSON Schema describing the parameters (as a `serde_json::Value`).
    ///
    /// Must be `{"type": "object", "properties": {...}, "required": [...]}`.
    fn parameters(&self) -> Value;

    /// Execute the tool with the given arguments.
    ///
    /// Returns the tool output as a string (the LLM reads this).
    /// On failure, return an `Err` — the registry will catch it and
    /// convert to an error string for the LLM.
    async fn execute(&self, params: HashMap<String, Value>) -> anyhow::Result<String>;

    /// Per-call timeout enforced by the registry, in seconds.
    fn timeout_secs(&self) -> u64 {
        120
    }

    /// Side-effect category, used for locking.
    fn effect(&self) -> ToolEffect {
        ToolEffect::External
    }

    /// Build the `ToolDefinition` sent to the LLM.
    ///
    /// Default implementation — rarely needs overriding.
    fn to_definition(&self) -> ToolDefinition {
        ToolDefinition::new(self.name(), self.description(), self.parameters())
    }
}

// ─────────────────────────────────────────────
// JSON Schema validation
// ─────────────────────────────────────────────

/// Validate `params` against a JSON Schema subset (type, required, enum,
/// min/max, length, pattern, items, additionalProperties, anyOf/oneOf).
/// Returns human-readable errors the LLM can use to correct its call.
pub fn validate_params(params: &Value, schema: &Value) -> Vec<String> {
    validate(params, schema, "")
}

fn join_path(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn validate(val: &Value, schema: &Value, path: &str) -> Vec<String> {
    let label = if path.is_empty() { "parameter" } else { path };

    if let Some(variants) = schema.get("anyOf").and_then(|v| v.as_array()) {
        if !variants.is_empty() && !variants.iter().any(|s| validate(val, s, path).is_empty()) {
            return vec![format!("{label} does not match any allowed schema")];
        }
    }
    if let Some(variants) = schema.get("oneOf").and_then(|v| v.as_array()) {
        let n = variants
            .iter()
            .filter(|s| validate(val, s, path).is_empty())
            .count();
        if n != 1 {
            return vec![format!("{label} must match exactly one allowed schema")];
        }
    }

    let typ = schema.get("type").and_then(|t| t.as_str()).unwrap_or("");
    let type_ok = match typ {
        "string" => val.is_string(),
        "integer" => val.is_i64() || val.is_u64(),
        "number" => val.is_number(),
        "boolean" => val.is_boolean(),
        "array" => val.is_array(),
        "object" => val.is_object(),
        _ => true,
    };
    if !type_ok {
        return vec![format!("{label} should be {typ}")];
    }

    let mut errors = Vec::new();

    if let Some(allowed) = schema.get("enum").and_then(|e| e.as_array()) {
        if !allowed.contains(val) {
            errors.push(format!("{label} must be one of {allowed:?}"));
        }
    }

    if let Some(num) = val.as_f64().filter(|_| typ == "integer" || typ == "number") {
        if let Some(min) = schema.get("minimum").and_then(|m| m.as_f64()) {
            if num < min {
                errors.push(format!("{label} must be >= {min}"));
            }
        }
        if let Some(max) = schema.get("maximum").and_then(|m| m.as_f64()) {
            if num > max {
                errors.push(format!("{label} must be <= {max}"));
            }
        }
    }

    if let Some(text) = val.as_str() {
        let chars = text.chars().count() as u64;
        if let Some(min) = schema.get("minLength").and_then(|m| m.as_u64()) {
            if chars < min {
                errors.push(format!("{label} must be at least {min} chars"));
            }
        }
        if let Some(max) = schema.get("maxLength").and_then(|m| m.as_u64()) {
            if chars > max {
                errors.push(format!("{label} must be at most {max} chars"));
            }
        }
        if let Some(pattern) = schema.get("pattern").and_then(|p| p.as_str()) {
            if Regex::new(pattern)
                .map(|re| !re.is_match(text))
                .unwrap_or(false)
            {
                errors.push(format!("{label} must match pattern {pattern}"));
            }
        }
    }

    if let Some(obj) = val.as_object() {
        let props = schema.get("properties").and_then(|p| p.as_object());
        if let Some(required) = schema.get("required").and_then(|r| r.as_array()) {
            for key in required.iter().filter_map(|r| r.as_str()) {
                if !obj.contains_key(key) {
                    errors.push(format!("missing required {}", join_path(path, key)));
                }
            }
        }
        for (key, value) in obj {
            let field = join_path(path, key);
            if let Some(prop_schema) = props.and_then(|p| p.get(key)) {
                errors.extend(validate(value, prop_schema, &field));
            } else {
                match schema.get("additionalProperties") {
                    Some(Value::Bool(false)) => errors.push(format!("unknown property {field}")),
                    Some(extra @ Value::Object(_)) => errors.extend(validate(value, extra, &field)),
                    _ => {}
                }
            }
        }
    }

    if let Some(arr) = val.as_array() {
        let len = arr.len() as u64;
        if let Some(min) = schema.get("minItems").and_then(|m| m.as_u64()) {
            if len < min {
                errors.push(format!("{label} must have at least {min} items"));
            }
        }
        if let Some(max) = schema.get("maxItems").and_then(|m| m.as_u64()) {
            if len > max {
                errors.push(format!("{label} must have at most {max} items"));
            }
        }
        if let Some(items) = schema.get("items") {
            for (i, item) in arr.iter().enumerate() {
                errors.extend(validate(item, items, &format!("{path}[{i}]")));
            }
        }
    }

    errors
}

// ─────────────────────────────────────────────
// Param helpers
// ─────────────────────────────────────────────

/// Extract a required `String` param, returning a user-friendly error.
pub fn require_string(params: &HashMap<String, Value>, key: &str) -> anyhow::Result<String> {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: {key}"))
}

/// Extract an optional `String` param.
pub fn optional_string(params: &HashMap<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

/// Extract an optional integer param.
pub fn optional_i64(params: &HashMap<String, Value>, key: &str) -> Option<i64> {
    params.get(key).and_then(|v| v.as_i64())
}

/// Extract an optional boolean param (defaults to `false` if absent).
pub fn optional_bool(params: &HashMap<String, Value>, key: &str) -> bool {
    params.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_validate_required_and_types() {
        let schema = json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "count": {"type": "integer", "minimum": 1, "maximum": 10}
            },
            "required": ["path"]
        });
        assert!(validate_params(&json!({"path": "/x", "count": 3}), &schema).is_empty());
        let errs = validate_params(&json!({"count": 0}), &schema);
        assert!(errs.iter().any(|e| e.contains("missing required path")));
        assert!(errs.iter().any(|e| e.contains("must be >= 1")));
        let errs = validate_params(&json!({"path": 1}), &schema);
        assert!(errs.iter().any(|e| e.contains("should be string")));
    }

    #[test]
    fn test_validate_enum_items_additional() {
        let schema = json!({
            "type": "object",
            "properties": {
                "mode": {"enum": ["a", "b"]},
                "tags": {"type": "array", "items": {"type": "string"}, "maxItems": 2}
            },
            "additionalProperties": false
        });
        let errs = validate_params(
            &json!({"mode": "c", "tags": ["x", 1, "z"], "extra": 1}),
            &schema,
        );
        assert!(errs.iter().any(|e| e.contains("must be one of")));
        assert!(errs.iter().any(|e| e.contains("tags[1] should be string")));
        assert!(errs.iter().any(|e| e.contains("at most 2 items")));
        assert!(errs.iter().any(|e| e.contains("unknown property extra")));
    }

    #[test]
    fn test_require_string_present() {
        let mut params = HashMap::new();
        params.insert("path".into(), json!("/tmp/foo.txt"));
        assert_eq!(require_string(&params, "path").unwrap(), "/tmp/foo.txt");
    }

    #[test]
    fn test_require_string_missing() {
        let params = HashMap::new();
        assert!(require_string(&params, "path").is_err());
    }

    #[test]
    fn test_require_string_wrong_type() {
        let mut params = HashMap::new();
        params.insert("path".into(), json!(42));
        assert!(require_string(&params, "path").is_err());
    }

    #[test]
    fn test_optional_string() {
        let mut params = HashMap::new();
        params.insert("mode".into(), json!("markdown"));
        assert_eq!(optional_string(&params, "mode"), Some("markdown".into()));
        assert_eq!(optional_string(&params, "other"), None);
    }

    #[test]
    fn test_optional_i64() {
        let mut params = HashMap::new();
        params.insert("count".into(), json!(5));
        assert_eq!(optional_i64(&params, "count"), Some(5));
        assert_eq!(optional_i64(&params, "missing"), None);
    }

    #[test]
    fn test_optional_bool() {
        let mut params = HashMap::new();
        params.insert("force".into(), json!(true));
        assert!(optional_bool(&params, "force"));
        assert!(!optional_bool(&params, "missing"));
    }

    /// Verify the default `to_definition()` produces the right shape.
    #[tokio::test]
    async fn test_to_definition_default() {
        struct DummyTool;

        #[async_trait]
        impl Tool for DummyTool {
            fn name(&self) -> &str {
                "dummy"
            }
            fn description(&self) -> &str {
                "A test tool"
            }
            fn parameters(&self) -> Value {
                json!({
                    "type": "object",
                    "properties": {
                        "msg": { "type": "string" }
                    },
                    "required": ["msg"]
                })
            }
            async fn execute(&self, _params: HashMap<String, Value>) -> anyhow::Result<String> {
                Ok("ok".into())
            }
        }

        let def = DummyTool.to_definition();
        assert_eq!(def.function.name, "dummy");
        assert_eq!(def.function.description, "A test tool");
        assert_eq!(def.tool_type, "function");
    }
}
