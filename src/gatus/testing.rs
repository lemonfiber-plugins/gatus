//! What the tests share: a directory of their own, and Gatus at it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use lemonfiber_fixtures::ports::Chance;
use lemonfiber_ports::http::Http;

use super::Gatus;

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Where Gatus answers in the tests.
pub const AT: &str = "http://gatus:8080";

/// A directory of its own, removed when dropped, holding Gatus's configuration under
/// `gatus/` and the adapter's under `adapter/`.
pub struct Directory(pub PathBuf);

impl Directory {
    pub fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "gatus-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        let _ = std::fs::create_dir_all(path.join("gatus"));
        let _ = std::fs::create_dir_all(path.join("adapter"));
        Self(path)
    }

    /// Gatus's configuration directory.
    pub fn shared(&self) -> PathBuf {
        self.0.join("gatus")
    }

    /// The adapter's configuration directory.
    pub fn adapter(&self) -> PathBuf {
        self.0.join("adapter")
    }

    /// Gatus asked through `http`, at this directory.
    pub fn gatus(&self, http: Arc<dyn Http>) -> Gatus {
        Gatus::new(
            http,
            AT.to_owned(),
            &self.shared(),
            &self.adapter(),
            Arc::new(Chance::turning(1)),
        )
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
