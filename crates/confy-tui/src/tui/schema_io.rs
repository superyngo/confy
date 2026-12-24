//! Host-side schema-source resolution for the TUI: a local hint/override
//! resolves against the open file's directory (spec §1); a URL hint fetches
//! over HTTP with a blocking client (confy-tui has no other networking —
//! this is the one new capability the schema feature adds to this crate).
//! The event loop never waits for either: `SchemaLoader` runs them on a thread.

use confy_core::schema::SchemaSource;
use std::io::Read;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, Sender};

/// The limit `ureq`'s `into_string` puts on a fetched schema; a local one gets
/// the same.
const MAX_SCHEMA_BYTES: u64 = 10 * 1024 * 1024;

pub fn resolve_schema_source(
    source: &SchemaSource,
    open_file_dir: &Path,
) -> Result<String, String> {
    match source {
        SchemaSource::Local(rel) => {
            let path = open_file_dir.join(rel);
            read_local(&path).map_err(|e| format!("{}: {e}", path.display()))
        }
        SchemaSource::Url(url) => ureq::get(url)
            .timeout(std::time::Duration::from_secs(10))
            .call()
            .map_err(|e| format!("{url}: {e}"))?
            .into_string()
            .map_err(|e| format!("{url}: {e}")),
    }
}

fn read_local(path: &Path) -> Result<String, String> {
    // Checked before opening: opening a pipe waits for its other end.
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_SCHEMA_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_SCHEMA_BYTES {
        return Err("larger than 10 MB".into());
    }
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

type Loaded = (SchemaSource, Result<String, String>);

/// Loads schemas on a background thread, one wanted source at a time.
pub struct SchemaLoader {
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
    wanted: Option<SchemaSource>,
}

impl Default for SchemaLoader {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            tx,
            rx,
            wanted: None,
        }
    }
}

impl SchemaLoader {
    /// Start loading `source`, unless that is what is being loaded already.
    pub fn start(&mut self, source: SchemaSource, open_file_dir: &Path) {
        if self.wanted.as_ref() == Some(&source) {
            return;
        }
        self.wanted = Some(source.clone());
        let (tx, dir) = (self.tx.clone(), open_file_dir.to_path_buf());
        std::thread::spawn(move || {
            let text = resolve_schema_source(&source, &dir);
            let _ = tx.send((source, text));
        });
    }

    pub fn is_loading(&self) -> bool {
        self.wanted.is_some()
    }

    /// The wanted source's result, once there. One that `start` has replaced
    /// since is dropped.
    pub fn finished(&mut self) -> Option<Loaded> {
        while let Ok(loaded) = self.rx.try_recv() {
            if self.wanted.as_ref() == Some(&loaded.0) {
                self.wanted = None;
                return Some(loaded);
            }
        }
        None
    }
}
