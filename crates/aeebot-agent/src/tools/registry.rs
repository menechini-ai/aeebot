//! Tool Registry — thread-safe store matching nanobot's `ToolRegistry`.
//!
//! The agent loop registers tools here and dispatches LLM tool-call requests
//! by name.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::sync::Mutex;

use aeebot_core::types::ToolDefinition;
use tracing::{info, warn};

use super::base::{validate_params, Tool, ToolEffect};

// ─────────────────────────────────────────────
// Registry
// ─────────────────────────────────────────────

/// Locks that serialize conflicting tool calls (see [`ToolEffect`]).
#[derive(Default)]
struct ToolLocks {
    shell: Arc<Mutex<()>>,
    scheduler: Arc<Mutex<()>>,
    external: Arc<Mutex<()>>,
    paths: StdMutex<HashMap<String, Arc<Mutex<()>>>>,
    targets: StdMutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl ToolLocks {
    fn keyed(map: &StdMutex<HashMap<String, Arc<Mutex<()>>>>, key: &str) -> Arc<Mutex<()>> {
        let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(guard.entry(key.to_string()).or_default())
    }

    /// Pick the lock a call must hold, or `None` when it may run freely.
    fn lock_for(
        &self,
        tool: &dyn Tool,
        params: &HashMap<String, serde_json::Value>,
    ) -> Option<Arc<Mutex<()>>> {
        let get = |k: &str| params.get(k).and_then(|v| v.as_str()).unwrap_or("");
        match tool.effect() {
            ToolEffect::ReadOnly => None,
            ToolEffect::FileWrite => {
                let path = get("path");
                let key = std::path::absolute(path)
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| path.to_string());
                Some(Self::keyed(&self.paths, &key))
            }
            ToolEffect::Shell => Some(Arc::clone(&self.shell)),
            ToolEffect::Message => {
                let key = format!("{}:{}", get("channel"), get("chat_id"));
                Some(Self::keyed(&self.targets, &key))
            }
            ToolEffect::Scheduler => Some(Arc::clone(&self.scheduler)),
            ToolEffect::External => Some(Arc::clone(&self.external)),
        }
    }
}

/// Stores tools keyed by name and dispatches calls.
///
/// Owns `Arc<dyn Tool>` so tools can be shared across threads.
pub struct ToolRegistry {
    tools: HashMap<String, Arc<dyn Tool>>,
    locks: ToolLocks,
}

impl ToolRegistry {
    /// Create an empty registry.
    pub fn new() -> Self {
        Self {
            tools: HashMap::new(),
            locks: ToolLocks::default(),
        }
    }

    /// Register a tool. Overwrites any previous tool with the same name.
    pub fn register(&mut self, tool: Arc<dyn Tool>) {
        info!(tool = tool.name(), "registered tool");
        self.tools.insert(tool.name().to_string(), tool);
    }

    /// Unregister a tool by name. Returns the removed tool, if any.
    pub fn unregister(&mut self, name: &str) -> Option<Arc<dyn Tool>> {
        let removed = self.tools.remove(name);
        if removed.is_some() {
            info!(tool = name, "unregistered tool");
        }
        removed
    }

    /// Look up a tool by name.
    pub fn get(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.tools.get(name)
    }

    /// Check if a tool is registered.
    pub fn has(&self, name: &str) -> bool {
        self.tools.contains_key(name)
    }

    /// Names of all registered tools, sorted for determinism.
    pub fn tool_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.tools.keys().cloned().collect();
        names.sort();
        names
    }

    /// Get the LLM-facing definitions for all registered tools.
    pub fn get_definitions(&self) -> Vec<ToolDefinition> {
        let mut defs: Vec<ToolDefinition> =
            self.tools.values().map(|t| t.to_definition()).collect();
        defs.sort_by(|a, b| a.function.name.cmp(&b.function.name));
        defs
    }

    /// Resolve an exact tool name, or a common alias models tend to emit
    /// (`bash` → `exec`, `ls` → `list_dir`, …), to a registered name.
    pub fn resolve_name(&self, name: &str) -> Option<String> {
        if self.has(name) {
            return Some(name.to_string());
        }
        let lower = name.trim().to_ascii_lowercase();
        if self.has(&lower) {
            return Some(lower);
        }
        let canonical = match lower.as_str() {
            "read" | "readfile" | "open_file" => "read_file",
            "write" | "writefile" => "write_file",
            "edit" | "editfile" => "edit_file",
            "ls" | "list" | "listdir" | "glob" | "dir" => "list_dir",
            "shell" | "bash" | "sh" | "execute" | "run" | "exec_cmd" => "exec",
            "fetch" | "fetch_url" => "web_fetch",
            "search" | "websearch" => "web_search",
            "subagent" | "delegate" => "spawn",
            _ => return None,
        };
        self.has(canonical).then(|| canonical.to_string())
    }

    /// Execute a tool by name with the given parameters.
    ///
    /// Mirrors nanobot's error-string convention: the LLM always gets a
    /// `String` back, even on failure. Before running, the name is resolved
    /// (aliases), parameters are validated against the tool's schema, a lock
    /// for the tool's [`ToolEffect`] is taken and a timeout is applied.
    pub async fn execute(&self, name: &str, params: HashMap<String, serde_json::Value>) -> String {
        let Some(resolved) = self.resolve_name(name) else {
            warn!(tool = name, "tool not found");
            let available = self.tool_names().join(", ");
            return format!(
                "Error: Tool '{name}' not found. Available tools: {available}. Use one of these exact names."
            );
        };
        let tool = &self.tools[&resolved];
        let name = resolved.as_str();

        let as_value = serde_json::Value::Object(params.clone().into_iter().collect());
        let errors = validate_params(&as_value, &tool.parameters());
        if !errors.is_empty() {
            warn!(tool = name, "invalid tool parameters");
            return format!(
                "Error: Invalid parameters for tool '{name}': {}",
                errors.join("; ")
            );
        }

        let _guard = match self.locks.lock_for(tool.as_ref(), &params) {
            Some(lock) => Some(lock.lock_owned().await),
            None => None,
        };

        let timeout = tool.timeout_secs().max(1);
        match tokio::time::timeout(Duration::from_secs(timeout), tool.execute(params)).await {
            Ok(Ok(result)) => result,
            Ok(Err(e)) => {
                warn!(tool = name, error = %e, "tool execution failed");
                format!("Error executing {name}: {e}")
            }
            Err(_) => {
                warn!(tool = name, timeout, "tool timed out");
                format!("Error: Tool '{name}' timed out after {timeout}s")
            }
        }
    }

    /// Number of registered tools.
    pub fn len(&self) -> usize {
        self.tools.len()
    }

    /// Whether the registry is empty.
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use serde_json::json;

    /// Minimal test tool.
    struct EchoTool;

    #[async_trait]
    impl Tool for EchoTool {
        fn name(&self) -> &str {
            "echo"
        }
        fn description(&self) -> &str {
            "Echoes back the input"
        }
        fn parameters(&self) -> serde_json::Value {
            json!({
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "Text to echo" }
                },
                "required": ["text"]
            })
        }
        async fn execute(
            &self,
            params: HashMap<String, serde_json::Value>,
        ) -> anyhow::Result<String> {
            let text = params
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("(empty)");
            Ok(format!("Echo: {text}"))
        }
    }

    /// Tool that always fails.
    struct FailTool;

    #[async_trait]
    impl Tool for FailTool {
        fn name(&self) -> &str {
            "fail"
        }
        fn description(&self) -> &str {
            "Always fails"
        }
        fn parameters(&self) -> serde_json::Value {
            json!({"type": "object", "properties": {}, "required": []})
        }
        async fn execute(
            &self,
            _params: HashMap<String, serde_json::Value>,
        ) -> anyhow::Result<String> {
            anyhow::bail!("intentional failure")
        }
    }

    #[test]
    fn test_register_and_lookup() {
        let mut reg = ToolRegistry::new();
        reg.register(Arc::new(EchoTool));
        assert!(reg.has("echo"));
        assert!(!reg.has("nope"));
        assert_eq!(reg.len(), 1);
    }

    #[test]
    fn test_unregister() {
        let mut reg = ToolRegistry::new();
        reg.register(Arc::new(EchoTool));
        assert!(reg.unregister("echo").is_some());
        assert!(!reg.has("echo"));
        assert!(reg.is_empty());
    }

    #[test]
    fn test_tool_names_sorted() {
        let mut reg = ToolRegistry::new();
        reg.register(Arc::new(FailTool));
        reg.register(Arc::new(EchoTool));
        assert_eq!(reg.tool_names(), vec!["echo", "fail"]);
    }

    #[test]
    fn test_get_definitions() {
        let mut reg = ToolRegistry::new();
        reg.register(Arc::new(EchoTool));
        let defs = reg.get_definitions();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].function.name, "echo");
        assert_eq!(defs[0].tool_type, "function");
    }

    #[tokio::test]
    async fn test_execute_success() {
        let mut reg = ToolRegistry::new();
        reg.register(Arc::new(EchoTool));
        let mut params = HashMap::new();
        params.insert("text".into(), json!("hello"));
        let result = reg.execute("echo", params).await;
        assert_eq!(result, "Echo: hello");
    }

    #[tokio::test]
    async fn test_execute_not_found() {
        let reg = ToolRegistry::new();
        let result = reg.execute("missing", HashMap::new()).await;
        assert!(result.starts_with("Error: Tool 'missing' not found"));
    }

    #[tokio::test]
    async fn test_execute_error_caught() {
        let mut reg = ToolRegistry::new();
        reg.register(Arc::new(FailTool));
        let result = reg.execute("fail", HashMap::new()).await;
        assert!(result.starts_with("Error executing fail:"));
        assert!(result.contains("intentional failure"));
    }

    #[test]
    fn test_default() {
        let reg = ToolRegistry::default();
        assert!(reg.is_empty());
    }

    /// Tool aliased as "exec" that sleeps, to test timeout and locking.
    struct SlowShell {
        millis: u64,
        timeout: u64,
    }

    #[async_trait]
    impl Tool for SlowShell {
        fn name(&self) -> &str {
            "exec"
        }
        fn description(&self) -> &str {
            "slow"
        }
        fn parameters(&self) -> serde_json::Value {
            json!({"type": "object", "properties": {}})
        }
        fn effect(&self) -> ToolEffect {
            ToolEffect::Shell
        }
        fn timeout_secs(&self) -> u64 {
            self.timeout
        }
        async fn execute(&self, _p: HashMap<String, serde_json::Value>) -> anyhow::Result<String> {
            tokio::time::sleep(Duration::from_millis(self.millis)).await;
            Ok("done".into())
        }
    }

    #[tokio::test]
    async fn test_alias_resolution() {
        let mut reg = ToolRegistry::new();
        reg.register(Arc::new(SlowShell {
            millis: 0,
            timeout: 5,
        }));
        assert_eq!(reg.resolve_name("bash").as_deref(), Some("exec"));
        assert_eq!(reg.resolve_name("EXEC").as_deref(), Some("exec"));
        assert_eq!(reg.resolve_name("read"), None); // read_file not registered
        assert_eq!(reg.execute("bash", HashMap::new()).await, "done");
    }

    #[tokio::test]
    async fn test_not_found_lists_available() {
        let mut reg = ToolRegistry::new();
        reg.register(Arc::new(EchoTool));
        let out = reg.execute("nope", HashMap::new()).await;
        assert!(out.contains("not found"));
        assert!(out.contains("echo"));
    }

    #[tokio::test]
    async fn test_invalid_params_rejected() {
        let mut reg = ToolRegistry::new();
        reg.register(Arc::new(EchoTool));
        let out = reg.execute("echo", HashMap::new()).await;
        assert!(out.contains("Invalid parameters"));
        assert!(out.contains("missing required text"));
        let mut p = HashMap::new();
        p.insert("text".to_string(), json!(5));
        assert!(reg.execute("echo", p).await.contains("should be string"));
    }

    #[tokio::test]
    async fn test_timeout() {
        let mut reg = ToolRegistry::new();
        reg.register(Arc::new(SlowShell {
            millis: 3000,
            timeout: 1,
        }));
        let out = reg.execute("exec", HashMap::new()).await;
        assert!(out.contains("timed out after 1s"), "{out}");
    }

    #[tokio::test]
    async fn test_shell_calls_are_serialized() {
        let mut reg = ToolRegistry::new();
        reg.register(Arc::new(SlowShell {
            millis: 150,
            timeout: 5,
        }));
        let start = std::time::Instant::now();
        let (a, b) = tokio::join!(
            reg.execute("exec", HashMap::new()),
            reg.execute("exec", HashMap::new())
        );
        assert_eq!((a.as_str(), b.as_str()), ("done", "done"));
        assert!(start.elapsed() >= Duration::from_millis(300));
    }
}
