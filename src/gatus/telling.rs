//! What Gatus is told: lemonfiber's file written whole, once however many monitors
//! changed, and one wait for Gatus to read it. Each writing holds a mark of its own, so a
//! monitor changed or gone is told from the one Gatus still holds under the same key.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, SystemTime};

use lemonfiber_adapter_kit::shared::{Shared, SharedName, Unshared};
use lemonfiber_contract::capabilities::status::{PROVISION_ALL_DEADLINE, PROVISION_DEADLINE};
use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{Failure, Provision, Provisioned, Settling, ToldMonitor};

use super::kept::{self, Held};
use super::shaping::{self, key, Mark, GROUP};
use super::{disallowed, ours, reading, refused, Gatus, OWN, PATIENCE};

/// The mode lemonfiber's file is written with: its owner's alone.
const WRITTEN: u32 = 0o600;

/// How long Gatus takes to read its configuration again once it changes: it looks every
/// thirty seconds, then waits one more before reading.
const READ_AGAIN: Duration = Duration::from_secs(31);

/// How long Gatus takes to stop what it was checking and start from what it read.
const STARTING: Duration = Duration::from_secs(12);

/// How long Gatus is waited for to read what it was told.
const READ_WITHIN: Duration = READ_AGAIN.saturating_add(STARTING);

/// How far past now lemonfiber's file is marked written: Gatus reads a file as changed
/// only where it was written in a later whole second than the moment Gatus last read its
/// configuration, which may be this second or the next.
const MARKED_AHEAD: Duration = Duration::from_secs(2);

/// How long between the asks whether Gatus has read it.
const ASKED_EVERY: Duration = Duration::from_secs(1);

const _: () = assert!(READ_WITHIN.as_secs() + ASKED_EVERY.as_secs() < PROVISION_DEADLINE.as_secs());

const _: () = assert!(
    READ_WITHIN.as_secs() + ASKED_EVERY.as_secs() + PATIENCE.as_secs()
        < PROVISION_ALL_DEADLINE.as_secs()
);

/// What the mark of a file is asked for with to learn whether Gatus has read it: never a
/// token that is drawn, so Gatus refuses it, with 401 where it holds the mark and 404
/// where it does not, and records nothing.
const NO_TOKEN: &str = "lemonfiber-asks-whether-it-is-read";

impl Gatus {
    /// The one monitor `provision` asks for held, once Gatus has read it.
    pub(super) async fn told_one(&self, provision: &Provision) -> Result<Provisioned, Failure> {
        ours(&provision.tag)?;
        let _telling = self.telling.lock().await;
        let keys = reading::keys(&self.operators().await?);
        let mut provisioned = self.provisioned().await?;
        let held = self.holding(provision, &provisioned, &keys)?;
        provisioned.insert(provision.tag.clone(), held);
        let mark = self.written(&provisioned).await?;
        self.read(&mark).await?;
        Ok(answered(&provision.tag))
    }

    /// The monitor holding `tag` taken out of what Gatus is told.
    pub(super) async fn untold(&self, tag: &str) -> Result<(), Failure> {
        ours(tag)?;
        let _telling = self.telling.lock().await;
        let mut provisioned = self.provisioned().await?;
        if provisioned.remove(tag).is_some() {
            self.written(&provisioned).await?;
        }
        Ok(())
    }

    /// Every one of `provisions` held and none of `retire`, and what each came to.
    pub(super) async fn told_all(
        &self,
        provisions: &[Provision],
        retire: &[String],
    ) -> Result<Vec<ToldMonitor>, Failure> {
        named_once(provisions, retire)?;
        let _telling = self.telling.lock().await;
        let keys = reading::keys(&self.operators().await?);
        let kept = self.provisioned().await?;
        let mut provisioned = kept.clone();
        let mut came = BTreeMap::new();
        for provision in provisions {
            let tag = provision.tag.clone();
            let settled = match self.holding(provision, &kept, &keys) {
                Ok(held) => {
                    provisioned.insert(tag.clone(), held);
                    Settling::Held(answered(&tag))
                }
                Err(why) => Settling::Refused { why: worded(why) },
            };
            came.insert(tag, settled);
        }
        for tag in retire {
            let settled = match ours(tag) {
                Ok(()) => {
                    provisioned.remove(tag);
                    Settling::Gone
                }
                Err(why) => Settling::Refused { why: worded(why) },
            };
            came.insert(tag.clone(), settled);
        }
        let mark = self.written(&provisioned).await?;
        if let Err(unread) = self.read(&mark).await {
            let why = worded(unread);
            for settled in came.values_mut() {
                if !matches!(settled, Settling::Refused { .. }) {
                    *settled = Settling::Unread { why: why.clone() };
                }
            }
        }
        Ok(came
            .into_iter()
            .map(|(tag, came_to)| ToldMonitor { tag, came_to })
            .collect())
    }

    /// `provision` as Gatus is told it, a heartbeat over the token `kept` holds for it,
    /// where the operator's own monitors, by their `keys`, leave its name free.
    fn holding(
        &self,
        provision: &Provision,
        kept: &kept::Provisioned,
        keys: &BTreeSet<String>,
    ) -> Result<Held, Failure> {
        ours(&provision.tag)?;
        if keys.contains(&key(GROUP, &provision.tag)) {
            return Err(disallowed(format!(
                "the operator's configuration already holds a monitor named {} in the group {GROUP}",
                provision.tag
            )));
        }
        let token = if shaping::checked_in(provision) {
            match kept.get(&provision.tag).and_then(|held| held.token.clone()) {
                Some(token) => Some(token),
                None => Some(self.token()?),
            }
        } else {
            None
        };
        shaping::shaped(provision, token.as_deref()).map_err(disallowed)?;
        Ok(Held {
            provision: provision.clone(),
            token,
        })
    }

    /// The mark of the file telling Gatus `provisioned`: the one there where it tells
    /// Gatus the same already, and one written now otherwise; what it tells is kept.
    async fn written(&self, provisioned: &kept::Provisioned) -> Result<Mark, Failure> {
        let unwritten =
            |why: Unshared| refused(&format!("its monitors could not be written: {why}"));
        if let Ok(there) = tokio::fs::read(self.shared.join(OWN)).await {
            if let Some(mark) = Mark::of(&there) {
                if there == shaping::told(provisioned, &mark).map_err(disallowed)? {
                    self.kept.write(provisioned).await.map_err(unwritten)?;
                    return Ok(mark);
                }
            }
        }
        let mark = Mark {
            nonce: self.token()?,
            token: self.token()?,
        };
        let text = shaping::told(provisioned, &mark).map_err(disallowed)?;
        Shared::at(&self.shared)
            .write(&SharedName::new(OWN).map_err(unwritten)?, text, WRITTEN)
            .await
            .map_err(unwritten)?;
        marked_ahead(&self.shared, OWN).map_err(unwritten)?;
        self.kept.write(provisioned).await.map_err(unwritten)?;
        Ok(mark)
    }

    /// Nothing once Gatus has read the file holding `mark`, asked again until
    /// [`READ_WITHIN`] has passed, whether it answered 404 or nothing.
    async fn read(&self, mark: &Mark) -> Result<(), Failure> {
        let path = format!("/api/v1/endpoints/{}/external?success=false", mark.key());
        let started = tokio::time::Instant::now();
        loop {
            let headers = vec![("Authorization".to_owned(), format!("Bearer {NO_TOKEN}"))];
            let answer = self.sent(Method::Post, &path, headers).await;
            let waited = started.elapsed();
            match answer {
                Ok(answered) if answered.status != 404 => return Ok(()),
                Err(unanswered) if waited >= READ_WITHIN => return Err(unanswered),
                _ => {}
            }
            if waited >= READ_WITHIN {
                return Err(refused(&format!(
                    "Gatus did not read its monitors within {} seconds",
                    READ_WITHIN.as_secs()
                )));
            }
            tokio::time::sleep(ASKED_EVERY).await;
        }
    }
}

/// The monitor holding `tag`, as Gatus answers it.
fn answered(tag: &str) -> Provisioned {
    Provisioned {
        id: key(GROUP, tag),
        instead: None,
    }
}

/// Nothing where each tag is named once, and why not otherwise.
fn named_once(provisions: &[Provision], retire: &[String]) -> Result<(), Failure> {
    let mut named = BTreeSet::new();
    let tags = provisions.iter().map(|provision| &provision.tag);
    match tags.chain(retire).find(|tag| !named.insert(*tag)) {
        Some(tag) => Err(disallowed(format!("{tag} is named twice"))),
        None => Ok(()),
    }
}

/// What `why` says, Gatus not answering said in words.
fn worded(why: Failure) -> String {
    match why {
        Failure::Refused { detail, .. } | Failure::Disallowed { detail, .. } => detail,
        _ => "Gatus did not answer".to_owned(),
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
