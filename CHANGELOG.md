# Changelog

All notable changes to this project are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.3] - 2026-12-26

Engineering quality & release checkpoint. Patch-line candidate on top of published `0.2.2`.

### Added

- Capability claims, consumer and evidence verification modules; recipe
  rendering against an explicit target capability version.

### Fixed

- Plugin stdio output and concurrency are now bounded (`OutputTooLarge`,
  `ConcurrencyLimit`).

### Known limitations

- `cargo semver-checks` vs published `0.2.2` flags added fields on
  `Capability` / `CapabilityVerifyReport` / `Requirement`, new `PluginError`
  variants, and the `recipe::render` signature. Recorded in the Session 7
  ledger; publication requires a maintainer SemVer decision.

## [0.2.2] - 2026-12-24

Foundation Consolidation & Developer Adoption. Packages remain `axvora-harness` / workspace harness.

### Changed

- Coordinated workspace version bump to `0.2.2`.
- Quality-gate automation migrated to `axvora-eng` Rust runners.

## [0.0.1] - 2026-12-19

### Added

- Initial `0.0.1` release.
- Packages: `axvora-harness`.
- Initial commit (`3416250`).

### Changed

- Rename default branch from main to master (`0ec9a83`).

## Published crates.io artifacts (no matching tag)

- `0.1.0` - published 2026-12-06.
- `0.2.0` - published 2026-12-16.

These artifacts predate the corrected version policy. No `v0.1.0` or `v0.2.0` tag exists in this repository, and they are preserved for transparency - never yanked or deleted without explicit maintainer authorization. Their archive `.cargo_vcs_info.json` commits do not exist in this history (see `release/historical-archives.json`).

[Unreleased]: https://github.com/axvora-rs/harness/compare/v0.2.2...HEAD
[0.2.2]: https://github.com/axvora-rs/harness/releases/tag/v0.2.2
[0.0.1]: https://github.com/axvora-rs/harness/releases/tag/v0.0.1
