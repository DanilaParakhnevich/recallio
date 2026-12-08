/// Interface language for UI strings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UiLang {
    Ru,
    En,
}

impl UiLang {
    pub const ALL: &'static [UiLang] = &[UiLang::Ru, UiLang::En];

    pub fn label(self) -> &'static str {
        match self {
            UiLang::Ru => "Русский",
            UiLang::En => "English",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            UiLang::Ru => "ru",
            UiLang::En => "en",
        }
    }

    pub fn from_code(s: &str) -> UiLang {
        if s == "en" {
            UiLang::En
        } else {
            UiLang::Ru
        }
    }
}

/// Look up a localized string. Falls back to the key itself when missing.
pub fn tr(lang: UiLang, key: &str) -> &str {
    use UiLang::*;
    match (lang, key) {
        // -- tabs / sidebar --
        (Ru, "new_deck") => "➕ Новая колода",
        (En, "new_deck") => "➕ New deck",
        (Ru, "create") => "Создать",
        (En, "create") => "Create",
        (Ru, "delete_deck") => "Удалить колоду",
        (En, "delete_deck") => "Delete deck",
        (Ru, "tab_review") => "Повторение",
        (En, "tab_review") => "Review",
        (Ru, "tab_browse") => "Обзор",
        (En, "tab_browse") => "Browse",
        (Ru, "tab_add") => "Добавить карточку",
        (En, "tab_add") => "Add card",
        (Ru, "tab_import") => "Импорт",
        (En, "tab_import") => "Import",
        (Ru, "tab_settings") => "Настройки",
        (En, "tab_settings") => "Settings",
        (Ru, "tagline") => "интервальные повторения",
        (En, "tagline") => "spaced repetition",
        (Ru, "deck_name") => "Название колоды",
        (En, "deck_name") => "Deck name",
        (Ru, "deck_stats") => "{0} карточек · {1} к повторению",
        (En, "deck_stats") => "{0} cards · {1} due",
        (Ru, "study") => "▶ Учить",
        (En, "study") => "▶ Study",
        (Ru, "no_cards_in_deck") => "В колоде пока нет карточек. Импортируйте .apkg или добавьте карточку вручную.",
        (En, "no_cards_in_deck") => "This deck has no cards yet. Import an .apkg or add a card manually.",
        (Ru, "delete") => "Удалить",
        (En, "delete") => "Delete",
        (Ru, "media_missing") => "Медиафайл не найден: {0}",
        (En, "media_missing") => "Media file not found: {0}",
        (Ru, "play_audio") => "🔊 Прослушать",
        (En, "play_audio") => "🔊 Play",

        // -- review --
        (Ru, "review_no_deck") => "Создайте или выберите колоду слева, чтобы начать повторение.",
        (En, "review_no_deck") => "Create or select a deck on the left to start reviewing.",
        (Ru, "review_done") => "🎉 Всё повторено!",
        (En, "review_done") => "🎉 All caught up!",
        (Ru, "review_deck_empty") => "В колоде «{0}» сейчас нет карточек.",
        (En, "review_deck_empty") => "Deck “{0}” has no cards due now.",
        (Ru, "review_hint") => "Попробуйте импортировать колоду или добавить карточки.",
        (En, "review_hint") => "Try importing a deck or adding cards.",
        (Ru, "review_remaining") => "Осталось: {0}",
        (En, "review_remaining") => "{0} due",
        (Ru, "show_answer_hint") => "Пробел — показать ответ",
        (En, "show_answer_hint") => "Space — show answer",
        (Ru, "grade_hint") => "1–4 — оценка · Пробел — «Хорошо»",
        (En, "grade_hint") => "1–4 — grade · Space — Good",
        (Ru, "pronounce") => "🔊 Произнести",
        (En, "pronounce") => "🔊 Pronounce",
        (Ru, "show_answer") => "Показать ответ",
        (En, "show_answer") => "Show answer",
        (Ru, "transcription_prefix") => "Транскрипция:",
        (En, "transcription_prefix") => "Transcription:",
        (Ru, "suggest_transcription") => "Подобрать транскрипцию",
        (En, "suggest_transcription") => "Suggest transcription",
        (Ru, "grade_again") => "Снова",
        (En, "grade_again") => "Again",
        (Ru, "grade_hard") => "Трудно",
        (En, "grade_hard") => "Hard",
        (Ru, "grade_good") => "Хорошо",
        (En, "grade_good") => "Good",
        (Ru, "grade_easy") => "Легко",
        (En, "grade_easy") => "Easy",

        // -- browse --
        (Ru, "select_deck_first") => "Сначала выберите колоду.",
        (En, "select_deck_first") => "Select a deck first.",
        (Ru, "search") => "Поиск:",
        (En, "search") => "Search:",
        (Ru, "n_cards") => "карточек: {0}",
        (En, "n_cards") => "{0} cards",

        // -- add card --
        (Ru, "field_front") => "Вопрос (лицевая сторона)",
        (En, "field_front") => "Front (question)",
        (Ru, "field_back") => "Ответ (скрытая сторона)",
        (En, "field_back") => "Back (answer)",
        (Ru, "field_word") => "Слово (для озвучки и транскрипции)",
        (En, "field_word") => "Word (for audio and transcription)",
        (Ru, "field_image") => "Картинка",
        (En, "field_image") => "Image",
        (Ru, "add_image") => "🖼 Добавить картинку",
        (En, "add_image") => "🖼 Add image",
        (Ru, "remove_image") => "Убрать картинку",
        (En, "remove_image") => "Remove image",
        (Ru, "status_image_failed") => "Не удалось добавить картинку: {0}",
        (En, "status_image_failed") => "Failed to add image: {0}",
        (Ru, "field_audio") => "Аудио",
        (En, "field_audio") => "Audio",
        (Ru, "add_audio") => "🔊 Добавить аудиофайл",
        (En, "add_audio") => "🔊 Add audio file",
        (Ru, "generate_audio") => "✨ Озвучить",
        (En, "generate_audio") => "✨ Generate audio",
        (Ru, "generate_audio_hint") => "Сгенерировать произношение слова и прикрепить его к карточке как аудиофайл",
        (En, "generate_audio_hint") => "Generate pronunciation of the word and attach it to the card as an audio file",
        (Ru, "remove_audio") => "Убрать аудио",
        (En, "remove_audio") => "Remove audio",
        (Ru, "status_audio_failed") => "Не удалось добавить аудио: {0}",
        (En, "status_audio_failed") => "Failed to add audio: {0}",
        (Ru, "language") => "Язык",
        (En, "language") => "Language",
        (Ru, "transcription") => "Транскрипция",
        (En, "transcription") => "Transcription",
        (Ru, "suggest") => "✨ Подобрать",
        (En, "suggest") => "✨ Suggest",
        (Ru, "save_card") => "💾 Сохранить",
        (En, "save_card") => "💾 Save card",
        (Ru, "preview") => "🔊 Прослушать",
        (En, "preview") => "🔊 Preview",

        // -- import --
        (Ru, "import_title") => "Импорт карточек из пакета Anki (.apkg):",
        (En, "import_title") => "Import cards from an Anki package (.apkg):",
        (Ru, "browse") => "Обзор…",
        (En, "browse") => "Browse…",
        (Ru, "import_btn") => "📥 Импортировать",
        (En, "import_btn") => "📥 Import",
        (Ru, "file_not_found") => "Файл не найден.",
        (En, "file_not_found") => "File does not exist.",
        (Ru, "import_help") => "Переносятся карточки, расписание, изображения и звук. Картинки и аудио показываются прямо в карточках. Повторный импорт обновляет уже существующие карточки.",
        (En, "import_help") => "Cards, scheduling, images and audio are imported. Pictures and sounds are shown right inside the cards. Re-importing updates already existing cards.",

        // -- settings --
        (Ru, "default_language") => "Язык слов по умолчанию",
        (En, "default_language") => "Default language",
        (Ru, "tts_mode") => "Озвучка (TTS)",
        (En, "tts_mode") => "Text-to-speech",
        (Ru, "ui_language") => "Язык интерфейса",
        (En, "ui_language") => "Interface language",
        (Ru, "save_settings") => "Сохранить настройки",
        (En, "save_settings") => "Save settings",
        (Ru, "settings_help") => "Озвучка требует интернет (Google TTS) или установленный espeak-ng в PATH. Транскрипция использует Free Dictionary API с фолбэком на английский Викисловарь.",
        (En, "settings_help") => "Audio requires internet (Google TTS) or an installed espeak-ng binary on your PATH. Transcriptions use the Free Dictionary API with an English Wiktionary fallback.",

        // -- tts modes --
        (Ru, "tts_both") => "Онлайн + espeak-ng (фолбэк)",
        (En, "tts_both") => "Online + espeak-ng fallback",
        (Ru, "tts_online") => "Только онлайн",
        (En, "tts_online") => "Online only",
        (Ru, "tts_espeak") => "Только espeak-ng",
        (En, "tts_espeak") => "espeak-ng only",

        // -- status --
        (Ru, "ready") => "Готово",
        (En, "ready") => "Ready",
        (Ru, "status_lookup") => "Ищу транскрипцию для «{0}»…",
        (En, "status_lookup") => "Looking up transcription for “{0}”…",
        (Ru, "status_trans_found") => "Транскрипция найдена.",
        (En, "status_trans_found") => "Transcription found.",
        (Ru, "status_trans_none") => "Транскрипция не найдена.",
        (En, "status_trans_none") => "No transcription found.",
        (Ru, "status_synth") => "Синтез речи для «{0}»…",
        (En, "status_synth") => "Synthesizing “{0}”…",
        (Ru, "status_playing") => "Воспроизведение.",
        (En, "status_playing") => "Playing audio.",
        (Ru, "status_audio_error") => "Ошибка озвучки: {0}",
        (En, "status_audio_error") => "Audio error: {0}",
        (Ru, "status_imported") => "Импорт: добавлено {0}, обновлено {1}, пропущено {2}, медиафайлов {3}.",
        (En, "status_imported") => "Import: {0} added, {1} updated, {2} skipped, {3} media files.",
        (Ru, "status_import_failed") => "Ошибка импорта: {0}",
        (En, "status_import_failed") => "Import failed: {0}",
        (Ru, "status_saved") => "Карточка сохранена.",
        (En, "status_saved") => "Card saved.",
        (Ru, "status_deleted") => "Карточка удалена.",
        (En, "status_deleted") => "Card deleted.",
        (Ru, "status_save_failed") => "Не удалось сохранить: {0}",
        (En, "status_save_failed") => "Save failed: {0}",
        (Ru, "status_empty") => "Карточка пуста.",
        (En, "status_empty") => "Card is empty.",
        (Ru, "status_no_audio") => "Аудиоустройство не найдено",
        (En, "status_no_audio") => "No audio output device found",
        (Ru, "status_nothing_to_play") => "Нечего произносить: у карточки нет слова",
        (En, "status_nothing_to_play") => "Nothing to pronounce: the card has no word",
        (Ru, "status_settings_saved") => "Настройки сохранены.",
        (En, "status_settings_saved") => "Settings saved.",
        (Ru, "status_importing") => "Импорт…",
        (En, "status_importing") => "Importing…",

        // -- language names (for the language combo) --
        (Ru, "lang_auto") => "Авто (определить)",
        (En, "lang_auto") => "Auto (detect)",
        (Ru, "lang_en") => "Английский",
        (En, "lang_en") => "English",
        (Ru, "lang_ru") => "Русский",
        (En, "lang_ru") => "Russian",
        (Ru, "lang_de") => "Немецкий",
        (En, "lang_de") => "German",
        (Ru, "lang_fr") => "Французский",
        (En, "lang_fr") => "French",
        (Ru, "lang_es") => "Испанский",
        (En, "lang_es") => "Spanish",
        (Ru, "lang_it") => "Итальянский",
        (En, "lang_it") => "Italian",
        (Ru, "lang_ja") => "Японский",
        (En, "lang_ja") => "Japanese",
        (Ru, "lang_ko") => "Корейский",
        (En, "lang_ko") => "Korean",
        (Ru, "lang_pt") => "Португальский",
        (En, "lang_pt") => "Portuguese",
        (Ru, "lang_ar") => "Арабский",
        (En, "lang_ar") => "Arabic",
        (Ru, "lang_tr") => "Турецкий",
        (En, "lang_tr") => "Turkish",
        (Ru, "lang_zh") => "Китайский",
        (En, "lang_zh") => "Chinese",
        (Ru, "lang_he") => "Иврит",
        (En, "lang_he") => "Hebrew",
        (Ru, "lang_hi") => "Хинди",
        (En, "lang_hi") => "Hindi",

        _ => key,
    }
}
