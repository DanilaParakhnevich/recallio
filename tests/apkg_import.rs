use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use recallio::anki::import_apkg;
use recallio::db::Db;
use rusqlite::{params, Connection};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

const CRT: i64 = 1_600_000_000;

const SCHEMA: &str = r#"
CREATE TABLE col (id INTEGER PRIMARY KEY, crt INTEGER, models TEXT, decks TEXT);
CREATE TABLE notes (
    id INTEGER PRIMARY KEY, guid TEXT, mid INTEGER, mod INTEGER, usn INTEGER,
    tags TEXT, flds TEXT, sfld TEXT, csum INTEGER, flags INTEGER, data TEXT
);
CREATE TABLE cards (
    id INTEGER PRIMARY KEY, nid INTEGER, did INTEGER, ord INTEGER, mod INTEGER,
    usn INTEGER, type INTEGER, queue INTEGER, due INTEGER, ivl INTEGER,
    factor INTEGER, reps INTEGER, lapses INTEGER, left INTEGER, odue INTEGER, odid INTEGER
);
"#;

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "recallio_apkg_{}_{}_{}_{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        n
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png_bytes() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([220, 40, 60, 255]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

fn build_apkg(dir: &Path) -> PathBuf {
    let models = r#"{
        "1": {
            "id": 1,
            "name": "Basic",
            "type": 0,
            "flds": [{"name": "Front", "ord": 0}, {"name": "Back", "ord": 1}],
            "tmpls": [{"qfmt": "{{Front}}", "afmt": "{{FrontSide}}<hr id=answer>{{Back}}"}]
        }
    }"#;
    let decks = r#"{"1": {"id": 1, "name": "Pictures"}}"#;

    let sqlite_path = dir.join("collection.anki2");
    {
        let conn = Connection::open(&sqlite_path).unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO col (id, crt, models, decks) VALUES (1, ?1, ?2, ?3)",
            params![CRT, models, decks],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data)
             VALUES (10, 'guid-pic', 1, 0, 0, '', ?1, '', 0, 0, '')",
            params!["<div>Hello</div><img src=\"pic.png\">cat\u{1f}кот"],
        )
        .unwrap();
        // New card.
        conn.execute(
            "INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, due, ivl, factor, reps, lapses)
             VALUES (100, 10, 1, 0, 0, 0, 0, 0, 1, 0, 2500, 0, 0)",
            [],
        )
        .unwrap();
        // Review card due 5 days after collection creation.
        conn.execute(
            "INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, due, ivl, factor, reps, lapses)
             VALUES (101, 10, 1, 1, 0, 0, 2, 2, 5, 10, 2500, 7, 0)",
            [],
        )
        .unwrap();
    }

    let apkg_path = dir.join("deck.apkg");
    let file = std::fs::File::create(&apkg_path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default();
    zip.start_file("collection.anki2", opts).unwrap();
    zip.write_all(&std::fs::read(&sqlite_path).unwrap())
        .unwrap();
    zip.start_file("media", opts).unwrap();
    zip.write_all(br#"{"0": "pic.png"}"#).unwrap();
    zip.start_file("0", opts).unwrap();
    zip.write_all(&png_bytes()).unwrap();
    zip.finish().unwrap();
    apkg_path
}

#[test]
fn imports_pictures_and_reschedules() {
    let apkg_dir = temp_dir("pkg");
    let apkg = build_apkg(&apkg_dir);

    let data_dir = temp_dir("data");
    let db = Db::open(&data_dir).unwrap();

    let first = import_apkg(&db, &apkg).unwrap();
    assert_eq!(first.cards, 2, "both cards should be imported");
    assert_eq!(first.updated, 0);
    assert_eq!(first.decks, 1);
    assert_eq!(first.media, 1, "picture should be extracted");
    let deck_id = first.first_deck.expect("first deck");

    assert!(data_dir.join("media").join("pic.png").exists());

    let cards = db.list_cards(deck_id, "");
    assert_eq!(cards.len(), 2);
    let pic = cards
        .iter()
        .find(|c| c.front.contains("<img"))
        .expect("card keeps the image tag");
    assert!(pic.front.contains(r#"<img src="pic.png">"#));
    assert_eq!(pic.word, "Hello cat");

    let review = cards
        .iter()
        .find(|c| c.anki_guid.as_deref() == Some("guid-pic|1"))
        .expect("review card");
    assert_eq!(review.due, CRT + 5 * 86_400);
    assert!(
        !review.back.contains("Hello"),
        "answer must not repeat the question: {}",
        review.back
    );

    // Re-import updates instead of duplicating, so old broken text is fixed.
    let second = import_apkg(&db, &apkg).unwrap();
    assert_eq!(second.cards, 0);
    assert_eq!(second.updated, 2);
    assert_eq!(db.list_cards(deck_id, "").len(), 2);

    let _ = std::fs::remove_dir_all(&apkg_dir);
    let _ = std::fs::remove_dir_all(&data_dir);
}
