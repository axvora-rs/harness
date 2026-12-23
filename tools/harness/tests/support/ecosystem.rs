#![allow(clippy::expect_used)]

//! Shared fixture for ecosystem integration tests.

use std::fs;
use std::path::PathBuf;

use axvora_harness::Harness;
use axvora_harness::ecosystem::{ClaimKind, ClaimRequest, Ecosystem};
use axvora_harness::store;

pub type TestResult = Result<(), Box<dyn std::error::Error>>;

pub struct Fixture {
    _temp: tempfile::TempDir,
    pub root: PathBuf,
}

impl Fixture {
    pub fn new(repos: &[&str]) -> TestResult2<Self> {
        Self::with_marker(repos, "")
    }

    pub fn with_marker(repos: &[&str], extra: &str) -> TestResult2<Self> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().to_path_buf();
        for repo in repos {
            fs::create_dir_all(root.join(repo))?;
            store::init(&root.join(repo))?;
        }
        fs::write(
            root.join("axvora-ecosystem.toml"),
            format!("schema = 1\nid = \"test-eco\"\n{extra}"),
        )?;
        Ok(Self { _temp: temp, root })
    }

    pub fn ecosystem(&self) -> Ecosystem {
        Ecosystem::open_root(&self.root).expect("ecosystem opens")
    }

    pub fn harness(&self, repo: &str, agent: &str) -> TestResult2<Harness> {
        let harness = Harness::open(&self.root.join(repo))?;
        harness.ensure_session(Some(agent))?;
        Ok(harness)
    }
}

pub type TestResult2<T> = Result<T, Box<dyn std::error::Error>>;

pub fn joined(
    harness: &Harness,
    ecosystem: &Ecosystem,
    agent: &str,
    repo: &str,
    ecosystem_scope: bool,
) -> TestResult2<String> {
    let session = harness.ensure_session(Some(agent))?;
    ecosystem.register(&session, agent, repo, ecosystem_scope)?;
    Ok(session)
}

pub fn claim(session: &str, repo: Option<&str>, scope: &[&str]) -> ClaimRequest {
    let mut request = ClaimRequest::new(
        session,
        scope.iter().map(|value| (*value).to_owned()).collect(),
    );
    request.repo = repo.map(str::to_owned);
    request.kind = ClaimKind::File;
    request
}
