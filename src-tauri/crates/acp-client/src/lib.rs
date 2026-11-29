//! Thin ACP Client layer for AQBot.
//!
//! - Registry: builtin snapshot + live/cache fetch
//! - Config: `~/.aqbot/acp/agents.toml`
//! - Runtime: spawn external ACP agents over stdio via `agent-client-protocol`

mod command_resolve;
pub mod config;
mod npm_global;
pub mod paths;
pub mod proxy;
pub mod registry;
pub mod registry_plan;
pub mod runtime;
mod shell_path;
mod startup_output;
pub mod types;

pub use command_resolve::refresh_shell_path;
pub use config::{
    AcpAgentsFile, AcpGeneralConfig, ConfiguredAgent, QuarantinedConfiguredAgent,
    RegistryAddPreview,
};
pub use registry::{
    load_registry, refresh_registry, RegistryAgent, RegistrySource, ResolvedLaunch,
};
pub use registry_plan::{
    issue_approval_token, plan_registry_launch, RegistryLaunchPlan, RegistryPlanOutcome,
};
pub use runtime::{
    AcpEvent, AcpPromptAttachment, AcpPromptHandle, AcpPromptInput, AcpRuntime, PromptOutcome,
};
pub use types::*;
