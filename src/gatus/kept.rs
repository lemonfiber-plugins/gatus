//! What lemonfiber provisioned, kept owner-only in the adapter's configuration directory:
//! each provision by its tag, with the token a heartbeat takes its check-ins with. The
//! file Gatus reads lemonfiber's monitors from is written from it whole.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use lemonfiber_adapter_kit::shared::{Shared, SharedName, Unshared};
use lemonfiber_ports::service::Provision;
use serde::{Deserialize, Serialize};

/// The file it is kept in.
pub const FILE: &str = "provisioned.json";

/// The mode it is kept with: the adapter's alone.
const KEPT: u32 = 0o600;

/// One provision held, and the token its heartbeat checks in with where it is one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    /// What lemonfiber asked for.
    pub provision: Provision,
    /// The token a heartbeat's check-ins are taken with.
    pub token: Option<String>,
}

/// Every provision held, by its tag.
pub type Provisioned = BTreeMap<String, Held>;

/// What is kept in a directory.
pub struct Kept {
    directory: PathBuf,
}

impl Kept {
    /// What is kept in `directory`.
    #[must_use]
    pub fn in_directory(directory: &Path) -> Self {
        Self {
            directory: directory.to_path_buf(),
        }
    }

    /// Every provision held, none where nothing was ever provisioned.
    ///
    /// # Errors
    ///
    /// Why what is kept could not be read.
    pub async fn read(&self) -> Result<Provisioned, String> {
        match tokio::fs::read(self.directory.join(FILE)).await {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|why| format!("what it provisioned could not be read: {why}")),
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(Provisioned::new()),
            Err(why) => Err(format!("what it provisioned could not be read: {why}")),
        }
    }

    /// Keep `provisioned`.
    ///
    /// # Errors
    ///
    /// [`Unshared`] where it could not be written.
    pub async fn write(&self, provisioned: &Provisioned) -> Result<(), Unshared> {
        let bytes = serde_json::to_vec(provisioned).unwrap_or_default();
        Shared::at(&self.directory)
            .write(&SharedName::new(FILE)?, bytes, KEPT)
            .await
    }
}

#[cfg(test)]
mod tests;
