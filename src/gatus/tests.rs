use std::sync::Arc;

use lemonfiber_adapter_kit::shared::Unshared;
use lemonfiber_fixtures::http::{Answer, Fake};
use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{
    Failure, MonitorKind, MonitorState, Monitoring as _, Provision, Provisioned, Reach,
};
use serde_json::{json, Value};

use super::testing::{Directory, AT};
use super::{marked_ahead, Gatus, OWN};

fn asked(tag: &str, kind: MonitorKind) -> Provision {
    Provision {
        tag: tag.to_owned(),
        kind,
        target: "sonarr:8989".to_owned(),
        every_s: 60,
        grace_s: Some(60),
        retries: 1,
        accepted: None,
    }
}

/// What Gatus was told, in the file that is lemonfiber's.
fn told(directory: &Directory) -> Value {
    std::fs::read(directory.shared().join(OWN))
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default()
}

/// Gatus answering every ask, so each monitor it is told reads as read at once.
fn read() -> Arc<Fake> {
    Fake::always(Answer::reply(200, ""))
}

fn detail(failure: Result<impl std::fmt::Debug, Failure>) -> String {
    match failure {
        Err(Failure::Refused { detail, .. } | Failure::Disallowed { detail, .. }) => detail,
        other => format!("{other:?}"),
    }
}

#[tokio::test]
async fn gatus_is_reachable_while_it_says_it_is_up_and_says_why_not_otherwise() {
    let directory = Directory::new("reach");
    let reach = |answer: Answer| {
        let gatus = directory.gatus(Fake::always(answer));
        async move { gatus.reachable().await.ok() }
    };
    assert_eq!(
        reach(Answer::reply(200, r#"{"status":"UP"}"#)).await,
        Some(Reach {
            reachable: true,
            why: None
        })
    );
    for (answer, why) in [
        (
            Answer::reply(503, r#"{"status":"DOWN"}"#),
            "Gatus says it is DOWN",
        ),
        (
            Answer::reply(200, "<html>"),
            "Gatus answered 200 with no state",
        ),
        (Answer::unreached("refused"), "Gatus did not answer"),
    ] {
        assert_eq!(
            reach(answer).await,
            Some(Reach {
                reachable: false,
                why: Some(why.to_owned())
            })
        );
    }
    let up = Fake::always(Answer::reply(200, r#"{"status":"UP"}"#));
    assert!(directory.gatus(Arc::clone(&up) as _).answers().await);
    assert!(up
        .requests()
        .iter()
        .all(|asked| asked.url == format!("{AT}/health")));
}

#[tokio::test]
async fn a_provision_is_told_gatus_and_kept_and_a_tag_provisioned_twice_held_once() {
    let directory = Directory::new("provision");
    let gatus = directory.gatus(read());
    let port = asked("lemonfiber:service:sonarr", MonitorKind::Port);

    assert_eq!(
        gatus.provision(&port).await.ok(),
        Some(Provisioned {
            id: "lemonfiber_lemonfiber:service:sonarr".to_owned(),
            instead: None,
        })
    );
    let mut moved = port.clone();
    moved.target = "sonarr:9999".to_owned();
    assert!(gatus.provision(&moved).await.is_ok());

    assert_eq!(
        told(&directory),
        json!({ "endpoints": [{
            "name": "lemonfiber:service:sonarr",
            "group": "lemonfiber",
            "url": "tcp://sonarr:9999",
            "interval": "60s",
            "conditions": ["[CONNECTED] == true"],
            "client": { "timeout": "10s" },
        }]})
    );
}

#[tokio::test]
async fn a_heartbeat_keeps_its_token_when_provisioned_again_and_a_job_checks_in_with_it() {
    let directory = Directory::new("heartbeat");
    let fake = Fake::always(Answer::reply(200, ""));
    let gatus = directory.gatus(Arc::clone(&fake) as _);
    let tag = "lemonfiber:job:backup";
    let beat = asked(tag, MonitorKind::Heartbeat);

    assert!(gatus.provision(&beat).await.is_ok());
    let token = told(&directory)
        .pointer("/external-endpoints/0/token")
        .and_then(Value::as_str)
        .map(str::to_owned);
    assert!(gatus.provision(&beat).await.is_ok());
    assert_eq!(
        told(&directory)
            .pointer("/external-endpoints/0/token")
            .and_then(Value::as_str),
        token.as_deref()
    );
    assert_eq!(token.as_ref().map(String::len), Some(32));
    assert_eq!(
        told(&directory).pointer("/external-endpoints/0/heartbeat/interval"),
        Some(&json!("120s"))
    );

    assert!(gatus.check_in(tag).await.is_ok());
    let checked = fake.requests().into_iter().last();
    assert_eq!(
        checked.as_ref().map(|asked| (asked.method, asked.url.as_str())),
        Some((
            Method::Post,
            "http://gatus:8080/api/v1/endpoints/lemonfiber_lemonfiber:job:backup/external?success=true"
        ))
    );
    assert!(checked.is_some_and(|asked| asked.headers.contains(&(
        "Authorization".to_owned(),
        format!("Bearer {}", token.unwrap_or_default())
    ))));
}

#[tokio::test]
async fn a_check_in_gatus_has_not_read_or_does_not_take_is_refused_with_why() {
    let directory = Directory::new("check-in");
    let tag = "lemonfiber:job:backup";
    assert!(directory
        .gatus(read())
        .provision(&asked(tag, MonitorKind::Heartbeat))
        .await
        .is_ok());
    assert!(directory
        .gatus(read())
        .provision(&asked("lemonfiber:service:sonarr", MonitorKind::Port))
        .await
        .is_ok());

    for (answer, said) in [
        (
            Answer::reply(404, ""),
            "Gatus has not read the heartbeat of lemonfiber:job:backup yet; it reads its configuration again within thirty seconds".to_owned(),
        ),
        (
            Answer::reply(401, ""),
            "Gatus did not take the check-in of lemonfiber:job:backup: it answered 401".to_owned(),
        ),
    ] {
        assert_eq!(detail(directory.gatus(Fake::always(answer)).check_in(tag).await), said);
    }
    assert!(matches!(
        directory.gatus(Fake::silent()).check_in(tag).await,
        Err(Failure::Unavailable { .. })
    ));
    for unbeaten in ["lemonfiber:service:sonarr", "lemonfiber:job:other"] {
        assert_eq!(
            detail(directory.gatus(Fake::silent()).check_in(unbeaten).await),
            format!("no heartbeat holds {unbeaten}")
        );
    }
}

#[tokio::test]
async fn a_tag_not_lemonfiber_s_or_a_monitor_gatus_cannot_make_is_disallowed_and_nothing_told() {
    let directory = Directory::new("disallowed");
    let gatus = directory.gatus(Fake::silent());

    for tag in ["sonarr", "lemonfiber:nothing:x"] {
        assert_eq!(
            detail(gatus.provision(&asked(tag, MonitorKind::Port)).await),
            format!("{tag} is not a tag of lemonfiber's")
        );
        assert!(matches!(
            gatus.check_in(tag).await,
            Err(Failure::Disallowed { .. })
        ));
        assert!(matches!(
            gatus.retire(tag).await,
            Err(Failure::Disallowed { .. })
        ));
    }
    assert_eq!(
        detail(
            gatus
                .provision(&asked("lemonfiber:service:x", MonitorKind::Docker))
                .await
        ),
        "Gatus checks addresses, hosts and names, never a container"
    );
    assert!(!directory.shared().join(OWN).exists());
}

#[tokio::test]
async fn a_tag_the_operator_s_configuration_already_holds_is_disallowed_and_nothing_told() {
    let directory = Directory::new("collides");
    assert!(std::fs::write(
        directory.shared().join("config.yaml"),
        "external-endpoints:\n  - name: lemonfiber:job:backup\n    group: lemonfiber\n",
    )
    .is_ok());
    let gatus = directory.gatus(read());

    assert_eq!(
        detail(
            gatus
                .provision(&asked("lemonfiber:job:backup", MonitorKind::Port))
                .await
        ),
        "the operator's configuration already holds a monitor named lemonfiber:job:backup in the group lemonfiber"
    );
    assert!(!directory.shared().join(OWN).exists());
    assert!(gatus
        .provision(&asked("lemonfiber:job:other", MonitorKind::Port))
        .await
        .is_ok());
}

#[tokio::test]
async fn retiring_removes_the_monitor_and_nothing_where_none_holds_the_tag() {
    let directory = Directory::new("retire");
    let gatus = directory.gatus(read());
    let tag = "lemonfiber:service:sonarr";
    assert!(gatus
        .provision(&asked(tag, MonitorKind::Port))
        .await
        .is_ok());

    assert!(gatus.retire(tag).await.is_ok());
    assert_eq!(told(&directory), json!({}));
    assert!(gatus.retire(tag).await.is_ok());
    assert!(gatus.retire("lemonfiber:job:never").await.is_ok());
}

#[tokio::test]
async fn every_monitor_is_read_the_operator_s_and_lemonfiber_s_with_what_each_found() {
    let directory = Directory::new("monitors");
    assert!(std::fs::write(
        directory.shared().join("config.yaml"),
        "storage:\n  type: sqlite\nendpoints:\n  - name: Gatus\n    url: \"http://127.0.0.1:8080/health\"\n    conditions: [\"[STATUS] == 200\"]\n",
    )
    .is_ok());
    assert!(std::fs::write(directory.shared().join("notes.txt"), "not read").is_ok());
    assert!(std::fs::create_dir_all(directory.shared().join("below.yaml")).is_ok());
    let statuses = json!([{
        "name": "Gatus", "key": "_gatus",
        "results": [{ "success": true, "timestamp": "2026-12-13T21:00:00Z" }]
    }]);
    let fake = Fake::by_path(vec![(
        "/api/v1/endpoints/statuses",
        Answer::reply(200, statuses.to_string()),
    )]);
    let gatus = directory.gatus(Arc::clone(&fake) as _);
    assert!(directory
        .gatus(read())
        .provision(&asked("lemonfiber:service:sonarr", MonitorKind::Port))
        .await
        .is_ok());

    let read = gatus.monitors().await.unwrap_or_default();

    assert_eq!(
        read.iter()
            .map(|monitor| (monitor.id.as_str(), monitor.tag.as_deref(), monitor.state))
            .collect::<Vec<_>>(),
        [
            ("_gatus", None, MonitorState::Up),
            (
                "lemonfiber_lemonfiber:service:sonarr",
                Some("lemonfiber:service:sonarr"),
                MonitorState::Pending
            ),
        ]
    );
    assert!(fake.requests().iter().all(
        |asked| asked.url == "http://gatus:8080/api/v1/endpoints/statuses?page=1&pageSize=100"
    ));
}

#[tokio::test]
async fn monitors_gatus_cannot_answer_or_files_it_cannot_read_are_refused_by_name() {
    let directory = Directory::new("monitors-refused");
    let answering = |body: &str| {
        Fake::by_path(vec![(
            "/api/v1/endpoints/statuses",
            Answer::reply(200, body.to_owned()),
        )])
    };
    assert!(matches!(
        directory.gatus(Fake::silent()).monitors().await,
        Err(Failure::Unavailable { .. })
    ));
    assert_eq!(
        detail(
            directory
                .gatus(Fake::always(Answer::reply(500, "")))
                .monitors()
                .await
        ),
        "Gatus answered 500 for its readings"
    );
    assert_eq!(
        detail(directory.gatus(answering("not json")).monitors().await),
        "Gatus answered its readings unreadably"
    );
    assert!(std::fs::write(directory.shared().join("broken.yml"), "endpoints: [\n").is_ok());
    assert!(detail(directory.gatus(answering("[]")).monitors().await)
        .starts_with("broken.yml is not YAML Gatus reads"));
    assert!(std::fs::remove_file(directory.shared().join("broken.yml")).is_ok());
    {
        use std::os::unix::fs::PermissionsExt as _;
        let locked = directory.shared().join("locked.yaml");
        assert!(std::fs::write(&locked, "endpoints: []\n").is_ok());
        assert!(std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).is_ok());
        assert!(detail(directory.gatus(answering("[]")).monitors().await)
            .starts_with("locked.yaml could not be read"));
        assert!(std::fs::remove_file(&locked).is_ok());
    }
    assert!(std::fs::write(directory.adapter().join(super::kept::FILE), "not json").is_ok());
    assert!(detail(directory.gatus(answering("[]")).monitors().await)
        .starts_with("what it provisioned could not be read"));
    let gone = Directory::new("monitors-gone");
    assert!(std::fs::remove_dir_all(gone.shared()).is_ok());
    assert!(detail(gone.gatus(answering("[]")).monitors().await)
        .starts_with("its configuration could not be listed"));
}

#[tokio::test]
async fn a_monitor_that_cannot_be_written_or_whose_token_cannot_be_drawn_is_refused() {
    use std::os::unix::fs::PermissionsExt as _;
    let directory = Directory::new("unwritten");
    let sealed =
        std::fs::set_permissions(directory.shared(), std::fs::Permissions::from_mode(0o500));
    assert!(sealed.is_ok());
    let unwritten = detail(
        directory
            .gatus(Fake::silent())
            .provision(&asked("lemonfiber:service:sonarr", MonitorKind::Port))
            .await,
    );
    let opened =
        std::fs::set_permissions(directory.shared(), std::fs::Permissions::from_mode(0o700));
    assert!(opened.is_ok());
    assert!(unwritten.starts_with("its monitors could not be written"));

    let drained = Gatus::new(
        Fake::silent(),
        AT.to_owned(),
        &directory.shared(),
        &directory.adapter(),
        Arc::new(lemonfiber_fixtures::ports::Chance::exactly(None)),
    );
    assert_eq!(
        detail(
            drained
                .provision(&asked("lemonfiber:job:backup", MonitorKind::Heartbeat))
                .await
        ),
        "no token could be drawn for its heartbeat"
    );
}

#[tokio::test(start_paused = true)]
async fn a_provision_answers_once_gatus_has_read_the_monitor_asking_a_heartbeat_with_no_token() {
    let directory = Directory::new("read");
    let fake = Fake::in_turn(vec![
        Answer::reply(404, ""),
        Answer::reply(404, ""),
        Answer::reply(401, ""),
        Answer::reply(404, ""),
        Answer::reply(200, "[]"),
    ]);
    let gatus = directory.gatus(Arc::clone(&fake) as _);

    assert!(gatus
        .provision(&asked("lemonfiber:job:backup", MonitorKind::Heartbeat))
        .await
        .is_ok());
    let asks = fake.requests();
    assert_eq!(asks.len(), 3);
    assert!(asks.iter().all(|asked| asked.method == Method::Post
        && asked.url
            == "http://gatus:8080/api/v1/endpoints/lemonfiber_lemonfiber:job:backup/external?success=false"
        && asked.headers.contains(&(
            "Authorization".to_owned(),
            "Bearer lemonfiber-asks-whether-it-is-read".to_owned()
        ))));

    assert!(gatus
        .provision(&asked("lemonfiber:service:sonarr", MonitorKind::Port))
        .await
        .is_ok());
    assert_eq!(
        fake.requests()
            .iter()
            .skip(3)
            .map(|asked| (asked.method, asked.url.as_str()))
            .collect::<Vec<_>>(),
        [(
            Method::Get,
            "http://gatus:8080/api/v1/endpoints/lemonfiber_lemonfiber:service:sonarr/statuses"
        ); 2]
    );
}

#[tokio::test(start_paused = true)]
async fn a_provision_gatus_never_reads_is_refused_after_its_time_and_kept() {
    let directory = Directory::new("unread");
    let fake = Fake::always(Answer::reply(404, ""));
    let gatus = directory.gatus(Arc::clone(&fake) as _);

    assert_eq!(
        detail(
            gatus
                .provision(&asked("lemonfiber:service:sonarr", MonitorKind::Port))
                .await
        ),
        "Gatus did not read the monitor of lemonfiber:service:sonarr within 43 seconds"
    );
    assert_eq!(fake.requests().len(), 44);
    assert!(told(&directory).pointer("/endpoints/0").is_some());
    assert!(matches!(
        directory
            .gatus(Fake::silent())
            .provision(&asked("lemonfiber:service:sonarr", MonitorKind::Port))
            .await,
        Err(Failure::Unavailable { .. })
    ));
}

#[tokio::test(start_paused = true)]
async fn a_provision_waits_through_the_moment_gatus_reads_its_configuration_again() {
    let directory = Directory::new("reloading");
    let fake = Fake::in_turn(vec![
        Answer::reply(404, ""),
        Answer::unreached("connection refused"),
        Answer::unreached("connection refused"),
        Answer::reply(200, "[]"),
    ]);
    let gatus = directory.gatus(Arc::clone(&fake) as _);

    assert!(gatus
        .provision(&asked("lemonfiber:service:sonarr", MonitorKind::Port))
        .await
        .is_ok());
    assert_eq!(fake.requests().len(), 4);
}

#[tokio::test]
async fn the_file_of_its_monitors_is_marked_written_past_the_second_gatus_may_have_read_it_in() {
    let directory = Directory::new("marked");
    let gatus = directory.gatus(read());
    let second_before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    assert!(gatus
        .provision(&asked("lemonfiber:service:sonarr", MonitorKind::Port))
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
