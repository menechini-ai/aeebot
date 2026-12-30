//! Tool modules for Aeebot agent.

pub mod base;
pub mod filesystem;
pub mod mcp;
pub mod message;
pub mod registry;
pub mod shell;
pub mod spawn;
pub mod web;

pub use base::{
    optional_bool, optional_i64, optional_string, require_string, validate_params, Tool, ToolEffect,
};
pub use registry::ToolRegistry;
