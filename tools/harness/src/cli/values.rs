//! Value enums shared by several commands, and their domain conversions.

use clap::ValueEnum;

use crate::model::{BlockerKind, FailureKind, GateTier};

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum TierArg {
    Fast,
    Standard,
    Security,
    Deep,
    Release,
}

impl From<TierArg> for GateTier {
    fn from(value: TierArg) -> Self {
        match value {
            TierArg::Fast => Self::Fast,
            TierArg::Standard => Self::Standard,
            TierArg::Security => Self::Security,
            TierArg::Deep => Self::Deep,
            TierArg::Release => Self::Release,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum FailureArg {
    Compilation,
    Test,
    Architecture,
    Security,
    Dependency,
    Infrastructure,
    Permissions,
    Credentials,
    Flaky,
    Resource,
    Interrupted,
    Review,
}

impl From<FailureArg> for FailureKind {
    fn from(value: FailureArg) -> Self {
        match value {
            FailureArg::Compilation => Self::Compilation,
            FailureArg::Test => Self::Test,
            FailureArg::Architecture => Self::Architecture,
            FailureArg::Security => Self::Security,
            FailureArg::Dependency => Self::Dependency,
            FailureArg::Infrastructure => Self::Infrastructure,
            FailureArg::Permissions => Self::Permissions,
            FailureArg::Credentials => Self::Credentials,
            FailureArg::Flaky => Self::Flaky,
            FailureArg::Resource => Self::Resource,
            FailureArg::Interrupted => Self::Interrupted,
            FailureArg::Review => Self::Review,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum BlockerArg {
    Infrastructure,
    Credentials,
    Permissions,
    External,
    Decision,
    Dependency,
    Resource,
    Flaky,
}

impl From<BlockerArg> for BlockerKind {
    fn from(value: BlockerArg) -> Self {
        match value {
            BlockerArg::Infrastructure => Self::Infrastructure,
            BlockerArg::Credentials => Self::Credentials,
            BlockerArg::Permissions => Self::Permissions,
            BlockerArg::External => Self::External,
            BlockerArg::Decision => Self::Decision,
            BlockerArg::Dependency => Self::Dependency,
            BlockerArg::Resource => Self::Resource,
            BlockerArg::Flaky => Self::Flaky,
        }
    }
}
