use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;

use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::db::Db;
use crate::models::{now_secs, CardState};
use crate::richtext::{parse, plain_text, sanitize_media_name, Segment};

pub struct ImportResult {
    pub decks: usize,
    pub cards: usize,
    pub updated: usize,
    pub skipped: usize,
    pub media: usize,
    pub first_deck: Option<i64>,
}

/// Import an Anki `.apkg` package into the local database.
pub fn import_apkg(db: &Db, path: &Path) -> Result<ImportResult, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;

    // Anki stores its package format version in a protobuf `meta` entry.
    // Packages without it are legacy (schema 11); version 3 uses a zstd-
    // compressed schema-18 collection. See anki/rslib
    // `import_export/package/meta.rs`.
    let version = read_zip_file(&mut zip, "meta").and_then(|b| parse_meta_version(&b));
    if version == Some(0) {
        return Err(
            "this package was created by a newer Anki version than this app \
                    can read. Re-export it with 'Support older versions of Anki' enabled."
                .to_string(),
        );
    }
    let latest = version == Some(3);

    let coll_bytes = read_collection(&mut zip, version)?;

    let media_map = read_zip_file(&mut zip, "media").and_then(|b| decode_media_map(&b, latest));

    let media = extract_media(db, &mut zip, media_map.as_ref(), latest);

    // rusqlite needs a real file, so dump the collection to a temp file.
    let tmp = std::env::temp_dir().join(format!(
        "recallio_import_{}_{}.anki2",
        std::process::id(),
        now_secs()
    ));
    std::fs::write(&tmp, &coll_bytes).map_err(|e| e.to_string())?;

    let result = (|| {
        let conn = Connection::open(&tmp).map_err(|e| e.to_string())?;
        import_collection(&conn, db, media)
    })();

    let _ = std::fs::remove_file(&tmp);
    result
}

fn read_collection(
    zip: &mut zip::ZipArchive<std::fs::File>,
    version: Option<u64>,
) -> Result<Vec<u8>, String> {
    let preferred: &[&str] = match version {
        Some(3) => &[
            "collection.anki21b",
            "collection.anki21",
            "collection.anki2",
        ],
        _ => &[
            "collection.anki21",
            "collection.anki2",
            "collection.anki21b",
        ],
    };
    for name in preferred {
        if let Some(bytes) = read_zip_file(zip, name) {
            return if is_zstd(&bytes) {
                zstd::stream::decode_all(&bytes[..])
                    .map_err(|e| format!("cannot decompress {name}: {e}"))
            } else {
                Ok(bytes)
            };
        }
    }
    Err("the package has no collection.anki2 / collection.anki21 / collection.anki21b".into())
}

/// The package `meta` entry is a protobuf with `Version version = 1`.
fn parse_meta_version(bytes: &[u8]) -> Option<u64> {
    let fields = pb_fields(bytes)?;
    fields
        .iter()
        .find(|(num, _, _)| *num == 1)
        .map(|(_, val, _)| *val)
}

fn is_zstd(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[..4] == [0x28, 0xB5, 0x2F, 0xFD]
}

fn import_collection(conn: &Connection, db: &Db, media: usize) -> Result<ImportResult, String> {
    if !table_exists(conn, "cards")? {
        return Err("this file does not contain an Anki collection (no `cards` table)".to_string());
    }

    // Schema 11 keeps notetypes/decks as JSON in `col`; since schema 15 they
    // live in dedicated tables with protobuf blobs (see anki/rslib
    // storage/upgrades/schema15_upgrade.sql). Fall back to the tables when
    // the JSON was emptied.
    let (models, decks, crt) = if table_exists(conn, "col")? {
        let (models_json, decks_json, crt): (String, String, i64) = conn
            .query_row("SELECT models, decks, crt FROM col LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(|e| format!("cannot read Anki collection: {e}"))?;
        let mut models = parse_models(&models_json);
        if models.is_empty() {
            models = models_from_tables(conn).unwrap_or_default();
        }
        let mut decks = parse_decks(&decks_json);
        if decks.is_empty() {
            decks = decks_from_tables(conn).unwrap_or_default();
        }
        (models, decks, crt)
    } else {
        (
            models_from_tables(conn).unwrap_or_default(),
            decks_from_tables(conn).unwrap_or_default(),
            now_secs() - 30 * 86_400,
        )
    };

    if models.is_empty() {
        return Err("this package uses a collection format not supported yet \
                    (no note types found). Re-export it with 'Support older versions of Anki' enabled."
            .to_string());
    }

    let mut result = ImportResult {
        decks: 0,
        cards: 0,
        updated: 0,
        skipped: 0,
        media,
        first_deck: None,
    };
    let now = now_secs();
    let mut used_decks: HashSet<i64> = HashSet::new();
    let mut deck_ids: HashMap<i64, i64> = HashMap::new();

    let mut stmt = conn
        .prepare(
            "SELECT c.id, c.nid, c.did, c.ord, c.due, c.ivl, c.factor, c.reps, c.lapses, c.queue, c.type,
                    n.flds, n.guid, n.mid
             FROM cards c JOIN notes n ON c.nid = n.id",
        )
        .map_err(|e| format!("cannot read Anki cards: {e}"))?;

    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(2)?,     // did
                r.get::<_, i64>(3)?,     // ord
                r.get::<_, i64>(4)?,     // due
                r.get::<_, i64>(5)?,     // ivl
                r.get::<_, i64>(6)?,     // factor
                r.get::<_, i64>(7)?,     // reps
                r.get::<_, i64>(8)?,     // lapses
                r.get::<_, i64>(9)?,     // queue
                r.get::<_, i64>(10)?,    // type
                r.get::<_, String>(11)?, // flds
                r.get::<_, String>(12)?, // guid
                r.get::<_, i64>(13)?,    // mid
            ))
        })
        .map_err(|e| format!("cannot read Anki cards: {e}"))?;

    for row in rows {
        let (did, ord, due, ivl, factor, reps, lapses, queue, typ, flds, guid, mid) = match row {
            Ok(v) => v,
            Err(_) => {
                result.skipped += 1;
                continue;
            }
        };

        let model = match models.get(&mid) {
            Some(m) => m,
            None => {
                result.skipped += 1;
                continue;
            }
        };

        let fields = fields_map(&model.fld_names, &flds);
        let ord = ord.max(0) as usize;

        let (qfmt, afmt) = model
            .tmpls
            .get(ord)
            .cloned()
            .or_else(|| model.tmpls.first().cloned())
            .unwrap_or_default();

        let (front_html, back_html, word) = if model.is_cloze {
            let source = model
                .fld_names
                .iter()
                .filter_map(|n| fields.get(n))
                .find(|v| v.contains("{{c"))
                .cloned()
                .or_else(|| model.fld_names.first().and_then(|n| fields.get(n)).cloned())
                .unwrap_or_default();
            let front = render_template(&qfmt, &fields, None, ord, false);
            let back = render_template(&afmt, &fields, None, ord, true);
            let word = plain_text(&cloze_answer(&source, ord));
            (front, back, word)
        } else {
            let front = render_template(&qfmt, &fields, None, ord, false);
            // The review screen keeps the question visible, so `{{FrontSide}}`
            // is left out of the answer to avoid showing the question twice.
            let mut back = render_template(&afmt, &fields, None, ord, false);
            if plain_text(&back).trim().is_empty() {
                back = render_template(&afmt, &fields, Some(&front), ord, false);
            }
            let word = pick_word(&model.fld_names, &fields);
            (front, back, word)
        };

        let front = front_html.trim().to_string();
        let back = back_html.trim().to_string();
        if front.is_empty() && back.is_empty() {
            result.skipped += 1;
            continue;
        }

        let akey = format!("{}|{}", guid, ord);

        let deck_id = match deck_ids.get(&did) {
            Some(id) => *id,
            None => {
                let name = decks
                    .get(&did)
                    .map(|n| n.split("::").next().unwrap_or(n).trim().to_string())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "Imported".to_string());
                match db.get_or_create_deck(&name) {
                    Ok(id) => {
                        deck_ids.insert(did, id);
                        id
                    }
                    Err(_) => {
                        result.skipped += 1;
                        continue;
                    }
                }
            }
        };

        let sched = if queue < 0 {
            // Suspended/buried: keep the content browsable but out of rotation.
            (
                4_102_444_800, // 2100-01-01
                ivl.max(0) as f64,
                (factor.max(1300) as f64) / 1000.0,
                reps,
                lapses,
                CardState::New,
            )
        } else {
            map_srs(typ, due, ivl, factor, reps, lapses, crt, now)
        };

        if let Some(card_id) = db.find_card_by_anki(&akey) {
            let _ = db.update_card_content(card_id, deck_id, &front, &back, &word);
            let _ = db.set_schedule(
                card_id, sched.0, sched.1, sched.2, sched.3, sched.4, sched.5,
            );
            used_decks.insert(did);
            if result.first_deck.is_none() {
                result.first_deck = Some(deck_id);
            }
            result.updated += 1;
            continue;
        }

        let card_id =
            match db.add_card(deck_id, &front, &back, &word, None, None, None, Some(&akey)) {
                Ok(id) => id,
                Err(_) => {
                    result.skipped += 1;
                    continue;
                }
            };

        let _ = db.set_schedule(
            card_id, sched.0, sched.1, sched.2, sched.3, sched.4, sched.5,
        );

        used_decks.insert(did);
        if result.first_deck.is_none() {
            result.first_deck = Some(deck_id);
        }
        result.cards += 1;
    }

    // Leftover empty subdecks from imports made before subdecks were merged
    // into their top-level deck.
    let roots: HashSet<String> = decks
        .values()
        .filter_map(|n| n.split("::").next().map(|r| r.trim().to_string()))
        .collect();
    for d in db.list_decks(now) {
        let root = d.name.split("::").next().unwrap_or("").trim();
        if d.total == 0 && d.name.contains("::") && roots.contains(root) {
            let _ = db.delete_deck(d.id);
        }
    }

    result.decks = used_decks.len();
    Ok(result)
}

// ---- helpers ----

fn read_zip_file<R: Read + std::io::Seek>(
    zip: &mut zip::ZipArchive<R>,
    name: &str,
) -> Option<Vec<u8>> {
    let mut f = zip.by_name(name).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn parse_media(json: &str) -> Option<HashMap<String, String>> {
    let v: Value = serde_json::from_str(json).ok()?;
    let obj = v.as_object()?;
    let mut map = HashMap::new();
    for (k, val) in obj {
        if let Some(fname) = val.as_str() {
            map.insert(k.clone(), fname.to_string());
        } else if let Some(fname) = val.get("name").and_then(|v| v.as_str()) {
            // Newer packages may store entries as objects.
            map.insert(k.clone(), fname.to_string());
        }
    }
    Some(map)
}

/// Newer packages store the media list as zstd-compressed protobuf
/// (`MediaEntries`), with files inside the zip named by their index.
fn decode_media_map(bytes: &[u8], latest: bool) -> Option<HashMap<String, String>> {
    let data = if latest || is_zstd(bytes) {
        zstd::stream::decode_all(bytes).ok()?
    } else {
        bytes.to_vec()
    };
    if data.first() == Some(&b'{') {
        return parse_media(&String::from_utf8_lossy(&data));
    }
    parse_media_entries(&data)
}

fn parse_media_entries(bytes: &[u8]) -> Option<HashMap<String, String>> {
    let entries = pb_fields(bytes)?;
    let mut map = HashMap::new();
    let mut index = 0usize;
    for (num, _, data) in entries {
        if num != 1 {
            continue;
        }
        let fields = pb_fields(data)?;
        let mut name = None;
        let mut legacy_index = None;
        for (n, val, d) in fields {
            match n {
                1 => name = Some(String::from_utf8_lossy(d).to_string()),
                255 => legacy_index = Some(val),
                _ => {}
            }
        }
        if let Some(name) = name {
            let key = legacy_index
                .map(|v| v.to_string())
                .unwrap_or_else(|| index.to_string());
            map.insert(key, name);
        }
        index += 1;
    }
    Some(map)
}

fn extract_media(
    db: &Db,
    zip: &mut zip::ZipArchive<std::fs::File>,
    media: Option<&HashMap<String, String>>,
    latest: bool,
) -> usize {
    let map = match media {
        Some(m) => m,
        None => return 0,
    };
    let media_dir = db.data_dir.join("media");
    if std::fs::create_dir_all(&media_dir).is_err() {
        return 0;
    }
    let mut count = 0;
    for i in 0..zip.len() {
        let mut f = match zip.by_index(i) {
            Ok(f) => f,
            Err(_) => continue,
        };
        let entry_name = match f.name() {
            Ok(n) => n.to_string(),
            Err(_) => continue,
        };
        if let Some(real) = map.get(&entry_name) {
            let safe = sanitize_media_name(real);
            if safe.is_empty() {
                continue;
            }
            let out = media_dir.join(&safe);
            if out.exists() {
                continue;
            }
            let mut buf = Vec::new();
            if f.read_to_end(&mut buf).is_err() {
                continue;
            }
            if latest || is_zstd(&buf) {
                buf = match zstd::stream::decode_all(&buf[..]) {
                    Ok(b) => b,
                    Err(_) => continue,
                };
            }
            if std::fs::write(&out, &buf).is_ok() {
                count += 1;
            }
        }
    }
    count
}

// ---- minimal protobuf reader (only what the package format needs) ----

/// Decode protobuf fields into (field number, varint value, length-delimited
/// bytes). Other wire types are skipped.
fn pb_fields(mut b: &[u8]) -> Option<Vec<(u32, u64, &[u8])>> {
    let mut out = Vec::new();
    while !b.is_empty() {
        let (key, n) = pb_varint(b)?;
        b = &b[n..];
        let num = (key >> 3) as u32;
        match key & 7 {
            0 => {
                let (val, n) = pb_varint(b)?;
                b = &b[n..];
                out.push((num, val, &[][..]));
            }
            2 => {
                let (len, n) = pb_varint(b)?;
                b = &b[n..];
                let len = len as usize;
                if b.len() < len {
                    return None;
                }
                out.push((num, 0, &b[..len]));
                b = &b[len..];
            }
            1 => {
                if b.len() < 8 {
                    return None;
                }
                b = &b[8..];
            }
            5 => {
                if b.len() < 4 {
                    return None;
                }
                b = &b[4..];
            }
            _ => return None,
        }
    }
    Some(out)
}

fn pb_varint(mut b: &[u8]) -> Option<(u64, usize)> {
    let mut val = 0u64;
    for i in 0..10 {
        let byte = *b.first()?;
        b = &b[1..];
        val |= ((byte & 0x7f) as u64) << (7 * i);
        if byte & 0x80 == 0 {
            return Some((val, i + 1));
        }
    }
    None
}

fn parse_models(json: &str) -> HashMap<i64, AnkiModel> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let mut map = HashMap::new();
    match v {
        Value::Array(arr) => {
            for item in arr {
                if let Some(m) = parse_model(&item) {
                    map.insert(m.id, m);
                }
            }
        }
        Value::Object(obj) => {
            for (_, item) in obj {
                if let Some(m) = parse_model(&item) {
                    map.insert(m.id, m);
                }
            }
        }
        _ => {}
    }
    map
}

struct AnkiModel {
    id: i64,
    fld_names: Vec<String>,
    tmpls: Vec<(String, String)>,
    is_cloze: bool,
}

fn parse_model(v: &Value) -> Option<AnkiModel> {
    let id = v.get("id")?.as_i64()?;
    let fld_names = v
        .get("flds")?
        .as_array()?
        .iter()
        .filter_map(|f| f.get("name")?.as_str().map(|s| s.to_string()))
        .collect();
    let tmpls = v
        .get("tmpls")?
        .as_array()?
        .iter()
        .map(|t| {
            (
                t.get("qfmt")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                t.get("afmt")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
            )
        })
        .collect();
    let is_cloze = v.get("type").and_then(|x| x.as_i64()).unwrap_or(0) == 1;
    Some(AnkiModel {
        id,
        fld_names,
        tmpls,
        is_cloze,
    })
}

fn parse_decks(json: &str) -> HashMap<i64, String> {
    let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    let mut map = HashMap::new();
    if let Some(obj) = v.as_object() {
        for (_, d) in obj {
            if let (Some(id), Some(name)) = (
                d.get("id").and_then(|x| x.as_i64()),
                d.get("name").and_then(|x| x.as_str()),
            ) {
                map.insert(id, name.to_string());
            }
        }
    }
    map
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool, String> {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |_| Ok(true),
    )
    .optional()
    .map(|o| o.unwrap_or(false))
    .map_err(|e| e.to_string())
}

/// Schema 15+ stores notetypes in `notetypes` / `fields` / `templates`
/// tables; template formats and the cloze flag are protobuf fields.
fn models_from_tables(conn: &Connection) -> Option<HashMap<i64, AnkiModel>> {
    if !table_exists(conn, "notetypes").ok()? {
        return None;
    }
    let mut models: HashMap<i64, AnkiModel> = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT id, config FROM notetypes").ok()?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .ok()?;
        for (id, config) in rows.flatten() {
            let is_cloze = parse_notetype_kind(&config) == 1;
            models.insert(
                id,
                AnkiModel {
                    id,
                    fld_names: Vec::new(),
                    tmpls: Vec::new(),
                    is_cloze,
                },
            );
        }
    }
    if let Ok(mut stmt) = conn.prepare("SELECT ntid, name FROM fields ORDER BY ntid, ord") {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        {
            for (ntid, name) in rows.flatten() {
                if let Some(m) = models.get_mut(&ntid) {
                    m.fld_names.push(name);
                }
            }
        }
    }
    if let Ok(mut stmt) = conn.prepare("SELECT ntid, config FROM templates ORDER BY ntid, ord") {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))
        {
            for (ntid, config) in rows.flatten() {
                if let Some(m) = models.get_mut(&ntid) {
                    m.tmpls.push(parse_template_formats(&config));
                }
            }
        }
    }
    models.retain(|_, m| !m.fld_names.is_empty());
    if models.is_empty() {
        None
    } else {
        Some(models)
    }
}

fn decks_from_tables(conn: &Connection) -> Option<HashMap<i64, String>> {
    if !table_exists(conn, "decks").ok()? {
        return None;
    }
    let mut stmt = conn.prepare("SELECT id, name FROM decks").ok()?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .ok()?;
    let map: HashMap<i64, String> = rows.flatten().collect();
    if map.is_empty() {
        None
    } else {
        Some(map)
    }
}

fn parse_notetype_kind(config: &[u8]) -> u64 {
    pb_fields(config)
        .and_then(|fields| {
            fields
                .into_iter()
                .find(|(num, _, _)| *num == 1)
                .map(|(_, val, _)| val)
        })
        .unwrap_or(0)
}

fn parse_template_formats(config: &[u8]) -> (String, String) {
    let mut qfmt = String::new();
    let mut afmt = String::new();
    if let Some(fields) = pb_fields(config) {
        for (num, _, data) in fields {
            let text = String::from_utf8_lossy(data).to_string();
            match num {
                1 => qfmt = text,
                2 => afmt = text,
                _ => {}
            }
        }
    }
    (qfmt, afmt)
}

/// Split Anki's field blob (joined with 0x1f) into a name -> value map.
fn fields_map(names: &[String], flds: &str) -> HashMap<String, String> {
    let parts: Vec<&str> = flds.split('\u{1f}').collect();
    let mut map = HashMap::new();
    for (i, name) in names.iter().enumerate() {
        let val = parts.get(i).copied().unwrap_or("").to_string();
        map.insert(name.clone(), val);
    }
    map
}

/// Pick the field to use for audio/transcription. Anki models have no fixed
/// convention, so common "word" field names win and the last field is the
/// fallback.
fn pick_word(names: &[String], fields: &HashMap<String, String>) -> String {
    const CANDIDATES: &[&str] = &[
        "word",
        "expression",
        "term",
        "front",
        "question",
        "text",
        "phrase",
    ];
    for cand in CANDIDATES {
        for name in names {
            if name.eq_ignore_ascii_case(cand) {
                if let Some(v) = fields.get(name) {
                    let plain = plain_text(v);
                    if !plain.trim().is_empty() {
                        return plain;
                    }
                }
            }
        }
    }
    names
        .last()
        .and_then(|n| fields.get(n))
        .map(|s| plain_text(s))
        .unwrap_or_default()
}

/// Map Anki card scheduling onto our SRS state.
#[allow(clippy::too_many_arguments)]
fn map_srs(
    typ: i64,
    due: i64,
    ivl: i64,
    factor: i64,
    reps: i64,
    lapses: i64,
    crt: i64,
    now: i64,
) -> (i64, f64, f64, i64, i64, CardState) {
    let ease = (factor.max(1300) as f64) / 1000.0;
    match typ {
        2 => {
            // Review: `due` is a day number counted from the collection creation.
            let d = crt + due.max(0) * 86_400;
            (d, ivl.max(1) as f64, ease, reps, lapses, CardState::Review)
        }
        1 | 3 => {
            // Learning/relearning: `due` is a unix timestamp in the v2 scheduler.
            let d = if due > 1_000_000_000 {
                due
            } else if ivl < 0 {
                now + (-ivl).max(60)
            } else {
                now + 600
            };
            let state = if typ == 3 {
                CardState::Relearning
            } else {
                CardState::Learning
            };
            (d, 0.0, ease, reps, lapses, state)
        }
        _ => (now, 0.0, 2.5, 0, 0, CardState::New),
    }
}

// ---- template rendering ----

enum Tok {
    Text(String),
    Var(String),
    Cloze(String),
    FrontSide,
    Sec(String),
    Inv(String),
    End(String),
}

fn tokenize(s: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(pos) = rest.find("{{") {
        if pos > 0 {
            out.push(Tok::Text(rest[..pos].to_string()));
        }
        let after = &rest[pos + 2..];
        if let Some(rel) = after.find("}}") {
            let tag = after[..rel].trim().to_string();
            rest = &after[rel + 2..];
            if let Some(x) = tag.strip_prefix('#') {
                out.push(Tok::Sec(x.trim().to_string()));
            } else if let Some(x) = tag.strip_prefix('^') {
                out.push(Tok::Inv(x.trim().to_string()));
            } else if let Some(x) = tag.strip_prefix('/') {
                out.push(Tok::End(x.trim().to_string()));
            } else if tag.eq_ignore_ascii_case("FrontSide") {
                out.push(Tok::FrontSide);
            } else if let Some(field) = tag.strip_prefix("cloze:") {
                out.push(Tok::Cloze(field.trim().to_string()));
            } else if let Some(field) = tag.strip_prefix("text:") {
                out.push(Tok::Var(field.trim().to_string()));
            } else {
                out.push(Tok::Var(tag));
            }
        } else {
            // malformed: no closing }}
            out.push(Tok::Text(rest.to_string()));
            return out;
        }
    }
    if !rest.is_empty() {
        out.push(Tok::Text(rest.to_string()));
    }
    out
}

fn render_template(
    tmpl: &str,
    fields: &HashMap<String, String>,
    front: Option<&str>,
    ord: usize,
    reveal: bool,
) -> String {
    let tokens = tokenize(tmpl);
    let mut out = String::new();
    render_tokens(&tokens, fields, front.unwrap_or(""), ord, reveal, &mut out);
    out
}

fn render_tokens(
    tokens: &[Tok],
    fields: &HashMap<String, String>,
    front: &str,
    ord: usize,
    reveal: bool,
    out: &mut String,
) {
    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Text(s) => out.push_str(s),
            Tok::Var(name) => {
                if let Some(v) = fields.get(name) {
                    out.push_str(v);
                }
            }
            Tok::Cloze(name) => {
                if let Some(v) = fields.get(name) {
                    out.push_str(&render_cloze(v, ord, reveal));
                }
            }
            Tok::FrontSide => out.push_str(front),
            Tok::Sec(name) => {
                let (inner, next) = find_section(tokens, i);
                let show = fields
                    .get(name)
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false);
                if show {
                    render_tokens(inner, fields, front, ord, reveal, out);
                }
                i = next;
                continue;
            }
            Tok::Inv(name) => {
                let (inner, next) = find_section(tokens, i);
                let show = fields
                    .get(name)
                    .map(|v| v.trim().is_empty())
                    .unwrap_or(true);
                if show {
                    render_tokens(inner, fields, front, ord, reveal, out);
                }
                i = next;
                continue;
            }
            Tok::End(_) => {}
        }
        i += 1;
    }
}

fn find_section(tokens: &[Tok], start: usize) -> (&[Tok], usize) {
    let name = match &tokens[start] {
        Tok::Sec(n) | Tok::Inv(n) => n.clone(),
        _ => return (&[], start + 1),
    };
    let mut depth = 1;
    let mut i = start + 1;
    while i < tokens.len() {
        match &tokens[i] {
            Tok::Sec(n) | Tok::Inv(n) if *n == name => depth += 1,
            Tok::End(n) if *n == name => {
                depth -= 1;
                if depth == 0 {
                    return (&tokens[start + 1..i], i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    (&tokens[start + 1..], tokens.len())
}

// ---- cloze ----

/// Render a cloze field: the active deletion (`{{c1::...}}`) is hidden on the
/// question side and revealed on the answer side.
fn render_cloze(source: &str, ord: usize, reveal: bool) -> String {
    let re = Regex::new(r"(?s)\{\{c(\d+)::(.*?)(?:::(.*?))?\}\}").unwrap();
    re.replace_all(source, |caps: &regex::Captures<'_>| {
        let n: usize = caps[1].parse().unwrap_or(0);
        let content = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        if n == ord + 1 && !reveal {
            "[…]".to_string()
        } else {
            content.to_string()
        }
    })
    .to_string()
}

fn cloze_answer(source: &str, ord: usize) -> String {
    let re = Regex::new(r"(?s)\{\{c(\d+)::(.*?)(?:::(.*?))?\}\}").unwrap();
    for caps in re.captures_iter(source) {
        let n: usize = caps[1].parse().unwrap_or(0);
        if n == ord + 1 {
            if let Some(m) = caps.get(2) {
                return m.as_str().to_string();
            }
        }
    }
    String::new()
}

// ---- export ----

/// Schema 11 is what every Anki version (desktop, mobile, AnkiWeb) can still
/// open, so an export in this shape imports without "newer Anki required"
/// errors. Mirrors anki/rslib `storage/schema11.sql`.
const EXPORT_SCHEMA: &str = r#"
CREATE TABLE col (
    id INTEGER PRIMARY KEY, crt INTEGER NOT NULL, mod INTEGER NOT NULL,
    scm INTEGER NOT NULL, ver INTEGER NOT NULL, dty INTEGER NOT NULL,
    usn INTEGER NOT NULL, ls INTEGER NOT NULL, conf TEXT NOT NULL,
    models TEXT NOT NULL, decks TEXT NOT NULL, dconf TEXT NOT NULL, tags TEXT NOT NULL
);
CREATE TABLE notes (
    id INTEGER PRIMARY KEY, guid TEXT NOT NULL, mid INTEGER NOT NULL,
    mod INTEGER NOT NULL, usn INTEGER NOT NULL, tags TEXT NOT NULL,
    flds TEXT NOT NULL, sfld INTEGER NOT NULL, csum INTEGER NOT NULL,
    flags INTEGER NOT NULL, data TEXT NOT NULL
);
CREATE TABLE cards (
    id INTEGER PRIMARY KEY, nid INTEGER NOT NULL, did INTEGER NOT NULL,
    ord INTEGER NOT NULL, mod INTEGER NOT NULL, usn INTEGER NOT NULL,
    type INTEGER NOT NULL, queue INTEGER NOT NULL, due INTEGER NOT NULL,
    ivl INTEGER NOT NULL, factor INTEGER NOT NULL, reps INTEGER NOT NULL,
    lapses INTEGER NOT NULL, left INTEGER NOT NULL, odue INTEGER NOT NULL,
    odid INTEGER NOT NULL, flags INTEGER NOT NULL, data TEXT NOT NULL
);
CREATE TABLE revlog (
    id INTEGER PRIMARY KEY, cid INTEGER NOT NULL, usn INTEGER NOT NULL,
    ease INTEGER NOT NULL, ivl INTEGER NOT NULL, lastIvl INTEGER NOT NULL,
    factor INTEGER NOT NULL, time INTEGER NOT NULL, type INTEGER NOT NULL
);
CREATE TABLE graves (usn INTEGER NOT NULL, oid INTEGER NOT NULL, type INTEGER NOT NULL);
CREATE INDEX ix_notes_usn ON notes (usn);
CREATE INDEX ix_cards_usn ON cards (usn);
CREATE INDEX ix_revlog_usn ON revlog (usn);
CREATE INDEX ix_cards_nid ON cards (nid);
CREATE INDEX ix_cards_sched ON cards (did, queue, due);
CREATE INDEX ix_revlog_cid ON revlog (cid);
CREATE INDEX ix_notes_csum ON notes (csum);
"#;

/// Export one deck as a legacy `.apkg` (schema 11, `collection.anki2`).
/// Referenced pictures and sounds are embedded; scheduling is preserved.
/// Returns the number of exported cards.
pub fn export_apkg(db: &Db, deck_id: i64, dest: &Path) -> Result<usize, String> {
    let deck_name = db
        .deck_name(deck_id)
        .ok_or_else(|| "deck not found".to_string())?;
    let cards = db.list_cards(deck_id, "");
    let now = now_secs();
    let crt = now - now.rem_euclid(86_400);

    let media_dir = db.data_dir.join("media");
    let mut media: BTreeSet<String> = BTreeSet::new();
    for card in &cards {
        for html in [&card.front, &card.back] {
            for segment in parse(html) {
                if let Segment::Image(name) | Segment::Sound(name) = segment {
                    let name = sanitize_media_name(&name);
                    if !name.is_empty() && media_dir.join(&name).is_file() {
                        media.insert(name);
                    }
                }
            }
        }
        if let Some(name) = &card.audio_file {
            let name = sanitize_media_name(name);
            if !name.is_empty() && media_dir.join(&name).is_file() {
                media.insert(name);
            }
        }
    }

    let tmp = std::env::temp_dir().join(format!(
        "recallio_export_{}_{}.anki2",
        std::process::id(),
        now
    ));
    let result = (|| {
        write_export_collection(&tmp, &cards, &deck_name, crt, now)?;
        write_export_zip(dest, &tmp, &media_dir, &media)?;
        Ok(cards.len())
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

fn write_export_collection(
    path: &Path,
    cards: &[crate::models::Card],
    deck_name: &str,
    crt: i64,
    now: i64,
) -> Result<(), String> {
    let conn = Connection::open(path).map_err(|e| e.to_string())?;
    conn.execute_batch(EXPORT_SCHEMA)
        .map_err(|e| e.to_string())?;
    let model_id = now * 1000;

    let model = serde_json::json!({
        "id": model_id,
        "name": "Recallio Basic",
        "type": 0,
        "mod": now,
        "usn": 0,
        "sortf": 0,
        "did": 1,
        "tags": [],
        "flds": [
            {"name": "Front", "ord": 0, "sticky": false, "rtl": false, "font": "Arial", "size": 20},
            {"name": "Back", "ord": 1, "sticky": false, "rtl": false, "font": "Arial", "size": 20}
        ],
        "tmpls": [{
            "name": "Card 1",
            "ord": 0,
            "qfmt": "{{Front}}",
            "afmt": "{{Back}}",
            "bqfmt": "",
            "bafmt": "",
            "did": null,
            "bfont": "Arial",
            "bsize": 12
        }],
        "css": ".card {\n  font-family: Arial;\n  font-size: 20px;\n  text-align: center;\n  color: black;\n  background-color: white;\n}\n",
        "latexPre": "\\documentclass[12pt]{article}\n\\begin{document}\n",
        "latexPost": "\\end{document}",
        "latexsvg": false,
        "req": [[0, "any", [0]]],
        "originalStockKind": 1
    });
    let mut models = serde_json::Map::new();
    models.insert(model_id.to_string(), model);

    let deck = serde_json::json!({
        "id": 1,
        "name": deck_name,
        "desc": "",
        "mod": now,
        "usn": 0,
        "collapsed": false,
        "browserCollapsed": false,
        "newToday": [0, 0],
        "revToday": [0, 0],
        "lrnToday": [0, 0],
        "timeToday": [0, 0],
        "conf": 1,
        "dyn": 0,
        "extendNew": 0,
        "extendRev": 0
    });
    let mut decks = serde_json::Map::new();
    decks.insert("1".to_string(), deck);

    let dconf = serde_json::json!({
        "1": {
            "id": 1,
            "mod": now,
            "name": "Default",
            "usn": 0,
            "maxTaken": 60,
            "autoplay": true,
            "timer": 0,
            "replayq": true,
            "new": {
                "bury": false,
                "delays": [1.0, 10.0],
                "initialFactor": 2500,
                "ints": [1, 4, 0],
                "order": 1,
                "perDay": 20
            },
            "rev": {
                "bury": false,
                "ease4": 1.3,
                "ivlFct": 1.0,
                "maxIvl": 36500,
                "perDay": 200,
                "hardFactor": 1.2
            },
            "lapse": {
                "delays": [10.0],
                "leechAction": 1,
                "leechFails": 8,
                "minInt": 1,
                "mult": 0.0
            },
            "dyn": false
        }
    });

    let conf = serde_json::json!({
        "activeDecks": [1],
        "curDeck": 1,
        "newSpread": 0,
        "collapseTime": 1200,
        "timeLim": 0,
        "estTimes": true,
        "dueCounts": true,
        "curModel": null,
        "nextPos": 1,
        "sortType": "noteFld",
        "sortBackwards": false,
        "addToCur": true,
        "newBury": false,
        "schedVer": 2
    });

    conn.execute(
        "INSERT INTO col (id, crt, mod, scm, ver, dty, usn, ls, conf, models, decks, dconf, tags)
         VALUES (1, ?1, ?2, ?3, 11, 0, 0, 0, ?4, ?5, ?6, ?7, '{}')",
        params![
            crt,
            now,
            now * 1000,
            conf.to_string(),
            serde_json::Value::Object(models).to_string(),
            serde_json::Value::Object(decks).to_string(),
            dconf.to_string(),
        ],
    )
    .map_err(|e| e.to_string())?;

    conn.execute_batch("BEGIN").map_err(|e| e.to_string())?;
    for (i, card) in cards.iter().enumerate() {
        let note_id = 1_000_000_000 + i as i64;
        let card_id = 1_100_000_000 + i as i64;
        // Guids must be unique per note; Anki deduplicates on them.
        let guid = format!("rc{:x}", card.id);
        let fields = format!("{}\u{1f}{}", card.front, card.back);
        conn.execute(
            "INSERT INTO notes (id, guid, mid, mod, usn, tags, flds, sfld, csum, flags, data)
             VALUES (?1, ?2, ?3, ?4, 0, '', ?5, ?6, 0, 0, '')",
            params![
                note_id,
                guid,
                model_id,
                now,
                fields,
                plain_text(&card.front)
            ],
        )
        .map_err(|e| e.to_string())?;

        let (kind, queue, due, ivl, left) = export_schedule(card, i, crt);
        conn.execute(
            "INSERT INTO cards (id, nid, did, ord, mod, usn, type, queue, due, ivl,
             factor, reps, lapses, left, odue, odid, flags, data)
             VALUES (?1, ?2, 1, 0, ?3, 0, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, 0, 0, '')",
            params![
                card_id,
                note_id,
                now,
                kind,
                queue,
                due,
                ivl,
                (card.ease * 1000.0).round() as i64,
                card.reps,
                card.lapses,
                left
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    conn.execute_batch("COMMIT").map_err(|e| e.to_string())?;
    Ok(())
}

/// Map the local (unix-timestamp based) schedule onto Anki card fields:
/// type (0 new, 1 learning, 2 review, 3 relearning), queue, due (position for
/// new, seconds for learning, day number for review), interval days and left
/// (1000 + remaining learning steps).
fn export_schedule(
    card: &crate::models::Card,
    index: usize,
    crt: i64,
) -> (i64, i64, i64, i64, i64) {
    match card.state {
        CardState::New => (0, 0, index as i64, 0, 0),
        CardState::Learning => (1, 1, card.due.max(0), 0, 1001),
        CardState::Relearning => (
            3,
            1,
            card.due.max(0),
            card.interval.round().max(0.0) as i64,
            1001,
        ),
        CardState::Review => {
            let day = ((card.due - crt) / 86_400).max(0);
            let ivl = card.interval.round().max(1.0) as i64;
            (2, 2, day, ivl, 0)
        }
    }
}

fn write_export_zip(
    dest: &Path,
    collection: &Path,
    media_dir: &Path,
    media: &BTreeSet<String>,
) -> Result<(), String> {
    let file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    zip.start_file("collection.anki2", deflated)
        .map_err(|e| e.to_string())?;
    let bytes = std::fs::read(collection).map_err(|e| e.to_string())?;
    zip.write_all(&bytes).map_err(|e| e.to_string())?;

    // Legacy media map: plain JSON `{ "<zip entry>": "<filename>" }`.
    let mut map = serde_json::Map::new();
    for (i, name) in media.iter().enumerate() {
        zip.start_file(i.to_string(), stored)
            .map_err(|e| e.to_string())?;
        let bytes = std::fs::read(media_dir.join(name)).map_err(|e| e.to_string())?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
        map.insert(i.to_string(), Value::from(name.as_str()));
    }

    zip.start_file("media", deflated)
        .map_err(|e| e.to_string())?;
    zip.write_all(serde_json::Value::Object(map).to_string().as_bytes())
        .map_err(|e| e.to_string())?;
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_basic_template() {
        let mut fields = HashMap::new();
        fields.insert("Front".to_string(), "hello".to_string());
        fields.insert("Back".to_string(), "привет".to_string());

        let front = render_template("{{Front}}", &fields, None, 0, false);
        assert_eq!(plain_text(&front), "hello");

        let back = render_template(
            "{{FrontSide}}<hr id=answer>{{Back}}",
            &fields,
            Some(&front),
            0,
            false,
        );
        assert_eq!(plain_text(&back), "hello\nпривет");
    }

    #[test]
    fn keeps_images_in_rendered_output() {
        let mut fields = HashMap::new();
        fields.insert("Front".to_string(), r#"<img src="cat.png">кот"#.to_string());

        let front = render_template("{{Front}}", &fields, None, 0, false);
        assert_eq!(front, r#"<img src="cat.png">кот"#);
        assert_eq!(plain_text(&front), "кот");
    }

    #[test]
    fn handles_conditionals() {
        let mut fields = HashMap::new();
        fields.insert("Front".to_string(), "cat".to_string());
        fields.insert("Notes".to_string(), String::new());

        let out = render_template(
            "{{Front}}{{#Notes}} ({{Notes}}){{/Notes}}",
            &fields,
            None,
            0,
            false,
        );
        assert_eq!(out, "cat");
    }

    #[test]
    fn renders_cloze_templates() {
        let mut fields = HashMap::new();
        fields.insert(
            "Text".to_string(),
            "The capital of {{c1::France::country}} is {{c2::Paris}}.".to_string(),
        );

        let front = render_template("<div>{{cloze:Text}}</div>", &fields, None, 0, false);
        assert_eq!(plain_text(&front), "The capital of […] is Paris.");

        let back = render_template("<div>{{cloze:Text}}</div>", &fields, None, 0, true);
        assert_eq!(plain_text(&back), "The capital of France is Paris.");
    }

    #[test]
    fn renders_cloze() {
        let source = "The capital of {{c1::France::country}} is {{c2::Paris}}.";
        assert_eq!(
            plain_text(&render_cloze(source, 0, false)),
            "The capital of […] is Paris."
        );
        assert_eq!(
            plain_text(&render_cloze(source, 0, true)),
            "The capital of France is Paris."
        );
        assert_eq!(cloze_answer(source, 1), "Paris");
    }

    #[test]
    fn exports_package_that_imports_back() {
        let base = std::env::temp_dir().join(format!(
            "recallio_export_test_{}_{}",
            std::process::id(),
            now_secs()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let data_dir = base.join("data");
        let db = Db::open(&data_dir).unwrap();
        std::fs::write(data_dir.join("media").join("pic.png"), b"png-bytes").unwrap();

        let deck = db.get_or_create_deck("Export test").unwrap();
        db.add_card(
            deck,
            r#"<div>Hello</div><img src="pic.png">cat"#,
            "кот",
            "cat",
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let reviewed = db
            .add_card(deck, "Question", "Answer", "q", None, None, None, None)
            .unwrap();
        let now = now_secs();
        let crt = now - now.rem_euclid(86_400);
        db.set_schedule(
            reviewed,
            crt + 5 * 86_400,
            5.0,
            2.5,
            7,
            0,
            CardState::Review,
        )
        .unwrap();

        let dest = base.join("deck.apkg");
        assert_eq!(export_apkg(&db, deck, &dest).unwrap(), 2);

        // The package carries a schema-11 collection and the legacy media map.
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&dest).unwrap()).unwrap();
        let media: Value = {
            let mut f = zip.by_name("media").unwrap();
            let mut s = String::new();
            f.read_to_string(&mut s).unwrap();
            serde_json::from_str(&s).unwrap()
        };
        assert_eq!(media["0"], "pic.png");
        assert!(zip.by_name("0").is_ok());
        let coll = {
            let mut f = zip.by_name("collection.anki2").unwrap();
            let mut bytes = Vec::new();
            f.read_to_end(&mut bytes).unwrap();
            bytes
        };
        drop(zip);

        let coll_path = base.join("collection.anki2");
        std::fs::write(&coll_path, &coll).unwrap();
        let conn = Connection::open(&coll_path).unwrap();
        let (ver, models): (i64, String) = conn
            .query_row("SELECT ver, models FROM col", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(ver, 11);
        assert!(models.contains("Recallio Basic"));
        let (kind, queue, day): (i64, i64, i64) = conn
            .query_row(
                "SELECT cards.type, cards.queue, cards.due FROM cards
                 JOIN notes ON notes.id = cards.nid WHERE notes.guid = ?1",
                params![format!("rc{:x}", reviewed)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((kind, queue, day), (2, 2, 5));
        drop(conn);

        // Round trip into a clean database.
        let db2 = Db::open(&base.join("data2")).unwrap();
        let imported = import_apkg(&db2, &dest).unwrap();
        assert_eq!(imported.cards, 2);
        assert_eq!(imported.media, 1);
        let deck2 = imported.first_deck.expect("deck");
        let cards = db2.list_cards(deck2, "");
        assert_eq!(cards.len(), 2);
        assert!(cards
            .iter()
            .any(|c| c.front.contains(r#"<img src="pic.png">"#)));
        assert!(base.join("data2/media/pic.png").exists());
        let rev = cards
            .iter()
            .find(|c| c.state == CardState::Review)
            .expect("review card");
        assert_eq!((rev.due - crt) / 86_400, 5);
        assert_eq!(rev.interval, 5.0);

        let _ = std::fs::remove_dir_all(&base);
    }
}
