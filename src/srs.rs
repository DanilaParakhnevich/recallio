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

/// A simplified SM-2 algorithm with Anki-style learning steps and four grades.
pub fn grade(card: &Card, g: Grade, now: i64) -> SrsUpdate {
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
            // Come back in 10 minutes.
            due = now + 600;
        }
        Grade::Hard => {
            ease = (ease - 0.15).max(1.3);
            reps += 1;
            interval = if interval <= 0.0 {
                0.5 // 12 hours
            } else {
                (interval * 1.2).max(interval + 0.5)
            };
            state = CardState::Review;
            due = now + (interval.max(0.1) * DAY) as i64;
        }
        Grade::Good => {
            reps += 1;
            interval = if reps <= 1 {
                1.0
            } else if reps == 2 {
                6.0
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
                4.0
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
