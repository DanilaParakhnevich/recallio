use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use eframe::egui::{self, Align, Color32, Layout, RichText, Stroke};

use crate::anki::{self, ImportResult};
use crate::audio::Audio;
use crate::db::Db;
use crate::i18n::{self, UiLang};
use crate::lang::Lang;
use crate::models::{now_secs, Card, Deck, Grade};
use crate::richtext::{self, Segment};
use crate::tts::{self, TtsMode};

const ACCENT: Color32 = Color32::from_rgb(66, 133, 244);
const ACCENT_DIM: Color32 = Color32::from_rgb(39, 71, 122);
const BG: Color32 = Color32::from_rgb(22, 24, 30);
const SURFACE: Color32 = Color32::from_rgb(31, 34, 41);
const TEXT_DIM: Color32 = Color32::from_rgb(152, 158, 170);
const BORDER: Color32 = Color32::from_rgb(45, 49, 59);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Review,
    Browse,
    Add,
    Import,
    Settings,
}

#[derive(Clone, Copy)]
enum TransTarget {
    AddForm,
    Card(i64),
}

#[derive(Clone, Copy)]
enum TtsTarget {
    AddFormPreview,
    AddFormAttach,
    Card(i64),
}

pub struct RecallioApp {
    db: Db,
    audio: Option<Audio>,
    decks: Vec<Deck>,
    selected_deck: Option<i64>,
    tab: Tab,

    // review
    current: Option<Card>,
    show_answer: bool,

    // add form
    add_front: String,
    add_back: String,
    add_word: String,
    add_lang: Lang,
    add_transcription: String,
    add_image: Option<String>,
    add_audio: Option<String>,
    // word whose TTS audio is being generated for the add form
    add_tts_word: Option<String>,

    // deck creation
    adding_deck: bool,
    new_deck_name: String,

    // import
    import_path: String,
    import_job: Option<mpsc::Receiver<Result<ImportResult, String>>>,

    // browse
    search: String,
    expanded: HashSet<i64>,
    previews: HashMap<i64, (String, String)>,

    // image textures, keyed by file path; None = failed to load
    textures: HashMap<PathBuf, Option<egui::TextureHandle>>,

    // settings
    default_lang: Lang,
    tts_mode: TtsMode,
    ui_lang: UiLang,

    // background jobs
    trans_job: Option<(TransTarget, String, mpsc::Receiver<Option<String>>)>,
    tts_job: Option<(TtsTarget, String, mpsc::Receiver<Result<PathBuf, String>>)>,

    // status line
    status: String,
}

impl RecallioApp {
    pub fn new(cc: &eframe::CreationContext<'_>, db: Db) -> Self {
        install_theme(&cc.egui_ctx);

        let default_lang = db
            .get_setting("default_lang")
            .and_then(|s| Lang::from_code(&s))
            .unwrap_or(Lang::Auto);
        let tts_mode = db
            .get_setting("tts_mode")
            .map(|s| TtsMode::from_code(&s))
            .unwrap_or(TtsMode::Both);
        let ui_lang = db
            .get_setting("ui_lang")
            .map(|s| UiLang::from_code(&s))
            .unwrap_or(UiLang::Ru);

        let decks = db.list_decks(now_secs());
        let selected_deck = decks.first().map(|d| d.id);
        let current = selected_deck.and_then(|id| db.next_due(id, now_secs()));

        let audio = Audio::new();
        let status = i18n::tr(ui_lang, "ready").to_string();

        Self {
            audio,
            db,
            decks,
            selected_deck,
            tab: Tab::Review,
            current,
            show_answer: false,
            add_front: String::new(),
            add_back: String::new(),
            add_word: String::new(),
            add_lang: Lang::Auto,
            add_transcription: String::new(),
            add_image: None,
            add_audio: None,
            add_tts_word: None,
            adding_deck: false,
            new_deck_name: String::new(),
            import_path: String::new(),
            import_job: None,
            search: String::new(),
            expanded: HashSet::new(),
            previews: HashMap::new(),
            textures: HashMap::new(),
            default_lang,
            tts_mode,
            ui_lang,
            trans_job: None,
            tts_job: None,
            status,
        }
    }

    fn t<'a>(&self, key: &'a str) -> &'a str {
        i18n::tr(self.ui_lang, key)
    }

    fn tf(&self, key: &str, args: &[&str]) -> String {
        let s = i18n::tr(self.ui_lang, key);
        let mut out = s.to_string();
        for (i, a) in args.iter().enumerate() {
            out = out.replace(&format!("{{{}}}", i), a);
        }
        out
    }

    fn refresh_decks(&mut self) {
        self.decks = self.db.list_decks(now_secs());
        if let Some(sel) = self.selected_deck {
            if !self.decks.iter().any(|d| d.id == sel) {
                self.selected_deck = self.decks.first().map(|d| d.id);
            }
        } else {
            self.selected_deck = self.decks.first().map(|d| d.id);
        }
    }

    fn refresh_current(&mut self) {
        self.current = self
            .selected_deck
            .and_then(|id| self.db.next_due(id, now_secs()));
        self.show_answer = false;
    }

    fn select_deck(&mut self, id: i64) {
        self.selected_deck = Some(id);
        self.tab = Tab::Review;
        self.show_answer = false;
        self.refresh_current();
    }

    // ---- background jobs ----

    fn suggest_transcription(&mut self, target: TransTarget, word: String, lang: Lang) {
        let word = word.trim().to_string();
        if word.is_empty() {
            return;
        }
        let concrete = lang.resolve(&word);
        let cache_key = format!("{}:{}", concrete.code(), word.to_lowercase());
        if let Some(c) = self.db.trans_cache_get(&cache_key) {
            self.apply_transcription(target, c);
            return;
        }
        let (tx, rx) = mpsc::channel();
        let w = word.clone();
        std::thread::spawn(move || {
            let res = crate::transcribe::fetch_transcription(&w, lang);
            let _ = tx.send(res);
        });
        self.trans_job = Some((target, cache_key, rx));
        self.status = self.tf("status_lookup", &[&word]);
    }

    fn apply_transcription(&mut self, target: TransTarget, value: String) {
        match target {
            TransTarget::AddForm => self.add_transcription = value,
            TransTarget::Card(id) => {
                let _ = self.db.set_transcription(id, &value);
                if let Some(c) = &mut self.current {
                    if c.id == id {
                        c.transcription = Some(value);
                    }
                }
            }
        }
    }

    fn play_word(&mut self, word: String, lang: Lang, target: TtsTarget) {
        let word = word.trim().to_string();
        if word.is_empty() {
            self.status = self.t("status_nothing_to_play").to_string();
            return;
        }
        if self.audio.is_none() {
            self.audio = Audio::new();
        }
        if self.audio.is_none() {
            self.status = self.t("status_no_audio").to_string();
            return;
        }
        let concrete = lang.resolve(&word);
        let code = concrete.code().to_string();
        self.add_tts_word = match target {
            TtsTarget::AddFormAttach => Some(word.clone()),
            _ => None,
        };

        // Play from cache if the card already has audio.
        if let TtsTarget::Card(id) = target {
            if let Some(card) = self.db.get_card(id) {
                if let Some(af) = &card.audio_file {
                    let full = self.db.data_dir.join(af);
                    if full.exists() {
                        if let Some(a) = &self.audio {
                            let _ = a.play_file(&full);
                        }
                        return;
                    }
                }
            }
        }

        let (tx, rx) = mpsc::channel();
        let data_dir = self.db.data_dir.clone();
        let mode = self.tts_mode;
        let w = word.clone();
        std::thread::spawn(move || {
            let res = tts::generate_audio(&w, concrete, &data_dir, mode);
            let _ = tx.send(res);
        });
        self.tts_job = Some((target, code, rx));
        self.status = self.tf("status_synth", &[&word]);
    }

    fn card_has_audio(&self, card: &Card) -> bool {
        card.audio_file
            .as_ref()
            .map(|f| self.db.data_dir.join(f).exists())
            .unwrap_or(false)
    }

    fn play_media(&mut self, path: PathBuf) {
        if !path.exists() {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            self.status = self.tf("media_missing", &[&name]);
            return;
        }
        if self.audio.is_none() {
            self.audio = Audio::new();
        }
        match &self.audio {
            Some(a) => match a.play_file(&path) {
                Ok(()) => self.status = self.t("status_playing").to_string(),
                Err(e) => self.status = self.tf("status_audio_error", &[&e]),
            },
            None => self.status = self.t("status_no_audio").to_string(),
        }
    }

    fn poll_jobs(&mut self) {
        // transcription
        if let Some((target, cache_key, rx)) = self.trans_job.take() {
            match rx.try_recv() {
                Ok(Some(v)) => {
                    let _ = self.db.trans_cache_set(&cache_key, &v);
                    self.apply_transcription(target, v);
                    self.status = self.t("status_trans_found").to_string();
                }
                Ok(None) => {
                    self.status = self.t("status_trans_none").to_string();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.trans_job = Some((target, cache_key, rx));
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }

        // audio
        if let Some((target, code, rx)) = self.tts_job.take() {
            match rx.try_recv() {
                Ok(Ok(path)) => {
                    let rel = path
                        .strip_prefix(&self.db.data_dir)
                        .ok()
                        .map(|r| r.to_string_lossy().replace('\\', "/"));
                    match target {
                        TtsTarget::Card(id) => {
                            if let Some(rel) = &rel {
                                let _ = self.db.set_audio(id, rel, &code);
                                if let Some(c) = &mut self.current {
                                    if c.id == id {
                                        c.audio_file = Some(rel.clone());
                                    }
                                }
                            }
                        }
                        TtsTarget::AddFormAttach => {
                            let word = self.add_tts_word.take().unwrap_or_default();
                            let ext = path
                                .extension()
                                .map(|e| e.to_string_lossy().to_string())
                                .unwrap_or_else(|| "mp3".to_string());
                            let stem: String = word.chars().take(40).collect();
                            let desired = if stem.is_empty() {
                                format!("tts.{ext}")
                            } else {
                                format!("tts-{stem}.{ext}")
                            };
                            match self.store_audio(&path, &desired) {
                                Ok(name) => self.add_audio = Some(name),
                                Err(e) => {
                                    self.status = self.tf("status_audio_failed", &[&e]);
                                }
                            }
                        }
                        TtsTarget::AddFormPreview => {}
                    }
                    if let Some(a) = &self.audio {
                        match a.play_file(&path) {
                            Ok(()) => self.status = self.t("status_playing").to_string(),
                            Err(e) => self.status = self.tf("status_audio_error", &[&e]),
                        }
                    }
                }
                Ok(Err(e)) => {
                    self.add_tts_word = None;
                    self.status = self.tf("status_audio_error", &[&e]);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.tts_job = Some((target, code, rx));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.add_tts_word = None;
                }
            }
        }

        // import
        if let Some(rx) = self.import_job.take() {
            match rx.try_recv() {
                Ok(Ok(r)) => {
                    let cards = r.cards.to_string();
                    let updated = r.updated.to_string();
                    let skipped = r.skipped.to_string();
                    let media = r.media.to_string();
                    self.status = self.tf("status_imported", &[&cards, &updated, &skipped, &media]);
                    self.refresh_decks();
                    if let Some(id) = r.first_deck {
                        self.selected_deck = Some(id);
                    }
                    self.expanded.clear();
                    self.previews.clear();
                    self.refresh_current();
                    self.tab = Tab::Browse;
                }
                Ok(Err(e)) => {
                    self.status = self.tf("status_import_failed", &[&e]);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.import_job = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }
    }

    // ---- rich card rendering ----

    fn texture_for(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::load::SizedTexture> {
        if let Some(entry) = self.textures.get(path) {
            return entry.as_ref().map(egui::load::SizedTexture::from_handle);
        }
        let loaded = load_texture(ctx, path);
        let out = loaded.as_ref().map(egui::load::SizedTexture::from_handle);
        self.textures.insert(path.to_path_buf(), loaded);
        out
    }

    /// Draw card HTML, returning a media file to play if the user clicked a
    /// sound button.
    fn render_html(
        &mut self,
        ui: &mut egui::Ui,
        html: &str,
        text_size: f32,
        max_img_height: f32,
    ) -> Option<PathBuf> {
        let segments = richtext::parse(html);
        let max_w = (ui.available_width() - 8.0).max(64.0);
        let has_real_sound = segments
            .iter()
            .any(|s| matches!(s, Segment::Sound(n) if !is_generated_tts(n)));
        let mut to_play = None;

        for seg in segments {
            match seg {
                Segment::Text(t) => {
                    ui.label(RichText::new(t).size(text_size));
                }
                Segment::Image(name) => {
                    let path = self.db.data_dir.join("media").join(&name);
                    match self.texture_for(ui.ctx(), &path) {
                        Some(tex) => {
                            let size = tex.size;
                            let scale = (max_w / size.x)
                                .min(max_img_height / size.y)
                                .min(1.0);
                            let display = size * scale.max(0.05);
                            ui.add(
                                egui::Image::new(egui::load::SizedTexture::new(tex.id, display))
                                    .corner_radius(egui::CornerRadius::same(8)),
                            );
                        }
                        None => {
                            ui.label(
                                RichText::new(self.tf("media_missing", &[&name]))
                                    .italics()
                                    .size(12.0)
                                    .color(TEXT_DIM),
                            );
                        }
                    }
                }
                Segment::Sound(name) => {
                    // Auto-generated TTS duplicates ("azure-...") are noise
                    // when the deck already has a real pronunciation clip.
                    if is_generated_tts(&name) && has_real_sound {
                        continue;
                    }
                    let safe = richtext::sanitize_media_name(&name);
                    let path = self.db.data_dir.join("media").join(&safe);
                    if !path.exists() {
                        continue;
                    }
                    let label = self.t("play_audio").to_string();
                    let btn = egui::Button::new(RichText::new(label).size(13.0))
                        .min_size(egui::vec2(0.0, 28.0));
                    if ui.add(btn).on_hover_text(name).clicked() {
                        to_play = Some(path);
                    }
                }
            }
        }

        to_play
    }
}

impl eframe::App for RecallioApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let busy = self.trans_job.is_some() || self.tts_job.is_some() || self.import_job.is_some();
        if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        self.poll_jobs();

        egui::Panel::bottom("status_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(self.status.as_str()).small().color(TEXT_DIM));
            });
        });

        egui::Panel::left("sidebar_v2")
            .resizable(true)
            .default_size(250.0)
            .min_size(190.0)
            .max_size(340.0)
            .frame(
                egui::Frame::default()
                    .fill(Color32::from_rgb(26, 28, 35))
                    .inner_margin(egui::Margin::symmetric(12, 10)),
            )
            .show(ui, |ui| {
                self.sidebar(ui);
            });

        egui::CentralPanel::default_margins().show(ui, |ui| {
            self.main_panel(ui);
        });
    }
}

impl RecallioApp {
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.label(RichText::new("Recallio").size(24.0).strong());
        ui.label(
            RichText::new(self.t("tagline"))
                .size(11.0)
                .color(TEXT_DIM),
        );
        ui.add_space(14.0);

        let new_deck_label = format!("➕ {}", self.t("new_deck"));
        if ui
            .add(
                egui::Button::new(RichText::new(new_deck_label).size(14.0))
                    .min_size(egui::vec2(ui.available_width(), 34.0)),
            )
            .clicked()
        {
            self.adding_deck = !self.adding_deck;
            self.new_deck_name.clear();
        }
        if self.adding_deck {
            let mut submitted = false;
            let deck_hint = self.t("deck_name").to_string();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("✓").clicked() {
                        submitted = true;
                    }
                    let edit_w = ui.available_width().max(40.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.new_deck_name)
                            .hint_text(deck_hint)
                            .desired_width(edit_w),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        submitted = true;
                    }
                });
            });
            if submitted {
                let name = self.new_deck_name.trim().to_string();
                if !name.is_empty() {
                    if let Ok(id) = self.db.get_or_create_deck(&name) {
                        self.adding_deck = false;
                        self.new_deck_name.clear();
                        self.refresh_decks();
                        self.select_deck(id);
                    }
                }
            }
        }

        ui.add_space(10.0);
        ui.separator();
        ui.add_space(6.0);

        let decks = self.decks.clone();
        let mut clicked: Option<i64> = None;
        let mut deleted: Option<i64> = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if decks.is_empty() {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(self.t("review_no_deck"))
                            .size(12.0)
                            .color(TEXT_DIM),
                    );
                }
                for deck in &decks {
                    let selected = self.selected_deck == Some(deck.id);
                    let mut frame = egui::Frame::default()
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .corner_radius(egui::CornerRadius::same(10));
                    if selected {
                        frame = frame.fill(ACCENT_DIM);
                    }
                    let stats = self.tf(
                        "deck_stats",
                        &[&deck.total.to_string(), &deck.due.to_string()],
                    );
                    let inner = frame
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(Align::Center),
                                    |ui| {
                                        if deck.due > 0 {
                                            egui::Frame::default()
                                                .fill(ACCENT)
                                                .corner_radius(egui::CornerRadius::same(9))
                                                .inner_margin(egui::Margin::symmetric(7, 1))
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        RichText::new(deck.due.to_string())
                                                            .size(11.0)
                                                            .color(Color32::WHITE),
                                                    );
                                                });
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.vertical(|ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&deck.name)
                                                                .strong()
                                                                .size(14.0),
                                                        )
                                                        .truncate(),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(stats)
                                                                .size(11.0)
                                                                .color(TEXT_DIM),
                                                        )
                                                        .truncate(),
                                                    );
                                                });
                                            },
                                        );
                                    },
                                );
                            });
                        })
                        .response;

                    let resp = ui.interact(
                        inner.rect,
                        inner.id.with(("deck", deck.id)),
                        egui::Sense::click(),
                    );
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        clicked = Some(deck.id);
                    }
                    resp.context_menu(|ui| {
                        if ui.button(self.t("delete_deck")).clicked() {
                            deleted = Some(deck.id);
                            ui.close();
                        }
                    });
                    ui.add_space(4.0);
                }
            });

        if let Some(id) = clicked {
            self.select_deck(id);
        }
        if let Some(id) = deleted {
            let _ = self.db.delete_deck(id);
            self.refresh_decks();
            self.refresh_current();
        }
    }

    fn main_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for (tab, key) in [
                (Tab::Review, "tab_review"),
                (Tab::Browse, "tab_browse"),
                (Tab::Add, "tab_add"),
                (Tab::Import, "tab_import"),
                (Tab::Settings, "tab_settings"),
            ] {
                let selected = self.tab == tab;
                let btn = egui::Button::new(RichText::new(self.t(key)).size(14.0))
                    .fill(if selected { ACCENT_DIM } else { Color32::TRANSPARENT })
                    .stroke(if selected {
                        Stroke::new(1.0, ACCENT)
                    } else {
                        Stroke::NONE
                    })
                    .corner_radius(egui::CornerRadius::same(8))
                    .min_size(egui::vec2(0.0, 30.0));
                if ui.add(btn).clicked() {
                    if tab == Tab::Review {
                        self.refresh_current();
                    }
                    self.tab = tab;
                }
            }
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(10.0);

        match self.tab {
            Tab::Review => self.review_ui(ui),
            Tab::Browse => self.browse_ui(ui),
            Tab::Add => self.add_ui(ui),
            Tab::Import => self.import_ui(ui),
            Tab::Settings => self.settings_ui(ui),
        }
    }

    // ---- review ----

    fn review_ui(&mut self, ui: &mut egui::Ui) {
        let Some(deck_id) = self.selected_deck else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(self.t("review_no_deck")).size(16.0));
            });
            return;
        };

        let now = now_secs();
        if self.current.is_none() {
            self.current = self.db.next_due(deck_id, now);
        }

        let Some(card) = self.current.clone() else {
            self.review_done_ui(ui, deck_id);
            return;
        };

        // Keyboard shortcuts: space = show answer / Good, 1-4 = grade.
        let mut grade_key: Option<Grade> = None;
        ui.input(|i| {
            if i.key_pressed(egui::Key::Space) {
                if self.show_answer {
                    grade_key = Some(Grade::Good);
                } else {
                    self.show_answer = true;
                }
            }
            if self.show_answer {
                if i.key_pressed(egui::Key::Num1) {
                    grade_key = Some(Grade::Again);
                }
                if i.key_pressed(egui::Key::Num2) {
                    grade_key = Some(Grade::Hard);
                }
                if i.key_pressed(egui::Key::Num3) {
                    grade_key = Some(Grade::Good);
                }
                if i.key_pressed(egui::Key::Num4) {
                    grade_key = Some(Grade::Easy);
                }
            }
        });

        let deck_name = self.db.deck_name(deck_id).unwrap_or_default();
        let remaining = self.tf(
            "review_remaining",
            &[&self.db.count_due(deck_id, now).to_string()],
        );
        ui.horizontal(|ui| {
            ui.label(RichText::new(deck_name).size(17.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(remaining).size(12.0).color(TEXT_DIM));
            });
        });
        ui.add_space(4.0);

        let show_label = self.t("show_answer").to_string();
        let show_hint = self.t("show_answer_hint").to_string();
        let grade_hint = self.t("grade_hint").to_string();
        let pronounce_label = self.t("pronounce").to_string();
        let trans_prefix = self.t("transcription_prefix").to_string();
        let grade_labels = [
            self.t("grade_again").to_string(),
            self.t("grade_hard").to_string(),
            self.t("grade_good").to_string(),
            self.t("grade_easy").to_string(),
        ];
        let grades = [
            (Grade::Again, Color32::from_rgb(198, 62, 62)),
            (Grade::Hard, Color32::from_rgb(200, 138, 42)),
            (Grade::Good, Color32::from_rgb(56, 152, 76)),
            (Grade::Easy, Color32::from_rgb(56, 120, 200)),
        ];
        let previews = grades.map(|(g, _)| {
            let due = crate::srs::grade(&card, g, now).due;
            format_delay(due - now, self.ui_lang)
        });

        let mut sound: Option<PathBuf> = None;
        let mut clicked_grade: Option<Grade> = None;
        let mut pronounce = false;
        let show_answer = self.show_answer;
        let has_audio = self.card_has_audio(&card);

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(14.0);
                ui.vertical_centered(|ui| {
                    let card_w = (ui.available_width() - 32.0).clamp(280.0, 840.0);
                    egui::Frame::default()
                        .fill(SURFACE)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(egui::CornerRadius::same(16))
                        .inner_margin(egui::Margin::same(22))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().min(card_w));
                            if let Some(p) = self.render_html(ui, &card.front, 24.0, 320.0) {
                                sound = Some(p);
                            }
                            if show_answer {
                                ui.add_space(14.0);
                                ui.separator();
                                ui.add_space(12.0);
                                if let Some(t) = &card.transcription {
                                    ui.label(
                                        RichText::new(format!("{trans_prefix} {t}"))
                                            .monospace()
                                            .size(14.0)
                                            .color(TEXT_DIM),
                                    );
                                    ui.add_space(4.0);
                                }
                                if let Some(p) = self.render_html(ui, &card.back, 18.0, 320.0) {
                                    sound = Some(p);
                                }
                                if show_answer && has_audio {
                                    ui.add_space(10.0);
                                    ui.horizontal(|ui| {
                                        if ui.button(pronounce_label.clone()).clicked() {
                                            pronounce = true;
                                        }
                                    });
                                }
                            }
                        });
                    ui.add_space(18.0);

                    if !show_answer {
                        let w = card_w.min(420.0);
                        let btn = egui::Button::new(
                            RichText::new(show_label.clone())
                                .size(16.0)
                                .color(Color32::WHITE),
                        )
                        .fill(ACCENT)
                        .corner_radius(egui::CornerRadius::same(10))
                        .min_size(egui::vec2(w, 46.0));
                        if ui.add(btn).clicked() {
                            self.show_answer = true;
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new(show_hint.clone()).size(12.0).color(TEXT_DIM));
                    } else {
                        ui.columns(4, |cols| {
                            for (i, (g, color)) in grades.iter().enumerate() {
                                let text = format!("{}\n{}", grade_labels[i], previews[i]);
                                let w = cols[i].available_width();
                                let btn = egui::Button::new(
                                    RichText::new(text)
                                        .size(14.0)
                                        .color(Color32::WHITE),
                                )
                                .fill(*color)
                                .corner_radius(egui::CornerRadius::same(10))
                                .min_size(egui::vec2(w, 52.0));
                                if cols[i].add(btn).clicked() {
                                    clicked_grade = Some(*g);
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(RichText::new(grade_hint.clone()).size(12.0).color(TEXT_DIM));
                    }
                });
            });

        if let Some(p) = sound {
            self.play_media(p);
        }
        if pronounce {
            self.play_word(card.word.clone(), Lang::Auto, TtsTarget::Card(card.id));
        }
        if let Some(g) = clicked_grade.or(grade_key) {
            let _ = self.db.apply_grade(&card, g, now_secs());
            self.refresh_current();
            self.refresh_decks();
        }
    }

    fn review_done_ui(&mut self, ui: &mut egui::Ui, deck_id: i64) {
        let deck_name = self.db.deck_name(deck_id).unwrap_or_default();
        let total = self
            .decks
            .iter()
            .find(|d| d.id == deck_id)
            .map(|d| d.total)
            .unwrap_or(0);
        ui.add_space(50.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(self.t("review_done")).size(24.0));
            ui.add_space(8.0);
            if total == 0 {
                ui.label(
                    RichText::new(self.tf("review_deck_empty", &[&deck_name]))
                        .size(14.0)
                        .color(TEXT_DIM),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(self.t("review_hint"))
                        .size(12.0)
                        .color(TEXT_DIM),
                );
            } else {
                ui.label(
                    RichText::new(self.tf("review_deck_empty", &[&deck_name]))
                        .size(14.0)
                        .color(TEXT_DIM),
                );
            }
        });
    }

    // ---- browse ----

    fn browse_ui(&mut self, ui: &mut egui::Ui) {
        let Some(deck_id) = self.selected_deck else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(self.t("select_deck_first")).size(16.0));
            });
            return;
        };

        let deck_name = self.db.deck_name(deck_id).unwrap_or_default();
        let stats = self.decks.iter().find(|d| d.id == deck_id).map(|d| {
            self.tf(
                "deck_stats",
                &[&d.total.to_string(), &d.due.to_string()],
            )
        });
        let study_label = self.t("study").to_string();
        let mut study = false;

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(deck_name).size(22.0).strong());
                if let Some(stats) = stats {
                    ui.label(RichText::new(stats).size(12.0).color(TEXT_DIM));
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let btn = egui::Button::new(
                    RichText::new(study_label).size(14.0).color(Color32::WHITE),
                )
                .fill(ACCENT)
                .corner_radius(egui::CornerRadius::same(9))
                .min_size(egui::vec2(110.0, 34.0));
                if ui.add(btn).clicked() {
                    study = true;
                }
            });
        });
        if study {
            self.tab = Tab::Review;
            self.refresh_current();
            return;
        }

        ui.add_space(10.0);
        let search_hint = self.t("search").to_string();
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text(search_hint)
                    .desired_width(320.0),
            );
            if !self.search.is_empty() && ui.button("✕").clicked() {
                self.search.clear();
            }
        });
        ui.add_space(8.0);

        let cards = self.db.list_cards(deck_id, &self.search);
        for card in &cards {
            if !self.previews.contains_key(&card.id) {
                self.previews.insert(
                    card.id,
                    (
                        shorten(&richtext::plain_text(&card.front), 170),
                        shorten(&richtext::plain_text(&card.back), 190),
                    ),
                );
            }
        }
        let n = cards.len().to_string();
        ui.label(
            RichText::new(self.tf("n_cards", &[&n]))
                .size(12.0)
                .color(TEXT_DIM),
        );
        ui.add_space(4.0);

        if cards.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(self.t("no_cards_in_deck"))
                        .size(14.0)
                        .color(TEXT_DIM),
                );
            });
            return;
        }

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for card in &cards {
                    self.browse_row(ui, card);
                }
            });
    }

    fn browse_row(&mut self, ui: &mut egui::Ui, card: &Card) {
        let expanded = self.expanded.contains(&card.id);
        let (front, back) = self
            .previews
            .get(&card.id)
            .cloned()
            .unwrap_or_default();
        let delete_hint = self.t("delete").to_string();
        let field_front = self.t("field_front").to_string();
        let field_back = self.t("field_back").to_string();
        let pronounce_label = self.t("pronounce").to_string();
        let suggest_label = self.t("suggest_transcription").to_string();

        let mut delete = false;
        let mut play_word = false;
        let mut suggest = false;
        let mut sound: Option<PathBuf> = None;
        let has_audio = self.card_has_audio(card);

        egui::Frame::default()
            .fill(SURFACE)
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let arrow = if expanded { "▾" } else { "▸" };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(arrow).size(16.0))
                                .frame(false)
                                .min_size(egui::vec2(22.0, 22.0)),
                        )
                        .clicked()
                    {
                        if expanded {
                            self.expanded.remove(&card.id);
                        } else {
                            self.expanded.insert(card.id);
                        }
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(front).strong().size(15.0));
                        if !back.is_empty() {
                            ui.label(RichText::new(back).size(13.0).color(TEXT_DIM));
                        }
                        if let Some(t) = &card.transcription {
                            ui.label(RichText::new(t).monospace().size(12.0).color(TEXT_DIM));
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("✕").size(14.0))
                                    .frame(false)
                                    .min_size(egui::vec2(22.0, 22.0)),
                            )
                            .on_hover_text(delete_hint)
                            .clicked()
                        {
                            delete = true;
                        }
                        if has_audio
                            && ui
                                .add(
                                    egui::Button::new(RichText::new("🔊").size(15.0))
                                        .frame(false)
                                        .min_size(egui::vec2(22.0, 22.0)),
                                )
                                .clicked()
                        {
                            play_word = true;
                        }
                    });
                });
                if expanded {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(RichText::new(field_front).size(11.0).color(TEXT_DIM));
                    if let Some(p) = self.render_html(ui, &card.front, 16.0, 320.0) {
                        sound = Some(p);
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(field_back).size(11.0).color(TEXT_DIM));
                    if let Some(p) = self.render_html(ui, &card.back, 16.0, 320.0) {
                        sound = Some(p);
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if has_audio && ui.button(pronounce_label).clicked() {
                            play_word = true;
                        }
                        if ui.button(suggest_label).clicked() {
                            suggest = true;
                        }
                    });
                }
            });

        if let Some(p) = sound {
            self.play_media(p);
        }
        if play_word {
            self.play_word(card.word.clone(), Lang::Auto, TtsTarget::Card(card.id));
        }
        if suggest {
            self.suggest_transcription(TransTarget::Card(card.id), card.word.clone(), self.default_lang);
        }
        if delete {
            let _ = self.db.delete_card(card.id);
            self.expanded.remove(&card.id);
            self.previews.remove(&card.id);
            if self.current.as_ref().map(|c| c.id) == Some(card.id) {
                self.refresh_current();
            }
            self.refresh_decks();
            self.status = self.t("status_deleted").to_string();
        }
        ui.add_space(6.0);
    }

    fn add_ui(&mut self, ui: &mut egui::Ui) {
        let Some(deck_id) = self.selected_deck else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(self.t("select_deck_first")).size(16.0));
            });
            return;
        };

        ui.add_space(4.0);
        egui::Frame::default()
            .fill(SURFACE)
            .corner_radius(egui::CornerRadius::same(12))
            .inner_margin(egui::Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().min(760.0));
                egui::Grid::new("add_card_grid")
                    .num_columns(2)
                    .spacing([12.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(self.t("field_front"));
                        ui.add(
                            egui::TextEdit::multiline(&mut self.add_front)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY),
                        );
                        ui.end_row();

                        ui.label(self.t("field_back"));
                        ui.add(
                            egui::TextEdit::multiline(&mut self.add_back)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY),
                        );
                        ui.end_row();

                        ui.label(self.t("field_image"));
                        ui.horizontal(|ui| {
                            if ui.button(self.t("add_image")).clicked() {
                                if let Some(path) = rfd::FileDialog::new()
                                    .add_filter(
                                        "Images",
                                        &["png", "jpg", "jpeg", "gif", "webp", "bmp"],
                                    )
                                    .pick_file()
                                {
                                    self.attach_image(&path);
                                }
                            }
                            if let Some(name) = self.add_image.clone() {
                                let path = self.db.data_dir.join("media").join(&name);
                                if let Some(tex) = self.texture_for(ui.ctx(), &path) {
                                    let scale = (56.0 / tex.size.y).min(1.0);
                                    ui.add(
                                        egui::Image::new(egui::load::SizedTexture::new(
                                            tex.id,
                                            tex.size * scale,
                                        ))
                                        .corner_radius(egui::CornerRadius::same(6)),
                                    );
                                }
                                if ui.button("✕").on_hover_text(self.t("remove_image")).clicked()
                                {
                                    self.add_image = None;
                                }
                            }
                        });
                        ui.end_row();

                        ui.label(self.t("field_audio"));
                        ui.horizontal(|ui| {
                            if ui.button(self.t("add_audio")).clicked() {
                                if let Some(path) = rfd::FileDialog::new()
                                    .add_filter(
                                        "Audio",
                                        &["mp3", "wav", "ogg", "flac", "m4a", "opus"],
                                    )
                                    .pick_file()
                                {
                                    self.attach_audio(&path);
                                }
                            }
                            let generating = self.add_tts_word.is_some();
                            if ui
                                .add_enabled(
                                    !generating,
                                    egui::Button::new(self.t("generate_audio")),
                                )
                                .on_hover_text(self.t("generate_audio_hint"))
                                .clicked()
                            {
                                let word = answer_word(&self.add_word, &self.add_back);
                                self.play_word(word, self.add_lang, TtsTarget::AddFormAttach);
                            }
                            if generating {
                                ui.spinner();
                            }
                            if let Some(name) = self.add_audio.clone() {
                                let path = self.db.data_dir.join("media").join(&name);
                                let play = ui
                                    .add(
                                        egui::Button::new(RichText::new("▶").size(13.0))
                                            .frame(false)
                                            .min_size(egui::vec2(22.0, 22.0)),
                                    )
                                    .on_hover_text(name.clone())
                                    .clicked();
                                if play {
                                    self.play_media(path);
                                }
                                ui.label(
                                    RichText::new(shorten(&name, 36))
                                        .size(12.0)
                                        .color(TEXT_DIM),
                                );
                                if ui.button("✕").on_hover_text(self.t("remove_audio")).clicked()
                                {
                                    self.add_audio = None;
                                }
                            }
                        });
                        ui.end_row();

                        ui.label(self.t("field_word"));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.add_word)
                                .desired_width(f32::INFINITY),
                        );
                        ui.end_row();

                        ui.label(self.t("language"));
                        language_combo(ui, &mut self.add_lang, self.ui_lang);
                        ui.end_row();

                        ui.label(self.t("transcription"));
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_transcription)
                                    .desired_width(260.0),
                            );
                            if ui.button(self.t("suggest")).clicked() {
                                let word = answer_word(&self.add_word, &self.add_back);
                                self.suggest_transcription(TransTarget::AddForm, word, self.add_lang);
                            }
                        });
                        ui.end_row();
                    });
            });

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(self.t("save_card"))
                            .size(15.0)
                            .color(Color32::WHITE),
                    )
                    .fill(ACCENT)
                    .corner_radius(egui::CornerRadius::same(9))
                    .min_size(egui::vec2(150.0, 36.0)),
                )
                .clicked()
            {
                self.save_card(deck_id);
            }
            if ui.button(self.t("preview")).clicked() {
                let word = answer_word(&self.add_word, &self.add_back);
                self.play_word(word, self.add_lang, TtsTarget::AddFormPreview);
            }
        });
    }

    fn save_card(&mut self, deck_id: i64) {
        let mut front = self.add_front.trim().to_string();
        let raw_back = self.add_back.trim().to_string();
        let mut back = raw_back.clone();
        if front.is_empty() && raw_back.is_empty() && self.add_image.is_none() && self.add_audio.is_none()
        {
            self.status = self.t("status_empty").to_string();
            return;
        }
        if let Some(image) = &self.add_image {
            if !front.is_empty() {
                front.push(' ');
            }
            front.push_str(&format!("<img src=\"{image}\">"));
        }
        if let Some(audio) = &self.add_audio {
            if !back.is_empty() {
                back.push(' ');
            }
            back.push_str(&format!("[sound:{audio}]"));
        }
        let mut word = self.add_word.trim().to_string();
        if word.is_empty() {
            word = raw_back.clone();
        }
        if word.is_empty() {
            word = richtext::plain_text(&front);
        }
        let trans = if self.add_transcription.trim().is_empty() {
            None
        } else {
            Some(self.add_transcription.trim().to_string())
        };
        match self.db.add_card(
            deck_id,
            &front,
            &back,
            &word,
            trans.as_deref(),
            None,
            None,
            None,
        ) {
            Ok(_) => {
                self.status = self.t("status_saved").to_string();
                self.add_front.clear();
                self.add_back.clear();
                self.add_word.clear();
                self.add_transcription.clear();
                self.add_image = None;
                self.add_audio = None;
                self.refresh_decks();
                self.refresh_current();
            }
            Err(e) => self.status = self.tf("status_save_failed", &[&e]),
        }
    }

    /// Copy a picked image into the media directory and remember its name for
    /// the card being composed.
    fn attach_image(&mut self, src: &Path) {
        if image::open(src).is_err() {
            self.status = self.tf("status_image_failed", &[src.to_string_lossy().as_ref()]);
            return;
        }
        let media = self.db.data_dir.join("media");
        let original = src
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut name = richtext::sanitize_media_name(&original);
        if name.is_empty() {
            self.status = self.tf("status_image_failed", &[src.to_string_lossy().as_ref()]);
            return;
        }
        let mut dest = media.join(&name);
        if dest.exists() {
            let stem = Path::new(&name)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "image".to_string());
            let ext = Path::new(&name)
                .extension()
                .map(|s| format!(".{}", s.to_string_lossy()))
                .unwrap_or_default();
            let mut n = 1;
            while dest.exists() {
                name = format!("{stem}_{n}{ext}");
                dest = media.join(&name);
                n += 1;
            }
        }
        match std::fs::copy(src, &dest) {
            Ok(_) => {
                self.textures.remove(&dest);
                self.add_image = Some(name);
            }
            Err(e) => self.status = self.tf("status_image_failed", &[&e.to_string()]),
        }
    }

    /// Copy a picked audio file into the media directory and remember it for
    /// the card being composed.
    fn attach_audio(&mut self, src: &Path) {
        let ext = src
            .extension()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "mp3" | "wav" | "ogg" | "flac" | "m4a" | "opus") {
            self.status = self.tf("status_audio_failed", &[src.to_string_lossy().as_ref()]);
            return;
        }
        let original = src
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        match self.store_audio(src, &original) {
            Ok(name) => self.add_audio = Some(name),
            Err(e) => self.status = self.tf("status_audio_failed", &[&e]),
        }
    }

    /// Copy an audio file into the media directory under `desired`, avoiding
    /// clashes with existing files. Returns the stored file name.
    fn store_audio(&self, src: &Path, desired: &str) -> Result<String, String> {
        let media = self.db.data_dir.join("media");
        let mut name = richtext::sanitize_media_name(desired);
        if name.is_empty() {
            return Err(src.to_string_lossy().to_string());
        }
        let mut dest = media.join(&name);
        if dest.exists() {
            let stem = Path::new(&name)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "audio".to_string());
            let ext = Path::new(&name)
                .extension()
                .map(|s| format!(".{}", s.to_string_lossy()))
                .unwrap_or_default();
            let mut n = 1;
            while dest.exists() {
                name = format!("{stem}_{n}{ext}");
                dest = media.join(&name);
                n += 1;
            }
        }
        std::fs::copy(src, &dest).map_err(|e| e.to_string())?;
        Ok(name)
    }

    fn import_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        egui::Frame::default()
            .fill(SURFACE)
            .corner_radius(egui::CornerRadius::same(12))
            .inner_margin(egui::Margin::same(18))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().min(680.0));
                ui.label(RichText::new(self.t("import_title")).size(16.0).strong());
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.import_path)
                            .hint_text("C:\\path\\to\\deck.apkg")
                            .desired_width(400.0),
                    );
                    if ui.button(self.t("browse")).clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Anki package", &["apkg"])
                            .pick_file()
                        {
                            self.import_path = path.to_string_lossy().to_string();
                        }
                    }
                });
                ui.add_space(12.0);
                let importing = self.import_job.is_some();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !importing,
                            egui::Button::new(
                                RichText::new(self.t("import_btn"))
                                    .size(14.0)
                                    .color(Color32::WHITE),
                            )
                            .fill(ACCENT)
                            .corner_radius(egui::CornerRadius::same(9))
                            .min_size(egui::vec2(170.0, 36.0)),
                        )
                        .clicked()
                    {
                        let path = PathBuf::from(self.import_path.trim());
                        if path.exists() {
                            self.start_import(path);
                        } else {
                            self.status = self.t("file_not_found").to_string();
                        }
                    }
                    if importing {
                        ui.spinner();
                        ui.label(
                            RichText::new(self.t("status_importing"))
                                .size(12.0)
                                .color(TEXT_DIM),
                        );
                    }
                });
                ui.add_space(12.0);
                ui.label(
                    RichText::new(self.t("import_help"))
                        .size(12.0)
                        .color(TEXT_DIM),
                );
            });
    }

    fn start_import(&mut self, path: PathBuf) {
        let (tx, rx) = mpsc::channel();
        let data_dir = self.db.data_dir.clone();
        std::thread::spawn(move || {
            let res = (|| -> Result<ImportResult, String> {
                let db = Db::open(&data_dir)?;
                anki::import_apkg(&db, &path)
            })();
            let _ = tx.send(res);
        });
        self.import_job = Some(rx);
        self.status = self.t("status_importing").to_string();
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        egui::Frame::default()
            .fill(SURFACE)
            .corner_radius(egui::CornerRadius::same(12))
            .inner_margin(egui::Margin::same(18))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().min(680.0));
                egui::Grid::new("settings_grid")
                    .num_columns(2)
                    .spacing([12.0, 12.0])
                    .show(ui, |ui| {
                        ui.label(self.t("ui_language"));
                        egui::ComboBox::from_id_salt("ui_lang")
                            .selected_text(self.ui_lang.label())
                            .show_ui(ui, |ui| {
                                for l in UiLang::ALL {
                                    ui.selectable_value(&mut self.ui_lang, *l, l.label());
                                }
                            });
                        ui.end_row();

                        ui.label(self.t("default_language"));
                        language_combo(ui, &mut self.default_lang, self.ui_lang);
                        ui.end_row();

                        ui.label(self.t("tts_mode"));
                        egui::ComboBox::from_id_salt("tts_mode")
                            .selected_text(tts_label(self.ui_lang, self.tts_mode))
                            .show_ui(ui, |ui| {
                                for m in [TtsMode::Both, TtsMode::OnlineOnly, TtsMode::EspeakOnly] {
                                    ui.selectable_value(&mut self.tts_mode, m, tts_label(self.ui_lang, m));
                                }
                            });
                        ui.end_row();
                    });

                ui.add_space(16.0);
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(self.t("save_settings"))
                                .size(14.0)
                                .color(Color32::WHITE),
                        )
                        .fill(ACCENT)
                        .corner_radius(egui::CornerRadius::same(9))
                        .min_size(egui::vec2(180.0, 34.0)),
                    )
                    .clicked()
                {
                    let _ = self.db.set_setting("default_lang", self.default_lang.code());
                    let _ = self.db.set_setting("tts_mode", self.tts_mode.code());
                    let _ = self.db.set_setting("ui_lang", self.ui_lang.code());
                    self.status = self.t("status_settings_saved").to_string();
                }
                ui.add_space(12.0);
                ui.label(
                    RichText::new(self.t("settings_help"))
                        .size(12.0)
                        .color(TEXT_DIM),
                );
            });
    }
}

fn install_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.visuals = egui::Visuals::dark();
        let v = &mut style.visuals;
        v.panel_fill = BG;
        v.window_fill = SURFACE;
        v.extreme_bg_color = Color32::from_rgb(16, 17, 21);
        v.faint_bg_color = Color32::from_rgb(28, 31, 38);
        v.selection.bg_fill = ACCENT_DIM;
        v.selection.stroke = Stroke::new(1.0, ACCENT);

        v.widgets.noninteractive.bg_fill = SURFACE;
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_DIM);
        v.widgets.inactive.bg_fill = SURFACE;
        v.widgets.inactive.weak_bg_fill = SURFACE;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, Color32::from_rgb(226, 229, 235));
        v.widgets.hovered.bg_fill = Color32::from_rgb(42, 46, 56);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(42, 46, 56);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        v.widgets.active.bg_fill = ACCENT_DIM;
        v.widgets.active.weak_bg_fill = ACCENT_DIM;
        v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        v.widgets.inactive.corner_radius = egui::CornerRadius::same(8);
        v.widgets.hovered.corner_radius = egui::CornerRadius::same(8);
        v.widgets.active.corner_radius = egui::CornerRadius::same(8);

        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(22.0));
        style
            .text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(11.0));
    });
}

fn load_texture(ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
    let img = image::open(path).ok()?;
    let img = if img.width() > 1600 || img.height() > 1600 {
        img.thumbnail(1600, 1600)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    Some(ctx.load_texture(
        path.to_string_lossy().to_string(),
        color_image,
        egui::TextureOptions::LINEAR,
    ))
}

/// Audio files produced by AwesomeTTS/Azure are named `azure-<uuid>.mp3`.
fn is_generated_tts(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("azure-")
}

fn shorten(s: &str, max_chars: usize) -> String {
    if let Some((byte_idx, _)) = s.char_indices().nth(max_chars) {
        let mut out = s[..byte_idx].to_string();
        out.push('…');
        out
    } else {
        s.to_string()
    }
}

fn format_delay(secs: i64, lang: UiLang) -> String {
    let ru = lang == UiLang::Ru;
    if secs <= 0 {
        return if ru { "сейчас".into() } else { "now".into() };
    }
    let days = secs / 86_400;
    if days >= 365 {
        format!("{} {}", days / 365, if ru { "г" } else { "y" })
    } else if days >= 30 {
        format!("{} {}", days / 30, if ru { "мес" } else { "mo" })
    } else if days >= 1 {
        format!("{} {}", days, if ru { "д" } else { "d" })
    } else if secs >= 3_600 {
        format!("{} {}", secs / 3_600, if ru { "ч" } else { "h" })
    } else {
        format!("{} {}", (secs / 60).max(1), if ru { "м" } else { "m" })
    }
}

fn language_combo(ui: &mut egui::Ui, value: &mut Lang, ui_lang: UiLang) {
    egui::ComboBox::from_id_salt("lang_combo")
        .selected_text(i18n::tr(ui_lang, value.i18n_key()))
        .show_ui(ui, |ui| {
            for l in Lang::ALL {
                ui.selectable_value(value, *l, i18n::tr(ui_lang, l.i18n_key()));
            }
        });
}

fn tts_label(ui_lang: UiLang, mode: TtsMode) -> &'static str {
    match mode {
        TtsMode::Both => i18n::tr(ui_lang, "tts_both"),
        TtsMode::OnlineOnly => i18n::tr(ui_lang, "tts_online"),
        TtsMode::EspeakOnly => i18n::tr(ui_lang, "tts_espeak"),
    }
}

/// The word to transcribe/pronounce: the explicit word field if given,
/// otherwise the answer (back) text.
fn answer_word(explicit: &str, back: &str) -> String {
    let w = explicit.trim();
    if !w.is_empty() {
        w.to_string()
    } else {
        back.trim().to_string()
    }
}
