//! Conversion from the file config to the agent's exec tool config.

use aeebot_agent::ExecToolConfig;
use aeebot_core::config::schema::ExecToolConfig as CoreExecConfig;

const MIN_TIMEOUT_SECS: u64 = 1;
const MAX_TIMEOUT_SECS: u64 = 3600;

/// Map the configured exec settings to the agent's runtime settings.
pub fn exec_tool_config(core: &CoreExecConfig) -> ExecToolConfig {
    ExecToolConfig {
        timeout: core.timeout.clamp(MIN_TIMEOUT_SECS, MAX_TIMEOUT_SECS),
        env_passthrough: core.env_passthrough.clone(),
        confirm: core.confirm,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_exec_tool_config_maps_fields() {
        let core = CoreExecConfig {
            timeout: 7,
            env_passthrough: vec!["X".into()],
            confirm: false,
        };
        let agent = exec_tool_config(&core);
        assert_eq!(agent.timeout, 7);
        assert_eq!(agent.env_passthrough, ["X"]);
        assert!(!agent.confirm);
    }

    #[test]
    fn test_exec_tool_config_clamps_timeout() {
        let timeout = |t| {
            exec_tool_config(&CoreExecConfig {
                timeout: t,
                env_passthrough: vec![],
                confirm: true,
            })
            .timeout
        };
        assert_eq!(timeout(0), 1);
        assert_eq!(timeout(7), 7);
        assert_eq!(timeout(99999), 3600);
    }
}
