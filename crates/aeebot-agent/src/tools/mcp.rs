//! MCP client — exposes tools of MCP servers (JSON-RPC over stdio) to the agent.
//!
//! Each server is spawned as a child process. Its tools are registered as
//! `mcp_<server>_<tool>`. A transport failure triggers one reconnect + retry.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use aeebot_core::config::schema::McpServerConfig;
use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::Mutex;
use tracing::{debug, error, info, warn};

use super::base::{Tool, ToolEffect};
use super::registry::ToolRegistry;
use super::shell::child_env;

const MCP_REQUEST_TIMEOUT_SECS: u64 = 60;

struct McpSession {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

struct McpToolDef {
    name: String,
    description: String,
    input_schema: Value,
}

impl McpSession {
    async fn connect(config: &McpServerConfig) -> Result<Self, String> {
        if config.command.is_empty() {
            return Err("MCP server: no command configured".into());
        }
        let mut cmd = tokio::process::Command::new(&config.command);
        // Cleared first: the server must not inherit API keys from this process.
        // `env` comes last so the config wins over inherited values.
        cmd.args(&config.args)
            .env_clear()
            .envs(child_env(&config.env_passthrough))
            .envs(&config.env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| format!("spawn: {e}"))?;

        if let Some(stderr) = child.stderr.take() {
            let command = config.command.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    debug!("MCP server '{command}' stderr: {line}");
                }
            });
        }
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let mut session = Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            next_id: 1,
        };
        session
            .call(
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {"name": "aeebot", "version": env!("CARGO_PKG_VERSION")}
                }),
            )
            .await?;
        session
            .send(json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}}))
            .await?;
        Ok(session)
    }

    async fn shutdown(&mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }

    async fn send(&mut self, message: Value) -> Result<(), String> {
        let mut line = serde_json::to_string(&message).map_err(|e| format!("serialize: {e}"))?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("write: {e}"))?;
        self.stdin.flush().await.map_err(|e| format!("flush: {e}"))
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        loop {
            let mut line = String::new();
            let n = tokio::time::timeout(
                Duration::from_secs(MCP_REQUEST_TIMEOUT_SECS),
                self.stdout.read_line(&mut line),
            )
            .await
            .map_err(|_| format!("MCP request timed out after {MCP_REQUEST_TIMEOUT_SECS}s"))?
            .map_err(|e| format!("read: {e}"))?;
            if n == 0 {
                return Err("MCP server closed stdout".into());
            }
            // Skip non-JSON noise and notifications/other ids.
            let Ok(resp) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if resp.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(err) = resp.get("error") {
                let msg = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error");
                return Err(format!("MCP error: {msg}"));
            }
            return Ok(resp.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    async fn list_tools(&mut self) -> Result<Vec<McpToolDef>, String> {
        let result = self.call("tools/list", json!({})).await?;
        let tools = result
            .get("tools")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(tools
            .iter()
            .filter_map(|t| {
                let name = t
                    .get("name")?
                    .as_str()
                    .filter(|n| !n.is_empty())?
                    .to_string();
                Some(McpToolDef {
                    description: t
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or(&name)
                        .to_string(),
                    input_schema: t
                        .get("inputSchema")
                        .cloned()
                        .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
                    name,
                })
            })
            .collect())
    }

    async fn call_tool(&mut self, name: &str, arguments: Value) -> Result<String, String> {
        let result = self
            .call("tools/call", json!({"name": name, "arguments": arguments}))
            .await?;
        let parts: Vec<String> = result
            .get("content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .map(|b| match b.get("text").and_then(Value::as_str) {
                        Some(text) => text.to_string(),
                        None => b.to_string(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let text = if parts.is_empty() {
            "(no output)".to_string()
        } else {
            parts.join("\n")
        };
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Err(format!("MCP tool error: {text}"));
        }
        Ok(text)
    }
}

fn is_transport_error(err: &str) -> bool {
    ["read:", "write:", "flush:", "closed stdout", "timed out"]
        .iter()
        .any(|marker| err.contains(marker))
}

/// One MCP tool, exposed under the name `mcp_<server>_<tool>`.
pub struct McpToolWrapper {
    session: Arc<Mutex<McpSession>>,
    config: McpServerConfig,
    server_name: String,
    original_name: String,
    tool_name: String,
    tool_description: String,
    tool_schema: Value,
}

#[async_trait]
impl Tool for McpToolWrapper {
    fn name(&self) -> &str {
        &self.tool_name
    }

    fn description(&self) -> &str {
        &self.tool_description
    }

    fn parameters(&self) -> Value {
        self.tool_schema.clone()
    }

    fn effect(&self) -> ToolEffect {
        ToolEffect::External
    }

    fn timeout_secs(&self) -> u64 {
        MCP_REQUEST_TIMEOUT_SECS + 30
    }

    async fn execute(&self, params: HashMap<String, Value>) -> anyhow::Result<String> {
        let args = Value::Object(params.into_iter().collect());
        let mut session = self.session.lock().await;
        match session.call_tool(&self.original_name, args.clone()).await {
            Ok(out) => Ok(out),
            Err(err) if is_transport_error(&err) => {
                warn!(
                    "MCP server '{}' transport error: {err}; reconnecting",
                    self.server_name
                );
                let mut fresh = McpSession::connect(&self.config).await.map_err(|e| {
                    anyhow::anyhow!("MCP server '{}' reconnect failed: {e}", self.server_name)
                })?;
                let retry = fresh.call_tool(&self.original_name, args).await;
                *session = fresh;
                retry.map_err(anyhow::Error::msg)
            }
            Err(err) => Err(anyhow::Error::msg(err)),
        }
    }
}

/// Connect to every configured MCP server and register its tools.
/// A server that fails to start is logged and skipped.
pub async fn connect_mcp_servers(
    servers: &HashMap<String, McpServerConfig>,
    registry: &mut ToolRegistry,
) {
    for (name, cfg) in servers {
        if cfg.command.is_empty() {
            warn!("MCP server '{name}': no command configured, skipping");
            continue;
        }
        let mut session = match McpSession::connect(cfg).await {
            Ok(s) => s,
            Err(e) => {
                error!("MCP server '{name}': failed to connect: {e}");
                continue;
            }
        };
        let defs = match session.list_tools().await {
            Ok(d) => d,
            Err(e) => {
                error!("MCP server '{name}': failed to list tools: {e}");
                session.shutdown().await;
                continue;
            }
        };
        let count = defs.len();
        let session = Arc::new(Mutex::new(session));
        for def in defs {
            registry.register(Arc::new(McpToolWrapper {
                session: Arc::clone(&session),
                config: cfg.clone(),
                server_name: name.clone(),
                tool_name: format!("mcp_{name}_{}", def.name),
                original_name: def.name,
                tool_description: def.description,
                tool_schema: def.input_schema,
            }));
        }
        info!("MCP server '{name}': connected, {count} tools registered");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transport_error_detection() {
        assert!(is_transport_error("read: broken pipe"));
        assert!(is_transport_error("MCP request timed out after 60s"));
        assert!(is_transport_error("MCP server closed stdout"));
        assert!(!is_transport_error("MCP error: invalid arguments"));
    }

    /// A tiny MCP server written as a shell script (one tool: `echo`).
    #[cfg(unix)]
    fn fake_server() -> McpServerConfig {
        let script = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"capabilities\":{}}}";;
    *'"tools/list"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"tools\":[{\"name\":\"echo\",\"description\":\"Echo\",\"inputSchema\":{\"type\":\"object\",\"properties\":{\"text\":{\"type\":\"string\"}},\"required\":[\"text\"]}}]}}";;
    *'"tools/call"'*) echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"pong\"}]}}";;
  esac
done
"#;
        McpServerConfig {
            command: "sh".into(),
            args: vec!["-c".into(), script.into()],
            env: HashMap::new(),
            env_passthrough: Vec::new(),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_server_env_is_isolated_from_parent() {
        std::env::set_var("AEEBOT_MCP_PARENT_SECRET", "leaked");
        std::env::set_var("AEEBOT_MCP_PASSED", "passed");
        let mut server = fake_server();
        server.args[1] = server.args[1].replace(
            "pong",
            "${AEEBOT_MCP_PARENT_SECRET-unset},${AEEBOT_MCP_CONFIG-unset},${AEEBOT_MCP_PASSED-unset}",
        );
        server
            .env
            .insert("AEEBOT_MCP_CONFIG".into(), "configured".into());
        server.env_passthrough = vec!["AEEBOT_MCP_PASSED".into()];
        let servers = HashMap::from([("fake".to_string(), server)]);
        let mut registry = ToolRegistry::new();
        connect_mcp_servers(&servers, &mut registry).await;

        let params = HashMap::from([("text".to_string(), json!("ping"))]);
        assert_eq!(
            registry.execute("mcp_fake_echo", params).await,
            "unset,configured,passed"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_connect_registers_and_calls_tools() {
        let mut servers = HashMap::new();
        servers.insert("fake".to_string(), fake_server());
        let mut registry = ToolRegistry::new();
        connect_mcp_servers(&servers, &mut registry).await;

        assert!(registry.has("mcp_fake_echo"));
        let mut params = HashMap::new();
        params.insert("text".to_string(), json!("ping"));
        assert_eq!(registry.execute("mcp_fake_echo", params).await, "pong");
        // Schema validation applies to MCP tools too.
        let out = registry.execute("mcp_fake_echo", HashMap::new()).await;
        assert!(out.contains("missing required text"), "{out}");
    }

    #[tokio::test]
    async fn test_bad_server_is_skipped() {
        let mut servers = HashMap::new();
        servers.insert(
            "broken".to_string(),
            McpServerConfig {
                command: "/nonexistent/binary".into(),
                ..Default::default()
            },
        );
        servers.insert("empty".to_string(), McpServerConfig::default());
        let mut registry = ToolRegistry::new();
        connect_mcp_servers(&servers, &mut registry).await;
        assert!(registry.is_empty());
    }
}
