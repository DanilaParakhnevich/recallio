use regex::Regex;

use crate::lang::Lang;

/// Fetch a transcription for `word`. Tries the Free Dictionary API first,
/// then falls back to parsing the English Wiktionary for an IPA transcription.
/// Caching is handled by the caller.
pub fn fetch_transcription(word: &str, lang: Lang) -> Option<String> {
    let word = word.trim();
    if word.is_empty() {
        return None;
    }
    let lang = lang.resolve(word);
    dict_api(word, lang).or_else(|| wiktionary_ipa(word, lang))
}

fn get_text(url: &str) -> Option<String> {
    let mut resp = ureq::get(url)
        .header(
            "User-Agent",
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Recallio",
        )
        .call()
        .ok()?;
    resp.body_mut().read_to_string().ok()
}

fn dict_api(word: &str, lang: Lang) -> Option<String> {
    let code = lang.dict_code()?;
    let url = format!(
        "https://api.dictionaryapi.dev/api/v2/entries/{}/{}",
        code,
        urlencoding::encode(word)
    );
    let text = get_text(&url)?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let entry = v.as_array()?.first()?;

    if let Some(p) = entry.get("phonetic").and_then(|p| p.as_str()) {
        let p = p.trim();
        if !p.is_empty() {
            return Some(p.to_string());
        }
    }
    if let Some(phs) = entry.get("phonetics").and_then(|p| p.as_array()) {
        for ph in phs {
            if let Some(t) = ph.get("text").and_then(|t| t.as_str()) {
                let t = t.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
    }
    None
}

fn wiktionary_ipa(word: &str, lang: Lang) -> Option<String> {
    let section = lang.wiktionary_name()?;
    let url = format!(
        "https://en.wiktionary.org/w/api.php?action=parse&page={}&prop=wikitext&format=json&formatversion=2",
        urlencoding::encode(word)
    );
    let text = get_text(&url)?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let wikitext = v.get("parse")?.get("wikitext")?.as_str()?;

    // Locate the language section (==Russian==, ==English==, ...).
    let section_re =
        Regex::new(&format!(r"(?im)^==\s*{}\s*==\s*$", regex::escape(section))).ok()?;
    let m = section_re.find(wikitext)?;
    let after = &wikitext[m.end()..];

    // Cut the section at the next top-level heading.
    let next = Regex::new(r"(?m)^==[^=]").ok()?.find(after);
    let section_body = match next {
        Some(n) => &after[..n.start()],
        None => after,
    };

    // Within the "Pronunciation" subsection (if present), else the whole section.
    let body = pronunciation_subsection(section_body).unwrap_or(section_body);

    extract_ipa(body)
}

fn pronunciation_subsection(section: &str) -> Option<&str> {
    let re = Regex::new(r"(?im)^===+\s*Pronunciation\s*===+\s*$").ok()?;
    let m = re.find(section)?;
    let after = &section[m.end()..];
    let next = Regex::new(r"(?m)^===").ok()?.find(after);
    Some(match next {
        Some(n) => &after[..n.start()],
        None => after,
    })
}

/// Pull the first plausible IPA transcription out of some wikitext.
fn extract_ipa(text: &str) -> Option<String> {
    let re = Regex::new(r"[\[/]([^\[\]/\n]{1,60})[\]/]").ok()?;
    for caps in re.captures_iter(text) {
        let cand = caps.get(1)?.as_str().trim();
        // Must contain at least two alphabetic characters to look like a transcription.
        let letters = cand.chars().filter(|c| c.is_alphabetic()).count();
        if letters >= 2 {
            // Re-wrap in slashes for a uniform display.
            return Some(format!("/{}/", cand));
        }
    }
    None
}
