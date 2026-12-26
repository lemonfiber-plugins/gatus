//! Every conformance recording, held to the one judge the core reads recordings with, the
//! contracts the adapter says it speaks, and the image and version the manifest names.

use std::path::PathBuf;

use lemonfiber_plugin::conformance::{unpassed, unsaid};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn manifest() -> toml::Table {
    std::fs::read_to_string(root().join("plugin.toml"))
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or_default()
}

fn services() -> Vec<toml::Table> {
    manifest()
        .get("service")
        .and_then(toml::Value::as_array)
        .map(|services| {
            services
                .iter()
                .filter_map(|one| one.as_table().cloned())
                .collect()
        })
        .unwrap_or_default()
}

fn text(table: &toml::Table, field: &str) -> String {
    table
        .get(field)
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn adapter() -> toml::Table {
    services()
        .into_iter()
        .find(|one| one.contains_key("speaks"))
        .unwrap_or_default()
}

#[test]
fn every_case_the_manifest_declares_passes_the_judge_the_core_reads_recordings_with() {
    assert_eq!(unpassed(&root()), Vec::<String>::new());
}

#[test]
fn the_adapter_says_it_speaks_each_contract_exactly_as_the_manifest_names_it() {
    assert_eq!(
        unsaid(
            &root(),
            "gatus-adapter",
            &gatus_adapter::adapter::about().speaks
        ),
        Vec::<String>::new()
    );
}

#[test]
fn the_manifest_names_the_image_and_version_this_crate_publishes() {
    let adapter = adapter();
    let published = format!(
        "ghcr.io/{}",
        env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://github.com/")
    );
    assert!(adapter.is_empty() || text(&adapter, "image") == published);
    let version = manifest()
        .get("plugin")
        .and_then(toml::Value::as_table)
        .map(|plugin| text(plugin, "version"))
        .unwrap_or_default();
    assert_eq!(version, env!("CARGO_PKG_VERSION"));
}
