//! Compiles declared public imports in a clean, local Cargo consumer.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use super::cargo::CargoPackage;

static NEXT_CONSUMER: AtomicU64 = AtomicU64::new(1);

pub(super) struct ConsumerResult {
    pub success: bool,
    pub message: String,
}

pub(super) fn compile_imports(
    root: &Path,
    imports: &BTreeMap<String, Vec<String>>,
    features: &BTreeMap<String, Vec<String>>,
    packages: &BTreeMap<String, &CargoPackage>,
) -> ConsumerResult {
    if imports.is_empty() && features.is_empty() {
        return ConsumerResult {
            success: true,
            message: "no public_imports declared; consumer compilation not requested".into(),
        };
    }
    let Some(directory) = create_consumer_dir() else {
        return ConsumerResult {
            success: false,
            message: "could not create isolated consumer directory".into(),
        };
    };
    let result = compile_in_directory(root, &directory, imports, features, packages, None);
    let _ = fs::remove_dir_all(&directory);
    result
}

pub(super) fn compile_example(
    root: &Path,
    example: &Path,
    imports: &BTreeMap<String, Vec<String>>,
    features: &BTreeMap<String, Vec<String>>,
    packages: &BTreeMap<String, &CargoPackage>,
) -> ConsumerResult {
    let Some(directory) = create_consumer_dir() else {
        return ConsumerResult {
            success: false,
            message: "could not create isolated example consumer directory".into(),
        };
    };
    let result = compile_in_directory(root, &directory, imports, features, packages, Some(example));
    let _ = fs::remove_dir_all(&directory);
    result
}

fn compile_in_directory(
    root: &Path,
    directory: &Path,
    imports: &BTreeMap<String, Vec<String>>,
    features: &BTreeMap<String, Vec<String>>,
    packages: &BTreeMap<String, &CargoPackage>,
    example: Option<&Path>,
) -> ConsumerResult {
    let mut manifest = String::from(
        "[package]\nname = \"axvora_capability_consumer\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n\n[dependencies]\n",
    );
    let mut source = String::new();
    for (crate_name, package) in packages {
        let package_path = package.manifest_path.parent().unwrap_or(Path::new("."));
        let package_path = toml_string(package_path);
        let requested = features.get(crate_name).cloned().unwrap_or_default();
        manifest.push_str(&format!(
            "{crate_name} = {{ package = {crate_name:?}, path = {package_path:?}, default-features = false, features = {requested:?} }}\n"
        ));
        for import in imports.get(crate_name).into_iter().flatten() {
            if !valid_rust_path(import) {
                return ConsumerResult {
                    success: false,
                    message: format!("invalid Rust public import path '{import}'"),
                };
            }
            let rust_name = crate_name.replace('-', "_");
            source.push_str(&format!("use {rust_name}::{import};\n"));
        }
    }
    for crate_name in imports.keys() {
        if !packages.contains_key(crate_name) {
            return ConsumerResult {
                success: false,
                message: format!("public imports name undeclared crate '{crate_name}'"),
            };
        }
    }
    for crate_name in features.keys() {
        if !packages.contains_key(crate_name) {
            return ConsumerResult {
                success: false,
                message: format!("feature requirements name undeclared crate '{crate_name}'"),
            };
        }
    }
    if let Some(example) = example {
        let Some(example_path) = contained_example_path(root, example) else {
            return ConsumerResult {
                success: false,
                message: format!(
                    "Rust example '{}' is outside the canonical repository root or resolves through an invalid path",
                    example.display()
                ),
            };
        };
        let Ok(contents) = fs::read_to_string(&example_path) else {
            return ConsumerResult {
                success: false,
                message: format!("cannot read Rust example '{}'", example.display()),
            };
        };
        source.push_str(&contents);
    } else {
        source.push_str("fn main() {}\n");
    }
    // Import-only consumers exist to prove resolvability, not usage.
    source.insert_str(0, "#![allow(unused_imports)]\n");
    let source_dir = directory.join("src");
    if fs::create_dir_all(&source_dir).is_err()
        || fs::write(source_dir.join("main.rs"), source).is_err()
        || fs::write(directory.join("Cargo.toml"), manifest).is_err()
    {
        return ConsumerResult {
            success: false,
            message: "could not write isolated consumer project".into(),
        };
    }
    // Pin the consumer to the workspace lockfile: a fresh resolution can
    // select dependency versions absent from an offline cache (CI), which
    // would fail the check for reasons unrelated to the public imports.
    let workspace_lock = root.join("Cargo.lock");
    if workspace_lock.is_file() {
        let _ = fs::copy(&workspace_lock, directory.join("Cargo.lock"));
    }
    let target_dir = root.join("target/harness-capability-consumers");
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .arg("check")
        .arg("--offline")
        .arg("--quiet")
        .arg("--manifest-path")
        .arg(directory.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", target_dir)
        .output();
    match output {
        Ok(output) if output.status.success() => ConsumerResult {
            success: true,
            message: "isolated consumer compiled with local Cargo package paths".into(),
        },
        Ok(output) => ConsumerResult {
            success: false,
            message: format!(
                "isolated consumer compilation failed: {}",
                bounded_text(&String::from_utf8_lossy(&output.stderr), 4_000)
            ),
        },
        Err(error) => ConsumerResult {
            success: false,
            message: format!("could not execute Cargo consumer check: {error}"),
        },
    }
}

fn contained_example_path(root: &Path, example: &Path) -> Option<PathBuf> {
    let canonical_root = root.canonicalize().ok()?;
    let candidate = if example.is_absolute() {
        example.to_path_buf()
    } else {
        canonical_root.join(example)
    };
    let canonical_example = candidate.canonicalize().ok()?;
    (canonical_example.starts_with(canonical_root) && canonical_example.is_file())
        .then_some(canonical_example)
}

fn valid_rust_path(value: &str) -> bool {
    !value.is_empty()
        && value.split("::").all(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
                && chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
        })
}

fn create_consumer_dir() -> Option<PathBuf> {
    let base = std::env::temp_dir();
    for _ in 0..8 {
        let sequence = NEXT_CONSUMER.fetch_add(1, Ordering::Relaxed);
        let directory = base.join(format!(
            "axvora-capability-{}-{sequence}",
            std::process::id()
        ));
        match fs::create_dir(&directory) {
            Ok(()) => return Some(directory),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

fn toml_string(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

fn bounded_text(value: &str, max_chars: usize) -> String {
    let mut output: String = value.chars().take(max_chars).collect();
    if value.chars().count() > max_chars {
        output.push('…');
    }
    output
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use std::{collections::BTreeMap, fs, path::PathBuf};

    use super::{compile_example, compile_imports};
    use crate::capability::cargo::CargoPackage;
    use crate::capability::cargo::CargoWorkspace;

    #[test]
    fn consumer_compilation_accepts_public_and_rejects_private_or_missing_contracts() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let workspace = CargoWorkspace::load(&root).expect("Harness Cargo metadata");
        let package = workspace.get("axvora-harness").expect("Harness package");
        let packages = BTreeMap::from([("axvora-harness".to_owned(), package)]);
        let features = BTreeMap::new();
        let public = BTreeMap::from([(
            "axvora-harness".to_owned(),
            vec!["capability::Version".to_owned()],
        )]);
        let public_result = compile_imports(&root, &public, &features, &packages);
        assert!(public_result.success, "{}", public_result.message);

        let private = BTreeMap::from([(
            "axvora-harness".to_owned(),
            vec!["capability::verify::verify".to_owned()],
        )]);
        assert!(!compile_imports(&root, &private, &features, &packages).success);

        let missing_feature = BTreeMap::from([(
            "axvora-harness".to_owned(),
            vec!["not-a-real-feature".to_owned()],
        )]);
        assert!(!compile_imports(&root, &public, &missing_feature, &packages).success);

        let example = root.join("target/consumer-example-fixture.rs");
        std::fs::write(
            &example,
            "fn main() { assert!(axvora_harness::capability::Version::parse(\"1.0.0\").is_some()); }\n",
        )
        .expect("write isolated example fixture");
        assert!(compile_example(&root, &example, &BTreeMap::new(), &features, &packages).success);
        let _ = std::fs::remove_file(example);
    }

    #[test]
    fn consumer_rejects_incompatible_transitive_dependency_versions() {
        let root = test_root("incompatible");
        write_package(&root, "leaf", "fixture-leaf", "0.2.0", "pub struct Leaf;\n");
        write_package(
            &root,
            "bridge",
            "fixture-bridge",
            "0.1.0",
            "pub struct Bridge;\n",
        );
        fs::write(
            root.join("bridge/Cargo.toml"),
            "[package]\nname = \"fixture-bridge\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\nfixture-leaf = { path = \"../leaf\", version = \"=0.1.0\" }\n",
        )
        .expect("configure incompatible bridge dependency");
        let bridge = package(&root, "bridge", "fixture-bridge", "0.1.0");
        let leaf = package(&root, "leaf", "fixture-leaf", "0.2.0");
        let packages = BTreeMap::from([
            ("fixture-bridge".to_owned(), &bridge),
            ("fixture-leaf".to_owned(), &leaf),
        ]);
        let imports = BTreeMap::from([("fixture-bridge".to_owned(), vec!["Bridge".to_owned()])]);
        assert!(!compile_imports(&root, &imports, &BTreeMap::new(), &packages).success);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn example_compilation_rejects_paths_outside_repository_and_symlinks() {
        let root = test_root("example-paths");
        fs::create_dir_all(root.join("examples")).expect("create examples directory");
        fs::write(root.join("examples/valid.rs"), "fn main() {}\n").expect("write example");
        let outside = root.with_extension("outside.rs");
        fs::write(&outside, "fn main() {}\n").expect("write outside example");
        write_package(
            &root,
            "crate",
            "fixture-paths",
            "0.1.0",
            "pub struct Fixture;\n",
        );
        let package = package(&root, "crate", "fixture-paths", "0.1.0");
        let packages = BTreeMap::from([("fixture-paths".to_owned(), &package)]);
        assert!(
            compile_example(
                &root,
                std::path::Path::new("examples/valid.rs"),
                &BTreeMap::new(),
                &BTreeMap::new(),
                &packages,
            )
            .success
        );
        assert!(
            !compile_example(
                &root,
                &outside,
                &BTreeMap::new(),
                &BTreeMap::new(),
                &packages,
            )
            .success
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("examples/linked.rs"))
                .expect("create escaping symlink");
            assert!(
                !compile_example(
                    &root,
                    std::path::Path::new("examples/linked.rs"),
                    &BTreeMap::new(),
                    &BTreeMap::new(),
                    &packages,
                )
                .success
            );
        }
        let _ = fs::remove_dir_all(root);
        let _ = fs::remove_file(outside);
    }

    fn test_root(name: &str) -> PathBuf {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "axvora-consumer-{name}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&root).expect("create consumer dependency fixture");
        root
    }

    fn write_package(
        root: &std::path::Path,
        relative: &str,
        name: &str,
        version: &str,
        source: &str,
    ) {
        let directory = root.join(relative);
        fs::create_dir_all(directory.join("src")).expect("create fixture crate");
        fs::write(
            directory.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2024\"\n"),
        )
        .expect("write fixture manifest");
        fs::write(directory.join("src/lib.rs"), source).expect("write fixture source");
    }

    fn package(root: &std::path::Path, relative: &str, name: &str, version: &str) -> CargoPackage {
        CargoPackage {
            name: name.into(),
            version: version.into(),
            manifest_path: root.join(relative).join("Cargo.toml"),
            features: BTreeMap::new(),
            source_paths: vec![root.join(relative).join("src/lib.rs")],
        }
    }
}
