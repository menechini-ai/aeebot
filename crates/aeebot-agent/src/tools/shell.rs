//! Shell tool — execute commands in a subprocess.
//!
//! Port of nanobot's `agent/tools/shell.py` `ExecTool`.
//! Includes deny-pattern safety guard and optional workspace restriction.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use async_trait::async_trait;
use regex::Regex;
use serde_json::{json, Value};
use tokio::process::Command;
use tracing::{debug, info, warn};

use super::base::{optional_string, require_string, Tool, ToolEffect};

/// Maximum output length before truncation (characters).
const MAX_OUTPUT_LEN: usize = 10_000;

/// Default command timeout in seconds.
const DEFAULT_TIMEOUT_SECS: u64 = 60;

/// Dangerous command patterns that are always blocked.
///
/// NOTE: this deny-list is a best-effort regex filter, NOT a sandbox. A
/// determined caller can bypass it (quoting, encoding, other interpreters).
/// The real boundary is the working-directory check plus OS-level isolation.
const DENY_PATTERNS: &[&str] = &[
    r"\brm\s+-[rf]{1,2}\b",
    r"\brm\s+(?:-\S+\s+)*(?:-[a-z]*r[a-z]*|--recursive)\b", // any recursive rm
    r"\bbase64\s+(?:-d|--decode)\b.*\|\s*(?:ba|z)?sh\b",
    r"\bfind\b.*\s-delete\b",
    r"\bdel\s+/[fq]\b",
    r"\brmdir\s+/s\b",
    r"\b(format|mkfs|diskpart)\b",
    r"\bdd\s+if=",
    r">\s*/dev/sd",
    r"\b(shutdown|reboot|poweroff)\b",
    r":\(\)\s*\{.*\};\s*:", // fork bomb
];

static DENY_SET: LazyLock<regex::RegexSet> =
    LazyLock::new(|| regex::RegexSet::new(DENY_PATTERNS).expect("valid deny patterns"));

/// Whether the deny-list refuses this command (given in lowercase).
pub(crate) fn is_denied(lower: &str) -> bool {
    DENY_SET.is_match(lower)
}

/// Absolute paths (unix or windows style) mentioned in a command.
static ABS_PATH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:/[^\s"']+|[A-Za-z]:\\[^\s"']+)"#).expect("valid regex"));

/// `~` or `$VAR` / `${VAR}`: expansions that escape the workspace check.
static EXPANSION_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[\s=:><;|&(`])~|\$\{?[A-Za-z_]").expect("valid regex"));

/// `..` as an isolated path component (`cd ..`, `a/..`), not `a..b` or `...`.
static DOTDOT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:^|[\s/\\=:><;|&(`'"])\.\.(?:$|[\s/\\;|&)`'"<>])"#).expect("valid regex")
});

/// Parent env vars always forwarded to the child (besides the locale list).
const BASE_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "SHELL",
    "LANG",
    "TERM",
    "TMPDIR",
    #[cfg(windows)]
    "SYSTEMROOT",
    #[cfg(windows)]
    "COMSPEC",
    #[cfg(windows)]
    "PATHEXT",
];

/// Locale variables forwarded to the child (fixed list, no `LC_*` prefix match).
const LOCALE_ENV: &[&str] = &[
    "LC_ALL",
    "LC_CTYPE",
    "LC_COLLATE",
    "LC_MESSAGES",
    "LC_NUMERIC",
    "LC_TIME",
    "LC_MONETARY",
    "LC_PAPER",
    "LC_NAME",
    "LC_ADDRESS",
    "LC_TELEPHONE",
    "LC_MEASUREMENT",
    "LC_IDENTIFICATION",
];

/// Passthrough names that can alter how the child loads code or finds binaries.
fn is_risky_env_name(name: &str) -> bool {
    matches!(name, "BASH_ENV" | "ENV" | "PATH")
        || name.starts_with("DYLD_")
        || name.starts_with("LD_")
}

/// Whether `candidate` is `name`; case-insensitive on Windows, exact elsewhere.
fn env_name_eq(candidate: &str, name: &str) -> bool {
    #[cfg(windows)]
    {
        candidate.eq_ignore_ascii_case(name)
    }
    #[cfg(not(windows))]
    {
        candidate == name
    }
}

/// A name usable as a child env var: non-empty, without `=` or NUL.
fn is_valid_env_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['=', '\0'])
}

/// Environment for the child process: the base and locale lists, and the
/// `passthrough` names, restricted to what exists in the parent.
pub(super) fn child_env(passthrough: &[String]) -> Vec<(String, String)> {
    let extra: Vec<&str> = passthrough
        .iter()
        .map(String::as_str)
        .filter(|n| is_valid_env_name(n))
        .collect();
    for name in extra.iter().filter(|n| is_risky_env_name(n)) {
        warn!(name = %name, "env_passthrough forwards a sensitive variable name");
    }

    // `vars_os` (unlike `vars`) does not panic on non-UTF-8 entries.
    let vars: BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(k, _)| {
            BASE_ENV
                .iter()
                .chain(LOCALE_ENV)
                .chain(&extra)
                .any(|n| env_name_eq(n, k))
        })
        .collect();
    vars.into_iter().collect()
}

// ─────────────────────────────────────────────
// ExecTool
// ─────────────────────────────────────────────

/// Execute shell commands in a subprocess.
pub struct ExecTool {
    /// Working directory for commands.
    working_dir: PathBuf,
    /// Command timeout.
    timeout: Duration,
    /// If true, block commands that reference paths outside `working_dir`.
    restrict_to_workspace: bool,
    /// Compiled deny regexes (built once at construction).
    deny_regexes: Vec<Regex>,
    /// Names of parent env vars forwarded to the child.
    env_passthrough: Vec<String>,
}

impl ExecTool {
    /// Create a new `ExecTool`.
    pub fn new(
        working_dir: PathBuf,
        timeout_secs: Option<u64>,
        restrict_to_workspace: bool,
    ) -> Self {
        let deny_regexes: Vec<Regex> = DENY_PATTERNS
            .iter()
            .filter_map(|p| Regex::new(p).ok())
            .collect();

        Self {
            working_dir,
            timeout: Duration::from_secs(timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS)),
            restrict_to_workspace,
            deny_regexes,
            env_passthrough: Vec::new(),
        }
    }

    /// Set the parent env var names forwarded to child processes.
    pub fn with_env_passthrough(mut self, names: Vec<String>) -> Self {
        self.env_passthrough = names;
        self
    }

    #[cfg(test)]
    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Canonical workspace root (falls back to the configured path).
    fn workspace_root(&self) -> PathBuf {
        self.working_dir
            .canonicalize()
            .unwrap_or_else(|_| self.working_dir.clone())
    }

    /// Check if a command is safe to execute. Returns an error message if blocked.
    ///
    /// Paths are compared against the workspace root, never the model-chosen
    /// cwd (`_cwd` is validated separately in `execute`).
    fn guard_command(&self, command: &str, _cwd: &str) -> Option<String> {
        let lower = command.to_lowercase();

        // Check deny patterns
        for re in &self.deny_regexes {
            if re.is_match(&lower) {
                warn!(command = command, "command blocked by safety guard");
                return Some(
                    "Error: Command blocked by safety guard (dangerous pattern detected)".into(),
                );
            }
        }

        // Workspace restriction
        if self.restrict_to_workspace {
            // Block path traversal
            if command.contains("../") || command.contains("..\\") || DOTDOT_RE.is_match(command) {
                return Some(
                    "Error: Command blocked — path traversal (../) not allowed in restricted mode"
                        .into(),
                );
            }

            if EXPANSION_RE.is_match(command) {
                return Some(
                    "Error: Command blocked — '~' and '$VAR' expansion not allowed in restricted mode"
                        .into(),
                );
            }

            // Check for absolute paths outside workspace
            let root = self.workspace_root();
            for cap in ABS_PATH_RE.find_iter(command) {
                let p = PathBuf::from(cap.as_str());
                let resolved = p.canonicalize().unwrap_or(p);
                if !resolved.starts_with(&root) {
                    return Some(format!(
                        "Error: Command references path '{}' outside workspace",
                        cap.as_str()
                    ));
                }
            }
        }

        None
    }

    /// Resolve `cwd` and ensure it stays inside the workspace (restricted mode).
    fn resolve_restricted_cwd(&self, cwd: &str) -> Result<PathBuf, String> {
        let outside =
            || format!("Error: working_dir '{cwd}' is outside workspace (or cannot be resolved)");
        let root = self.working_dir.canonicalize().map_err(|_| outside())?;
        let resolved = Path::new(cwd).canonicalize().map_err(|_| outside())?;
        if resolved.starts_with(&root) {
            Ok(resolved)
        } else {
            Err(outside())
        }
    }
}

#[async_trait]
impl Tool for ExecTool {
    fn name(&self) -> &str {
        "exec"
    }

    fn effect(&self) -> ToolEffect {
        ToolEffect::Shell
    }

    fn timeout_secs(&self) -> u64 {
        self.timeout.as_secs().saturating_add(5)
    }

    fn description(&self) -> &str {
        "Execute a shell command and return its output. \
         Use this for running builds, tests, git, or any CLI tool."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "The shell command to execute"
                },
                "working_dir": {
                    "type": "string",
                    "description": "Optional working directory (defaults to workspace root)"
                }
            },
            "required": ["command"]
        })
    }

    async fn execute(&self, params: HashMap<String, Value>) -> anyhow::Result<String> {
        let command = require_string(&params, "command")?;
        let mut cwd = optional_string(&params, "working_dir")
            .unwrap_or_else(|| self.working_dir.to_string_lossy().to_string());

        if self.restrict_to_workspace {
            match self.resolve_restricted_cwd(&cwd) {
                Ok(resolved) => cwd = resolved.to_string_lossy().to_string(),
                Err(err) => return Ok(err),
            }
        }

        // Safety check
        if let Some(err) = self.guard_command(&command, &cwd) {
            return Ok(err); // return as tool output, not Rust error
        }

        info!(command = %command, cwd = %cwd, "executing shell command");
        debug!(env_passthrough = ?self.env_passthrough, "child env passthrough names");

        // Spawn the process
        let child = Command::new(if cfg!(target_os = "windows") {
            "cmd"
        } else {
            "sh"
        })
        .args(if cfg!(target_os = "windows") {
            vec!["/C", &command]
        } else {
            vec!["-c", &command]
        })
        .current_dir(&cwd)
        .env_clear()
        .envs(child_env(&self.env_passthrough))
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| anyhow::anyhow!("Failed to spawn command: {e}"))?;

        // Wait with timeout
        let result = tokio::time::timeout(self.timeout, child.wait_with_output()).await;

        match result {
            Ok(Ok(output)) => {
                let stdout = String::from_utf8_lossy(&output.stdout).to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).to_string();
                let code = output.status.code().unwrap_or(-1);

                let mut parts = Vec::new();
                if !stdout.is_empty() {
                    parts.push(stdout);
                }
                if !stderr.is_empty() {
                    parts.push(format!("STDERR:\n{stderr}"));
                }
                if code != 0 {
                    parts.push(format!("Exit code: {code}"));
                }

                let mut combined = if parts.is_empty() {
                    "(no output)".to_string()
                } else {
                    parts.join("\n")
                };

                // Truncate if too long
                if combined.len() > MAX_OUTPUT_LEN {
                    let remaining = combined.len() - MAX_OUTPUT_LEN;
                    let mut end = MAX_OUTPUT_LEN;
                    while !combined.is_char_boundary(end) {
                        end -= 1;
                    }
                    combined.truncate(end);
                    combined.push_str(&format!("\n... (truncated, {remaining} more chars)"));
                }

                Ok(combined)
            }
            Ok(Err(e)) => {
                anyhow::bail!("Command failed: {e}");
            }
            Err(_) => {
                // Timeout
                Ok(format!(
                    "Error: Command timed out after {} seconds",
                    self.timeout.as_secs()
                ))
            }
        }
    }
}

// ─────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Serializes tests that mutate the process environment.
    pub(crate) static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// Sets an env var and restores the previous value on drop.
    pub(crate) struct EnvVarGuard(&'static str, Option<std::ffi::OsString>);

    impl EnvVarGuard {
        pub(crate) fn set(name: &'static str, value: &str) -> Self {
            let previous = std::env::var_os(name);
            std::env::set_var(name, value);
            Self(name, previous)
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            match self.1.take() {
                Some(v) => std::env::set_var(self.0, v),
                None => std::env::remove_var(self.0),
            }
        }
    }

    fn make_params(pairs: &[(&str, &str)]) -> HashMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
            .collect()
    }

    #[tokio::test]
    async fn test_exec_echo() {
        let _lock = ENV_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let tool = ExecTool::new(dir.path().to_path_buf(), Some(10), false);
        let result = tool
            .execute(make_params(&[("command", "echo hello")]))
            .await
            .unwrap();
        assert!(result.contains("hello"));
    }

    #[tokio::test]
    async fn test_exec_exit_code() {
        let _lock = ENV_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let tool = ExecTool::new(dir.path().to_path_buf(), Some(10), false);
        let result = tool
            .execute(make_params(&[("command", "exit 42")]))
            .await
            .unwrap();
        assert!(result.contains("Exit code: 42"));
    }

    #[test]
    fn test_guard_blocks_rm_rf() {
        let tool = ExecTool::new(PathBuf::from("/tmp"), None, false);
        let guard = tool.guard_command("rm -rf /", "/tmp");
        assert!(guard.is_some());
        assert!(guard.unwrap().contains("dangerous pattern"));
    }

    #[test]
    fn test_guard_blocks_fork_bomb() {
        let tool = ExecTool::new(PathBuf::from("/tmp"), None, false);
        let guard = tool.guard_command(":() { :|:& };:", "/tmp");
        assert!(guard.is_some());
    }

    #[test]
    fn test_guard_blocks_shutdown() {
        let tool = ExecTool::new(PathBuf::from("/tmp"), None, false);
        let guard = tool.guard_command("sudo shutdown -h now", "/tmp");
        assert!(guard.is_some());
    }

    #[test]
    fn test_guard_allows_safe_commands() {
        let tool = ExecTool::new(PathBuf::from("/tmp"), None, false);
        assert!(tool.guard_command("echo hello", "/tmp").is_none());
        assert!(tool.guard_command("ls -la", "/tmp").is_none());
        assert!(tool.guard_command("cat file.txt", "/tmp").is_none());
        assert!(tool.guard_command("cargo test", "/tmp").is_none());
        assert!(tool.guard_command("find . -name x", "/tmp").is_none());
        assert!(tool.guard_command("echo $(date)", "/tmp").is_none());
    }

    #[test]
    fn test_guard_blocks_traversal_in_restricted_mode() {
        let tool = ExecTool::new(PathBuf::from("/tmp/workspace"), None, true);
        let guard = tool.guard_command("cat ../../../etc/passwd", "/tmp/workspace");
        assert!(guard.is_some());
        assert!(guard.unwrap().contains("path traversal"));
    }

    #[tokio::test]
    async fn test_exec_timeout() {
        let _lock = ENV_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let tool = ExecTool::new(dir.path().to_path_buf(), Some(1), false);
        let result = tool
            .execute(make_params(&[("command", "sleep 30")]))
            .await
            .unwrap();
        assert!(result.contains("timed out"));
    }

    // ── Hardening (spec 202612301607) ──

    fn restricted_workspace() -> (tempfile::TempDir, PathBuf, ExecTool) {
        let dir = tempfile::tempdir().unwrap();
        // macOS: /tmp and /var are symlinks, so canonicalize the workspace.
        let ws = dir.path().canonicalize().unwrap();
        let tool = ExecTool::new(ws.clone(), Some(10), true);
        (dir, ws, tool)
    }

    #[tokio::test]
    async fn test_exec_restricted_rejects_outside_working_dir() {
        let _lock = ENV_LOCK.lock().await;
        let (_dir, ws, tool) = restricted_workspace();
        let sentinel = ws.join("sentinela");
        let command = format!("touch {}", sentinel.display());
        let result = tool
            .execute(make_params(&[("command", &command), ("working_dir", "/")]))
            .await
            .unwrap();
        assert!(result.contains("outside workspace"), "got: {result}");
        assert!(!sentinel.exists(), "command ran despite restriction");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_exec_restricted_rejects_symlink_working_dir() {
        let _lock = ENV_LOCK.lock().await;
        let (_dir, ws, tool) = restricted_workspace();
        let outside = tempfile::tempdir().unwrap();
        let outside_path = outside.path().canonicalize().unwrap();
        let link = ws.join("link");
        std::os::unix::fs::symlink(&outside_path, &link).unwrap();

        let result = tool
            .execute(make_params(&[
                ("command", "touch sentinela"),
                ("working_dir", link.to_str().unwrap()),
            ]))
            .await
            .unwrap();
        assert!(result.contains("outside workspace"), "got: {result}");
        assert!(
            !outside_path.join("sentinela").exists(),
            "command ran outside the workspace"
        );
    }

    #[tokio::test]
    async fn test_exec_restricted_allows_subdir_working_dir() {
        let _lock = ENV_LOCK.lock().await;
        let (_dir, ws, tool) = restricted_workspace();
        let sub = ws.join("sub");
        std::fs::create_dir(&sub).unwrap();

        let result = tool
            .execute(make_params(&[
                ("command", "pwd"),
                ("working_dir", sub.to_str().unwrap()),
            ]))
            .await
            .unwrap();
        assert!(result.trim().ends_with("sub"), "got: {result}");
        assert!(!result.contains("outside workspace"), "got: {result}");
    }

    #[test]
    fn test_guard_restricted_blocks_tilde_and_env() {
        let (_dir, _ws, tool) = restricted_workspace();
        // No `/` in these commands: only the expansion rule can block them.
        for cmd in [
            "cat ~",
            "echo $HOME",
            "cat ${HOME}",
            "echo x >~/.bashrc",
            "ls;~/x",
            "cat <~",
            "true|~",
            "true&~",
            "(~)",
            "echo `~`",
        ] {
            let guard = tool.guard_command(cmd, "/");
            assert!(
                guard.is_some_and(|m| m.contains("expansion")),
                "should block by expansion rule: {cmd}"
            );
        }
    }

    #[test]
    fn test_guard_restricted_allows_safe_commands() {
        let (_dir, _ws, tool) = restricted_workspace();
        for cmd in [
            "echo hello",
            "ls -la",
            "cat file.txt",
            "cargo test",
            "find . -name x",
            "echo $(date)",
            "echo a..b ...",
        ] {
            assert!(
                tool.guard_command(cmd, "/").is_none(),
                "should allow: {cmd}"
            );
        }
    }

    #[test]
    fn test_guard_restricted_blocks_isolated_dotdot() {
        let (_dir, _ws, tool) = restricted_workspace();
        for cmd in ["cd ..", "ls ..", "cat a/..", "cd ..;ls", "ls ..&& x"] {
            let guard = tool.guard_command(cmd, "/");
            assert!(
                guard.is_some_and(|m| m.contains("path traversal")),
                "should block: {cmd}"
            );
        }
    }

    #[tokio::test]
    async fn test_exec_truncates_on_utf8_boundary() {
        let _lock = ENV_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let tool = ExecTool::new(dir.path().to_path_buf(), Some(10), false);
        // 6000 x "é\n" = 18000 bytes; byte 10000 falls inside a character.
        let result = tool
            .execute(make_params(&[("command", "yes é | head -n 6000")]))
            .await
            .unwrap();
        assert!(result.contains("truncated"), "got len {}", result.len());
        assert!(result.starts_with('é'));
    }

    #[tokio::test]
    async fn test_exec_restricted_working_dir_dotdot_and_missing() {
        let _lock = ENV_LOCK.lock().await;
        let (_dir, ws, tool) = restricted_workspace();
        std::fs::create_dir(ws.join("sub")).unwrap();
        let run = |wd: String| {
            let tool = &tool;
            async move {
                tool.execute(make_params(&[("command", "pwd"), ("working_dir", &wd)]))
                    .await
                    .unwrap()
            }
        };

        let ok = run(format!("{}/sub/..", ws.display())).await;
        assert!(!ok.contains("outside workspace"), "got: {ok}");

        let up = run(format!("{}/..", ws.display())).await;
        assert!(up.contains("outside workspace"), "got: {up}");

        let missing = run(format!("{}/nao-existe", ws.display())).await;
        assert!(missing.contains("outside workspace"), "got: {missing}");
    }

    #[test]
    fn test_guard_blocks_variants() {
        let tool = ExecTool::new(PathBuf::from("/tmp"), None, false);
        for cmd in [
            "rm -r -f x",
            "rm -rv x",
            "rm --recursive x",
            "echo $(rm -rf x)",
            "`rm -rf x`",
            "echo cm0= | base64 -d | sh",
            "find . -delete",
        ] {
            let guard = tool.guard_command(cmd, "/tmp");
            assert!(
                guard.is_some_and(|m| m.contains("dangerous pattern")),
                "should block as dangerous pattern: {cmd}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_exec_timeout_kills_child() {
        let _lock = ENV_LOCK.lock().await;
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().canonicalize().unwrap();
        let tool = ExecTool::new(ws.clone(), Some(1), false);
        let result = tool
            .execute(make_params(&[("command", "echo $$ > pid; exec sleep 30")]))
            .await
            .unwrap();
        assert!(result.contains("timed out"), "got: {result}");

        let pid = std::fs::read_to_string(ws.join("pid"))
            .unwrap()
            .trim()
            .to_string();
        let alive = || {
            std::process::Command::new("kill")
                .args(["-0", &pid])
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        };
        let mut still_alive = alive();
        for _ in 0..20 {
            if !still_alive {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            still_alive = alive();
        }
        if still_alive {
            // Clean up the leaked process before failing.
            let _ = std::process::Command::new("kill")
                .args(["-9", &pid])
                .status();
        }
        assert!(!still_alive, "child {pid} survived the timeout");
    }

    #[test]
    fn test_tool_definition() {
        let tool = ExecTool::new(PathBuf::from("/tmp"), None, false);
        let def = tool.to_definition();
        assert_eq!(def.function.name, "exec");
        assert_eq!(def.tool_type, "function");
    }

    // ── Env isolation (spec 202612301830) ──

    #[tokio::test]
    async fn test_exec_does_not_leak_parent_env() {
        let _lock = ENV_LOCK.lock().await;
        let _guard = EnvVarGuard::set("AEEBOT_T1_SECRET", "segredo-t1-valor");
        let dir = tempfile::tempdir().unwrap();
        let tool = ExecTool::new(dir.path().to_path_buf(), Some(10), false);
        for cmd in ["printenv AEEBOT_T1_SECRET", "env"] {
            let out = tool
                .execute(make_params(&[("command", cmd)]))
                .await
                .unwrap();
            assert!(
                !out.contains("segredo-t1-valor"),
                "leaked via `{cmd}`: {out}"
            );
        }
    }

    // Guard: PATH and HOME survive the env_clear.
    #[tokio::test]
    async fn test_exec_clean_env_keeps_path_and_home() {
        let _lock = ENV_LOCK.lock().await;
        let _home = EnvVarGuard::set("HOME", "/home/sentinela");
        let _path = EnvVarGuard::set("PATH", "/usr/bin:/bin:/sentinela");
        let dir = tempfile::tempdir().unwrap();
        let tool = ExecTool::new(dir.path().to_path_buf(), Some(10), false);
        let out = tool
            .execute(make_params(&[("command", "printenv HOME; printenv PATH")]))
            .await
            .unwrap();
        assert!(out.contains("/home/sentinela"), "got: {out}");
        assert!(out.contains("/usr/bin:/bin:/sentinela"), "got: {out}");
    }

    #[test]
    fn test_is_valid_env_name_filters_invalid() {
        let accepted: Vec<&str> = ["", "A=B", "X\0Y", "OK"]
            .into_iter()
            .filter(|n| is_valid_env_name(n))
            .collect();
        assert_eq!(accepted, ["OK"]);
    }

    #[tokio::test]
    async fn test_exec_env_passthrough_forwards_named_var() {
        let _lock = ENV_LOCK.lock().await;
        let _guard = EnvVarGuard::set("AEEBOT_T3_TOKEN", "valor-t3-passado");
        let dir = tempfile::tempdir().unwrap();
        let tool = ExecTool::new(dir.path().to_path_buf(), Some(10), false)
            .with_env_passthrough(vec!["AEEBOT_T3_TOKEN".into()]);
        let out = tool
            .execute(make_params(&[("command", "printenv AEEBOT_T3_TOKEN")]))
            .await
            .unwrap();
        assert!(out.contains("valor-t3-passado"), "got: {out}");
    }

    #[tokio::test]
    async fn test_child_env_lc_and_invalid_names() {
        let _lock = ENV_LOCK.lock().await;
        let _lc = EnvVarGuard::set("LC_CTYPE", "lc-valor");
        let _secret = EnvVarGuard::set("LC_SECRET_TOKEN", "segredo");
        let _other = EnvVarGuard::set("AEEBOT_T5_OTHER", "outro");
        let env = child_env(&[
            String::new(),
            "A=B".into(),
            "X\0Y".into(),
            "PATH".into(),
            "PATH".into(),
        ]);
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("LC_CTYPE"), Some("lc-valor"));
        assert_eq!(get("LC_SECRET_TOKEN"), None);
        assert_eq!(get("AEEBOT_T5_OTHER"), None);
        assert_eq!(env.iter().filter(|(n, _)| n == "PATH").count(), 1);
    }

    #[tokio::test]
    async fn test_exec_env_passthrough_ignores_missing() {
        let _lock = ENV_LOCK.lock().await;
        std::env::remove_var("AEEBOT_T4_MISSING");
        let dir = tempfile::tempdir().unwrap();
        let tool = ExecTool::new(dir.path().to_path_buf(), Some(10), false)
            .with_env_passthrough(vec!["AEEBOT_T4_MISSING".into()]);
        let out = tool
            .execute(make_params(&[("command", "env; echo done")]))
            .await
            .unwrap();
        assert!(out.contains("done"), "got: {out}");
        assert!(!out.contains("AEEBOT_T4_MISSING"), "got: {out}");
    }
}
