//! What the manifest declares of Gatus's metrics, held to the configuration it starts with.

use toml::{Table, Value};

fn read(path: &str) -> String {
    std::fs::read_to_string(format!("{}/{path}", env!("CARGO_MANIFEST_DIR"))).unwrap_or_default()
}

#[test]
fn gatus_starts_answering_the_metrics_its_manifest_declares_on_the_port_it_listens_on() {
    let manifest: Table = read("plugin.toml").parse().unwrap_or_default();
    let gatus = manifest
        .get("service")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|service| service.get("id").and_then(Value::as_str) == Some("gatus"));
    let declared = |field: &str| gatus?.get("metrics")?.get(field).cloned();

    assert_eq!(declared("path"), Some(Value::from("/metrics")));
    assert!(declared("port").is_some());
    assert_eq!(
        declared("port"),
        gatus.and_then(|gatus| gatus.get("listens")).cloned()
    );
    assert!(read("config/gatus/config.yaml")
        .lines()
        .any(|line| line == "metrics: true"));
}
