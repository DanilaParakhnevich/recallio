use std::time::{SystemTime, UNIX_EPOCH};

/// Current unix time in seconds.
pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardState {
    New,
    Learning,
    Review,
    Relearning,
}

impl CardState {
    pub fn to_i64(self) -> i64 {
        match self {
            CardState::New => 0,
            CardState::Learning => 1,
            CardState::Review => 2,
            CardState::Relearning => 3,
        }
    }

    pub fn from_i64(v: i64) -> Self {
        match v {
            1 => CardState::Learning,
            2 => CardState::Review,
            3 => CardState::Relearning,
            _ => CardState::New,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Deck {
    pub id: i64,
    pub name: String,
    pub due: i64,
    pub total: i64,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct Card {
    pub id: i64,
    pub deck_id: i64,
    pub front: String,
    pub back: String,
    pub word: String,
    pub transcription: Option<String>,
    pub audio_file: Option<String>,
    pub audio_lang: Option<String>,
    pub due: i64,
    pub interval: f64,
    pub ease: f64,
    pub reps: i64,
    pub lapses: i64,
    pub state: CardState,
    pub created_at: i64,
    pub anki_guid: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Grade {
    Again,
    Hard,
    Good,
    Easy,
}

impl Grade {
    pub fn label(self) -> &'static str {
        match self {
            Grade::Again => "Again",
            Grade::Hard => "Hard",
            Grade::Good => "Good",
            Grade::Easy => "Easy",
        }
    }
}
