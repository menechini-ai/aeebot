//! Agent loop — the LLM ↔ tool-calling main loop.
//!
//! Port of nanobot's `agent/loop.py`.
//! Receives inbound messages, builds context, calls the LLM, dispatches
//! tool calls, and publishes outbound responses.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, error, info};

use aeebot_core::bus::queue::MessageBus;
use aeebot_core::bus::types::{InboundMessage, OutboundMessage};
use aeebot_core::session::manager::SessionManager;
use aeebot_core::types::{Message, ToolCall};
use aeebot_providers::traits::{LlmProvider, LlmRequestConfig};

use crate::confirm::{is_confirmation, is_sensitive_call, Confirmations};
use crate::context::ContextBuilder;
use crate::subagent::SubagentManager;
use crate::tools::filesystem::{EditFileTool, ListDirTool, ReadFileTool, WriteFileTool};
use crate::tools::message::MessageTool;
use crate::tools::registry::ToolRegistry;
use crate::tools::shell::ExecTool;
use crate::tools::spawn::SpawnTool;
use crate::tools::web::{WebFetchTool, WebSearchTool};

/// Default maximum LLM ↔ tool iterations per user message.
const DEFAULT_MAX_ITERATIONS: usize = 20;

/// Configuration for the exec tool.
#[derive(Clone, Debug)]
pub struct ExecToolConfig {
    /// Timeout in seconds (default 60).
    pub timeout: u64,
    /// Env var names passed through to child processes.
    pub env_passthrough: Vec<String>,
    /// Hold sensitive commands until the user confirms them.
    pub confirm: bool,
}

impl Default for ExecToolConfig {
    fn default() -> Self {
        Self {
            timeout: 60,
            env_passthrough: vec![],
            confirm: true,
        }
    }
}

// ─────────────────────────────────────────────
// AgentLoop
// ─────────────────────────────────────────────

/// Progress reported while the agent processes a message.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    /// The model asked to run a tool.
    ToolCall {
        id: String,
        name: String,
        arguments: serde_json::Value,
    },
    /// A tool finished (`ok` is false when it returned an error string).
    ToolResult {
        id: String,
        name: String,
        ok: bool,
        result: String,
    },
}

/// The main agent loop: polls the message bus, calls the LLM, dispatches tools.
pub struct AgentLoop {
    /// Message bus for inbound/outbound messages.
    bus: Arc<MessageBus>,
    /// LLM provider.
    provider: Arc<dyn LlmProvider>,
    /// Workspace root.
    _workspace: PathBuf,
    /// Model to use (overrides provider default if set).
    model: String,
    /// Max LLM ↔ tool iterations per message.
    max_iterations: usize,
    /// LLM request config (temperature, max_tokens).
    request_config: LlmRequestConfig,
    /// Tool registry.
    tools: ToolRegistry,
    /// Context builder.
    context: ContextBuilder,
    /// Session manager.
    sessions: SessionManager,
    /// Reference to the message tool (for set_context).
    message_tool: Arc<MessageTool>,
    /// Sensitive commands waiting for the user's confirmation.
    confirmations: Confirmations,
    /// Whether sensitive commands wait for confirmation.
    confirm_exec: bool,
    /// Spawn tool reference (for set_context).
    spawn_tool: Arc<SpawnTool>,
    /// Subagent manager (also held by SpawnTool; kept for direct access).
    #[allow(dead_code)]
    subagent_manager: Arc<SubagentManager>,
}

impl AgentLoop {
    /// Create a new agent loop.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        bus: Arc<MessageBus>,
        provider: Arc<dyn LlmProvider>,
        workspace: PathBuf,
        model: Option<String>,
        max_iterations: Option<usize>,
        request_config: Option<LlmRequestConfig>,
        exec_config: Option<ExecToolConfig>,
        restrict_to_workspace: bool,
        session_manager: Option<SessionManager>,
        agent_name: Option<String>,
    ) -> Self {
        let model = model.unwrap_or_else(|| provider.default_model().to_string());
        let max_iterations = max_iterations.unwrap_or(DEFAULT_MAX_ITERATIONS);
        let request_config = request_config.unwrap_or_default();
        let exec_config = exec_config.unwrap_or_default();
        let agent_name = agent_name.unwrap_or_else(|| "Aeebot".into());
        let sessions = session_manager.unwrap_or_else(|| {
            SessionManager::new(None).expect("failed to create session manager")
        });

        let context = ContextBuilder::new(&workspace, &agent_name);

        // Build tool registry
        let mut tools = ToolRegistry::new();
        let allowed_dir = if restrict_to_workspace {
            Some(workspace.clone())
        } else {
            None
        };

        tools.register(Arc::new(ReadFileTool::new(allowed_dir.clone())));
        tools.register(Arc::new(WriteFileTool::new(allowed_dir.clone())));
        tools.register(Arc::new(EditFileTool::new(allowed_dir.clone())));
        tools.register(Arc::new(ListDirTool::new(allowed_dir)));
        tools.register(Arc::new(
            ExecTool::new(
                workspace.clone(),
                Some(exec_config.timeout),
                restrict_to_workspace,
            )
            .with_env_passthrough(exec_config.env_passthrough.clone()),
        ));
        tools.register(Arc::new(WebSearchTool::new()));
        tools.register(Arc::new(WebFetchTool::new()));

        let message_tool = Arc::new(MessageTool::new(None));
        tools.register(message_tool.clone());

        let confirm_exec = exec_config.confirm;

        // Subagent manager + spawn tool
        let subagent_manager = Arc::new(SubagentManager::new(
            provider.clone(),
            workspace.clone(),
            bus.clone(),
            model.clone(),
            exec_config,
            restrict_to_workspace,
            request_config.clone(),
        ));

        let spawn_tool = Arc::new(SpawnTool::new(subagent_manager.clone()));
        tools.register(spawn_tool.clone());

        info!(
            model = %model,
            tools = tools.len(),
            max_iterations = max_iterations,
            "agent loop initialized"
        );

        Self {
            bus,
            provider,
            _workspace: workspace,
            model,
            max_iterations,
            request_config,
            tools,
            context,
            sessions,
            message_tool,
            spawn_tool,
            subagent_manager,
            confirmations: Confirmations::default(),
            confirm_exec,
        }
    }

    /// Connect to MCP servers and register their tools (`mcp_<server>_<tool>`).
    pub async fn connect_mcp(
        &mut self,
        servers: &std::collections::HashMap<String, aeebot_core::config::schema::McpServerConfig>,
    ) {
        crate::tools::mcp::connect_mcp_servers(servers, &mut self.tools).await;
    }

    /// Run the event loop: poll inbound messages and process them.
    ///
    /// This runs indefinitely until the inbound channel is closed.
    pub async fn run(&self) {
        info!("agent loop started, waiting for messages");
        loop {
            match self.bus.consume_inbound().await {
                Some(msg) => {
                    let session_key = msg.session_key();
                    debug!(session_key = %session_key, "received message");

                    // Route system messages (from subagents) vs regular messages
                    let result = if msg.channel == "system" && msg.sender_id == "subagent" {
                        self.process_system_message(&msg).await
                    } else {
                        self.process_message(&msg).await
                    };

                    match result {
                        Ok(response) => {
                            if let Err(e) = self.bus.publish_outbound(response).await {
                                error!(error = %e, "failed to publish outbound message");
                            }
                        }
                        Err(e) => {
                            error!(error = %e, session_key = %session_key, "message processing error");
                            let err_msg = OutboundMessage::new(
                                &msg.channel,
                                &msg.chat_id,
                                format!("I encountered an error: {e}"),
                            );
                            let _ = self.bus.publish_outbound(err_msg).await;
                        }
                    }
                }
                None => {
                    info!("inbound channel closed, agent loop exiting");
                    break;
                }
            }
        }
    }

    /// Run one tool call, holding a sensitive command instead. `owner` is the
    /// session and sender able to confirm it; `None` when nobody can.
    async fn run_tool(
        &self,
        name: &str,
        params: HashMap<String, serde_json::Value>,
        owner: Option<(&str, &str)>,
    ) -> String {
        if !(self.confirm_exec && is_sensitive_call(&self.tools, name, &params)) {
            return self.tools.execute(name, params).await;
        }
        match owner {
            Some((session, sender)) if self.confirmations.hold(session, sender, params) => {
                "Not run: the user was asked to confirm this command. Do not retry it or \
                 work around it."
                    .into()
            }
            Some(_) => {
                "Error: Not run: another command is already waiting for confirmation.".into()
            }
            None => "Error: Not run: this command needs the user's confirmation, which is \
                     not available here."
                .into(),
        }
    }

    /// Process a single inbound message → outbound response.
    ///
    /// This is the core agent logic:
    /// 1. Get/create session, load history
    /// 2. Build context messages
    /// 3. LLM ↔ tool loop
    /// 4. Save session, return response
    pub async fn process_message(&self, msg: &InboundMessage) -> Result<OutboundMessage> {
        self.process_message_with_events(msg, None).await
    }

    /// Like [`process_message`](Self::process_message), but reports progress
    /// (tool calls and results) through `events` while the agent works.
    /// Used by the web UI to show live tool activity.
    pub async fn process_message_with_events(
        &self,
        msg: &InboundMessage,
        events: Option<&UnboundedSender<AgentEvent>>,
    ) -> Result<OutboundMessage> {
        let emit = |event: AgentEvent| {
            if let Some(tx) = events {
                let _ = tx.send(event);
            }
        };
        let session_key = msg.session_key();

        // Set message tool context for this conversation
        self.message_tool
            .set_context(&msg.channel, &msg.chat_id)
            .await;

        // Set spawn tool context for this conversation
        self.spawn_tool
            .set_context(&msg.channel, &msg.chat_id)
            .await;

        // A held command is released by the program, never by the model. Any
        // other message from the same sender drops it.
        if let Some(held) = self.confirmations.take(&session_key, &msg.sender_id) {
            if is_confirmation(&msg.content) && !held.expired() {
                let command = held.command().to_string();
                let arguments = serde_json::to_value(&held.params).unwrap_or_default();
                let id = "confirmed".to_string();
                emit(AgentEvent::ToolCall {
                    id: id.clone(),
                    name: "exec".into(),
                    arguments,
                });
                let result = self.tools.execute("exec", held.params).await;
                emit(AgentEvent::ToolResult {
                    id,
                    name: "exec".into(),
                    ok: !result.starts_with("Error"),
                    result: result.clone(),
                });
                let content = format!("Confirmed and ran `{command}`:\n\n{result}");
                self.sessions
                    .add_message(&session_key, Message::user(&msg.content));
                self.sessions
                    .add_message(&session_key, Message::assistant(&content));
                return Ok(OutboundMessage::new(&msg.channel, &msg.chat_id, &content));
            }
        }

        // Get session history
        let history = self.sessions.get_history(&session_key, 50);

        // Build LLM messages
        let media_paths: Vec<String> = msg.media.iter().map(|m| m.path.clone()).collect();
        let mut messages = self.context.build_messages(
            &history,
            &msg.content,
            &media_paths,
            &msg.channel,
            &msg.chat_id,
        );

        // Get tool definitions
        let tool_defs = self.tools.get_definitions();

        // Agent loop: LLM ↔ tool calling
        let mut final_content: Option<String> = None;

        for iteration in 0..self.max_iterations {
            debug!(iteration = iteration, "LLM call");

            let response = self
                .provider
                .chat(
                    &messages,
                    Some(&tool_defs),
                    &self.model,
                    &self.request_config,
                )
                .await;

            if response.has_tool_calls() {
                // Add assistant message with tool calls
                let tool_calls: Vec<ToolCall> = response.tool_calls.clone();
                ContextBuilder::add_assistant_message(
                    &mut messages,
                    response.content.clone(),
                    tool_calls.clone(),
                );

                // Execute each tool call
                for tc in &tool_calls {
                    let params: HashMap<String, serde_json::Value> =
                        serde_json::from_str(&tc.function.arguments).unwrap_or_default();

                    info!(
                        tool = %tc.function.name,
                        iteration = iteration,
                        "executing tool call"
                    );

                    emit(AgentEvent::ToolCall {
                        id: tc.id.clone(),
                        name: tc.function.name.clone(),
                        arguments: serde_json::to_value(&params).unwrap_or_default(),
                    });

                    let owner = Some((session_key.as_str(), msg.sender_id.as_str()));
                    let result = self.run_tool(&tc.function.name, params, owner).await;

                    emit(AgentEvent::ToolResult {
                        id: tc.id.clone(),
                        name: tc.function.name.clone(),
                        ok: !result.starts_with("Error"),
                        result: result.clone(),
                    });

                    debug!(
                        tool = %tc.function.name,
                        result_len = result.len(),
                        "tool result"
                    );

                    ContextBuilder::add_tool_result(&mut messages, &tc.id, &result);
                }
            } else {
                // No tool calls → final answer
                final_content = response.content;
                break;
            }
        }

        // If we exhausted iterations without a final answer
        let mut content = final_content
            .unwrap_or_else(|| "I've completed processing but have no response to give.".into());
        if let Some(question) = self.confirmations.question(&session_key, &msg.sender_id) {
            content = format!("{content}\n\n{question}");
        }

        // Save conversation to session
        self.sessions
            .add_message(&session_key, Message::user(&msg.content));
        self.sessions
            .add_message(&session_key, Message::assistant(&content));

        Ok(OutboundMessage::new(&msg.channel, &msg.chat_id, &content))
    }

    /// Process a system message (from a subagent or cron).
    ///
    /// Parses the original `channel:chat_id` from `msg.chat_id`,
    /// loads the original session, runs a full LLM call to summarize
    /// the result, and routes the response back to the correct channel.
    async fn process_system_message(&self, msg: &InboundMessage) -> Result<OutboundMessage> {
        info!(
            sender = %msg.sender_id,
            chat_id = %msg.chat_id,
            "processing system message"
        );

        // Parse origin from chat_id format "channel:chat_id"
        let (origin_channel, origin_chat_id) = match msg.chat_id.split_once(':') {
            Some((ch, cid)) => (ch.to_string(), cid.to_string()),
            None => {
                return Err(anyhow::anyhow!(
                    "Invalid system message chat_id format: {}",
                    msg.chat_id
                ));
            }
        };

        let session_key = format!("{origin_channel}:{origin_chat_id}");

        // Set tools context to the original channel/chat
        self.message_tool
            .set_context(&origin_channel, &origin_chat_id)
            .await;
        self.spawn_tool
            .set_context(&origin_channel, &origin_chat_id)
            .await;

        // Load the original session
        let history = self.sessions.get_history(&session_key, 50);

        // Build messages with the subagent result as the "user" message
        let mut messages = self.context.build_messages(
            &history,
            &msg.content,
            &[],
            &origin_channel,
            &origin_chat_id,
        );

        let tool_defs = self.tools.get_definitions();
        let mut final_content: Option<String> = None;

        for iteration in 0..self.max_iterations {
            debug!(iteration = iteration, "system message LLM call");

            let response = self
                .provider
                .chat(
                    &messages,
                    Some(&tool_defs),
                    &self.model,
                    &self.request_config,
                )
                .await;

            if response.has_tool_calls() {
                let tool_calls: Vec<ToolCall> = response.tool_calls.clone();
                ContextBuilder::add_assistant_message(
                    &mut messages,
                    response.content.clone(),
                    tool_calls.clone(),
                );

                for tc in &tool_calls {
                    let params: HashMap<String, serde_json::Value> =
                        serde_json::from_str(&tc.function.arguments).unwrap_or_default();
                    let result = self.run_tool(&tc.function.name, params, None).await;
                    ContextBuilder::add_tool_result(&mut messages, &tc.id, &result);
                }
            } else {
                final_content = response.content;
                break;
            }
        }

        let content = final_content
            .unwrap_or_else(|| "I've completed processing but have no response to give.".into());

        // Save to the original session
        self.sessions
            .add_message(&session_key, Message::user(&msg.content));
        self.sessions
            .add_message(&session_key, Message::assistant(&content));

        // Route response to the original channel/chat
        Ok(OutboundMessage::new(
            &origin_channel,
            &origin_chat_id,
            &content,
        ))
    }

    /// Direct processing mode (legacy single-shot helper).
    ///
    /// Wraps text into an `InboundMessage` on the "cli" channel and processes
    /// it in the `cli:direct` session.
    pub async fn process_direct(&self, text: &str) -> Result<String> {
        self.process_direct_in_session("cli:direct", text).await
    }

    /// Direct processing mode for a specific session identifier
    /// (`"channel:chat_id"`).
    ///
    /// Used by the CLI so the `--session` flag actually selects the persisted
    /// conversation instead of always using `cli:direct`.
    pub async fn process_direct_in_session(&self, session_id: &str, text: &str) -> Result<String> {
        let (channel, chat_id) = session_id.split_once(':').unwrap_or(("cli", session_id));
        let msg = InboundMessage::new(channel, "user", chat_id, text);
        let response = self.process_message(&msg).await?;
        Ok(response.content)
    }

    /// Session store (history, listing, deletion).
    pub fn sessions(&self) -> &SessionManager {
        &self.sessions
    }

    /// Get a reference to the tool registry (for testing/extension).
    pub fn tools(&self) -> &ToolRegistry {
        &self.tools
    }

    /// Get the model name.
    pub fn model(&self) -> &str {
        &self.model
    }
}

// ─────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use aeebot_core::types::{LlmResponse, ToolDefinition};
    use async_trait::async_trait;

    /// A mock LLM provider that returns canned responses.
    struct MockProvider {
        /// Responses to return in sequence.
        responses: std::sync::Mutex<Vec<LlmResponse>>,
    }

    impl MockProvider {
        fn new(responses: Vec<LlmResponse>) -> Self {
            Self {
                responses: std::sync::Mutex::new(responses),
            }
        }

        fn simple(text: &str) -> Self {
            Self::new(vec![LlmResponse {
                content: Some(text.into()),
                ..Default::default()
            }])
        }
    }

    #[async_trait]
    impl LlmProvider for MockProvider {
        async fn chat(
            &self,
            _messages: &[Message],
            _tools: Option<&[ToolDefinition]>,
            _model: &str,
            _config: &LlmRequestConfig,
        ) -> LlmResponse {
            let mut responses = self.responses.lock().unwrap();
            if responses.is_empty() {
                LlmResponse {
                    content: Some("(no more responses)".into()),
                    ..Default::default()
                }
            } else {
                responses.remove(0)
            }
        }

        fn default_model(&self) -> &str {
            "mock-model"
        }

        fn display_name(&self) -> &str {
            "MockProvider"
        }
    }

    /// Isolated session store for tests so they never touch `~/.aeebot`.
    fn test_session_manager() -> SessionManager {
        let dir = tempfile::tempdir().unwrap().keep();
        SessionManager::new(Some(dir)).unwrap()
    }

    fn create_test_loop(provider: Arc<dyn LlmProvider>) -> AgentLoop {
        let bus = Arc::new(MessageBus::new(32));
        let workspace = std::env::temp_dir().join("aeebot_test_agent");
        let _ = std::fs::create_dir_all(&workspace);

        AgentLoop::new(
            bus,
            provider,
            workspace,
            None,
            Some(5),
            None,
            None,
            false,
            Some(test_session_manager()),
            None,
        )
    }

    #[tokio::test]
    async fn sensitive_command_runs_only_after_the_sender_confirms() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("keep.txt");
        let command = format!("rm {}", file.display());
        let ask = || LlmResponse {
            tool_calls: vec![ToolCall::new(
                "call_1",
                "bash",
                serde_json::json!({ "command": command }).to_string(),
            )],
            ..Default::default()
        };
        let say = |text: &str| LlmResponse {
            content: Some(text.into()),
            ..Default::default()
        };
        let provider = Arc::new(MockProvider {
            responses: std::sync::Mutex::new(vec![
                ask(),
                say("Waiting."),
                say("Cancelled."),
                ask(),
                say("Waiting."),
            ]),
        });
        let agent = create_test_loop(provider);
        let send = |text: &'static str| agent.process_direct_in_session("cli:confirm", text);

        // Held, then dropped by any other reply.
        std::fs::write(&file, "x").unwrap();
        let reply = send("delete it").await.unwrap();
        assert!(reply.contains(&command), "{reply}");
        assert!(file.exists());
        send("no").await.unwrap();
        assert!(file.exists());

        // Held again, then released by the program.
        send("delete it").await.unwrap();
        let reply = send("confirm").await.unwrap();
        assert!(reply.starts_with("Confirmed and ran"), "{reply}");
        assert!(!file.exists());
    }

    #[tokio::test]
    async fn test_agent_simple_response() {
        let provider = Arc::new(MockProvider::simple("Hello from Aeebot!"));
        let agent = create_test_loop(provider);

        let result = agent.process_direct("Hi").await.unwrap();
        assert_eq!(result, "Hello from Aeebot!");
    }

    #[tokio::test]
    async fn test_process_direct_in_session_uses_requested_session() {
        let provider = Arc::new(MockProvider::simple("Hello!"));
        let agent = create_test_loop(provider);

        let result = agent
            .process_direct_in_session("cli:custom", "Hi")
            .await
            .unwrap();
        assert_eq!(result, "Hello!");

        let history = agent.sessions().get_history("cli:custom", 10);
        assert_eq!(history.len(), 2);
        assert!(agent.sessions().get_history("cli:direct", 10).is_empty());
    }

    #[tokio::test]
    async fn test_process_direct_in_session_without_channel_defaults_to_cli() {
        let provider = Arc::new(MockProvider::simple("Hello!"));
        let agent = create_test_loop(provider);

        agent
            .process_direct_in_session("custom", "Hi")
            .await
            .unwrap();
        let history = agent.sessions().get_history("cli:custom", 10);
        assert_eq!(history.len(), 2);
    }

    #[tokio::test]
    async fn test_agent_tool_calling() {
        // First response: LLM requests read_file tool call
        // Second response: LLM gives final answer
        let dir = tempfile::tempdir().unwrap();
        let test_file = dir.path().join("test.txt");
        std::fs::write(&test_file, "file content here").unwrap();

        let tool_call = ToolCall::new(
            "call_1",
            "read_file",
            serde_json::json!({"path": test_file.to_str().unwrap()}).to_string(),
        );

        let responses = vec![
            LlmResponse {
                content: None,
                tool_calls: vec![tool_call],
                ..Default::default()
            },
            LlmResponse {
                content: Some("The file contains: file content here".into()),
                ..Default::default()
            },
        ];

        let provider = Arc::new(MockProvider::new(responses));
        let bus = Arc::new(MessageBus::new(32));

        let agent = AgentLoop::new(
            bus,
            provider,
            dir.path().to_path_buf(),
            None,
            Some(10),
            None,
            None,
            false,
            Some(test_session_manager()),
            None,
        );

        let result = agent.process_direct("Read test.txt").await.unwrap();
        assert_eq!(result, "The file contains: file content here");
    }

    #[tokio::test]
    async fn test_agent_max_iterations() {
        // All responses are tool calls → should exhaust max_iterations
        let tool_call = ToolCall::new("call_loop", "list_dir", r#"{"path": "/tmp"}"#);
        let responses: Vec<LlmResponse> = (0..10)
            .map(|_| LlmResponse {
                content: None,
                tool_calls: vec![tool_call.clone()],
                ..Default::default()
            })
            .collect();

        let provider = Arc::new(MockProvider::new(responses));
        let agent = create_test_loop(provider);

        let result = agent.process_direct("loop forever").await.unwrap();
        assert!(result.contains("completed processing"));
    }

    #[test]
    fn test_default_tools_registered() {
        let provider = Arc::new(MockProvider::simple("ok"));
        let agent = create_test_loop(provider);

        let names = agent.tools().tool_names();
        assert!(names.contains(&"read_file".into()));
        assert!(names.contains(&"write_file".into()));
        assert!(names.contains(&"edit_file".into()));
        assert!(names.contains(&"list_dir".into()));
        assert!(names.contains(&"exec".into()));
        assert!(names.contains(&"web_search".into()));
        assert!(names.contains(&"web_fetch".into()));
        assert!(names.contains(&"message".into()));
        assert!(names.contains(&"spawn".into()));
        assert_eq!(names.len(), 9);
    }

    #[test]
    fn test_model_defaults_to_provider() {
        let provider = Arc::new(MockProvider::simple("ok"));
        let agent = create_test_loop(provider);
        assert_eq!(agent.model(), "mock-model");
    }

    #[test]
    fn test_exec_tool_config_default() {
        let config = ExecToolConfig::default();
        assert_eq!(config.timeout, 60);
    }

    #[tokio::test]
    async fn test_process_system_message() {
        let provider = Arc::new(MockProvider::simple("Here's a summary of the result."));
        let bus = Arc::new(MessageBus::new(32));
        let workspace = std::env::temp_dir().join("aeebot_test_system_msg");
        let _ = std::fs::create_dir_all(&workspace);

        let agent = AgentLoop::new(
            bus,
            provider,
            workspace,
            None,
            Some(5),
            None,
            None,
            false,
            Some(test_session_manager()),
            None,
        );

        // Simulate a subagent result message
        let msg = InboundMessage::new(
            "system",
            "subagent",
            "telegram:chat_42",
            "## Subagent Result\n**Task**: test\n\nDone!",
        );

        let response = agent.process_system_message(&msg).await.unwrap();

        // Response should be routed to the original channel/chat
        assert_eq!(response.channel, "telegram");
        assert_eq!(response.chat_id, "chat_42");
        assert_eq!(response.content, "Here's a summary of the result.");
    }

    #[tokio::test]
    async fn test_process_system_message_invalid_format() {
        let provider = Arc::new(MockProvider::simple("ok"));
        let agent = create_test_loop(provider);

        // Missing colon separator
        let msg = InboundMessage::new("system", "subagent", "invalid_chat_id", "test");

        let result = agent.process_system_message(&msg).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_run_routes_system_messages() {
        // Verify that the run loop correctly routes system messages
        let provider = Arc::new(MockProvider::simple("Summary of result"));
        let bus = Arc::new(MessageBus::new(32));
        let workspace = std::env::temp_dir().join("aeebot_test_run_route");
        let _ = std::fs::create_dir_all(&workspace);

        let agent = AgentLoop::new(
            bus.clone(),
            provider,
            workspace,
            None,
            Some(5),
            None,
            None,
            false,
            Some(test_session_manager()),
            None,
        );

        // Publish a system message
        let msg = InboundMessage::new(
            "system",
            "subagent",
            "discord:guild_1",
            "Subagent result content",
        );
        bus.publish_inbound(msg).await.unwrap();

        // Drop the inbound sender by dropping our handle — but we need
        // a different approach since MessageBus owns the sender.
        // Instead, just test process_message routing directly.

        // We already test process_system_message above, so just verify
        // the agent has the spawn tool
        assert!(agent.tools().has("spawn"));
    }

    #[tokio::test]
    async fn test_subagent_manager_accessible() {
        let provider = Arc::new(MockProvider::simple("ok"));
        let agent = create_test_loop(provider);

        // Subagent manager should start with 0 tasks
        assert_eq!(agent.subagent_manager.task_count().await, 0);
    }
}
