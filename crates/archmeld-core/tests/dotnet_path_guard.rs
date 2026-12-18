// Copyright 2026 ARCHMELD contributors
// SPDX-License-Identifier: Apache-2.0

//! Regression guards for the .NET test toolchain.
//!
//! Pointing the .NET CLI home at a temporary directory makes the SDK append
//! `<home>/.dotnet/tools` to the *user's persistent PATH* on first run. The
//! temporary directory is removed, the PATH entry is not, and a full test matrix
//! leaks hundreds of dead entries until new shells can no longer start. Every
//! test must obtain that home from `support::dotnet_cli_env`, which sets
//! `DOTNET_ADD_GLOBAL_TOOLS_TO_PATH=false` alongside it.

use std::fs;
use std::path::Path;

mod support;

#[test]
fn dotnet_cli_home_is_only_constructed_by_the_guarded_helper() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates directory");
    let allowed = crates
        .join("archmeld-core")
        .join("tests")
        .join("support")
        .join("mod.rs");
    let needle = ["DOTNET_CLI", "HOME"].join("_");
    let mut offenders = Vec::new();
    for entry in fs::read_dir(crates).expect("read crates directory") {
        let tests = entry.expect("crate entry").path().join("tests");
        if tests.is_dir() {
            scan(&tests, &allowed, &needle, &mut offenders);
        }
    }
    offenders.sort();
    assert!(
        offenders.is_empty(),
        "raw {needle} outside support::dotnet_cli_env leaks a persistent PATH entry; \
         use support::dotnet_cli_env(home) instead: {offenders:?}"
    );
}

fn scan(directory: &Path, allowed: &Path, needle: &str, offenders: &mut Vec<String>) {
    for entry in fs::read_dir(directory).expect("read tests directory") {
        let path = entry.expect("test entry").path();
        if path.is_dir() {
            scan(&path, allowed, needle, offenders);
            continue;
        }
        if path.extension().and_then(|value| value.to_str()) != Some("rs") || path == allowed {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap_or_default();
        if text.contains(needle) {
            offenders.push(path.display().to_string());
        }
    }
}

#[test]
fn dotnet_cli_env_always_carries_the_path_guard() {
    let home = Path::new("<path>");
    let home_key = ["DOTNET_CLI", "HOME"].join("_");
    let env = support::dotnet_cli_env(home);
    let home_entry = env
        .iter()
        .find(|(key, _)| key == &home_key)
        .expect("dotnet CLI home entry is present");
    assert_eq!(home_entry.1, home.to_string_lossy());
    let guarded = support::with_dotnet_path_guard(&env);
    let guards: Vec<&String> = guarded
        .iter()
        .filter(|(key, _)| key == "DOTNET_ADD_GLOBAL_TOOLS_TO_PATH")
        .map(|(_, value)| value)
        .collect();
    assert_eq!(guards, vec!["false"]);
}
