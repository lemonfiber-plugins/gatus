//! Gatus as the outside watcher. lemonfiber's monitors are kept by the adapter and told
//! Gatus in one file of its configuration directory, `lemonfiber.yaml`, which Gatus reads
//! again within thirty seconds of its changing; every other file there is the operator's
//! and is read, never written. What each monitor found is read from Gatus's API, and a job
//! checks in at its external endpoint with the token its heartbeat was told.

pub mod kept;
pub mod reading;
pub mod shaping;

#[cfg(test)]
pub(crate) mod testing;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use lemonfiber_adapter_kit::shared::{Shared, SharedName, Unshared};
use lemonfiber_ports::http::{Http, Method, Request, Response};
use lemonfiber_ports::random::Random;
use lemonfiber_ports::service::{
    Covers, Failure, Monitor, Monitoring, Provision, Provisioned, Reach,
};
use lemonfiber_ports::Instant;
use serde_json::Value;

use self::kept::{Held, Kept};
use self::shaping::{key, GROUP};

/// What a failure names Gatus as.
pub const SERVICE: &str = "gatus";

/// The file of Gatus's configuration directory that is lemonfiber's.
pub const OWN: &str = "lemonfiber.yaml";

/// The mode it is written with: its owner's alone.
const WRITTEN: u32 = 0o600;

/// Where Gatus answers whether it is up.
const HEALTH: &str = "/health";

/// What Gatus answers there while it is up.
const UP: &str = "UP";

/// Where Gatus answers every monitor's latest readings, as many as a monitor's retries
/// could ask for.
const STATUSES: &str = "/api/v1/endpoints/statuses?page=1&pageSize=100";

/// How long Gatus is waited for.
const PATIENCE: Duration = Duration::from_secs(10);

/// How long Gatus takes to read its configuration again once it changes: it looks every
/// thirty seconds, then waits one more before reading.
const READ_AGAIN: Duration = Duration::from_secs(31);

/// How long Gatus takes from reading its configuration to checking its monitors.
const STARTING: Duration = Duration::from_secs(2);

/// How long a provision waits for Gatus to read the monitor it was told: until Gatus has
/// read its configuration again, started, and checked the monitor once.
const READ_WITHIN: Duration = READ_AGAIN
    .saturating_add(STARTING)
    .saturating_add(Duration::from_secs(shaping::CHECKED_WITHIN_S));

/// How far past now the file of its monitors is marked written: Gatus reads a file as
/// changed only where it was written in a later whole second than the moment Gatus last
/// read its configuration, which may be this second or the next.
const MARKED_AHEAD: Duration = Duration::from_secs(2);

/// How long between the asks whether Gatus has read it.
const ASKED_EVERY: Duration = Duration::from_secs(1);

const _: () = assert!(
    READ_WITHIN.as_secs() + ASKED_EVERY.as_secs()
        < lemonfiber_contract::capabilities::status::PROVISION_DEADLINE.as_secs()
);

/// What a heartbeat's endpoint is asked with to learn whether Gatus holds it: never a
/// token a heartbeat is drawn, so Gatus refuses it, with 401 where it holds the heartbeat
/// and 404 where it does not, and records nothing.
const NO_TOKEN: &str = "lemonfiber-asks-whether-it-is-read";

/// The bytes a heartbeat's token is drawn from, written as twice as many hexadecimal
/// digits.
const TOKEN_BYTES: usize = 16;

/// Gatus, as the adapter reaches it.
pub struct Gatus {
    http: Arc<dyn Http>,
    at: String,
    shared: PathBuf,
    kept: Kept,
    random: Arc<dyn Random>,
}

impl Gatus {
    /// Gatus at `at`, asked through `http`, its configuration directory shared at
    /// `shared`, what lemonfiber provisioned kept in the adapter's own `configuration`
    /// directory, and each heartbeat's token drawn from `random`.
    #[must_use]
    pub fn new(
        http: Arc<dyn Http>,
        at: String,
        shared: &Path,
        configuration: &Path,
        random: Arc<dyn Random>,
    ) -> Self {
        Self {
            http,
            at,
            shared: shared.to_path_buf(),
            kept: Kept::in_directory(configuration),
            random,
        }
    }

    /// Whether Gatus answers that it is up.
    pub async fn answers(&self) -> bool {
        self.health().await.is_ok()
    }

    /// Ask Gatus `method` at `path` with `headers`; unavailable where nothing answered.
    async fn sent(
        &self,
        method: Method,
        path: &str,
        headers: Vec<(String, String)>,
    ) -> Result<Response, Failure> {
        self.http
            .send(&Request {
                method,
                url: format!("{}{path}", self.at),
                headers,
                body: None,
                pinned: None,
                deadline: Some(PATIENCE),
            })
            .await
            .map_err(|_| unavailable())
    }

    /// Whether Gatus says it is up, and why not where it does not.
    async fn health(&self) -> Result<(), String> {
        let answer = self
            .sent(Method::Get, HEALTH, Vec::new())
            .await
            .map_err(|_| "Gatus did not answer".to_owned())?;
        let status = serde_json::from_str::<Value>(&answer.body)
            .ok()
            .and_then(|said| {
                said.get("status")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
        match (answer.status, status.as_deref()) {
            (200, Some(UP)) => Ok(()),
            (_, Some(said)) => Err(format!("Gatus says it is {said}")),
            (status, None) => Err(format!("Gatus answered {status} with no state")),
        }
    }

    /// Every configuration file of Gatus's that is the operator's, read, in name order.
    async fn operators(&self) -> Result<Vec<Value>, Failure> {
        let mut named = Vec::new();
        let mut listed = tokio::fs::read_dir(&self.shared)
            .await
            .map_err(|why| refused(&format!("its configuration could not be listed: {why}")))?;
        while let Ok(Some(entry)) = listed.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            let yaml = Path::new(&name)
                .extension()
                .is_some_and(|extension| extension == "yaml" || extension == "yml");
            if yaml && name != OWN && entry.file_type().await.is_ok_and(|kind| kind.is_file()) {
                named.push(name);
            }
        }
        named.sort();
        let mut files = Vec::new();
        for name in named {
            let text = tokio::fs::read_to_string(self.shared.join(&name))
                .await
                .map_err(|why| refused(&format!("{name} could not be read: {why}")))?;
            let file: Value = serde_norway::from_str(&text)
                .map_err(|why| refused(&format!("{name} is not YAML Gatus reads: {why}")))?;
            files.push(file);
        }
        Ok(files)
    }

    /// Every monitor's latest readings, by its key.
    async fn readings(&self) -> Result<std::collections::BTreeMap<String, reading::Read>, Failure> {
        let answer = self.sent(Method::Get, STATUSES, Vec::new()).await?;
        if !answer.is_success() {
            return Err(refused(&format!(
                "Gatus answered {} for its readings",
                answer.status
            )));
        }
        let statuses: Value = serde_json::from_str(&answer.body)
            .map_err(|_| refused("Gatus answered its readings unreadably"))?;
        Ok(reading::readings(&statuses))
    }

    /// What lemonfiber provisioned, `changed`, told Gatus and kept.
    async fn told(&self, changed: &kept::Provisioned) -> Result<(), Failure> {
        let text = shaping::told(changed).map_err(disallowed)?;
        let unwritten =
            |why: Unshared| refused(&format!("its monitors could not be written: {why}"));
        Shared::at(&self.shared)
            .write(&SharedName::new(OWN).map_err(unwritten)?, text, WRITTEN)
            .await
            .map_err(unwritten)?;
        marked_ahead(&self.shared, OWN).map_err(unwritten)?;
        self.kept.write(changed).await.map_err(unwritten)
    }

    /// What lemonfiber provisioned.
    async fn provisioned(&self) -> Result<kept::Provisioned, Failure> {
        self.kept.read().await.map_err(|why| refused(&why))
    }

    /// Nothing once Gatus has read the monitor `provision` holds by its key `id`, asked
    /// again until [`READ_WITHIN`] has passed, whether it answered 404 or nothing.
    async fn read(&self, provision: &Provision, id: &str) -> Result<(), Failure> {
        let started = tokio::time::Instant::now();
        loop {
            let answer = if shaping::checked_in(provision) {
                self.sent(
                    Method::Post,
                    &format!("/api/v1/endpoints/{id}/external?success=false"),
                    vec![("Authorization".to_owned(), format!("Bearer {NO_TOKEN}"))],
                )
                .await
            } else {
                self.sent(
                    Method::Get,
                    &format!("/api/v1/endpoints/{id}/statuses"),
                    Vec::new(),
                )
                .await
            };
            let waited = started.elapsed();
            match answer {
                Ok(answered) if answered.status != 404 => return Ok(()),
                Err(unanswered) if waited >= READ_WITHIN => return Err(unanswered),
                _ => {}
            }
            if waited >= READ_WITHIN {
                return Err(refused(&format!(
                    "Gatus did not read the monitor of {} within {} seconds",
                    provision.tag,
                    READ_WITHIN.as_secs()
                )));
            }
            tokio::time::sleep(ASKED_EVERY).await;
        }
    }

    /// A heartbeat's token, drawn fresh.
    fn token(&self) -> Result<String, Failure> {
        self.random
            .bytes(TOKEN_BYTES)
            .filter(|bytes| bytes.len() == TOKEN_BYTES)
            .map(|bytes| {
                bytes.iter().fold(String::new(), |mut token, byte| {
                    let _ = write!(token, "{byte:02x}");
                    token
                })
            })
            .ok_or_else(|| refused("no token could be drawn for its heartbeat"))
    }
}

#[async_trait]
impl Monitoring for Gatus {
    async fn reachable(&self) -> Result<Reach, Failure> {
        Ok(match self.health().await {
            Ok(()) => Reach {
                reachable: true,
                why: None,
            },
            Err(why) => Reach {
                reachable: false,
                why: Some(why),
            },
        })
    }

    async fn monitors(&self) -> Result<Vec<Monitor>, Failure> {
        let read = self.readings().await?;
        let files = self.operators().await?;
        let provisioned = self.provisioned().await?;
        Ok(reading::monitors(
            &files,
            &provisioned,
            &read,
            Instant::of(SystemTime::now()),
        ))
    }

    async fn provision(&self, provision: &Provision) -> Result<Provisioned, Failure> {
        ours(&provision.tag)?;
        let id = key(GROUP, &provision.tag);
        if reading::keys(&self.operators().await?).contains(&id) {
            return Err(disallowed(format!(
                "the operator's configuration already holds a monitor named {} in the group {GROUP}",
                provision.tag
            )));
        }
        let mut provisioned = self.provisioned().await?;
        let token = if shaping::checked_in(provision) {
            match provisioned
                .get(&provision.tag)
                .and_then(|held| held.token.clone())
            {
                Some(token) => Some(token),
                None => Some(self.token()?),
            }
        } else {
            None
        };
        shaping::shaped(provision, token.as_deref()).map_err(disallowed)?;
        provisioned.insert(
            provision.tag.clone(),
            Held {
                provision: provision.clone(),
                token,
            },
        );
        self.told(&provisioned).await?;
        self.read(provision, &id).await?;
        Ok(Provisioned { id, instead: None })
    }

    async fn check_in(&self, tag: &str) -> Result<(), Failure> {
        ours(tag)?;
        let token = self
            .provisioned()
            .await?
            .get(tag)
            .filter(|held| shaping::checked_in(&held.provision))
            .and_then(|held| held.token.clone())
            .ok_or_else(|| refused(&format!("no heartbeat holds {tag}")))?;
        let answer = self
            .sent(
                Method::Post,
                &format!(
                    "/api/v1/endpoints/{}/external?success=true",
                    key(GROUP, tag)
                ),
                vec![("Authorization".to_owned(), format!("Bearer {token}"))],
            )
            .await?;
        match answer.status {
            200..=299 => Ok(()),
            404 => Err(refused(&format!(
                "Gatus has not read the heartbeat of {tag} yet; it reads its configuration again within thirty seconds"
            ))),
            status => Err(refused(&format!(
                "Gatus did not take the check-in of {tag}: it answered {status}"
            ))),
        }
    }

    async fn retire(&self, tag: &str) -> Result<(), Failure> {
        ours(tag)?;
        let mut provisioned = self.provisioned().await?;
        if provisioned.remove(tag).is_some() {
            self.told(&provisioned).await?;
        }
        Ok(())
    }
}

/// Nothing where `tag` is one of lemonfiber's, and why not otherwise.
fn ours(tag: &str) -> Result<(), Failure> {
    match Covers::read(tag) {
        Some(_) => Ok(()),
        None => Err(disallowed(format!("{tag} is not a tag of lemonfiber's"))),
    }
}

/// A provision Gatus cannot be told, saying why.
fn disallowed(why: String) -> Failure {
    Failure::Disallowed {
        service: SERVICE.to_owned(),
        detail: why,
    }
}

/// A refusal saying `detail`.
fn refused(detail: &str) -> Failure {
    Failure::Refused {
        service: SERVICE.to_owned(),
        detail: detail.to_owned(),
    }
}

/// Gatus not answering.
fn unavailable() -> Failure {
    Failure::Unavailable {
        service: SERVICE.to_owned(),
    }
}

/// Mark the file `name` in `directory` written [`MARKED_AHEAD`] from now, following no
/// link, so Gatus reads it as changed since it last read its configuration.
fn marked_ahead(directory: &Path, name: &str) -> Result<(), Unshared> {
    let unmarked = |why: std::io::Error| Unshared::Failed(name.to_owned(), why.to_string());
    let ahead = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .saturating_add(MARKED_AHEAD);
    let at = rustix::fs::Timespec {
        tv_sec: i64::try_from(ahead.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: 0,
    };
    let opened = std::fs::File::open(directory).map_err(unmarked)?;
    rustix::fs::utimensat(
        &opened,
        name,
        &rustix::fs::Timestamps {
            last_access: at,
            last_modification: at,
        },
        rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
    )
    .map_err(|why| unmarked(why.into()))
}

#[cfg(test)]
mod tests;
