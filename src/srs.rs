use crate::models::{Card, CardState, Grade};

/// Result of applying a review grade to a card.
pub struct SrsUpdate {
    pub due: i64,
    pub interval: f64,
    pub ease: f64,
    pub reps: i64,
    pub lapses: i64,
    pub state: CardState,
}

const DAY: f64 = 86_400.0;

/// User-tunable learning steps and first intervals (Anki-style defaults).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SrsConfig {
    /// Delay after «Again», minutes.
    pub again_min: i64,
    /// Delay after «Hard» on a fresh card, minutes.
    pub hard_min: i64,
    /// Interval after the first «Good», days.
    pub good1_days: i64,
    /// Interval after the second «Good», days.
    pub good2_days: i64,
    /// Interval after the first «Easy», days.
    pub easy_days: i64,
}

impl Default for SrsConfig {
    fn default() -> Self {
        Self {
            again_min: 10,
            hard_min: 12 * 60,
            good1_days: 1,
            good2_days: 6,
            easy_days: 4,
        }
    }
}

impl SrsConfig {
    pub fn load(get: impl Fn(&str) -> Option<String>) -> Self {
        let num = |key: &str, default: i64| {
            get(key)
                .and_then(|v| v.trim().parse::<i64>().ok())
                .unwrap_or(default)
        };
        let d = Self::default();
        Self {
            again_min: num("srs_again_min", d.again_min).clamp(1, 1440),
            hard_min: num("srs_hard_min", d.hard_min).clamp(1, 100_000),
            good1_days: num("srs_good1_days", d.good1_days).clamp(1, 3650),
            good2_days: num("srs_good2_days", d.good2_days).clamp(1, 3650),
            easy_days: num("srs_easy_days", d.easy_days).clamp(1, 3650),
        }
    }

    pub fn save(&self, mut set: impl FnMut(&str, &str) -> Result<(), String>) {
        let _ = set("srs_again_min", &self.again_min.to_string());
        let _ = set("srs_hard_min", &self.hard_min.to_string());
        let _ = set("srs_good1_days", &self.good1_days.to_string());
        let _ = set("srs_good2_days", &self.good2_days.to_string());
        let _ = set("srs_easy_days", &self.easy_days.to_string());
    }
}

/// A simplified SM-2 algorithm with Anki-style learning steps and four grades.
pub fn grade(card: &Card, g: Grade, now: i64, cfg: &SrsConfig) -> SrsUpdate {
    let mut ease = card.ease;
    let mut interval = card.interval;
    let mut reps = card.reps;
    let mut lapses = card.lapses;
    let state;
    let due;

    match g {
        Grade::Again => {
            lapses += 1;
            reps = 0;
            ease = (ease - 0.20).max(1.3);
            interval = 0.0;
            state = if card.state == CardState::New {
                CardState::Learning
            } else {
                CardState::Relearning
            };
            due = now + cfg.again_min * 60;
        }
        Grade::Hard => {
            ease = (ease - 0.15).max(1.3);
            reps += 1;
            interval = if interval <= 0.0 {
                cfg.hard_min as f64 / 1440.0
            } else {
                (interval * 1.2).max(interval + 0.5)
            };
            state = CardState::Review;
            due = now + (interval.max(0.1) * DAY) as i64;
        }
        Grade::Good => {
            reps += 1;
            interval = if reps <= 1 {
                cfg.good1_days as f64
            } else if reps == 2 {
                cfg.good2_days as f64
            } else {
                (interval * ease).max(1.0)
            };
            state = CardState::Review;
            due = now + (interval * DAY) as i64;
        }
        Grade::Easy => {
            ease += 0.15;
            reps += 1;
            interval = if reps <= 1 {
                cfg.easy_days as f64
            } else {
                (interval * ease * 1.3).max(interval + 1.0)
            };
            state = CardState::Review;
            due = now + (interval * DAY) as i64;
        }
    }

    SrsUpdate {
        due,
        interval,
        ease,
        reps,
        lapses,
        state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Card;

    fn card(state: CardState) -> Card {
        Card {
            id: 1,
            deck_id: 1,
            front: String::new(),
            back: String::new(),
            word: String::new(),
            transcription: None,
            audio_file: None,
            audio_lang: None,
            due: 0,
            interval: 0.0,
            ease: 2.5,
            reps: 0,
            lapses: 0,
            state,
            created_at: 0,
            anki_guid: None,
        }
    }

    #[test]
    fn respects_custom_steps() {
        let cfg = SrsConfig {
            again_min: 3,
            hard_min: 60,
            good1_days: 2,
            good2_days: 9,
            easy_days: 5,
        };
        let now = 1_600_000_000;
        let c = card(CardState::New);

        assert_eq!(grade(&c, Grade::Again, now, &cfg).due, now + 180);
        let good = grade(&c, Grade::Good, now, &cfg);
        assert_eq!(good.interval, 2.0);
        assert_eq!(good.due, now + 2 * 86_400);
        let easy = grade(&c, Grade::Easy, now, &cfg);
        assert_eq!(easy.interval, 5.0);
        let hard = grade(&c, Grade::Hard, now, &cfg);
        assert_eq!(hard.interval, 60.0 / 1440.0);
    }
}
