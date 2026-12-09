use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use crate::models::{Card, CardState, Deck, Grade};
use crate::srs::{self, SrsConfig, SrsUpdate};

const SCHEMA: &str = r#"
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS decks (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS cards (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    deck_id       INTEGER NOT NULL REFERENCES decks(id) ON DELETE CASCADE,
    front         TEXT NOT NULL,
    back          TEXT NOT NULL,
    word          TEXT NOT NULL,
    transcription TEXT,
    audio_file    TEXT,
    audio_lang    TEXT,
    due           INTEGER NOT NULL,
    interval      REAL NOT NULL,
    ease          REAL NOT NULL,
    reps          INTEGER NOT NULL,
    lapses        INTEGER NOT NULL,
    state         INTEGER NOT NULL,
    created_at    INTEGER NOT NULL,
    anki_guid     TEXT UNIQUE
);

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT
);

CREATE TABLE IF NOT EXISTS trans_cache (
    key            TEXT PRIMARY KEY,
    transcription  TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_cards_deck ON cards(deck_id);
CREATE INDEX IF NOT EXISTS idx_cards_due  ON cards(due);
"#;

pub struct Db {
    pub conn: Connection,
    pub data_dir: PathBuf,
}

impl Db {
    pub fn open(data_dir: &Path) -> Result<Db, String> {
        std::fs::create_dir_all(data_dir).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(data_dir.join("audio")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(data_dir.join("media")).map_err(|e| e.to_string())?;
        let conn = Connection::open(data_dir.join("recallio.db")).map_err(|e| e.to_string())?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| e.to_string())?;
        conn.pragma_update(None, "busy_timeout", 5000)
            .map_err(|e| e.to_string())?;
        conn.execute_batch(SCHEMA).map_err(|e| e.to_string())?;
        Ok(Db {
            conn,
            data_dir: data_dir.to_path_buf(),
        })
    }

    // ----- decks -----

    pub fn get_or_create_deck(&self, name: &str) -> Result<i64, String> {
        let name = name.trim();
        self.conn
            .execute(
                "INSERT OR IGNORE INTO decks (name, created_at) VALUES (?1, ?2)",
                params![name, crate::models::now_secs()],
            )
            .map_err(|e| e.to_string())?;
        self.conn
            .query_row("SELECT id FROM decks WHERE name = ?1", params![name], |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())
    }

    pub fn list_decks(&self, now: i64) -> Vec<Deck> {
        let mut stmt = match self.conn.prepare(
            "SELECT d.id, d.name,
                    (SELECT COUNT(*) FROM cards c WHERE c.deck_id = d.id AND c.due <= ?1) AS due,
                    (SELECT COUNT(*) FROM cards c WHERE c.deck_id = d.id) AS total
             FROM decks d ORDER BY d.name",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows = stmt.query_map(params![now], |r| {
            Ok(Deck {
                id: r.get(0)?,
                name: r.get(1)?,
                due: r.get(2)?,
                total: r.get(3)?,
            })
        });
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn delete_deck(&self, id: i64) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM decks WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Remove every deck, card, cached transcription and media/audio file.
    /// Settings are kept so the UI keeps its language and theme.
    pub fn wipe(&self) -> Result<(), String> {
        self.conn
            .execute_batch("DELETE FROM cards; DELETE FROM decks; DELETE FROM trans_cache;")
            .map_err(|e| e.to_string())?;
        for sub in ["media", "audio"] {
            let dir = self.data_dir.join(sub);
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    std::fs::remove_file(&path).map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }

    pub fn deck_name(&self, id: i64) -> Option<String> {
        self.conn
            .query_row("SELECT name FROM decks WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten()
    }

    // ----- cards -----

    #[allow(clippy::too_many_arguments)]
    pub fn add_card(
        &self,
        deck_id: i64,
        front: &str,
        back: &str,
        word: &str,
        transcription: Option<&str>,
        audio_file: Option<&str>,
        audio_lang: Option<&str>,
        anki_guid: Option<&str>,
    ) -> Result<i64, String> {
        let now = crate::models::now_secs();
        self.conn
            .execute(
                "INSERT INTO cards
                 (deck_id, front, back, word, transcription, audio_file, audio_lang,
                  due, interval, ease, reps, lapses, state, created_at, anki_guid)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, 2.5, 0, 0, 0, ?9, ?10)",
                params![
                    deck_id,
                    front,
                    back,
                    word,
                    transcription,
                    audio_file,
                    audio_lang,
                    now,
                    now,
                    anki_guid
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn get_card(&self, id: i64) -> Option<Card> {
        self.conn
            .query_row(
                "SELECT * FROM cards WHERE id = ?1",
                params![id],
                row_to_card,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn next_due(&self, deck_id: i64, now: i64) -> Option<Card> {
        self.conn
            .query_row(
                "SELECT * FROM cards WHERE deck_id = ?1 AND due <= ?2 ORDER BY due ASC, id ASC LIMIT 1",
                params![deck_id, now],
                row_to_card,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn list_cards(&self, deck_id: i64, search: &str) -> Vec<Card> {
        let sql = if search.trim().is_empty() {
            "SELECT * FROM cards WHERE deck_id = ?1 ORDER BY id DESC".to_string()
        } else {
            "SELECT * FROM cards WHERE deck_id = ?1 AND (front LIKE ?2 OR back LIKE ?2 OR word LIKE ?2) ORDER BY id DESC".to_string()
        };
        let mut stmt = match self.conn.prepare(&sql) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let like = format!("%{}%", search.trim());
        let rows = if search.trim().is_empty() {
            stmt.query_map(params![deck_id], row_to_card)
        } else {
            stmt.query_map(params![deck_id, like], row_to_card)
        };
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn count_cards_matching(&self, deck_id: i64, search: &str) -> i64 {
        let sql = if search.trim().is_empty() {
            "SELECT COUNT(*) FROM cards WHERE deck_id = ?1"
        } else {
            "SELECT COUNT(*) FROM cards WHERE deck_id = ?1 AND (front LIKE ?2 OR back LIKE ?2 OR word LIKE ?2)"
        };
        let like = format!("%{}%", search.trim());
        let res = if search.trim().is_empty() {
            self.conn.query_row(sql, params![deck_id], |r| r.get(0))
        } else {
            self.conn
                .query_row(sql, params![deck_id, like], |r| r.get(0))
        };
        res.unwrap_or(0)
    }

    pub fn list_cards_page(
        &self,
        deck_id: i64,
        search: &str,
        limit: i64,
        offset: i64,
    ) -> Vec<Card> {
        let sql = if search.trim().is_empty() {
            "SELECT * FROM cards WHERE deck_id = ?1 ORDER BY id DESC LIMIT ?2 OFFSET ?3".to_string()
        } else {
            "SELECT * FROM cards WHERE deck_id = ?1 AND (front LIKE ?2 OR back LIKE ?2 OR word LIKE ?2) ORDER BY id DESC LIMIT ?3 OFFSET ?4".to_string()
        };
        let mut stmt = match self.conn.prepare(&sql) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let like = format!("%{}%", search.trim());
        let rows = if search.trim().is_empty() {
            stmt.query_map(params![deck_id, limit, offset], row_to_card)
        } else {
            stmt.query_map(params![deck_id, like, limit, offset], row_to_card)
        };
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).collect(),
            Err(_) => Vec::new(),
        }
    }

    pub fn count_due(&self, deck_id: i64, now: i64) -> i64 {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM cards WHERE deck_id = ?1 AND due <= ?2",
                params![deck_id, now],
                |r| r.get(0),
            )
            .unwrap_or(0)
    }

    pub fn apply_grade(
        &self,
        card: &Card,
        g: Grade,
        now: i64,
        cfg: &SrsConfig,
    ) -> Result<SrsUpdate, String> {
        let u = srs::grade(card, g, now, cfg);
        self.conn
            .execute(
                "UPDATE cards SET due = ?1, interval = ?2, ease = ?3, reps = ?4, lapses = ?5, state = ?6 WHERE id = ?7",
                params![u.due, u.interval, u.ease, u.reps, u.lapses, u.state.to_i64(), card.id],
            )
            .map_err(|e| e.to_string())?;
        Ok(u)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_schedule(
        &self,
        id: i64,
        due: i64,
        interval: f64,
        ease: f64,
        reps: i64,
        lapses: i64,
        state: CardState,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE cards SET due = ?1, interval = ?2, ease = ?3, reps = ?4, lapses = ?5, state = ?6 WHERE id = ?7",
                params![due, interval, ease, reps, lapses, state.to_i64(), id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Reset a card's scheduling so it can be reviewed from scratch now.
    pub fn reset_card(&self, id: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE cards SET due = ?1, interval = 0, ease = 2.5, reps = 0,
                 lapses = 0, state = 0 WHERE id = ?2",
                params![crate::models::now_secs(), id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Reset every card of a deck; returns how many cards were reset.
    pub fn reset_deck(&self, deck_id: i64) -> Result<usize, String> {
        self.conn
            .execute(
                "UPDATE cards SET due = ?1, interval = 0, ease = 2.5, reps = 0,
                 lapses = 0, state = 0 WHERE deck_id = ?2",
                params![crate::models::now_secs(), deck_id],
            )
            .map_err(|e| e.to_string())
    }

    pub fn set_transcription(&self, id: i64, transcription: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE cards SET transcription = ?1 WHERE id = ?2",
                params![transcription, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_audio(&self, id: i64, audio_file: &str, audio_lang: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE cards SET audio_file = ?1, audio_lang = ?2 WHERE id = ?3",
                params![audio_file, audio_lang, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_card(&self, id: i64) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM cards WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn anki_guid_exists(&self, guid: &str) -> bool {
        self.find_card_by_anki(guid).is_some()
    }

    pub fn find_card_by_anki(&self, guid: &str) -> Option<i64> {
        self.conn
            .query_row(
                "SELECT id FROM cards WHERE anki_guid = ?1 LIMIT 1",
                params![guid],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn update_card_content(
        &self,
        id: i64,
        deck_id: i64,
        front: &str,
        back: &str,
        word: &str,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE cards SET deck_id = ?1, front = ?2, back = ?3, word = ?4 WHERE id = ?5",
                params![deck_id, front, back, word, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    // ----- settings -----

    pub fn get_setting(&self, key: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    // ----- transcription cache -----

    pub fn trans_cache_get(&self, key: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT transcription FROM trans_cache WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn trans_cache_set(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO trans_cache (key, transcription) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET transcription = excluded.transcription",
                params![key, value],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

fn row_to_card(row: &rusqlite::Row<'_>) -> rusqlite::Result<Card> {
    Ok(Card {
        id: row.get(0)?,
        deck_id: row.get(1)?,
        front: row.get(2)?,
        back: row.get(3)?,
        word: row.get(4)?,
        transcription: row.get(5)?,
        audio_file: row.get(6)?,
        audio_lang: row.get(7)?,
        due: row.get(8)?,
        interval: row.get(9)?,
        ease: row.get(10)?,
        reps: row.get(11)?,
        lapses: row.get(12)?,
        state: CardState::from_i64(row.get::<_, i64>(13)?),
        created_at: row.get(14)?,
        anki_guid: row.get(15)?,
    })
}
