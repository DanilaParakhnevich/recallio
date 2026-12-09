use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use recallio::db::Db;
use recallio::models::{now_secs, Grade};
use recallio::srs::{grade, SrsConfig};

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
        .add_card(
            deck_id,
            "hello",
            "привет",
            "hello",
            Some("/həˈloʊ/"),
            None,
            None,
            None,
        )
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

    let good = grade(&card, Grade::Good, now, &SrsConfig::default());
    assert_eq!(good.reps, 1);
    assert_eq!(good.interval, 1.0);
    assert!(good.due > now);

    let again = grade(&card, Grade::Again, now, &SrsConfig::default());
    assert_eq!(again.lapses, 1);
    assert!(again.due <= now + 600);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reset_card_clears_schedule() {
    let (db, dir) = temp_db();
    let deck_id = db.get_or_create_deck("Test").unwrap();
    let card_id = db
        .add_card(deck_id, "a", "b", "a", None, None, None, None)
        .unwrap();
    let card = db.get_card(card_id).unwrap();
    let upd = grade(&card, Grade::Good, now_secs(), &SrsConfig::default());
    db.set_schedule(
        card.id,
        upd.due,
        upd.interval,
        upd.ease,
        upd.reps,
        upd.lapses,
        upd.state,
    )
    .unwrap();
    assert!(db.get_card(card_id).unwrap().reps > 0);

    db.reset_card(card_id).unwrap();
    let reset = db.get_card(card_id).unwrap();
    assert_eq!(reset.reps, 0);
    assert_eq!(reset.interval, 0.0);
    assert!(reset.due <= now_secs() + 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reset_deck_affects_all_cards() {
    let (db, dir) = temp_db();
    let deck_id = db.get_or_create_deck("Test").unwrap();
    for w in ["a", "b", "c"] {
        db.add_card(deck_id, w, w, w, None, None, None, None)
            .unwrap();
    }
    let n = db.reset_deck(deck_id).unwrap();
    assert_eq!(n, 3);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn srs_config_roundtrip() {
    let cfg = SrsConfig {
        again_min: 3,
        hard_min: 30,
        good1_days: 2,
        good2_days: 5,
        easy_days: 9,
    };
    let mut store = std::collections::HashMap::new();
    cfg.save(|k, v| {
        store.insert(k.to_string(), v.to_string());
        Ok(())
    });
    let loaded = SrsConfig::load(|k| store.get(k).cloned());
    assert_eq!(loaded, cfg);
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

#[test]
fn wipe_removes_everything_but_settings() {
    let (db, dir) = temp_db();
    let deck_id = db.get_or_create_deck("Test").unwrap();
    db.add_card(deck_id, "a", "b", "a", None, None, None, None)
        .unwrap();
    db.set_setting("theme", "light").unwrap();
    std::fs::write(db.data_dir.join("media").join("pic.png"), b"png").unwrap();
    std::fs::write(db.data_dir.join("audio").join("word.mp3"), b"mp3").unwrap();

    db.wipe().unwrap();

    assert!(db.list_decks(now_secs()).is_empty());
    assert!(db.find_card_by_anki("guid|0").is_none());
    assert_eq!(db.get_setting("theme").as_deref(), Some("light"));
    let media_empty = std::fs::read_dir(db.data_dir.join("media"))
        .unwrap()
        .next()
        .is_none();
    let audio_empty = std::fs::read_dir(db.data_dir.join("audio"))
        .unwrap()
        .next()
        .is_none();
    assert!(media_empty && audio_empty);

    // The schema stays usable right after a wipe.
    let id = db.get_or_create_deck("Again").unwrap();
    db.add_card(id, "x", "y", "x", None, None, None, None)
        .unwrap();
    assert_eq!(db.list_decks(now_secs()).len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}
