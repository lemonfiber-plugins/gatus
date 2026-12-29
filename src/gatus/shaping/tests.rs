use std::collections::BTreeMap;

use lemonfiber_ports::service::{MonitorKind, Provision, Statuses};
use serde_json::{json, Value};

use super::{escaped, key, shaped, told, Mark};
use crate::gatus::kept::Held;

fn asked(kind: MonitorKind, target: &str) -> Provision {
    Provision {
        tag: "lemonfiber:service:sonarr".to_owned(),
        kind,
        target: target.to_owned(),
        every_s: 60,
        grace_s: None,
        retries: 2,
        accepted: None,
    }
}

fn mark() -> Mark {
    Mark {
        nonce: "0a1b".to_owned(),
        token: "2c3d".to_owned(),
    }
}

#[test]
fn a_key_is_the_group_and_the_name_as_gatus_writes_them() {
    assert_eq!(
        key("lemonfiber", "lemonfiber:job:Nightly Backup"),
        "lemonfiber_lemonfiber:job:nightly-backup"
    );
    assert_eq!(key("", "a/b_c.d,e#f+g&h"), "_a-b-c-d-e-f-g-h");
}

#[test]
fn an_address_reads_up_on_the_statuses_it_is_told_and_on_success_where_it_is_told_none() {
    let mut http = asked(MonitorKind::Http, "http://sonarr:8989/ping");
    assert_eq!(
        shaped(&http, None).ok(),
        Some(json!({
            "name": "lemonfiber:service:sonarr",
            "group": "lemonfiber",
            "url": "http://sonarr:8989/ping",
            "interval": "60s",
            "conditions": ["[STATUS] >= 200", "[STATUS] <= 299"],
            "client": { "timeout": "10s" },
        }))
    );
    http.accepted = Some(vec![Statuses { from: 401, to: 401 }]);
    assert_eq!(
        shaped(&http, None)
            .ok()
            .and_then(|told| told.get("conditions").cloned()),
        Some(json!(["[STATUS] == 401"]))
    );
    http.accepted = Some(vec![
        Statuses { from: 200, to: 201 },
        Statuses { from: 401, to: 401 },
    ]);
    assert_eq!(
        shaped(&http, None)
            .ok()
            .and_then(|told| told.get("conditions").cloned()),
        Some(json!(["[STATUS] == any(200, 201, 401)"]))
    );
}

#[test]
fn a_port_a_host_and_a_name_are_checked_as_gatus_checks_each() {
    let conditions = |provision: &Provision| {
        shaped(provision, None).ok().map(|told| {
            (
                told.get("url").cloned(),
                told.get("conditions").cloned(),
                told.get("dns").cloned(),
            )
        })
    };
    assert_eq!(
        conditions(&asked(MonitorKind::Port, "[::1]:9696")),
        Some((
            Some(json!("tcp://[::1]:9696")),
            Some(json!(["[CONNECTED] == true"])),
            None
        ))
    );
    assert_eq!(
        conditions(&asked(MonitorKind::Ping, "1.1.1.1")),
        Some((
            Some(json!("icmp://1.1.1.1")),
            Some(json!(["[CONNECTED] == true"])),
            None
        ))
    );
    assert_eq!(
        conditions(&asked(MonitorKind::Dns, "example.org")),
        Some((
            Some(json!("127.0.0.11")),
            Some(json!(["[DNS_RCODE] == NOERROR"])),
            Some(json!({ "query-name": "example.org", "query-type": "A" }))
        ))
    );
}

#[test]
fn a_heartbeat_is_an_external_endpoint_waiting_its_interval_and_grace_for_its_token() {
    let mut beat = asked(MonitorKind::Heartbeat, "backup");
    beat.grace_s = Some(30);
    assert_eq!(
        shaped(&beat, Some("t0k3n")).ok(),
        Some(json!({
            "name": "lemonfiber:service:sonarr",
            "group": "lemonfiber",
            "token": "t0k3n",
            "heartbeat": { "interval": "90s" },
        }))
    );
    assert_eq!(
        shaped(&beat, None).err(),
        Some("a heartbeat is told no token to take its check-ins with".to_owned())
    );
    beat.every_s = 5;
    beat.grace_s = None;
    assert_eq!(
        shaped(&beat, Some("t0k3n")).err(),
        Some(
            "Gatus waits at least 10 seconds between a heartbeat's check-ins, and 5 were asked for"
                .to_owned()
        )
    );
}

#[test]
fn a_container_a_word_or_a_port_check_naming_no_port_is_refused_with_why() {
    assert_eq!(
        shaped(&asked(MonitorKind::Docker, "sonarr"), None).err(),
        Some("Gatus checks addresses, hosts and names, never a container".to_owned())
    );
    assert_eq!(
        shaped(&asked(MonitorKind::Keyword, "http://sonarr"), None).err(),
        Some("a keyword monitor names a word to look for, and a provision names none".to_owned())
    );
    for target in ["sonarr", ":8989", "sonarr:port", "tcp://sonarr:8989"] {
        assert_eq!(
            shaped(&asked(MonitorKind::Port, target), None).err(),
            Some(format!("{target} names no host and port"))
        );
    }
}

#[test]
fn an_address_with_no_http_scheme_or_an_empty_host_or_name_is_refused_with_why() {
    for target in ["sonarr:8989", "http://", "", "ftp://sonarr"] {
        assert_eq!(
            shaped(&asked(MonitorKind::Http, target), None).err(),
            Some(format!("{target} is not an address Gatus checks over HTTP"))
        );
    }
    for kind in [MonitorKind::Ping, MonitorKind::Dns] {
        for target in ["", "icmp://1.1.1.1", "a b"] {
            assert_eq!(
                shaped(&asked(kind, target), None).err(),
                Some(format!("{target:?} is not a host or a name Gatus checks"))
            );
        }
    }
    assert!(shaped(&asked(MonitorKind::Http, "https://sonarr"), None).is_ok());
}

#[test]
fn the_file_holds_every_monitor_provisioned_and_no_dollar_gatus_would_expand() {
    let mut provisioned = BTreeMap::new();
    let mut http = asked(MonitorKind::Http, "http://sonarr:8989/$HOME");
    http.tag = "lemonfiber:service:sonarr".to_owned();
    let mut beat = asked(MonitorKind::Heartbeat, "backup");
    beat.tag = "lemonfiber:job:backup".to_owned();
    provisioned.insert(
        http.tag.clone(),
        Held {
            provision: http,
            token: None,
        },
    );
    provisioned.insert(
        beat.tag.clone(),
        Held {
            provision: beat,
            token: Some("t0k3n".to_owned()),
        },
    );

    let text = told(&provisioned, &mark()).unwrap_or_default();
    let file: Value = serde_json::from_slice(&text).unwrap_or_default();

    assert!(text.ends_with(b"}\n"));
    assert_eq!(
        file.get("endpoints")
            .and_then(|each| each.get(0))
            .and_then(|one| one.get("url")),
        Some(&json!("http://sonarr:8989/$$HOME"))
    );
    assert_eq!(
        file.get("external-endpoints")
            .and_then(|each| each.get(0))
            .and_then(|one| one.get("name")),
        Some(&json!("lemonfiber:job:backup"))
    );
    let bare = told(&BTreeMap::new(), &mark()).unwrap_or_default();
    assert_eq!(
        serde_json::from_slice::<Value>(&bare).ok(),
        Some(json!({ "external-endpoints": [
            { "name": "lemonfiber:read:0a1b", "group": "lemonfiber", "token": "2c3d" }
        ]}))
    );
    assert_eq!(Mark::of(&text), Some(mark()));
    assert_eq!(Mark::of(&bare), Some(mark()));
    for unmarked in [
        &b"{}"[..],
        b"not json",
        br#"{"external-endpoints":[{"name":"x"}]}"#,
    ] {
        assert_eq!(Mark::of(unmarked), None);
    }
    assert_eq!(mark().key(), "lemonfiber_lemonfiber:read:0a1b");
    let mut refused = BTreeMap::new();
    refused.insert(
        "lemonfiber:job:x".to_owned(),
        Held {
            provision: asked(MonitorKind::Docker, "x"),
            token: None,
        },
    );
    assert!(told(&refused, &mark()).is_err());
}

#[test]
fn only_text_is_escaped_and_everything_else_kept_as_it_was() {
    assert_eq!(
        escaped(json!({ "a$": "$x", "n": 1, "each": [true, null, "$$"] })),
        json!({ "a$": "$$x", "n": 1, "each": [true, null, "$$$$"] })
    );
}
