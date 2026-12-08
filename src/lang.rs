/// Languages supported for transcription and text-to-speech.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Auto,
    En,
    Ru,
    De,
    Fr,
    Es,
    It,
    Ja,
    Ko,
    Pt,
    Ar,
    Tr,
    Zh,
    He,
    Hi,
}

impl Lang {
    pub const ALL: &'static [Lang] = &[
        Lang::Auto,
        Lang::En,
        Lang::Ru,
        Lang::De,
        Lang::Fr,
        Lang::Es,
        Lang::It,
        Lang::Ja,
        Lang::Ko,
        Lang::Pt,
        Lang::Ar,
        Lang::Tr,
        Lang::Zh,
        Lang::He,
        Lang::Hi,
    ];

    /// Human-readable label.
    pub fn label(self) -> &'static str {
        match self {
            Lang::Auto => "Auto (detect)",
            Lang::En => "English",
            Lang::Ru => "Russian",
            Lang::De => "German",
            Lang::Fr => "French",
            Lang::Es => "Spanish",
            Lang::It => "Italian",
            Lang::Ja => "Japanese",
            Lang::Ko => "Korean",
            Lang::Pt => "Portuguese",
            Lang::Ar => "Arabic",
            Lang::Tr => "Turkish",
            Lang::Zh => "Chinese",
            Lang::He => "Hebrew",
            Lang::Hi => "Hindi",
        }
    }

    /// Key used to look up a localized language name in [`crate::i18n::tr`].
    pub fn i18n_key(self) -> &'static str {
        match self {
            Lang::Auto => "lang_auto",
            Lang::En => "lang_en",
            Lang::Ru => "lang_ru",
            Lang::De => "lang_de",
            Lang::Fr => "lang_fr",
            Lang::Es => "lang_es",
            Lang::It => "lang_it",
            Lang::Ja => "lang_ja",
            Lang::Ko => "lang_ko",
            Lang::Pt => "lang_pt",
            Lang::Ar => "lang_ar",
            Lang::Tr => "lang_tr",
            Lang::Zh => "lang_zh",
            Lang::He => "lang_he",
            Lang::Hi => "lang_hi",
        }
    }

    /// Stable short code used for storage and cache keys.
    pub fn code(self) -> &'static str {
        match self {
            Lang::Auto => "auto",
            Lang::En => "en",
            Lang::Ru => "ru",
            Lang::De => "de",
            Lang::Fr => "fr",
            Lang::Es => "es",
            Lang::It => "it",
            Lang::Ja => "ja",
            Lang::Ko => "ko",
            Lang::Pt => "pt",
            Lang::Ar => "ar",
            Lang::Tr => "tr",
            Lang::Zh => "zh",
            Lang::He => "he",
            Lang::Hi => "hi",
        }
    }

    pub fn from_code(s: &str) -> Option<Lang> {
        Lang::ALL.iter().copied().find(|l| l.code() == s)
    }

    /// Language code for Google Translate TTS.
    pub fn tts_code(self) -> &'static str {
        match self {
            Lang::Zh => "zh-CN",
            Lang::He => "iw",
            _ => self.code(),
        }
    }

    /// Language code for the espeak-ng voice.
    pub fn espeak_code(self) -> &'static str {
        match self {
            Lang::Zh => "cmn",
            _ => self.code(),
        }
    }

    /// Language code accepted by the Free Dictionary API (dictionaryapi.dev).
    /// Returns None for languages the API does not cover.
    pub fn dict_code(self) -> Option<&'static str> {
        match self {
            Lang::En => Some("en"),
            Lang::Ru => Some("ru"),
            Lang::De => Some("de"),
            Lang::Fr => Some("fr"),
            Lang::Es => Some("es"),
            Lang::It => Some("it"),
            Lang::Ja => Some("ja"),
            Lang::Ko => Some("ko"),
            Lang::Pt => Some("pt-BR"),
            Lang::Ar => Some("ar"),
            Lang::Tr => Some("tr"),
            Lang::Hi => Some("hi"),
            _ => None,
        }
    }

    /// English language name as used by en.wiktionary.org section headings.
    pub fn wiktionary_name(self) -> Option<&'static str> {
        match self {
            Lang::En => Some("English"),
            Lang::Ru => Some("Russian"),
            Lang::De => Some("German"),
            Lang::Fr => Some("French"),
            Lang::Es => Some("Spanish"),
            Lang::It => Some("Italian"),
            Lang::Ja => Some("Japanese"),
            Lang::Ko => Some("Korean"),
            Lang::Pt => Some("Portuguese"),
            Lang::Ar => Some("Arabic"),
            Lang::Tr => Some("Turkish"),
            Lang::Zh => Some("Chinese"),
            Lang::He => Some("Hebrew"),
            Lang::Hi => Some("Hindi"),
            Lang::Auto => None,
        }
    }

    /// Resolve `Auto` into a concrete language using script heuristics.
    pub fn resolve(self, text: &str) -> Lang {
        if self != Lang::Auto {
            return self;
        }
        detect(text)
    }
}

/// Best-effort language detection based on the script of the text.
pub fn detect(text: &str) -> Lang {
    let t = text.trim();
    if t.is_empty() {
        return Lang::En;
    }
    if t.chars().any(|c| matches!(c, '\u{0400}'..='\u{04FF}')) {
        return Lang::Ru; // Cyrillic
    }
    if t.chars().any(|c| matches!(c, '\u{3040}'..='\u{30FF}')) {
        return Lang::Ja; // Hiragana / Katakana
    }
    if t.chars().any(|c| matches!(c, '\u{AC00}'..='\u{D7AF}')) {
        return Lang::Ko; // Hangul
    }
    if t.chars().any(|c| matches!(c, '\u{4E00}'..='\u{9FFF}')) {
        return Lang::Zh; // Han characters
    }
    if t.chars().any(|c| matches!(c, '\u{0600}'..='\u{06FF}')) {
        return Lang::Ar; // Arabic
    }
    if t.chars().any(|c| matches!(c, '\u{0590}'..='\u{05FF}')) {
        return Lang::He; // Hebrew
    }
    if t.chars().any(|c| matches!(c, '\u{0900}'..='\u{097F}')) {
        return Lang::Hi; // Devanagari
    }
    Lang::En // Latin scripts default to English
}
