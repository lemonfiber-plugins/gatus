//! What this adapter says it is, and the kit that serves its contract.

use std::sync::Arc;

use lemonfiber_adapter_kit::{Kit, Readiness};
use lemonfiber_contract::adapter::{About, Release};
use lemonfiber_contract::capabilities::status;

use crate::gatus::Gatus;

/// Where Gatus answers, by its service id and the port it listens on.
pub const ADDRESS: &str = "http://gatus:8080";

/// Where Gatus's configuration directory is, in the adapter's container, which the
/// adapter shares.
pub const SHARED: &str = "/gatus";

/// The upstream this adapter fronts, as its project names itself.
pub const UPSTREAM: &str = "Gatus";

/// The minor of `status.watch` this adapter answers, which `provision_all` came with.
const STATUS_WATCH_MINOR: u32 = 2;

include!(concat!(env!("OUT_DIR"), "/fronted.rs"));

/// What this adapter says it is: the contract it speaks and the release it supports.
#[must_use]
pub fn about() -> About {
    About {
        speaks: vec![format!(
            "{}.{STATUS_WATCH_MINOR}",
            lemonfiber_contract::spoken(status::watch::CAPABILITY, status::watch::MAJOR)
        )],
        upstream: UPSTREAM.to_owned(),
        releases: vec![Release {
            version: RELEASE.to_owned(),
            digest: DIGEST.to_owned(),
        }],
    }
}

/// The contract, served from `gatus` under `key`, ready while Gatus answers.
#[must_use]
pub fn kit(key: String, gatus: Arc<Gatus>) -> Kit {
    let asked = Arc::clone(&gatus);
    let ready: Readiness = Arc::new(move || {
        let asked = Arc::clone(&asked);
        Box::pin(async move { asked.answers().await })
    });
    Kit::new(key, about())
        .ready_when(ready)
        .serving(status::watch::served(gatus))
}

#[cfg(test)]
mod tests;
