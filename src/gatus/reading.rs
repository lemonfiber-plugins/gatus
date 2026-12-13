//! Every monitor Gatus holds: the operator's, read from the configuration files that are
//! theirs, and lemonfiber's, read from what it provisioned, each with what Gatus last
//! found of it, read from the readings it answers.

use std::collections::BTreeMap;

use lemonfiber_ports::service::{Beat, Monitor, MonitorKind, MonitorState};
use serde_json::Value;

use super::kept::Provisioned;
use super::shaping::{key, GROUP};

/// One monitor's readings, oldest first. Gatus answers every monitor's readings at once
/// with none of its changes of state.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Read {
    /// When each reading was taken, and whether it was a success.
    pub readings: Vec<(u64, bool)>,
}

/// What Gatus answers for each monitor's readings, by its key.
#[must_use]
pub fn readings(statuses: &Value) -> BTreeMap<String, Read> {
    statuses
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|status| {
            let key = status.get("key").and_then(Value::as_str)?.to_owned();
            let readings = status
                .get("results")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|result| {
                    Some((
                        at(result)?,
                        result.get("success").and_then(Value::as_bool) == Some(true),
                    ))
                })
                .collect();
            Some((key, Read { readings }))
        })
        .collect()
}

/// Every monitor: those `files` the operator wrote hold, each file's `endpoints` and
/// `external-endpoints` in order, then those `provisioned` holds by their tags, each with
/// what `read` holds for it. `now` is what a monitor Gatus has read nothing of is said to
/// stand since.
#[must_use]
pub fn monitors(
    files: &[Value],
    provisioned: &Provisioned,
    read: &BTreeMap<String, Read>,
    now: u64,
) -> Vec<Monitor> {
    let mut monitors = Vec::new();
    for file in files {
        for (field, heartbeat) in [("endpoints", false), ("external-endpoints", true)] {
            for endpoint in file
                .get(field)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(monitor) = operators(endpoint, heartbeat, read, now) {
                    monitors.push(monitor);
                }
            }
        }
    }
    for (tag, held) in provisioned {
        let provision = &held.provision;
        let id = key(GROUP, tag);
        let found = read.get(&id).cloned().unwrap_or_default();
        let heartbeat = (provision.kind == MonitorKind::Heartbeat).then(|| Beat {
            every_s: provision.every_s,
            grace_s: provision.grace_s.unwrap_or_default(),
            last_check_in: found
                .readings
                .iter()
                .rev()
                .find(|(_, success)| *success)
                .map(|(at, _)| *at),
        });
        monitors.push(Monitor {
            id,
            tag: Some(tag.clone()),
            name: tag.clone(),
            kind: provision.kind,
            target: provision.target.clone(),
            active: true,
            heartbeat,
            state: state(&found, true, provision.retries),
            since: since(&found, now),
            last_reading: found.readings.last().map(|(at, _)| *at),
        });
    }
    monitors
}

/// The key of every monitor `files` the operator wrote hold.
#[must_use]
pub fn keys(files: &[Value]) -> std::collections::BTreeSet<String> {
    files
        .iter()
        .flat_map(|file| {
            ["endpoints", "external-endpoints"]
                .into_iter()
                .filter_map(|field| file.get(field).and_then(Value::as_array))
                .flatten()
        })
        .filter_map(|endpoint| {
            let text = |field: &str| endpoint.get(field).and_then(Value::as_str);
            Some(key(text("group").unwrap_or_default(), text("name")?))
        })
        .collect()
}

/// One endpoint the operator wrote, an external one where it is a `heartbeat`; nothing
/// where it names nothing.
fn operators(
    endpoint: &Value,
    heartbeat: bool,
    read: &BTreeMap<String, Read>,
    now: u64,
) -> Option<Monitor> {
    let text = |field: &str| endpoint.get(field).and_then(Value::as_str);
    let name = text("name")?;
    let id = key(text("group").unwrap_or_default(), name);
    let active = endpoint.get("enabled").and_then(Value::as_bool) != Some(false);
    let found = read.get(&id).cloned().unwrap_or_default();
    let (kind, target) = if heartbeat {
        (MonitorKind::Heartbeat, name.to_owned())
    } else {
        checked(endpoint, text("url").unwrap_or_default())
    };
    let heartbeat = heartbeat.then(|| Beat {
        every_s: endpoint
            .get("heartbeat")
            .and_then(|beat| beat.get("interval"))
            .and_then(Value::as_str)
            .and_then(seconds)
            .unwrap_or_default(),
        grace_s: 0,
        last_check_in: found
            .readings
            .iter()
            .rev()
            .find(|(_, success)| *success)
            .map(|(at, _)| *at),
    });
    Some(Monitor {
        id,
        tag: None,
        name: name.to_owned(),
        kind,
        target,
        active,
        heartbeat,
        state: state(&found, active, 1),
        since: since(&found, now),
        last_reading: found.readings.last().map(|(at, _)| *at),
    })
}

/// How an endpoint at `url` checks, and what it is pointed at.
fn checked(endpoint: &Value, url: &str) -> (MonitorKind, String) {
    if let Some(name) = endpoint
        .get("dns")
        .and_then(|dns| dns.get("query-name"))
        .and_then(Value::as_str)
    {
        return (MonitorKind::Dns, name.to_owned());
    }
    if let Some(host) = url.strip_prefix("icmp://") {
        return (MonitorKind::Ping, host.to_owned());
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        let worded = endpoint
            .get("conditions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|condition| condition.contains("[BODY]"));
        let kind = if worded {
            MonitorKind::Keyword
        } else {
            MonitorKind::Http
        };
        return (kind, url.to_owned());
    }
    let target = url
        .split_once("://")
        .map_or(url, |(_, target)| target)
        .to_owned();
    (MonitorKind::Port, target)
}

/// What a monitor found: paused where it is not `active`, up where its last reading was a
/// success, down where its last `retries` were failures, and pending otherwise.
fn state(found: &Read, active: bool, retries: u32) -> MonitorState {
    if !active {
        return MonitorState::Paused;
    }
    match found.readings.last() {
        None => MonitorState::Pending,
        Some((_, true)) => MonitorState::Up,
        Some(_) => {
            let failed = found
                .readings
                .iter()
                .rev()
                .take_while(|(_, success)| !success)
                .count();
            if failed >= usize::try_from(retries.max(1)).unwrap_or(usize::MAX) {
                MonitorState::Down
            } else {
                MonitorState::Pending
            }
        }
    }
}

/// Since when a monitor stands as it does: the first of its latest readings that all
/// found what the last one found, or `now` where it has none.
fn since(found: &Read, now: u64) -> u64 {
    let Some((_, last)) = found.readings.last() else {
        return now;
    };
    found
        .readings
        .iter()
        .rev()
        .take_while(|(_, success)| success == last)
        .last()
        .map_or(now, |(at, _)| *at)
}

/// `text`, a duration as Gatus's configuration writes one, `30s`, `5m` or `1h`, in seconds.
fn seconds(text: &str) -> Option<u64> {
    let split = text.find(|letter: char| !letter.is_ascii_digit())?;
    let (count, unit) = text.split_at(split);
    let count: u64 = count.parse().ok()?;
    let each = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3_600,
        _ => return None,
    };
    count.checked_mul(each)
}

/// When `reading` was taken, in seconds since the Unix epoch.
fn at(reading: &Value) -> Option<u64> {
    instant(reading.get("timestamp")?.as_str()?)
}

/// `text`, a UTC moment as Gatus writes one, `YYYY-MM-DDTHH:MM:SS` with any fraction and
/// `Z` after it, in seconds since the Unix epoch.
fn instant(text: &str) -> Option<u64> {
    let (date, time) = text.split_once('T')?;
    let mut date = date.splitn(3, '-').map(str::parse::<i64>);
    let (year, month, day) = (date.next()?.ok()?, date.next()?.ok()?, date.next()?.ok()?);
    let whole = time.split(['.', 'Z', '+']).next()?;
    let mut time = whole.splitn(3, ':').map(str::parse::<i64>);
    let (hour, minute, second) = (time.next()?.ok()?, time.next()?.ok()?, time.next()?.ok()?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    let seconds = days(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second;
    u64::try_from(seconds).ok()
}

/// The days from the Unix epoch to a date of the proleptic Gregorian calendar.
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_cycle - 719_468
}

#[cfg(test)]
mod tests;
