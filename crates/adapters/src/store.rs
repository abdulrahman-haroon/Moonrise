use std::path::Path;

use ishara_core::{Audit, Entry};
use ishara_domain::policy::Permissions;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

const MAX_ENTRIES: u32 = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub permissions: Permissions,
    pub folder: Option<String>,
    pub planner_model: String,
    pub speech_model: String,
    pub read_aloud: bool,
    pub reduce_motion: bool,
    pub autostart: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            permissions: Permissions::default(),
            folder: None,
            planner_model: "qwen3.5:9b".to_owned(),
            speech_model: "ggml-base.en.bin".to_owned(),
            read_aloud: false,
            reduce_motion: false,
            autostart: true,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Logged {
    pub at: String,
    #[serde(flatten)]
    pub entry: Entry,
}

pub struct Store(Connection);

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        Self::prepare(Connection::open(path)?)
    }

    fn prepare(db: Connection) -> rusqlite::Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(2))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS config (id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS audit (
                 id INTEGER PRIMARY KEY, at TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
                 heard TEXT NOT NULL, action TEXT NOT NULL, tier TEXT NOT NULL,
                 result TEXT NOT NULL, left_pc INTEGER NOT NULL);",
        )?;
        Ok(Self(db))
    }

    pub fn config(&self) -> rusqlite::Result<Config> {
        let json: Option<String> = self
            .0
            .query_row("SELECT json FROM config WHERE id = 1", [], |r| r.get(0))
            .optional()?;
        Ok(json
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default())
    }

    pub fn save(&self, config: &Config) -> rusqlite::Result<()> {
        let json = serde_json::to_string(config)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        self.0.execute(
            "INSERT INTO config (id, json) VALUES (1, ?1) ON CONFLICT (id) DO UPDATE SET json = ?1",
            [json],
        )?;
        Ok(())
    }

    fn insert(&self, entry: &Entry) -> rusqlite::Result<()> {
        self.0.execute(
            "INSERT INTO audit (heard, action, tier, result, left_pc) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                entry.heard,
                entry.action,
                entry.tier,
                entry.result,
                entry.left_pc
            ],
        )?;
        self.0.execute(
            "DELETE FROM audit WHERE id <= (SELECT max(id) FROM audit) - ?1",
            [MAX_ENTRIES],
        )?;
        Ok(())
    }

    pub fn entries(&self) -> rusqlite::Result<Vec<Logged>> {
        let mut query = self.0.prepare(
            "SELECT at, heard, action, tier, result, left_pc FROM audit ORDER BY id DESC",
        )?;
        let rows = query.query_map([], |r| {
            Ok(Logged {
                at: r.get(0)?,
                entry: Entry {
                    heard: r.get(1)?,
                    action: r.get(2)?,
                    tier: r.get(3)?,
                    result: r.get(4)?,
                    left_pc: r.get(5)?,
                },
            })
        })?;
        rows.collect()
    }
}

impl Audit for Store {
    fn record(&mut self, entry: Entry) {
        if let Err(error) = self.insert(&entry) {
            eprintln!("could not write the activity log: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trips_and_reading_aloud_is_off_by_default() {
        let store = Store::prepare(Connection::open_in_memory().unwrap()).unwrap();
        let mut config = store.config().unwrap();
        assert!(!config.read_aloud);
        assert!(!config.reduce_motion);
        config.folder = Some("C:/work".to_owned());
        store.save(&config).unwrap();
        store.save(&config).unwrap();
        assert_eq!(store.config().unwrap(), config);
    }

    #[test]
    fn the_log_is_newest_first_and_bounded() {
        let mut store = Store::prepare(Connection::open_in_memory().unwrap()).unwrap();
        for i in 0..=MAX_ENTRIES {
            store.record(Entry {
                heard: i.to_string(),
                action: String::new(),
                tier: "read".to_owned(),
                result: "done".to_owned(),
                left_pc: false,
            });
        }
        let entries = store.entries().unwrap();
        assert_eq!(entries.len(), MAX_ENTRIES as usize);
        assert_eq!(entries[0].entry.heard, MAX_ENTRIES.to_string());
    }
}
