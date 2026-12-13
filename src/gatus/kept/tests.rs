use std::collections::BTreeMap;

use lemonfiber_ports::service::{MonitorKind, Provision};

use super::{Held, Kept, FILE};
use crate::gatus::testing::Directory;

#[tokio::test]
async fn what_is_provisioned_is_kept_owner_only_and_read_again() {
    use std::os::unix::fs::PermissionsExt as _;
    let directory = Directory::new("kept");
    let kept = Kept::in_directory(&directory.adapter());
    let mut provisioned = BTreeMap::new();
    provisioned.insert(
        "lemonfiber:job:backup".to_owned(),
        Held {
            provision: Provision {
                tag: "lemonfiber:job:backup".to_owned(),
                kind: MonitorKind::Heartbeat,
                target: "backup".to_owned(),
                every_s: 60,
                grace_s: Some(60),
                retries: 1,
                accepted: None,
            },
            token: Some("t0k3n".to_owned()),
        },
    );

    assert_eq!(kept.read().await, Ok(BTreeMap::new()));
    assert!(kept.write(&provisioned).await.is_ok());
    assert_eq!(kept.read().await, Ok(provisioned));
    let mode = std::fs::metadata(directory.adapter().join(FILE))
        .map(|written| written.permissions().mode() & 0o777);
    assert_eq!(mode.ok(), Some(0o600));
}

#[tokio::test]
async fn what_is_kept_unreadably_is_refused_rather_than_read_as_nothing() {
    let directory = Directory::new("kept-unreadable");
    let kept = Kept::in_directory(&directory.adapter());
    assert!(std::fs::write(directory.adapter().join(FILE), b"not json").is_ok());
    assert!(kept
        .read()
        .await
        .is_err_and(|why| why.starts_with("what it provisioned could not be read")));

    let gone = Kept::in_directory(&directory.adapter().join(FILE).join("below"));
    assert!(gone
        .read()
        .await
        .is_err_and(|why| why.starts_with("what it provisioned could not be read")));
}
