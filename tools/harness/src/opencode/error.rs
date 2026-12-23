//! Typed failures from process setup, resource limits, and event validation.

use std::io;

/// Typed failures from process setup, resource limits, and event validation.
#[derive(Debug)]
pub enum OpenCodeError {
    CloudModelNotAllowed,
    InvalidConfig,
    MissingCapabilitySource(String),
    InvalidSession,
    InvalidPrompt,
    ProjectRoot(io::Error),
    StateDirectory(io::Error),
    SystemConfiguration,
    SystemConfigurationCheck(io::Error),
    UnsupportedPlatform,
    AgentProfile(io::Error),
    InvalidAgentProfile,
    AgentProfileTooLarge,
    InvalidStateDirectory,
    Spawn(io::Error),
    ReaderSpawn(io::Error),
    Reader(io::Error),
    ReaderPanicked,
    Wait(io::Error),
    MissingPipe,
    TimedOut,
    ProcessTreeCleanup,
    OutputTooLarge { limit: usize },
    InvalidJsonEvent,
    TooManyEvents,
    AlreadyCompleted,
}

impl std::fmt::Display for OpenCodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CloudModelNotAllowed => {
                formatter.write_str("Ollama Cloud models are not allowed by local-only policy")
            }
            Self::InvalidConfig => formatter.write_str("invalid OpenCode runner configuration"),
            Self::MissingCapabilitySource(source) => {
                write!(
                    formatter,
                    "no concrete definition for routed capability {source}"
                )
            }
            Self::InvalidSession => formatter.write_str("invalid OpenCode session identifier"),
            Self::InvalidPrompt => formatter.write_str("prompt is empty or exceeds its byte limit"),
            Self::ProjectRoot(_) => formatter.write_str("OpenCode project root is unavailable"),
            Self::StateDirectory(_) => {
                formatter.write_str("OpenCode state directory is unavailable")
            }
            Self::SystemConfiguration => formatter
                .write_str("system-managed OpenCode configuration prevents local-only execution"),
            Self::SystemConfigurationCheck(_) => {
                formatter.write_str("could not verify system-managed OpenCode configuration")
            }
            Self::UnsupportedPlatform => {
                formatter.write_str("local-only OpenCode execution is unsupported on this platform")
            }
            Self::AgentProfile(_) => formatter.write_str("OpenCode agent profile is unavailable"),
            Self::InvalidAgentProfile => {
                formatter.write_str("OpenCode agent profile escapes the project root")
            }
            Self::AgentProfileTooLarge => {
                formatter.write_str("OpenCode agent profile exceeds its byte limit")
            }
            Self::InvalidStateDirectory => {
                formatter.write_str("OpenCode state directory escapes the project root")
            }
            Self::Spawn(_) => formatter.write_str("could not start the OpenCode CLI"),
            Self::ReaderSpawn(_) => formatter.write_str("could not supervise OpenCode output"),
            Self::Reader(_) => formatter.write_str("could not read OpenCode output"),
            Self::ReaderPanicked => formatter.write_str("OpenCode output reader panicked"),
            Self::Wait(_) => formatter.write_str("could not supervise the OpenCode process"),
            Self::MissingPipe => formatter.write_str("OpenCode output pipe was not created"),
            Self::TimedOut => formatter.write_str("OpenCode execution exceeded its deadline"),
            Self::ProcessTreeCleanup => {
                formatter.write_str("could not confirm OpenCode process-tree cleanup")
            }
            Self::OutputTooLarge { limit } => {
                write!(formatter, "OpenCode output exceeded the {limit}-byte limit")
            }
            Self::InvalidJsonEvent => formatter.write_str("OpenCode emitted an invalid JSON event"),
            Self::TooManyEvents => formatter.write_str("OpenCode emitted too many JSON events"),
            Self::AlreadyCompleted => formatter.write_str("OpenCode process already completed"),
        }
    }
}

impl std::error::Error for OpenCodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::ProjectRoot(error)
            | Self::StateDirectory(error)
            | Self::SystemConfigurationCheck(error)
            | Self::AgentProfile(error)
            | Self::Spawn(error)
            | Self::ReaderSpawn(error)
            | Self::Reader(error)
            | Self::Wait(error) => Some(error),
            _ => None,
        }
    }
}
