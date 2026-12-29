use std::sync::Arc;

use lemonfiber_adapter_kit::shared::Unshared;
use lemonfiber_fixtures::http::{Answer, Fake};
use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{
    Failure, MonitorKind, Monitoring as _, Provision, Provisioned, Settling, ToldMonitor,
};
use serde_json::Value;

use super::super::shaping::Mark;
use super::super::testing::Directory;
use super::super::tests::{asked, detail, told};
use super::super::{Gatus, OWN};
use super::marked_ahead;

const SONARR: &str = "lemonfiber:service:sonarr";

const RADARR: &str = "lemonfiber:service:radarr";

const BACKUP: &str = "lemonfiber:job:backup";

/// The mark of the file Gatus was told last.
fn mark(directory: &Directory) -> Option<Mark> {
    Mark::of(&std::fs::read(directory.shared().join(OWN)).ok()?)
}

/// Where the mark of the file Gatus was told last is asked for.
fn marked_at(directory: &Directory) -> Option<String> {
    mark(directory).map(|mark| {
        format!(
            "http://gatus:8080/api/v1/endpoints/lemonfiber_lemonfiber:read:{}/external?success=false",
            mark.nonce
        )
    })
}

fn ports(tags: &[&str]) -> Vec<Provision> {
    tags.iter()
        .map(|tag| asked(tag, MonitorKind::Port))
        .collect()
}

fn held(tag: &str) -> (String, Settling) {
    let provisioned = Provisioned {
        id: format!("lemonfiber_{tag}"),
        instead: None,
    };
    (tag.to_owned(), Settling::Held(provisioned))
}

fn unread(tag: &str, why: &str) -> (String, Settling) {
    let why = why.to_owned();
    (tag.to_owned(), Settling::Unread { why })
}

fn refused(tag: &str, why: &str) -> (String, Settling) {
    let why = why.to_owned();
    (tag.to_owned(), Settling::Refused { why })
}

async fn at_once(
    gatus: &Gatus,
    provisions: &[Provision],
    retire: &[&str],
) -> Vec<(String, Settling)> {
    let retire: Vec<String> = retire.iter().map(|tag| (*tag).to_owned()).collect();
    gatus
        .provision_all(provisions, &retire)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|ToldMonitor { tag, came_to }| (tag, came_to))
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_provision_answers_once_gatus_has_read_the_file_asked_by_its_mark_with_no_token() {
    let directory = Directory::new("read");
    let fake = Fake::in_turn(vec![
        Answer::reply(404, ""),
        Answer::unreached("connection refused"),
        Answer::reply(404, ""),
        Answer::reply(401, ""),
    ]);
    let gatus = directory.gatus(Arc::clone(&fake) as _);

    assert!(gatus
        .provision(&asked(BACKUP, MonitorKind::Heartbeat))
        .await
        .is_ok());

    let asks = fake.requests();
    assert_eq!(asks.len(), 4);
    assert!(asks.iter().all(|asked| asked.method == Method::Post
        && Some(&asked.url) == marked_at(&directory).as_ref()
        && asked.headers.contains(&(
            "Authorization".to_owned(),
            "Bearer lemonfiber-asks-whether-it-is-read".to_owned()
        ))));
    let token = mark(&directory).map(|mark| mark.token);
    assert!(token.is_some_and(|token| token.len() == 32));
}

#[tokio::test(start_paused = true)]
async fn a_provision_gatus_never_reads_is_refused_after_its_time_and_kept() {
    let directory = Directory::new("unread");
    let fake = Fake::always(Answer::reply(404, ""));
    let gatus = directory.gatus(Arc::clone(&fake) as _);

    assert_eq!(
        detail(gatus.provision(&asked(SONARR, MonitorKind::Port)).await),
        "Gatus did not read its monitors within 43 seconds"
    );
    assert_eq!(fake.requests().len(), 44);
    assert!(told(&directory).pointer("/endpoints/0").is_some());
    assert!(matches!(
        directory
            .gatus(Fake::silent())
            .provision(&asked(SONARR, MonitorKind::Port))
            .await,
        Err(Failure::Unavailable { .. })
    ));
}

#[tokio::test(start_paused = true)]
async fn every_monitor_is_written_once_and_waited_for_once() {
    let directory = Directory::new("at-once");
    let fake = Fake::in_turn(vec![
        Answer::reply(401, ""),
        Answer::reply(404, ""),
        Answer::reply(401, ""),
        Answer::reply(401, ""),
    ]);
    let gatus = directory.gatus(Arc::clone(&fake) as _);
    let first = ports(&[RADARR]);
    assert_eq!(at_once(&gatus, &first, &[]).await, [held(RADARR)]);
    let before = mark(&directory);

    let mut both = ports(&[SONARR]);
    both.push(asked(BACKUP, MonitorKind::Heartbeat));
    let came = at_once(&gatus, &both, &[RADARR, "lemonfiber:job:never"]).await;

    assert_eq!(
        came,
        [
            held(BACKUP),
            ("lemonfiber:job:never".to_owned(), Settling::Gone),
            (RADARR.to_owned(), Settling::Gone),
            held(SONARR),
        ]
    );
    assert_eq!(fake.requests().len(), 3);
    let after = mark(&directory);
    assert!(after.is_some() && after != before);
    let file = told(&directory);
    assert_eq!(
        file.pointer("/endpoints/0/name").and_then(Value::as_str),
        Some(SONARR)
    );
    assert_eq!(file.pointer("/endpoints/1"), None);

    assert_eq!(
        at_once(&gatus, &both, &[]).await,
        [held(BACKUP), held(SONARR)]
    );
    assert_eq!(mark(&directory), after);
    assert_eq!(fake.requests().len(), 4);
}

#[tokio::test(start_paused = true)]
async fn a_file_that_carries_no_mark_is_written_again_and_waited_for() {
    let directory = Directory::new("unmarked-file");
    let gatus = directory.gatus(Fake::always(Answer::reply(401, "")));
    assert_eq!(
        at_once(&gatus, &ports(&[SONARR]), &[]).await,
        [held(SONARR)]
    );
    assert!(std::fs::write(directory.shared().join(OWN), "endpoints: []\n").is_ok());

    assert_eq!(
        at_once(&gatus, &ports(&[SONARR]), &[]).await,
        [held(SONARR)]
    );

    assert!(mark(&directory).is_some());
    assert_eq!(
        told(&directory)
            .pointer("/endpoints/0/name")
            .and_then(Value::as_str),
        Some(SONARR)
    );
}

#[tokio::test(start_paused = true)]
async fn a_monitor_changed_is_held_only_once_gatus_has_read_the_file_changing_it() {
    let directory = Directory::new("changed");
    let read = directory.gatus(Fake::always(Answer::reply(401, "")));
    assert_eq!(at_once(&read, &ports(&[SONARR]), &[]).await, [held(SONARR)]);
    let mut moved = ports(&[SONARR]);
    for provision in &mut moved {
        provision.target = "sonarr:9999".to_owned();
    }

    let why = "Gatus did not read its monitors within 43 seconds";
    let slow = directory.gatus(Fake::always(Answer::reply(404, "")));
    assert_eq!(at_once(&slow, &moved, &[]).await, [unread(SONARR, why)]);
    let written = mark(&directory);
    let silent = directory.gatus(Fake::silent());
    assert_eq!(
        at_once(&silent, &moved, &[RADARR]).await,
        [
            unread(RADARR, "Gatus did not answer"),
            unread(SONARR, "Gatus did not answer")
        ]
    );
    assert_eq!(at_once(&read, &moved, &[]).await, [held(SONARR)]);
    assert_eq!(mark(&directory), written);
}

#[tokio::test(start_paused = true)]
async fn one_refused_is_answered_with_why_and_keeps_gatus_from_no_other() {
    let directory = Directory::new("partly");
    assert!(std::fs::write(
        directory.shared().join("config.yaml"),
        "endpoints:\n  - name: lemonfiber:service:radarr\n    group: lemonfiber\n",
    )
    .is_ok());
    let mut asking = ports(&[SONARR, RADARR, "sonarr"]);
    asking.push(asked(BACKUP, MonitorKind::Docker));
    let answers = [
        refused(BACKUP, "Gatus checks addresses, hosts and names, never a container"),
        refused(
            RADARR,
            "the operator's configuration already holds a monitor named lemonfiber:service:radarr in the group lemonfiber",
        ),
        refused("router", "router is not a tag of lemonfiber's"),
        refused("sonarr", "sonarr is not a tag of lemonfiber's"),
    ];
    let mut sorted = answers.to_vec();
    sorted.push(held(SONARR));
    sorted.sort_by(|one, other| one.0.cmp(&other.0));

    let gatus = directory.gatus(Fake::always(Answer::reply(401, "")));
    assert_eq!(at_once(&gatus, &asking, &["router"]).await, sorted);

    let silent = directory.gatus(Fake::silent());
    let came = at_once(&silent, &asking, &["router"]).await;
    assert!(answers.iter().all(|refused| came.contains(refused)));
    assert!(came.contains(&unread(SONARR, "Gatus did not answer")));
}

#[tokio::test]
async fn a_tag_named_twice_is_disallowed_and_nothing_is_written() {
    let directory = Directory::new("twice");
    let gatus = directory.gatus(Fake::silent());

    for (provisions, retire) in [
        (ports(&[SONARR, SONARR]), Vec::new()),
        (ports(&[SONARR]), vec![SONARR.to_owned()]),
        (Vec::new(), vec![SONARR.to_owned(), SONARR.to_owned()]),
    ] {
        assert!(matches!(
            gatus.provision_all(&provisions, &retire).await,
            Err(Failure::Disallowed { detail, .. })
                if detail == "lemonfiber:service:sonarr is named twice"
        ));
    }
    assert!(!directory.shared().join(OWN).exists());
}

#[tokio::test]
async fn callers_at_once_lose_none_of_each_others_monitors() {
    let directory = Directory::new("together");
    let gatus = directory.gatus(Fake::always(Answer::reply(401, "")));
    let (sonarr, radarr) = (
        asked(SONARR, MonitorKind::Port),
        asked(RADARR, MonitorKind::Port),
    );
    let beat = [asked(BACKUP, MonitorKind::Heartbeat)];

    let (one, other, all) = tokio::join!(
        gatus.provision(&sonarr),
        gatus.provision(&radarr),
        gatus.provision_all(&beat, &[]),
    );

    assert!(one.is_ok() && other.is_ok() && all.is_ok());
    let file = told(&directory);
    let named = |list: &str| {
        file.get(list)
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or_default()
    };
    assert_eq!((named("endpoints"), named("external-endpoints")), (2, 1));
}

#[tokio::test]
async fn the_file_of_its_monitors_is_marked_written_past_the_second_gatus_may_have_read_it_in() {
    let directory = Directory::new("marked");
    let gatus = directory.gatus(Fake::always(Answer::reply(401, "")));
    let second_before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    assert!(gatus
        .provision(&asked(SONARR, MonitorKind::Port))
        .await
        .is_ok());

    let written = std::fs::metadata(directory.shared().join(OWN)).and_then(|file| file.modified());
    let past_the_next =
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(second_before.saturating_add(2));
    assert!(
        written.as_ref().is_ok_and(|at| *at >= past_the_next),
        "{written:?}"
    );
}

#[test]
fn a_file_that_cannot_be_marked_says_which() {
    let directory = Directory::new("unmarked");

    assert!(matches!(
        marked_ahead(&directory.shared(), "gone.yaml"),
        Err(Unshared::Failed(name, _)) if name == "gone.yaml"
    ));
    assert!(matches!(
        marked_ahead(&directory.shared().join("nowhere"), OWN),
        Err(Unshared::Failed(name, _)) if name == OWN
    ));
}
