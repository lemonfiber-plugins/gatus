//! What Gatus is told of each monitor lemonfiber provisions: an endpoint it checks, or an
//! external endpoint a job checks in to, each in the group `lemonfiber` and named by its
//! tag, written into the one file of Gatus's configuration directory that is lemonfiber's.
//!
//! Gatus expands `$` in its configuration as an environment variable, so every `$` told
//! it is written `$$`, which it reads back as `$`: nothing a provision names can draw a
//! value out of Gatus's environment.

use lemonfiber_ports::service::{MonitorKind, Provision, Statuses};
use serde_json::{json, Map, Value};

use super::kept::Provisioned;

/// The group every monitor lemonfiber provisions is in.
pub const GROUP: &str = "lemonfiber";

/// The statuses an address reads up on where it is told none.
const SUCCESS: Statuses = Statuses { from: 200, to: 299 };

/// What the name of a file's mark starts with, which no tag of a monitor does.
const MARKED: &str = "lemonfiber:read:";

/// What tells one writing of lemonfiber's file from every other: an external endpoint
/// nothing checks in to, so Gatus shows it nowhere, and answers 404 for it until it has
/// read the file holding it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    /// What it is told apart by.
    pub nonce: String,
    /// The token a check-in would need, which is given to nobody.
    pub token: String,
}

impl Mark {
    /// The key Gatus answers it by.
    #[must_use]
    pub fn key(&self) -> String {
        key(GROUP, &format!("{MARKED}{}", self.nonce))
    }

    /// The mark `text`, a file as [`told`] writes one, holds.
    #[must_use]
    pub fn of(text: &[u8]) -> Option<Self> {
        let file: Value = serde_json::from_slice(text).ok()?;
        file.get("external-endpoints")?
            .as_array()?
            .iter()
            .find_map(|one| {
                let nonce = one.get("name")?.as_str()?.strip_prefix(MARKED)?;
                Some(Self {
                    nonce: nonce.to_owned(),
                    token: one.get("token")?.as_str()?.to_owned(),
                })
            })
    }
}

/// The resolver a DNS monitor asks: the one Docker answers in every container on a
/// network it made.
const RESOLVER: &str = "127.0.0.11";

/// The fewest seconds Gatus waits between a heartbeat's check-ins.
pub const SHORTEST_BEAT_S: u64 = 10;

/// The seconds Gatus waits on one check of a monitor before it reads the monitor down.
pub const CHECKED_WITHIN_S: u64 = 10;

/// Why a provision for a container cannot be made a monitor.
const NO_DOCKER: &str = "Gatus checks addresses, hosts and names, never a container";

/// Why a provision for a word in an answer cannot be made a monitor.
const NO_WORD: &str = "a keyword monitor names a word to look for, and a provision names none";

/// The schemes an address Gatus checks over HTTP starts with.
const WEB: [&str; 2] = ["http://", "https://"];

/// The key Gatus answers a monitor in `group` named `name` by, as Gatus makes one.
#[must_use]
pub fn key(group: &str, name: &str) -> String {
    format!("{}_{}", sanitised(group), sanitised(name))
}

/// `text` as Gatus writes it into a key.
fn sanitised(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .replace(['/', '_', '.', ',', ' ', '#', '+', '&'], "-")
}

/// Whether `provision` is told Gatus as an external endpoint a job checks in to.
#[must_use]
pub fn checked_in(provision: &Provision) -> bool {
    provision.kind == MonitorKind::Heartbeat
}

/// What Gatus is told of `provision`, a heartbeat taking its check-ins with `token`.
///
/// # Errors
///
/// Why it cannot be made a monitor: it asks for a container or a word, an address names
/// no HTTP scheme, a host or a name is empty, a port check's target names no port, or a
/// heartbeat is told no token or an interval Gatus does not take. Gatus stops on reading a
/// monitor it cannot check, so none is told it.
pub fn shaped(provision: &Provision, token: Option<&str>) -> Result<Value, String> {
    let every = format!("{}s", provision.every_s);
    let checking = |url: String, conditions: Vec<String>| {
        let mut told = Map::new();
        told.insert("name".to_owned(), json!(provision.tag));
        told.insert("group".to_owned(), json!(GROUP));
        told.insert("url".to_owned(), json!(url));
        told.insert("interval".to_owned(), json!(every));
        told.insert("conditions".to_owned(), json!(conditions));
        told.insert(
            "client".to_owned(),
            json!({ "timeout": format!("{CHECKED_WITHIN_S}s") }),
        );
        told
    };
    Ok(match provision.kind {
        MonitorKind::Docker => return Err(NO_DOCKER.to_owned()),
        MonitorKind::Keyword => return Err(NO_WORD.to_owned()),
        MonitorKind::Http => {
            if !WEB.iter().any(|scheme| {
                provision
                    .target
                    .strip_prefix(scheme)
                    .is_some_and(|rest| !rest.is_empty())
            }) {
                return Err(format!(
                    "{} is not an address Gatus checks over HTTP",
                    provision.target
                ));
            }
            Value::Object(checking(
                provision.target.clone(),
                accepting(provision.accepted.as_deref().unwrap_or(&[SUCCESS])),
            ))
        }
        MonitorKind::Port => {
            let (host, port) = hosted(&provision.target)
                .ok_or_else(|| format!("{} names no host and port", provision.target))?;
            Value::Object(checking(
                format!("tcp://{host}:{port}"),
                vec!["[CONNECTED] == true".to_owned()],
            ))
        }
        MonitorKind::Ping => Value::Object(checking(
            format!("icmp://{}", named(&provision.target)?),
            vec!["[CONNECTED] == true".to_owned()],
        )),
        MonitorKind::Dns => {
            named(&provision.target)?;
            let mut told = checking(
                RESOLVER.to_owned(),
                vec!["[DNS_RCODE] == NOERROR".to_owned()],
            );
            told.insert(
                "dns".to_owned(),
                json!({ "query-name": provision.target, "query-type": "A" }),
            );
            Value::Object(told)
        }
        MonitorKind::Heartbeat => {
            let token = token.ok_or("a heartbeat is told no token to take its check-ins with")?;
            let waited = provision
                .every_s
                .saturating_add(provision.grace_s.unwrap_or_default());
            if waited < SHORTEST_BEAT_S {
                return Err(format!(
                    "Gatus waits at least {SHORTEST_BEAT_S} seconds between a heartbeat's check-ins, and {waited} were asked for"
                ));
            }
            json!({
                "name": provision.tag,
                "group": GROUP,
                "token": token,
                "heartbeat": { "interval": format!("{waited}s") },
            })
        }
    })
}

/// The conditions an answer in `accepted` meets: within one range, or one of the
/// statuses of several.
fn accepting(accepted: &[Statuses]) -> Vec<String> {
    match accepted {
        [one] if one.from == one.to => vec![format!("[STATUS] == {}", one.from)],
        [one] => vec![
            format!("[STATUS] >= {}", one.from),
            format!("[STATUS] <= {}", one.to),
        ],
        several => {
            let each: Vec<String> = several
                .iter()
                .flat_map(|statuses| statuses.from..=statuses.to)
                .map(|status| status.to_string())
                .collect();
            vec![format!("[STATUS] == any({})", each.join(", "))]
        }
    }
}

/// `target`, where it names a host or a name and nothing else.
fn named(target: &str) -> Result<&str, String> {
    if target.is_empty() || target.contains(char::is_whitespace) || target.contains("://") {
        return Err(format!("{target:?} is not a host or a name Gatus checks"));
    }
    Ok(target)
}

/// `target`'s host and port, a bracketed IPv6 host kept bracketed.
fn hosted(target: &str) -> Option<(&str, u16)> {
    let (host, port) = target.rsplit_once(':')?;
    let port = port.parse().ok()?;
    named(host).is_ok().then_some((host, port))
}

/// The file Gatus reads lemonfiber's monitors from, holding every one `provisioned`
/// tells it and `mark`, each `$` written as Gatus reads a `$`.
///
/// # Errors
///
/// Why one of them cannot be told Gatus.
pub fn told(provisioned: &Provisioned, mark: &Mark) -> Result<Vec<u8>, String> {
    let mut endpoints = Vec::new();
    let mut external = Vec::new();
    for held in provisioned.values() {
        let shaped = shaped(&held.provision, held.token.as_deref())?;
        if checked_in(&held.provision) {
            external.push(shaped);
        } else {
            endpoints.push(shaped);
        }
    }
    external.push(json!({
        "name": format!("{MARKED}{}", mark.nonce),
        "group": GROUP,
        "token": mark.token,
    }));
    let mut file = Map::new();
    if !endpoints.is_empty() {
        file.insert("endpoints".to_owned(), Value::Array(endpoints));
    }
    file.insert("external-endpoints".to_owned(), Value::Array(external));
    let mut text = serde_json::to_vec_pretty(&escaped(Value::Object(file))).unwrap_or_default();
    text.push(b'\n');
    Ok(text)
}

/// `value` with each `$` in its text written `$$`.
fn escaped(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace('$', "$$")),
        Value::Array(each) => Value::Array(each.into_iter().map(escaped).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(name, value)| (name, escaped(value)))
                .collect(),
        ),
        other => other,
    }
}

#[cfg(test)]
mod tests;
