use std::collections::BTreeMap;

use lemonfiber_ports::service::{Beat, Monitor, MonitorKind, MonitorState, Provision};
use lemonfiber_ports::Instant;
use serde_json::json;

use super::{monitors, readings, Read};
use crate::gatus::kept::Held;

/// 2026-12-13T21:00:00Z.
const NINE: Instant = Instant::from_seconds(1_797_195_600);

fn statuses() -> serde_json::Value {
    json!([
        {
            "name": "Gatus", "key": "_gatus",
            "results": [
                { "success": true, "timestamp": "2026-12-13T21:00:00.123456Z" },
                { "success": true, "timestamp": "2026-12-13T21:01:00Z" }
            ]
        },
        {
            "name": "lemonfiber:service:sonarr", "group": "lemonfiber",
            "key": "lemonfiber_lemonfiber:service:sonarr",
            "results": [
                { "success": true, "timestamp": "2026-12-13T21:00:00Z" },
                { "success": false, "timestamp": "2026-12-13T21:01:00Z" }
            ]
        },
        { "key": "no-readings" },
        { "name": "keyless" }
    ])
}

fn provision(tag: &str, kind: MonitorKind, retries: u32) -> Held {
    Held {
        provision: Provision {
            tag: tag.to_owned(),
            kind,
            target: "sonarr:8989".to_owned(),
            every_s: 60,
            grace_s: Some(30),
            retries,
            accepted: None,
        },
        token: Some("t".to_owned()),
    }
}

#[test]
fn each_monitor_s_readings_are_read_by_its_key_oldest_first() {
    let read = readings(&statuses());
    assert_eq!(
        read.get("_gatus"),
        Some(&Read {
            readings: vec![(NINE, true), (NINE.later(60), true)],
        })
    );
    assert_eq!(read.get("no-readings"), Some(&Read::default()));
    assert_eq!(read.len(), 3);
    assert!(readings(&json!({"not": "a list"})).is_empty());
}

fn operators() -> [serde_json::Value; 1] {
    [json!({
        "endpoints": [
            { "name": "Gatus", "url": "http://127.0.0.1:8080/health", "conditions": ["[STATUS] == 200"] },
            { "name": "word", "group": "web", "url": "https://example.org", "conditions": ["[BODY] == pat(*ok*)"] },
            { "name": "host", "url": "icmp://1.1.1.1", "enabled": false },
            { "name": "name", "url": "127.0.0.11", "dns": { "query-name": "example.org" } },
            { "name": "port", "url": "tcp://10.0.0.1:22" },
            { "name": "bare", "url": "10.0.0.1" },
            { "url": "http://nameless" }
        ],
        "external-endpoints": [
            { "name": "nightly", "heartbeat": { "interval": "2h" } },
            { "name": "unbeaten" }
        ]
    })]
}

#[test]
fn the_operator_s_monitors_are_read_from_their_files_by_how_each_checks() {
    let read = monitors(
        &operators(),
        &BTreeMap::new(),
        &readings(&statuses()),
        NINE.later(600),
    );
    let shown: Vec<(&str, &str, MonitorKind, &str, bool, MonitorState)> = read
        .iter()
        .map(|monitor| {
            (
                monitor.id.as_str(),
                monitor.name.as_str(),
                monitor.kind,
                monitor.target.as_str(),
                monitor.active,
                monitor.state,
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            (
                "_gatus",
                "Gatus",
                MonitorKind::Http,
                "http://127.0.0.1:8080/health",
                true,
                MonitorState::Up
            ),
            (
                "web_word",
                "word",
                MonitorKind::Keyword,
                "https://example.org",
                true,
                MonitorState::Pending
            ),
            (
                "_host",
                "host",
                MonitorKind::Ping,
                "1.1.1.1",
                false,
                MonitorState::Paused
            ),
            (
                "_name",
                "name",
                MonitorKind::Dns,
                "example.org",
                true,
                MonitorState::Pending
            ),
            (
                "_port",
                "port",
                MonitorKind::Port,
                "10.0.0.1:22",
                true,
                MonitorState::Pending
            ),
            (
                "_bare",
                "bare",
                MonitorKind::Port,
                "10.0.0.1",
                true,
                MonitorState::Pending
            ),
            (
                "_nightly",
                "nightly",
                MonitorKind::Heartbeat,
                "nightly",
                true,
                MonitorState::Pending
            ),
            (
                "_unbeaten",
                "unbeaten",
                MonitorKind::Heartbeat,
                "unbeaten",
                true,
                MonitorState::Pending
            ),
        ]
    );
}

#[test]
fn an_operator_s_monitor_stands_since_its_latest_readings_agreed_and_a_heartbeat_says_its_interval()
{
    let read = monitors(
        &operators(),
        &BTreeMap::new(),
        &readings(&statuses()),
        NINE.later(600),
    );
    let gatus = read.first();
    assert_eq!(
        gatus.map(|monitor| (monitor.tag.clone(), monitor.since, monitor.last_reading)),
        Some((None, NINE, Some(NINE.later(60))))
    );
    assert_eq!(
        read.get(1).map(|monitor| monitor.since),
        Some(NINE.later(600))
    );
    assert_eq!(
        read.get(6).and_then(|monitor| monitor.heartbeat),
        Some(Beat {
            every_s: 7_200,
            grace_s: 0,
            last_check_in: None
        })
    );
    assert_eq!(
        read.get(7)
            .and_then(|monitor| monitor.heartbeat)
            .map(|beat| beat.every_s),
        Some(0)
    );
}

#[test]
fn lemonfiber_s_monitors_are_read_from_what_it_provisioned_down_only_after_their_retries() {
    let tag = "lemonfiber:service:sonarr";
    let read = readings(&statuses());
    let once = |retries: u32| {
        let mut provisioned = BTreeMap::new();
        provisioned.insert(tag.to_owned(), provision(tag, MonitorKind::Port, retries));
        monitors(&[], &provisioned, &read, NINE.later(600))
    };

    assert_eq!(
        once(1),
        [Monitor {
            id: "lemonfiber_lemonfiber:service:sonarr".to_owned(),
            tag: Some(tag.to_owned()),
            name: tag.to_owned(),
            kind: MonitorKind::Port,
            target: "sonarr:8989".to_owned(),
            active: true,
            heartbeat: None,
            state: MonitorState::Down,
            since: NINE.later(60),
            last_reading: Some(NINE.later(60)),
        }]
    );
    assert_eq!(
        once(2).first().map(|monitor| monitor.state),
        Some(MonitorState::Pending)
    );
    assert_eq!(
        once(0).first().map(|monitor| monitor.state),
        Some(MonitorState::Down)
    );
}

#[test]
fn a_heartbeat_provisioned_says_its_interval_grace_and_last_check_in() {
    let tag = "lemonfiber:job:backup";
    let mut provisioned = BTreeMap::new();
    provisioned.insert(tag.to_owned(), provision(tag, MonitorKind::Heartbeat, 1));
    let read = readings(&json!([{
        "key": "lemonfiber_lemonfiber:job:backup",
        "results": [
            { "success": true, "timestamp": "2026-12-13T21:00:00Z" },
            { "success": false, "timestamp": "2026-12-13T21:01:30Z" }
        ]
    }]));

    let beat = monitors(&[], &provisioned, &read, NINE.later(600));

    assert_eq!(
        beat.first().and_then(|monitor| monitor.heartbeat),
        Some(Beat {
            every_s: 60,
            grace_s: 30,
            last_check_in: Some(NINE)
        })
    );
    assert_eq!(
        beat.first().map(|monitor| monitor.state),
        Some(MonitorState::Down)
    );
    let never = monitors(&[], &provisioned, &BTreeMap::new(), NINE.later(600));
    assert_eq!(
        never
            .first()
            .map(|monitor| (monitor.state, monitor.since, monitor.last_reading)),
        Some((MonitorState::Pending, NINE.later(600), None))
    );
}

#[test]
fn a_moment_or_a_duration_gatus_never_writes_is_read_as_none() {
    let read = readings(&json!([{
        "key": "odd",
        "results": [
            { "success": true, "timestamp": "2026-13-01T00:00:00Z" },
            { "success": true, "timestamp": "2026-12-13 21:00:00" },
            { "success": true, "timestamp": "x-y-zT1:2:3" },
            { "success": true, "timestamp": "1960-01-01T00:00:00Z" },
            { "success": true }
        ]
    }]));
    assert_eq!(read.get("odd"), Some(&Read::default()));
    let files = [json!({ "external-endpoints": [
        { "name": "a", "heartbeat": { "interval": "5d" } },
        { "name": "b", "heartbeat": { "interval": "m" } },
        { "name": "c", "heartbeat": { "interval": "90" } },
        { "name": "d", "heartbeat": { "interval": "99999999999999999999h" } },
        { "name": "e", "heartbeat": { "interval": "30m" } }
    ]})];
    let every: Vec<u64> = monitors(&files, &BTreeMap::new(), &BTreeMap::new(), Instant::EPOCH)
        .iter()
        .filter_map(|monitor| monitor.heartbeat.map(|beat| beat.every_s))
        .collect();
    assert_eq!(every, [0, 0, 0, 0, 1_800]);
}
