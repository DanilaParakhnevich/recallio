use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use recallio::db::Db;
use recallio::models::{now_secs, Grade};
use recallio::srs::grade;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_db() -> (Db, PathBuf) {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "recallio_test_{}_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        n
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let db = Db::open(&dir).unwrap();
    (db, dir)
}

#[test]
fn deck_and_card_roundtrip() {
    let (db, dir) = temp_db();

    let deck_id = db.get_or_create_deck("Test").unwrap();
    assert_eq!(db.get_or_create_deck("Test").unwrap(), deck_id);

    let card_id = db
        .add_card(deck_id, "hello", "привет", "hello", Some("/həˈloʊ/"), None, None, None)
        .unwrap();

    let card = db.get_card(card_id).unwrap();
    assert_eq!(card.front, "hello");
    assert_eq!(card.word, "hello");
    assert_eq!(card.transcription.as_deref(), Some("/həˈloʊ/"));

    // New card is due immediately.
    assert!(db.next_due(deck_id, now_secs()).is_some());

    let decks = db.list_decks(now_secs());
    assert_eq!(decks.len(), 1);
    assert_eq!(decks[0].due, 1);
    assert_eq!(decks[0].total, 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn srs_moves_due_forward() {
    let (db, dir) = temp_db();
    let deck_id = db.get_or_create_deck("Test").unwrap();
    let card_id = db
        .add_card(deck_id, "a", "b", "a", None, None, None, None)
        .unwrap();
    let card = db.get_card(card_id).unwrap();
    let now = now_secs();

    let good = grade(&card, Grade::Good, now);
    assert_eq!(good.reps, 1);
    assert_eq!(good.interval, 1.0);
    assert!(good.due > now);

    let again = grade(&card, Grade::Again, now);
    assert_eq!(again.lapses, 1);
    assert!(again.due <= now + 600);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn anki_guid_dedup() {
    let (db, dir) = temp_db();
    let deck_id = db.get_or_create_deck("Test").unwrap();
    db.add_card(deck_id, "a", "b", "a", None, None, None, Some("guid|0"))
        .unwrap();
    assert!(db.anki_guid_exists("guid|0"));
    assert!(!db.anki_guid_exists("guid|1"));

    let _ = std::fs::remove_dir_all(&dir);
}
