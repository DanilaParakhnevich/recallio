use std::path::Path;

/// A piece of Anki card content: plain text, an embedded image file name
/// (relative to the media directory), or an embedded sound file name.
#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    Text(String),
    Image(String),
    Sound(String),
}

/// Strip directory components and characters that are illegal in Windows file
/// names. Used both when extracting media and when resolving it again later.
pub fn sanitize_media_name(name: &str) -> String {
    let decoded = urlencoding::decode(name)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| name.to_string());
    let base = Path::new(&decoded)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    base.chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            _ => c,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Plain text of an Anki field: tags removed, line breaks and entities kept,
/// embedded images and sounds dropped.
pub fn plain_text(html: &str) -> String {
    let mut out = String::new();
    for seg in parse(html) {
        match seg {
            Segment::Text(t) => out.push_str(&t),
            // Keep words on both sides of an image/sound apart, e.g.
            // "Hello<img>cat" must not become "Hellocat".
            _ => out.push(' '),
        }
    }
    tidy(&out)
}

/// Split Anki field HTML into text/image/sound segments.
pub fn parse(html: &str) -> Vec<Segment> {
    let cleaned = remove_blocks(html);
    let s = cleaned.as_str();
    let mut out: Vec<Segment> = Vec::new();
    let mut text = String::new();
    let mut i = 0usize;

    while i < s.len() {
        let rest = &s[i..];

        if rest.starts_with('[') {
            if let Some(end) = rest.find(']') {
                let inner = &rest[1..end];
                if let Some(name) = inner.strip_prefix("sound:") {
                    push_text(&mut out, &mut text);
                    out.push(Segment::Sound(name.trim().to_string()));
                    i += end + 1;
                    continue;
                }
            }
        }

        if let Some(after_comment) = rest.strip_prefix("<!--") {
            if let Some(end) = after_comment.find("-->") {
                i += 4 + end + 3;
                continue;
            }
        }

        if rest.starts_with('<') {
            let Some(tag_end) = rest.find('>') else {
                text.push_str(&rest[1..]);
                break;
            };
            let tag = &rest[1..tag_end];
            let lower = tag.trim_start().to_ascii_lowercase();
            if lower.starts_with("img") {
                if let Some(src) = extract_attr(tag, "src") {
                    push_text(&mut out, &mut text);
                    let name = sanitize_media_name(&src);
                    if !name.is_empty() {
                        out.push(Segment::Image(name));
                    }
                }
            } else if is_block_break(&lower) {
                text.push('\n');
            }
            i += tag_end + 1;
            continue;
        }

        let ch = rest.chars().next().unwrap();
        text.push(ch);
        i += ch.len_utf8();
    }

    push_text(&mut out, &mut text);
    out
}

fn is_block_break(lower: &str) -> bool {
    const BREAKS: &[&str] = &[
        "br",
        "hr",
        "/p",
        "/div",
        "/li",
        "/tr",
        "/table",
        "/ul",
        "/ol",
        "/h1",
        "/h2",
        "/h3",
        "/h4",
        "/h5",
        "/h6",
        "p",
        "div",
        "li",
        "tr",
        "table",
        "ul",
        "ol",
        "blockquote",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
    ];
    BREAKS.iter().any(|b| {
        lower == *b || lower.starts_with(&format!("{b} ")) || lower.starts_with(&format!("{b}/"))
    })
}

fn push_text(out: &mut Vec<Segment>, text: &mut String) {
    if text.is_empty() {
        return;
    }
    let decoded = tidy_fragment(&decode_entities(text));
    text.clear();
    let decoded = decoded.trim_matches('\n');
    if decoded.trim().is_empty() {
        return;
    }
    match out.last_mut() {
        Some(Segment::Text(prev)) => prev.push_str(decoded),
        _ => out.push(Segment::Text(decoded.to_string())),
    }
}

/// Normalize a text fragment without trimming its edges, so spaces around
/// embedded images/sounds survive when segments are concatenated.
fn tidy_fragment(s: &str) -> String {
    let s = s.replace('\u{00a0}', " ");
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(s.len());
    let mut prev_space = false;
    let mut newlines = 0usize;
    for ch in s.chars() {
        match ch {
            ' ' | '\t' => {
                if !prev_space {
                    out.push(' ');
                }
                prev_space = true;
                newlines = 0;
            }
            '\n' => {
                while out.ends_with(' ') {
                    out.pop();
                }
                newlines += 1;
                if newlines <= 2 {
                    out.push('\n');
                }
                prev_space = true;
            }
            _ => {
                out.push(ch);
                prev_space = false;
                newlines = 0;
            }
        }
    }
    out
}

fn tidy(s: &str) -> String {
    tidy_fragment(s).trim().to_string()
}

fn remove_blocks(html: &str) -> String {
    let mut out = html.to_string();
    for tag in ["style", "script"] {
        loop {
            let lower = out.to_ascii_lowercase();
            let Some(start) = lower.find(&format!("<{tag}")) else {
                break;
            };
            let close = format!("</{tag}>");
            let Some(rel_end) = lower[start..].find(&close) else {
                out.truncate(start);
                break;
            };
            let end = start + rel_end + close.len();
            out.replace_range(start..end, "");
        }
    }
    out
}

/// Find an attribute value in a tag body, e.g. `src="foo.png"` in `img src=...`.
fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut search = 0usize;
    while let Some(pos) = lower[search..].find(attr) {
        let start = search + pos;
        let prev_ok = start == 0 || tag.as_bytes()[start - 1].is_ascii_whitespace();
        if prev_ok {
            let after = &tag[start + attr.len()..];
            let after = after.trim_start();
            if let Some(rest) = after.strip_prefix('=') {
                let rest = rest.trim_start();
                let first = rest.chars().next()?;
                if first == '"' || first == '\'' {
                    if let Some(end) = rest[1..].find(first) {
                        return Some(rest[1..1 + end].to_string());
                    }
                } else {
                    let end = rest
                        .find(|c: char| c.is_whitespace() || c == '>')
                        .unwrap_or(rest.len());
                    if end > 0 {
                        return Some(rest[..end].to_string());
                    }
                }
            }
        }
        search = start + attr.len();
        if search >= lower.len() {
            break;
        }
    }
    None
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let Some(semi) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        if semi > 10 {
            out.push('&');
            rest = &after[1..];
            continue;
        }
        let name = &after[1..semi];
        let decoded = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if name.starts_with("#x") || name.starts_with("#X") => {
                u32::from_str_radix(&name[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if name.starts_with('#') => name[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(ch) => {
                out.push(ch);
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_images_and_sounds_in_order() {
        let segs = parse("Look <img src=\"cat.png\"> [sound:meow.mp3] here");
        assert_eq!(
            segs,
            vec![
                Segment::Text("Look ".into()),
                Segment::Image("cat.png".into()),
                Segment::Sound("meow.mp3".into()),
                Segment::Text(" here".into()),
            ]
        );
        assert_eq!(
            plain_text("Look <img src=\"cat.png\"> [sound:meow.mp3] here"),
            "Look here"
        );
    }

    #[test]
    fn handles_breaks_entities_and_tags() {
        let segs = parse("<div>A&amp;B</div><br><b>bold</b>");
        assert_eq!(segs, vec![Segment::Text("A&B\n\nbold".into())]);
    }

    #[test]
    fn removes_style_blocks() {
        assert_eq!(plain_text("<style>.x{color:red}</style>hi"), "hi");
    }

    #[test]
    fn sanitizes_media_names() {
        assert_eq!(sanitize_media_name("../../evil.png"), "evil.png");
        assert_eq!(sanitize_media_name("my%20image.jpg"), "my image.jpg");
    }
}
