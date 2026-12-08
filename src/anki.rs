use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path;

use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use crate::db::Db;
use crate::models::{now_secs, CardState};
use crate::richtext::{plain_text, sanitize_media_name};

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

    let coll_bytes = read_collection(&mut zip)?;

    let media_map = read_zip_file(&mut zip, "media")
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| parse_media(&s));

    let media = extract_media(db, &mut zip, media_map.as_ref());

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

fn read_collection(zip: &mut zip::ZipArchive<std::fs::File>) -> Result<Vec<u8>, String> {
    for name in ["collection.anki21", "collection.anki2", "collection.anki21b"] {
        if let Some(bytes) = read_zip_file(zip, name) {
            if is_zstd(&bytes) {
                return zstd::stream::decode_all(&bytes[..])
                    .map_err(|e| format!("cannot decompress {name}: {e}"));
            }
            return Ok(bytes);
        }
    }
    Err("the package has no collection.anki2 / collection.anki21 / collection.anki21b".into())
}

fn is_zstd(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[..4] == [0x28, 0xB5, 0x2F, 0xFD]
}

fn import_collection(
    conn: &Connection,
    db: &Db,
    media: usize,
) -> Result<ImportResult, String> {
    let has_col: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'col'",
            [],
            |_| Ok(true),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .unwrap_or(false);
    if !has_col {
        return Err(
            "this package uses Anki's new database format (schema 18), which is not supported yet. \
             Re-export the deck with 'Support older versions of Anki' enabled."
                .to_string(),
        );
    }

    let (models_json, decks_json, crt): (String, String, i64) = conn
        .query_row("SELECT models, decks, crt FROM col LIMIT 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .map_err(|e| format!("cannot read Anki collection: {e}"))?;

    let models = parse_models(&models_json);
    let decks = parse_decks(&decks_json);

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
                .or_else(|| {
                    model
                        .fld_names
                        .first()
                        .and_then(|n| fields.get(n))
                        .cloned()
                })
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

        let card_id = match db.add_card(
            deck_id,
            &front,
            &back,
            &word,
            None,
            None,
            None,
            Some(&akey),
        ) {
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

fn extract_media(
    db: &Db,
    zip: &mut zip::ZipArchive<std::fs::File>,
    media: Option<&HashMap<String, String>>,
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
            if f.read_to_end(&mut buf).is_ok() && std::fs::write(&out, &buf).is_ok() {
                count += 1;
            }
        }
    }
    count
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
                t.get("qfmt").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                t.get("afmt").and_then(|x| x.as_str()).unwrap_or("").to_string(),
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
                let show = fields.get(name).map(|v| !v.trim().is_empty()).unwrap_or(false);
                if show {
                    render_tokens(inner, fields, front, ord, reveal, out);
                }
                i = next;
                continue;
            }
            Tok::Inv(name) => {
                let (inner, next) = find_section(tokens, i);
                let show = fields.get(name).map(|v| v.trim().is_empty()).unwrap_or(true);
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
}
