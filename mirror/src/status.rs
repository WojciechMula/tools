use chrono::DateTime;
use chrono::Local;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;

type LocalDateTime = DateTime<Local>;

#[derive(Default, Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct Status {
    pub sources: SourceStatus,
    pub targets: TargetStatus,
}

#[derive(Default, Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct SourceStatus(pub BTreeMap<PathBuf, SourceStatusEntry>);

#[derive(Default, Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct TargetStatus(pub BTreeMap<PathBuf, TargetStatusEntry>);

#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct SourceStatusEntry {
    pub hash: String,
    pub last_checked: LocalDateTime,
}

#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
pub struct TargetStatusEntry {
    pub hash: String,
    pub last_synced: LocalDateTime,
}

impl SourceStatus {
    pub fn get(&self, path: &Path) -> Option<&SourceStatusEntry> {
        self.0.get(path)
    }

    pub fn update(&mut self, path: &Path, hash: String) {
        if let Some(entry) = self.0.get_mut(path) {
            if entry.hash != hash {
                entry.hash = hash;
                entry.last_checked = now();
            }
        } else {
            let entry = SourceStatusEntry {
                hash,
                last_checked: now(),
            };

            self.0.insert(path.to_path_buf(), entry);
        }
    }
}

impl TargetStatus {
    pub fn get(&self, path: &Path) -> Option<&TargetStatusEntry> {
        self.0.get(path)
    }

    pub fn mark_target_synced(&mut self, path: &Path, hash: String) {
        if let Some(entry) = self.0.get_mut(path) {
            entry.hash = hash;
            entry.last_synced = now();
        } else {
            let entry = TargetStatusEntry {
                hash,
                last_synced: now(),
            };

            self.0.insert(path.to_path_buf(), entry);
        }
    }
}

fn now() -> LocalDateTime {
    chrono::Local::now()
}
