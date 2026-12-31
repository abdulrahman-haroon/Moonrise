use std::path::Path;

use moonrise_core::{Audit, Entry};
use moonrise_domain::policy::Permissions;
use moonrise_domain::router::Memory;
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
    pub microphone: String,
    pub read_aloud: bool,
    pub reduce_motion: bool,
    pub autostart: bool,
    pub nickname: String,
    pub wake: bool,
    pub preferences: Vec<String>,
    pub claude: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            permissions: Permissions::default(),
            folder: None,
            planner_model: "qwen3.5:9b".to_owned(),
            speech_model: "ggml-base.en.bin".to_owned(),
            microphone: String::new(),
            read_aloud: false,
            reduce_motion: false,
            autostart: true,
            nickname: String::new(),
            wake: false,
            preferences: Vec::new(),
            claude: false,
        }
    }
}

const MAX_PREFERENCES: usize = 30;

impl Config {
    pub fn recollect(&mut self, memory: Memory) -> String {
        match memory {
            Memory::Name(name) => {
                self.wake = true;
                self.nickname = name;
                format!(
                    "I'm {}. Say my name to talk to me. You can turn that off in Settings.",
                    self.nickname
                )
            }
            Memory::Remember(fact) => {
                self.preferences.retain(|p| !p.eq_ignore_ascii_case(&fact));
                self.preferences.push(fact);
                let extra = self.preferences.len().saturating_sub(MAX_PREFERENCES);
                self.preferences.drain(..extra);
                "I'll remember that.".to_owned()
            }
            Memory::Forget(what) => {
                let what = what.to_lowercase();
                let before = self.preferences.len();
                if what == "your name" {
                    self.nickname.clear();
                    self.wake = false;
                    return "I have forgotten my name.".to_owned();
                }
                if what == "everything" {
                    self.preferences.clear();
                } else {
                    self.preferences
                        .retain(|p| !p.to_lowercase().contains(&what));
                }
                if self.preferences.len() < before {
                    "Forgotten.".to_owned()
                } else {
                    "I had nothing about that.".to_owned()
                }
            }
            Memory::Recall if self.preferences.is_empty() => {
                "I have nothing saved about you.".to_owned()
            }
            Memory::Recall => format!("I remember: {}.", self.preferences.join("; ")),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Logged {
    pub at: String,
    #[serde(flatten)]
    pub entry: Entry,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct Spent {
    pub requests: i64,
    pub input: i64,
    pub output: i64,
    pub cost: f64,
}

#[derive(Debug, Serialize)]
pub struct Spending {
    pub today: Spent,
    pub month: Spent,
}

pub struct Store(Connection);

pub fn now() -> Option<String> {
    let memory = Connection::open_in_memory().ok()?;
    let query = "SELECT strftime('%Y-%m-%d %H:%M (%I:%M %p)', 'now', 'localtime')";
    memory.query_row(query, [], |row| row.get(0)).ok()
}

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
                 result TEXT NOT NULL, left_pc INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS usage (
                 day TEXT PRIMARY KEY, requests INTEGER NOT NULL, input INTEGER NOT NULL,
                 output INTEGER NOT NULL, cost REAL NOT NULL);",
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

    pub fn spend(&self, spent: &Spent) -> rusqlite::Result<()> {
        self.0.execute(
            "INSERT INTO usage VALUES (date('now', 'localtime'), ?1, ?2, ?3, ?4)
             ON CONFLICT (day) DO UPDATE SET requests = requests + ?1, input = input + ?2,
             output = output + ?3, cost = cost + ?4",
            params![spent.requests, spent.input, spent.output, spent.cost],
        )?;
        Ok(())
    }

    pub fn spending(&self) -> rusqlite::Result<Spending> {
        let since = |start: &str| {
            self.0.query_row(
                "SELECT coalesce(sum(requests), 0), coalesce(sum(input), 0),
                 coalesce(sum(output), 0), total(cost) FROM usage
                 WHERE day >= date('now', 'localtime', ?1)",
                [start],
                |r| {
                    Ok(Spent {
                        requests: r.get(0)?,
                        input: r.get(1)?,
                        output: r.get(2)?,
                        cost: r.get(3)?,
                    })
                },
            )
        };
        Ok(Spending {
            today: since("start of day")?,
            month: since("start of month")?,
        })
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
    fn usage_adds_up_within_the_day() {
        let store = Store::prepare(Connection::open_in_memory().unwrap()).unwrap();
        let spent = Spent {
            requests: 1,
            input: 100,
            output: 20,
            cost: 0.5,
        };
        store.spend(&spent).unwrap();
        store.spend(&spent).unwrap();
        let spending = store.spending().unwrap();
        assert_eq!(spending.today.input, 200);
        assert_eq!(spending.month.requests, 2);
    }

    #[test]
    fn what_was_said_can_be_recalled_and_forgotten() {
        let mut config = Config::default();
        config.recollect(Memory::Name("Nova".to_owned()));
        assert!(config.wake);
        config.recollect(Memory::Remember("I fly from Dublin".to_owned()));
        assert_eq!(
            config.recollect(Memory::Recall),
            "I remember: I fly from Dublin."
        );
        assert_eq!(
            config.recollect(Memory::Forget("dublin".to_owned())),
            "Forgotten."
        );
        assert!(config.preferences.is_empty());
    }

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
