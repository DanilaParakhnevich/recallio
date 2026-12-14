use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use eframe::egui::{self, Align, Color32, Layout, RichText, Stroke};

use crate::anki::{self, ImportResult};
use crate::audio::Audio;
use crate::db::Db;
use crate::i18n::{self, UiLang};
use crate::lang::Lang;
use crate::models::{now_secs, Card, CardState, Deck, Grade};
use crate::platform::{self, FileKind};
use crate::richtext::{self, Segment};
use crate::srs::SrsConfig;
use crate::tts::{self, TtsMode};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Review,
    Browse,
    Add,
    Import,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Light,
    Midnight,
}

impl Theme {
    const ALL: [Theme; 2] = [Theme::Light, Theme::Midnight];

    fn code(self) -> &'static str {
        match self {
            Theme::Light => "light",
            Theme::Midnight => "midnight",
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        match code {
            "light" => Some(Theme::Light),
            "midnight" | "dark" => Some(Theme::Midnight),
            _ => None,
        }
    }

    fn label_key(self) -> &'static str {
        match self {
            Theme::Light => "theme_light",
            Theme::Midnight => "theme_midnight",
        }
    }

    fn palette(self) -> Palette {
        match self {
            Theme::Light => Palette {
                accent: Color32::from_rgb(45, 110, 226),
                accent_dim: Color32::from_rgb(208, 224, 250),
                bg: Color32::from_rgb(244, 245, 248),
                surface: Color32::from_rgb(253, 253, 254),
                sidebar: Color32::from_rgb(234, 236, 241),
                text: Color32::from_rgb(30, 33, 40),
                text_dim: Color32::from_rgb(103, 110, 124),
                border: Color32::from_rgb(214, 218, 226),
                hover: Color32::from_rgb(228, 232, 240),
                extreme_bg: Color32::WHITE,
                faint_bg: Color32::from_rgb(239, 241, 245),
            },
            Theme::Midnight => Palette {
                accent: Color32::from_rgb(96, 156, 255),
                accent_dim: Color32::from_rgb(28, 48, 86),
                bg: Color32::from_rgb(11, 15, 26),
                surface: Color32::from_rgb(19, 25, 40),
                sidebar: Color32::from_rgb(14, 19, 32),
                text: Color32::from_rgb(220, 228, 244),
                text_dim: Color32::from_rgb(126, 138, 162),
                border: Color32::from_rgb(35, 45, 66),
                hover: Color32::from_rgb(30, 40, 60),
                extreme_bg: Color32::from_rgb(7, 10, 18),
                faint_bg: Color32::from_rgb(16, 22, 34),
            },
        }
    }
}

#[derive(Clone, Copy)]
struct Palette {
    accent: Color32,
    accent_dim: Color32,
    bg: Color32,
    surface: Color32,
    sidebar: Color32,
    text: Color32,
    text_dim: Color32,
    border: Color32,
    hover: Color32,
    extreme_bg: Color32,
    faint_bg: Color32,
}

struct UndoGrade {
    card_id: i64,
    due: i64,
    interval: f64,
    ease: f64,
    reps: i64,
    lapses: i64,
    state: CardState,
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
    // export
    export_job: Option<mpsc::Receiver<Result<usize, String>>>,
    export_path: Option<PathBuf>,

    // browse
    search: String,
    browse_page: usize,
    expanded: HashSet<i64>,
    previews: HashMap<i64, (String, String)>,

    // image textures, keyed by file path; None = failed to load
    textures: HashMap<PathBuf, Option<egui::TextureHandle>>,

    // settings
    default_lang: Lang,
    tts_mode: TtsMode,
    ui_lang: UiLang,
    theme: Theme,
    palette: Palette,
    srs: SrsConfig,
    space_grades: bool,

    // review helpers
    undo: Option<UndoGrade>,
    confirm_reset_deck: bool,
    confirm_wipe: bool,

    // background jobs
    trans_job: Option<(TransTarget, String, mpsc::Receiver<Option<String>>)>,
    tts_job: Option<(TtsTarget, String, mpsc::Receiver<Result<PathBuf, String>>)>,

    // status line
    status: String,
}

impl RecallioApp {
    pub fn new(cc: &eframe::CreationContext<'_>, db: Db) -> Self {
        Self::with_ctx(&cc.egui_ctx, db)
    }

    fn with_ctx(ctx: &egui::Context, db: Db) -> Self {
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
        let theme = db
            .get_setting("theme")
            .and_then(|s| Theme::from_code(&s))
            .unwrap_or(Theme::Midnight);
        let srs = SrsConfig::load(|k| db.get_setting(k));
        let space_grades = db
            .get_setting("space_grades")
            .map(|v| v != "0")
            .unwrap_or(true);
        install_theme(ctx, theme);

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
            export_job: None,
            export_path: None,
            search: String::new(),
            browse_page: 0,
            expanded: HashSet::new(),
            previews: HashMap::new(),
            textures: HashMap::new(),
            default_lang,
            tts_mode,
            ui_lang,
            theme,
            palette: theme.palette(),
            srs,
            space_grades,
            undo: None,
            confirm_reset_deck: false,
            confirm_wipe: false,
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
        self.confirm_reset_deck = false;
    }

    /// After a full wipe there are no decks; creating a card should still work,
    /// so fall back to a default deck that is created on demand.
    fn ensure_default_deck(&mut self) -> Option<i64> {
        let name = self.t("default_deck_name").to_string();
        match self.db.get_or_create_deck(&name) {
            Ok(id) => {
                self.refresh_decks();
                self.selected_deck = Some(id);
                Some(id)
            }
            Err(e) => {
                self.status = self.tf("status_save_failed", &[&e]);
                None
            }
        }
    }

    fn undo_last(&mut self) {
        let Some(u) = self.undo.take() else {
            return;
        };
        if self
            .db
            .set_schedule(
                u.card_id, u.due, u.interval, u.ease, u.reps, u.lapses, u.state,
            )
            .is_ok()
        {
            self.current = self.db.get_card(u.card_id);
            self.show_answer = false;
            self.refresh_decks();
            self.status = self.t("status_undone").to_string();
        }
    }

    fn select_deck(&mut self, id: i64) {
        self.selected_deck = Some(id);
        self.browse_page = 0;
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
                    self.search.clear();
                    self.browse_page = 0;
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

        // export
        if let Some(rx) = self.export_job.take() {
            match rx.try_recv() {
                Ok(Ok(n)) => {
                    if let Some(path) = self.export_path.take() {
                        platform::finish_save(&path);
                    }
                    self.status = self.tf("status_exported", &[&n.to_string()]);
                }
                Ok(Err(e)) => {
                    self.export_path = None;
                    self.status = self.tf("status_export_failed", &[&e]);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.export_job = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.export_path = None;
                }
            }
        }
    }

    // ---- rich card rendering ----

    fn texture_for(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
    ) -> Option<egui::load::SizedTexture> {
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
                            let scale = (max_w / size.x).min(max_img_height / size.y).min(1.0);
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
                                    .color(self.palette.text_dim),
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
                    if icon_text_button(
                        ui,
                        "🔊",
                        &label,
                        None,
                        self.palette.text,
                        egui::vec2(0.0, BTN_H),
                        true,
                    )
                    .on_hover_text(name)
                    .clicked()
                    {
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
        if platform::has_window_chrome() {
            handle_window_resize(&ctx);
        }
        let busy = self.trans_job.is_some()
            || self.tts_job.is_some()
            || self.import_job.is_some()
            || self.export_job.is_some();
        if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        self.poll_jobs();

        egui::Panel::bottom("status_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(self.status.as_str())
                        .small()
                        .color(self.palette.text_dim),
                );
            });
        });

        egui::Panel::top("topbar")
            .frame(
                egui::Frame::default()
                    .fill(self.palette.surface)
                    .inner_margin(egui::Margin::symmetric(14, 7)),
            )
            .show(ui, |ui| {
                self.topbar(ui);
            });

        let sidebar_frame = egui::Frame::default()
            .fill(self.palette.sidebar)
            .inner_margin(egui::Margin::symmetric(12, 10));
        if platform::compact_layout() {
            egui::Panel::top("sidebar_v2")
                .resizable(true)
                .default_size(150.0)
                .min_size(92.0)
                .max_size(280.0)
                .frame(sidebar_frame)
                .show(ui, |ui| {
                    self.sidebar(ui);
                });
        } else {
            egui::Panel::left("sidebar_v2")
                .resizable(true)
                .default_size(250.0)
                .min_size(190.0)
                .max_size(340.0)
                .frame(sidebar_frame)
                .show(ui, |ui| {
                    self.sidebar(ui);
                });
        }

        egui::CentralPanel::default_margins().show(ui, |ui| {
            self.main_panel(ui);
        });
    }
}

impl RecallioApp {
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);

        let spacing = ui.spacing().item_spacing.x;
        let btn_w = ((ui.available_width() - spacing) / 2.0).max(60.0);
        let import_selected = self.tab == Tab::Import;
        ui.horizontal(|ui| {
            let new_deck_label = self.t("new_deck").to_string();
            if ui
                .add(
                    egui::Button::new(RichText::new(new_deck_label).size(13.0))
                        .min_size(egui::vec2(btn_w, BTN_H)),
                )
                .clicked()
            {
                self.adding_deck = !self.adding_deck;
                self.new_deck_name.clear();
            }
            let import_btn = egui::Button::new(RichText::new(self.t("tab_import")).size(13.0))
                .min_size(egui::vec2(btn_w, BTN_H))
                .fill(if import_selected {
                    self.palette.accent_dim
                } else {
                    Color32::TRANSPARENT
                });
            if ui.add(import_btn).clicked() {
                self.tab = Tab::Import;
            }
        });
        if self.adding_deck {
            let mut submitted = false;
            let deck_hint = self.t("deck_name").to_string();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, "✓", 13.0, true, "").clicked() {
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
                            .color(self.palette.text_dim),
                    );
                }
                for deck in &decks {
                    let selected = self.selected_deck == Some(deck.id);
                    let mut frame = egui::Frame::default()
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .corner_radius(egui::CornerRadius::same(10));
                    if selected {
                        frame = frame.fill(self.palette.accent_dim);
                    }
                    let stats = self.tf(
                        "deck_stats",
                        &[&deck.total.to_string(), &deck.due.to_string()],
                    );
                    let inner = frame
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    if deck.due > 0 {
                                        egui::Frame::default()
                                            .fill(self.palette.accent)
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
                                                            .color(self.palette.text_dim),
                                                    )
                                                    .truncate(),
                                                );
                                            });
                                        },
                                    );
                                });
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

    fn topbar(&mut self, ui: &mut egui::Ui) {
        if platform::compact_layout() {
            self.topbar_compact(ui);
            return;
        }
        const BAR_H: f32 = 36.0;
        let origin = ui.cursor().min;
        let width = ui.available_width();
        let bar_left = origin.x + 6.0;
        let bar_top = origin.y;
        let bar_right = origin.x + width - 6.0;

        let active = self.tab;
        let tabs = [
            (Tab::Review, "tab_review"),
            (Tab::Browse, "tab_browse"),
            (Tab::Add, "tab_add"),
            (Tab::Settings, "tab_settings"),
        ];
        let labels: Vec<String> = tabs
            .iter()
            .map(|(_, key)| self.t(key).to_string())
            .collect();
        let due: i64 = self.decks.iter().map(|d| d.due).sum();
        let due_label = self.t("review_remaining").replace("{0}", &due.to_string());
        let maximized = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
        let mut clicked_tab: Option<Tab> = None;
        let mut window_cmd: Option<egui::ViewportCommand> = None;
        let mut tabs_start = bar_left;
        let mut tabs_end = bar_right;
        let mut cluster_left = bar_right;
        ui.allocate_ui_with_layout(
            egui::vec2(width, BAR_H),
            Layout::left_to_right(Align::Center),
            |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(rect, egui::CornerRadius::same(7), self.palette.accent);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "R",
                    egui::FontId::proportional(15.0),
                    Color32::WHITE,
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Recallio")
                        .size(16.0)
                        .strong()
                        .color(self.palette.text),
                );
                ui.add_space(22.0);
                tabs_start = ui.cursor().min.x;
                for (i, (tab, _)) in tabs.iter().enumerate() {
                    let selected = active == *tab;
                    let text = if selected {
                        RichText::new(&labels[i]).size(13.5).color(Color32::WHITE)
                    } else {
                        RichText::new(&labels[i])
                            .size(13.5)
                            .color(self.palette.text_dim)
                    };
                    let btn = egui::Button::new(text)
                        .fill(if selected {
                            self.palette.accent
                        } else {
                            Color32::TRANSPARENT
                        })
                        .stroke(Stroke::NONE)
                        .corner_radius(egui::CornerRadius::same(8))
                        .min_size(egui::vec2(0.0, BTN_H));
                    if ui.add(btn).clicked() && !selected {
                        clicked_tab = Some(*tab);
                    }
                }
                tabs_end = ui.cursor().min.x;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let close = window_button(ui, WinBtn::Close, &self.palette);
                    cluster_left = cluster_left.min(close.rect.left());
                    if close.clicked() {
                        window_cmd = Some(egui::ViewportCommand::Close);
                    }
                    let maxb = window_button(ui, WinBtn::Max(maximized), &self.palette);
                    cluster_left = cluster_left.min(maxb.rect.left());
                    if maxb.clicked() {
                        window_cmd = Some(egui::ViewportCommand::Maximized(!maximized));
                    }
                    let minb = window_button(ui, WinBtn::Min, &self.palette);
                    cluster_left = cluster_left.min(minb.rect.left());
                    if minb.clicked() {
                        window_cmd = Some(egui::ViewportCommand::Minimized(true));
                    }
                    ui.add_space(10.0);
                    if due > 0 {
                        let chip = egui::Frame::default()
                            .fill(self.palette.accent_dim)
                            .corner_radius(egui::CornerRadius::same(9))
                            .inner_margin(egui::Margin::symmetric(9, 3))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(&due_label)
                                        .size(12.0)
                                        .color(self.palette.accent),
                                );
                            });
                        cluster_left = cluster_left.min(chip.response.rect.left());
                    }
                });
            },
        );
        self.drag_zone(
            ui,
            egui::Rect::from_min_max(
                egui::pos2(bar_left, bar_top),
                egui::pos2((tabs_start - 8.0).max(bar_left + 24.0), bar_top + BAR_H),
            ),
            "bar_drag_left",
        );
        if tabs_end + 24.0 < cluster_left {
            self.drag_zone(
                ui,
                egui::Rect::from_min_max(
                    egui::pos2(tabs_end + 8.0, bar_top),
                    egui::pos2(cluster_left - 8.0, bar_top + BAR_H),
                ),
                "bar_drag_mid",
            );
        }
        if let Some(cmd) = window_cmd {
            ui.ctx().send_viewport_cmd(cmd);
        }
        if let Some(tab) = clicked_tab {
            self.confirm_wipe = false;
            if tab == Tab::Review {
                self.refresh_current();
            }
            self.tab = tab;
        }
    }

    fn topbar_compact(&mut self, ui: &mut egui::Ui) {
        const BAR_H: f32 = 36.0;
        let active = self.tab;
        let tabs = [
            (Tab::Review, "tab_review"),
            (Tab::Browse, "tab_browse"),
            (Tab::Add, "tab_add"),
            (Tab::Settings, "tab_settings"),
        ];
        let mut clicked_tab: Option<Tab> = None;
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), BAR_H),
            Layout::left_to_right(Align::Center),
            |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(rect, egui::CornerRadius::same(7), self.palette.accent);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "R",
                    egui::FontId::proportional(15.0),
                    Color32::WHITE,
                );
                ui.add_space(6.0);
                egui::ScrollArea::horizontal()
                    .id_salt("topbar_tabs")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (tab, key) in tabs {
                                let selected = active == tab;
                                let label = self.t(key).to_string();
                                let text = if selected {
                                    RichText::new(label).size(13.5).color(Color32::WHITE)
                                } else {
                                    RichText::new(label).size(13.5).color(self.palette.text_dim)
                                };
                                let btn = egui::Button::new(text)
                                    .fill(if selected {
                                        self.palette.accent
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(egui::CornerRadius::same(8))
                                    .min_size(egui::vec2(0.0, BTN_H));
                                if ui.add(btn).clicked() && !selected {
                                    clicked_tab = Some(tab);
                                }
                            }
                        });
                    });
            },
        );
        if let Some(tab) = clicked_tab {
            self.confirm_wipe = false;
            if tab == Tab::Review {
                self.refresh_current();
            }
            self.tab = tab;
        }
    }

    fn drag_zone(&self, ui: &mut egui::Ui, rect: egui::Rect, id: &str) {
        if !platform::has_window_chrome() {
            return;
        }
        let resp = ui.interact(rect, ui.scope_id().with(id), egui::Sense::click_and_drag());
        if resp.is_pointer_button_down_on() && ui.ctx().input(|i| i.pointer.primary_pressed()) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    fn main_panel(&mut self, ui: &mut egui::Ui) {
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

        // Keyboard: Space/Enter = show answer, then Good (unless disabled);
        // 1-4 = grade; Ctrl+Z = undo the last grade.
        let mut grade_key: Option<Grade> = None;
        let mut undo_requested = false;
        ui.input(|i| {
            if i.key_pressed(egui::Key::Space) || i.key_pressed(egui::Key::Enter) {
                if self.show_answer {
                    if self.space_grades {
                        grade_key = Some(Grade::Good);
                    }
                } else {
                    self.show_answer = true;
                }
            }
            if i.modifiers.command && i.key_pressed(egui::Key::Z) {
                undo_requested = true;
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
        let undo_label = self.t("undo").to_string();
        let undo_hint = self.t("undo_hint").to_string();
        let has_undo = self.undo.is_some();
        ui.horizontal(|ui| {
            ui.label(RichText::new(deck_name).size(17.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(remaining)
                        .size(12.0)
                        .color(self.palette.text_dim),
                );
                if has_undo
                    && icon_text_button(
                        ui,
                        "↶",
                        &undo_label,
                        None,
                        self.palette.text,
                        egui::vec2(0.0, BTN_H),
                        true,
                    )
                    .on_hover_text(undo_hint)
                    .clicked()
                {
                    undo_requested = true;
                }
            });
        });
        ui.add_space(4.0);

        let show_label = self.t("show_answer").to_string();
        let show_hint = self.t("show_answer_hint").to_string();
        let grade_hint = self
            .t(if self.space_grades {
                "grade_hint"
            } else {
                "grade_hint_no_space"
            })
            .to_string();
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
            let due = crate::srs::grade(&card, g, now, &self.srs).due;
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
                        .fill(self.palette.surface)
                        .stroke(Stroke::new(1.0, self.palette.border))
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
                                            .color(self.palette.text_dim),
                                    );
                                    ui.add_space(4.0);
                                }
                                if let Some(p) = self.render_html(ui, &card.back, 18.0, 320.0) {
                                    sound = Some(p);
                                }
                                if show_answer && has_audio {
                                    ui.add_space(10.0);
                                    ui.horizontal(|ui| {
                                        if icon_text_button(
                                            ui,
                                            "🔊",
                                            &pronounce_label,
                                            None,
                                            self.palette.text,
                                            egui::vec2(0.0, BTN_H),
                                            true,
                                        )
                                        .clicked()
                                        {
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
                        .fill(self.palette.accent)
                        .corner_radius(egui::CornerRadius::same(10))
                        .min_size(egui::vec2(w, BIG_BTN_H));
                        if ui.add(btn).clicked() {
                            self.show_answer = true;
                        }
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(show_hint.clone())
                                .size(12.0)
                                .color(self.palette.text_dim),
                        );
                    } else {
                        ui.columns(4, |cols| {
                            for (i, (g, color)) in grades.iter().enumerate() {
                                let text = format!("{}\n{}", grade_labels[i], previews[i]);
                                let w = cols[i].available_width();
                                let font_size = if platform::compact_layout() {
                                    12.0
                                } else {
                                    14.0
                                };
                                let btn = egui::Button::new(
                                    RichText::new(text).size(font_size).color(Color32::WHITE),
                                )
                                .fill(*color)
                                .corner_radius(egui::CornerRadius::same(10))
                                .min_size(egui::vec2(w, BIG_BTN_H));
                                if cols[i].add(btn).clicked() {
                                    clicked_grade = Some(*g);
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(grade_hint.clone())
                                .size(12.0)
                                .color(self.palette.text_dim),
                        );
                    }
                });
            });

        if let Some(p) = sound {
            self.play_media(p);
        }
        if pronounce {
            self.play_word(card.word.clone(), Lang::Auto, TtsTarget::Card(card.id));
        }
        if undo_requested {
            self.undo_last();
        }
        if let Some(g) = clicked_grade.or(grade_key) {
            let snapshot = UndoGrade {
                card_id: card.id,
                due: card.due,
                interval: card.interval,
                ease: card.ease,
                reps: card.reps,
                lapses: card.lapses,
                state: card.state,
            };
            if self.db.apply_grade(&card, g, now_secs(), &self.srs).is_ok() {
                self.undo = Some(snapshot);
            }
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
        let empty_msg = self.tf("review_deck_empty", &[&deck_name]);
        let hint = self.t("review_hint").to_string();
        let done_label = self.t("review_done").to_string();
        let start_label = self
            .t(if self.confirm_reset_deck {
                "reset_deck_confirm"
            } else {
                "start_over"
            })
            .to_string();
        let start_hint = self.t("start_over_hint").to_string();
        let confirm = self.confirm_reset_deck;
        let mut reset_clicked = false;
        ui.add_space(50.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(done_label).size(24.0));
            ui.add_space(8.0);
            ui.label(
                RichText::new(&empty_msg)
                    .size(14.0)
                    .color(self.palette.text_dim),
            );
            if total == 0 {
                ui.add_space(4.0);
                ui.label(RichText::new(&hint).size(12.0).color(self.palette.text_dim));
            } else {
                ui.add_space(18.0);
                let fill = if confirm {
                    Color32::from_rgb(198, 62, 62)
                } else {
                    self.palette.accent
                };
                let btn = icon_text_button(
                    ui,
                    "↺",
                    &start_label,
                    Some(fill),
                    Color32::WHITE,
                    egui::vec2(240.0, BIG_BTN_H),
                    true,
                );
                if btn.on_hover_text(&start_hint).clicked() {
                    reset_clicked = true;
                }
            }
        });
        if reset_clicked {
            if confirm {
                self.confirm_reset_deck = false;
                match self.db.reset_deck(deck_id) {
                    Ok(n) => {
                        self.undo = None;
                        self.refresh_decks();
                        self.refresh_current();
                        self.status = self.tf("status_deck_reset", &[&n.to_string()]);
                    }
                    Err(e) => self.status = self.tf("status_reset_failed", &[&e]),
                }
            } else {
                self.confirm_reset_deck = true;
            }
        }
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
        let stats = self
            .decks
            .iter()
            .find(|d| d.id == deck_id)
            .map(|d| self.tf("deck_stats", &[&d.total.to_string(), &d.due.to_string()]));
        let study_label = self.t("study").to_string();
        let export_label = self.t("export_btn").to_string();
        let export_hint = self.t("export_hint").to_string();
        let reset_deck_label = self.t("reset_deck").to_string();
        let reset_confirm_label = self.t("reset_deck_confirm").to_string();
        let reset_deck_hint = self.t("reset_deck_hint").to_string();
        let mut study = false;
        let mut export = false;
        let mut reset_deck = false;

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(deck_name.clone()).size(22.0).strong());
                if let Some(stats) = stats {
                    ui.label(RichText::new(stats).size(12.0).color(self.palette.text_dim));
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let btn = icon_text_button(
                    ui,
                    "▶",
                    &study_label,
                    Some(self.palette.accent),
                    Color32::WHITE,
                    egui::vec2(110.0, BTN_H),
                    true,
                );
                if btn.clicked() {
                    study = true;
                }
                if icon_text_button(
                    ui,
                    "⬆",
                    &export_label,
                    None,
                    self.palette.text,
                    egui::vec2(0.0, BTN_H),
                    self.export_job.is_none(),
                )
                .on_hover_text(export_hint)
                .clicked()
                {
                    export = true;
                }
                if self.confirm_reset_deck {
                    if ui
                        .add(
                            egui::Button::new(RichText::new(reset_confirm_label).size(13.0))
                                .fill(Color32::from_rgb(198, 62, 62)),
                        )
                        .clicked()
                    {
                        reset_deck = true;
                    }
                    if icon_button(ui, "✕", 13.0, true, "").clicked() {
                        self.confirm_reset_deck = false;
                    }
                } else if icon_text_button(
                    ui,
                    "↺",
                    &reset_deck_label,
                    None,
                    self.palette.text,
                    egui::vec2(0.0, BTN_H),
                    true,
                )
                .on_hover_text(reset_deck_hint)
                .clicked()
                {
                    self.confirm_reset_deck = true;
                }
                if self.export_job.is_some() {
                    ui.spinner();
                }
            });
        });
        if reset_deck {
            self.confirm_reset_deck = false;
            match self.db.reset_deck(deck_id) {
                Ok(n) => {
                    self.browse_page = 0;
                    self.previews.clear();
                    self.undo = None;
                    self.refresh_decks();
                    self.refresh_current();
                    self.status = self.tf("status_deck_reset", &[&n.to_string()]);
                }
                Err(e) => {
                    self.status = self.tf("status_reset_failed", &[&e]);
                }
            }
        }
        if export {
            let file_name = format!("{}.apkg", deck_name);
            if let Some(path) = platform::save_file(&file_name, FileKind::Package) {
                self.start_export(deck_id, path);
            }
        }
        if study {
            self.tab = Tab::Review;
            self.refresh_current();
            return;
        }

        ui.add_space(10.0);
        let search_hint = self.t("search").to_string();
        let mut search_changed = false;
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text(search_hint)
                    .desired_width((ui.available_width() - 44.0).clamp(120.0, 320.0)),
            );
            if resp.changed() {
                search_changed = true;
            }
            if !self.search.is_empty() && icon_button(ui, "✕", 13.0, true, "").clicked() {
                self.search.clear();
                search_changed = true;
            }
        });
        if search_changed {
            self.browse_page = 0;
        }
        ui.add_space(8.0);

        const PAGE_SIZE: usize = 50;
        let total = self.db.count_cards_matching(deck_id, &self.search).max(0) as usize;
        let pages = total.div_ceil(PAGE_SIZE).max(1);
        if self.browse_page >= pages {
            self.browse_page = pages - 1;
        }
        let offset = self.browse_page * PAGE_SIZE;
        let cards = self
            .db
            .list_cards_page(deck_id, &self.search, PAGE_SIZE as i64, offset as i64);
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
        let n = total.to_string();
        let page_label = format!("{} / {}", self.browse_page + 1, pages);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(self.tf("n_cards", &[&n]))
                    .size(12.0)
                    .color(self.palette.text_dim),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, "▶", 12.0, self.browse_page + 1 < pages, "").clicked() {
                    self.browse_page += 1;
                }
                ui.label(
                    RichText::new(page_label)
                        .size(12.0)
                        .color(self.palette.text_dim),
                );
                if icon_button(ui, "◀", 12.0, self.browse_page > 0, "").clicked() {
                    self.browse_page -= 1;
                }
            });
        });
        ui.add_space(4.0);

        if cards.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(self.t("no_cards_in_deck"))
                        .size(14.0)
                        .color(self.palette.text_dim),
                );
            });
            return;
        }

        egui::ScrollArea::vertical()
            .id_salt(("browse_list", self.browse_page))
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
        let (front, back) = self.previews.get(&card.id).cloned().unwrap_or_default();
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
            .fill(self.palette.surface)
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let arrow = if expanded { "▾" } else { "▸" };
                    if icon_button(ui, arrow, 13.0, true, "").clicked() {
                        if expanded {
                            self.expanded.remove(&card.id);
                        } else {
                            self.expanded.insert(card.id);
                        }
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(front).strong().size(15.0));
                        if !back.is_empty() {
                            ui.label(RichText::new(back).size(13.0).color(self.palette.text_dim));
                        }
                        if let Some(t) = &card.transcription {
                            ui.label(
                                RichText::new(t)
                                    .monospace()
                                    .size(12.0)
                                    .color(self.palette.text_dim),
                            );
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, "✕", 13.0, true, &delete_hint).clicked() {
                            delete = true;
                        }
                        if has_audio && icon_button(ui, "🔊", 14.0, true, "").clicked() {
                            play_word = true;
                        }
                    });
                });
                if expanded {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(field_front)
                            .size(11.0)
                            .color(self.palette.text_dim),
                    );
                    if let Some(p) = self.render_html(ui, &card.front, 16.0, 320.0) {
                        sound = Some(p);
                    }
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(field_back)
                            .size(11.0)
                            .color(self.palette.text_dim),
                    );
                    if let Some(p) = self.render_html(ui, &card.back, 16.0, 320.0) {
                        sound = Some(p);
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if has_audio
                            && icon_text_button(
                                ui,
                                "🔊",
                                &pronounce_label,
                                None,
                                self.palette.text,
                                egui::vec2(0.0, BTN_H),
                                true,
                            )
                            .clicked()
                        {
                            play_word = true;
                        }
                        if icon_text_button(
                            ui,
                            "✨",
                            &suggest_label,
                            None,
                            self.palette.text,
                            egui::vec2(0.0, BTN_H),
                            true,
                        )
                        .clicked()
                        {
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
            self.suggest_transcription(
                TransTarget::Card(card.id),
                card.word.clone(),
                self.default_lang,
            );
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
        let deck_id = match self.selected_deck {
            Some(id) => id,
            None => match self.ensure_default_deck() {
                Some(id) => id,
                None => {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(self.t("select_deck_first")).size(16.0));
                    });
                    return;
                }
            },
        };

        ui.add_space(4.0);
        egui::Frame::default()
            .fill(self.palette.surface)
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
                        ui.horizontal_wrapped(|ui| {
                            if icon_text_button(
                                ui,
                                "🖼",
                                self.t("add_image"),
                                None,
                                self.palette.text,
                                egui::vec2(0.0, BTN_H),
                                true,
                            )
                            .clicked()
                            {
                                if let Some(path) = platform::pick_file(FileKind::Image) {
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
                                if icon_button(ui, "✕", 13.0, true, self.t("remove_image"))
                                    .clicked()
                                {
                                    self.add_image = None;
                                }
                            }
                        });
                        ui.end_row();

                        ui.label(self.t("field_audio"));
                        ui.horizontal_wrapped(|ui| {
                            if icon_text_button(
                                ui,
                                "🔊",
                                self.t("add_audio"),
                                None,
                                self.palette.text,
                                egui::vec2(0.0, BTN_H),
                                true,
                            )
                            .clicked()
                            {
                                if let Some(path) = platform::pick_file(FileKind::Audio) {
                                    self.attach_audio(&path);
                                }
                            }
                            let generating = self.add_tts_word.is_some();
                            if icon_text_button(
                                ui,
                                "✨",
                                self.t("generate_audio"),
                                None,
                                self.palette.text,
                                egui::vec2(0.0, BTN_H),
                                !generating,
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
                                let play = icon_button(ui, "▶", 12.0, true, &name).clicked();
                                if play {
                                    self.play_media(path);
                                }
                                ui.label(
                                    RichText::new(shorten(&name, 36))
                                        .size(12.0)
                                        .color(self.palette.text_dim),
                                );
                                if icon_button(ui, "✕", 13.0, true, self.t("remove_audio"))
                                    .clicked()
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
                        ui.horizontal_wrapped(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.add_transcription)
                                    .desired_width(260.0),
                            );
                            if icon_text_button(
                                ui,
                                "✨",
                                self.t("suggest"),
                                None,
                                self.palette.text,
                                egui::vec2(0.0, BTN_H),
                                true,
                            )
                            .clicked()
                            {
                                let word = answer_word(&self.add_word, &self.add_back);
                                self.suggest_transcription(
                                    TransTarget::AddForm,
                                    word,
                                    self.add_lang,
                                );
                            }
                        });
                        ui.end_row();
                    });
            });

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if icon_text_button(
                ui,
                "💾",
                self.t("save_card"),
                Some(self.palette.accent),
                Color32::WHITE,
                egui::vec2(150.0, BTN_H),
                true,
            )
            .clicked()
            {
                self.save_card(deck_id);
            }
            if icon_text_button(
                ui,
                "🔊",
                self.t("preview"),
                None,
                self.palette.text,
                egui::vec2(0.0, BTN_H),
                true,
            )
            .clicked()
            {
                let word = answer_word(&self.add_word, &self.add_back);
                self.play_word(word, self.add_lang, TtsTarget::AddFormPreview);
            }
        });
    }

    fn save_card(&mut self, deck_id: i64) {
        let mut front = self.add_front.trim().to_string();
        let raw_back = self.add_back.trim().to_string();
        let mut back = raw_back.clone();
        if front.is_empty()
            && raw_back.is_empty()
            && self.add_image.is_none()
            && self.add_audio.is_none()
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
        if !matches!(
            ext.as_str(),
            "mp3" | "wav" | "ogg" | "flac" | "m4a" | "opus"
        ) {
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
            .fill(self.palette.surface)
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
                            .desired_width((ui.available_width() - 110.0).clamp(100.0, 400.0)),
                    );
                    if ui.button(self.t("browse")).clicked() {
                        if let Some(path) = platform::pick_file(FileKind::Package) {
                            self.import_path = path.to_string_lossy().to_string();
                        }
                    }
                });
                ui.add_space(12.0);
                let importing = self.import_job.is_some();
                ui.horizontal(|ui| {
                    if icon_text_button(
                        ui,
                        "📥",
                        self.t("import_btn"),
                        Some(self.palette.accent),
                        Color32::WHITE,
                        egui::vec2(170.0, BTN_H),
                        !importing,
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
                                .color(self.palette.text_dim),
                        );
                    }
                });
                ui.add_space(12.0);
                ui.label(
                    RichText::new(self.t("import_help"))
                        .size(12.0)
                        .color(self.palette.text_dim),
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

    fn start_export(&mut self, deck_id: i64, path: PathBuf) {
        let (tx, rx) = mpsc::channel();
        let data_dir = self.db.data_dir.clone();
        let export_path = path.clone();
        std::thread::spawn(move || {
            let res = (|| -> Result<usize, String> {
                let db = Db::open(&data_dir)?;
                anki::export_apkg(&db, deck_id, &path)
            })();
            let _ = tx.send(res);
        });
        self.export_job = Some(rx);
        self.export_path = Some(export_path);
        self.status = self.t("status_exporting").to_string();
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .id_salt("settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(6.0);
                egui::Frame::default()
                    .fill(self.palette.surface)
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
                                        for m in [
                                            TtsMode::Both,
                                            TtsMode::OnlineOnly,
                                            TtsMode::EspeakOnly,
                                        ] {
                                            ui.selectable_value(
                                                &mut self.tts_mode,
                                                m,
                                                tts_label(self.ui_lang, m),
                                            );
                                        }
                                    });
                                ui.end_row();

                                let theme_labels: Vec<&'static str> =
                                    Theme::ALL.iter().map(|t| self.t(t.label_key())).collect();
                                let mut theme_changed = false;
                                ui.label(self.t("theme"));
                                egui::ComboBox::from_id_salt("theme")
                                    .selected_text(self.t(self.theme.label_key()))
                                    .show_ui(ui, |ui| {
                                        for (i, t) in Theme::ALL.iter().enumerate() {
                                            if ui
                                                .selectable_value(
                                                    &mut self.theme,
                                                    *t,
                                                    theme_labels[i],
                                                )
                                                .changed()
                                            {
                                                theme_changed = true;
                                            }
                                        }
                                    });
                                ui.end_row();
                                if theme_changed {
                                    self.palette = self.theme.palette();
                                    install_theme(ui.ctx(), self.theme);
                                    let _ = self.db.set_setting("theme", self.theme.code());
                                }

                                ui.label(self.t("space_action"));
                                let space_labels =
                                    [self.t("space_grades_on"), self.t("space_grades_off")];
                                let mut space_choice = if self.space_grades { 0 } else { 1 };
                                egui::ComboBox::from_id_salt("space_action")
                                    .selected_text(space_labels[space_choice])
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut space_choice, 0, space_labels[0]);
                                        ui.selectable_value(&mut space_choice, 1, space_labels[1]);
                                    });
                                self.space_grades = space_choice == 0;
                                ui.end_row();

                                ui.label(RichText::new(self.t("srs_title")).strong());
                                ui.label(
                                    RichText::new(self.t("srs_help"))
                                        .size(11.0)
                                        .color(self.palette.text_dim),
                                );
                                ui.end_row();

                                ui.label(self.t("srs_again"));
                                ui.add(
                                    egui::DragValue::new(&mut self.srs.again_min)
                                        .range(1..=1440)
                                        .speed(1.0),
                                );
                                ui.end_row();

                                ui.label(self.t("srs_hard"));
                                ui.add(
                                    egui::DragValue::new(&mut self.srs.hard_min)
                                        .range(1..=100_000)
                                        .speed(10.0),
                                );
                                ui.end_row();

                                ui.label(self.t("srs_good1"));
                                ui.add(
                                    egui::DragValue::new(&mut self.srs.good1_days)
                                        .range(1..=3650)
                                        .speed(1.0),
                                );
                                ui.end_row();

                                ui.label(self.t("srs_good2"));
                                ui.add(
                                    egui::DragValue::new(&mut self.srs.good2_days)
                                        .range(1..=3650)
                                        .speed(1.0),
                                );
                                ui.end_row();

                                ui.label(self.t("srs_easy"));
                                ui.add(
                                    egui::DragValue::new(&mut self.srs.easy_days)
                                        .range(1..=3650)
                                        .speed(1.0),
                                );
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
                                .fill(self.palette.accent)
                                .corner_radius(egui::CornerRadius::same(9))
                                .min_size(egui::vec2(180.0, BTN_H)),
                            )
                            .clicked()
                        {
                            let _ = self
                                .db
                                .set_setting("default_lang", self.default_lang.code());
                            let _ = self.db.set_setting("tts_mode", self.tts_mode.code());
                            let _ = self.db.set_setting("ui_lang", self.ui_lang.code());
                            let _ = self.db.set_setting("theme", self.theme.code());
                            let _ = self.db.set_setting(
                                "space_grades",
                                if self.space_grades { "1" } else { "0" },
                            );
                            self.srs.save(|k, v| self.db.set_setting(k, v));
                            self.palette = self.theme.palette();
                            install_theme(ui.ctx(), self.theme);
                            self.status = self.t("status_settings_saved").to_string();
                        }
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(self.t("settings_help"))
                                .size(12.0)
                                .color(self.palette.text_dim),
                        );

                        ui.add_space(18.0);
                        ui.separator();
                        ui.add_space(10.0);
                        ui.label(RichText::new(self.t("data_title")).size(15.0).strong());
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(format!(
                                "{} {}",
                                self.t("data_dir_label"),
                                self.db.data_dir.display()
                            ))
                            .size(11.0)
                            .monospace()
                            .color(self.palette.text_dim),
                        );
                        ui.add_space(8.0);
                        let wipe_label = if self.confirm_wipe {
                            self.t("delete_all_confirm")
                        } else {
                            self.t("delete_all")
                        };
                        let wipe_fill = if self.confirm_wipe {
                            Color32::from_rgb(198, 62, 62)
                        } else {
                            Color32::from_rgb(96, 34, 34)
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(wipe_label).size(14.0).color(Color32::WHITE),
                                )
                                .fill(wipe_fill)
                                .corner_radius(egui::CornerRadius::same(9))
                                .min_size(egui::vec2(240.0, BTN_H)),
                            )
                            .clicked()
                        {
                            if self.confirm_wipe {
                                self.confirm_wipe = false;
                                match self.db.wipe() {
                                    Ok(()) => {
                                        self.undo = None;
                                        self.current = None;
                                        self.selected_deck = None;
                                        self.expanded.clear();
                                        self.previews.clear();
                                        self.textures.clear();
                                        self.refresh_decks();
                                        self.refresh_current();
                                        self.status = self.t("status_all_deleted").to_string();
                                    }
                                    Err(e) => {
                                        self.status = self.tf("status_wipe_failed", &[&e]);
                                    }
                                }
                            } else {
                                self.confirm_wipe = true;
                            }
                        }
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(self.t("delete_all_hint"))
                                .size(11.0)
                                .color(self.palette.text_dim),
                        );
                    });
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(self.tf("version", &[env!("CARGO_PKG_VERSION")]))
                            .size(11.0)
                            .color(self.palette.text_dim),
                    );
                });
            });
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WinBtn {
    Min,
    Max(bool),
    Close,
}

fn window_button(ui: &mut egui::Ui, kind: WinBtn, p: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(38.0, 28.0), egui::Sense::click());
    let hovered = resp.hovered();
    let is_close = matches!(kind, WinBtn::Close);
    let painter = ui.painter();
    if hovered {
        let bg = if is_close {
            Color32::from_rgb(198, 62, 62)
        } else {
            p.hover
        };
        painter.rect_filled(rect, egui::CornerRadius::same(7), bg);
    }
    let color = if hovered && is_close {
        Color32::WHITE
    } else if hovered {
        p.text
    } else {
        p.text_dim
    };
    let stroke = Stroke::new(1.3, color);
    let c = rect.center();
    match kind {
        WinBtn::Min => {
            painter.hline(c.x - 6.0..=c.x + 6.0, c.y, stroke);
        }
        WinBtn::Max(maximized) => {
            if maximized {
                let back = egui::Rect::from_min_max(
                    egui::pos2(c.x - 5.0, c.y - 5.5),
                    egui::pos2(c.x + 2.5, c.y + 2.0),
                );
                let front = egui::Rect::from_min_max(
                    egui::pos2(c.x - 2.0, c.y - 1.5),
                    egui::pos2(c.x + 5.5, c.y + 6.0),
                );
                painter.rect_stroke(
                    front,
                    egui::CornerRadius::same(1),
                    stroke,
                    egui::StrokeKind::Inside,
                );
                painter.rect_stroke(
                    back,
                    egui::CornerRadius::same(1),
                    stroke,
                    egui::StrokeKind::Inside,
                );
            } else {
                let r = egui::Rect::from_center_size(c, egui::vec2(10.0, 10.0));
                painter.rect_stroke(
                    r,
                    egui::CornerRadius::same(1),
                    stroke,
                    egui::StrokeKind::Inside,
                );
            }
        }
        WinBtn::Close => {
            let r = 5.5;
            painter.line_segment(
                [egui::pos2(c.x - r, c.y - r), egui::pos2(c.x + r, c.y + r)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x + r, c.y - r), egui::pos2(c.x - r, c.y + r)],
                stroke,
            );
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Single height for every regular button in the app.
pub const BTN_H: f32 = 32.0;
/// Height of the large action buttons (review grades, "show answer").
pub const BIG_BTN_H: f32 = 48.0;

/// Square button with a single centered glyph (play, delete, arrows...).
fn icon_button(
    ui: &mut egui::Ui,
    glyph: &str,
    glyph_size: f32,
    enabled: bool,
    tip: &str,
) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(BTN_H, BTN_H), sense);
    let style = ui.style();
    let vis = style.interact(&resp);
    if enabled && (resp.hovered() || resp.is_pointer_button_down_on()) {
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(8), vis.bg_fill);
    }
    let color = if enabled {
        vis.fg_stroke.color
    } else {
        ui.visuals().weak_text_color()
    };
    let galley = ui.painter().layout_no_wrap(
        glyph.to_owned(),
        egui::FontId::proportional(glyph_size),
        color,
    );
    let pos = rect.center() - galley.size() / 2.0;
    ui.painter().galley(pos, galley, color);
    let resp = resp.on_hover_cursor(if enabled {
        egui::CursorIcon::PointingHand
    } else {
        egui::CursorIcon::Default
    });
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}

/// Button with an icon glyph optically centered next to the label, so symbols
/// do not sit on the text baseline and look offset.
#[allow(clippy::too_many_arguments)]
fn icon_text_button(
    ui: &mut egui::Ui,
    icon: &str,
    text: &str,
    fill: Option<Color32>,
    text_color: Color32,
    min_size: egui::Vec2,
    enabled: bool,
) -> egui::Response {
    const GAP: f32 = 7.0;
    const PAD_X: f32 = 12.0;
    let color = if enabled {
        text_color
    } else {
        text_color.gamma_multiply(0.45)
    };
    let text_galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), egui::FontId::proportional(14.0), color);
    let icon_galley =
        ui.painter()
            .layout_no_wrap(icon.to_owned(), egui::FontId::proportional(12.0), color);
    let icon_w = icon_galley.size().x;
    let content_w = icon_w + GAP + text_galley.size().x;
    let desired = egui::vec2(
        (content_w + PAD_X * 2.0).max(min_size.x),
        min_size.y.max(BTN_H),
    );
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(desired, sense);
    let style = ui.style();
    let hovered = enabled && resp.hovered();
    let (bg, stroke) = match fill {
        Some(f) => {
            let f = if hovered { f.linear_multiply(1.12) } else { f };
            (f, egui::Stroke::NONE)
        }
        None => {
            let w = if hovered {
                style.visuals.widgets.hovered
            } else {
                style.visuals.widgets.inactive
            };
            (w.weak_bg_fill, w.bg_stroke)
        }
    };
    ui.painter().rect(
        rect,
        egui::CornerRadius::same(9),
        bg,
        stroke,
        egui::StrokeKind::Inside,
    );
    let center = rect.center();
    let left = center.x - content_w / 2.0;
    ui.painter().galley(
        egui::pos2(left, center.y - icon_galley.size().y / 2.0),
        icon_galley,
        color,
    );
    ui.painter().galley(
        egui::pos2(left + icon_w + GAP, center.y - text_galley.size().y / 2.0),
        text_galley,
        color,
    );
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// The window is borderless, so edge resizing is reimplemented by hand.
fn handle_window_resize(ctx: &egui::Context) {
    use egui::viewport::ResizeDirection as Dir;
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(pos) = ctx.pointer_hover_pos() else {
        return;
    };
    let screen = ctx.viewport_rect();
    const M: f32 = 6.0;
    let l = pos.x <= screen.left() + M;
    let r = pos.x >= screen.right() - M;
    let t = pos.y <= screen.top() + M;
    let b = pos.y >= screen.bottom() - M;
    let dir = match (l, r, t, b) {
        (true, _, true, _) => Some(Dir::NorthWest),
        (_, true, true, _) => Some(Dir::NorthEast),
        (true, _, _, true) => Some(Dir::SouthWest),
        (_, true, _, true) => Some(Dir::SouthEast),
        (true, _, _, _) => Some(Dir::West),
        (_, true, _, _) => Some(Dir::East),
        (_, _, true, _) => Some(Dir::North),
        (_, _, _, true) => Some(Dir::South),
        _ => None,
    };
    let Some(dir) = dir else {
        return;
    };
    let icon = match dir {
        Dir::North | Dir::South => egui::CursorIcon::ResizeVertical,
        Dir::East | Dir::West => egui::CursorIcon::ResizeHorizontal,
        Dir::NorthEast | Dir::SouthWest => egui::CursorIcon::ResizeNeSw,
        Dir::NorthWest | Dir::SouthEast => egui::CursorIcon::ResizeNwSe,
    };
    ctx.set_cursor_icon(icon);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
    }
}

fn install_theme(ctx: &egui::Context, theme: Theme) {
    let p = theme.palette();
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|style| {
        style.visuals = if theme == Theme::Light {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        let v = &mut style.visuals;
        v.override_text_color = Some(p.text);
        v.panel_fill = p.bg;
        v.window_fill = p.surface;
        v.extreme_bg_color = p.extreme_bg;
        v.faint_bg_color = p.faint_bg;
        v.selection.bg_fill = p.accent_dim;
        v.selection.stroke = Stroke::new(1.0, p.accent);

        v.widgets.noninteractive.bg_fill = p.surface;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_dim);
        v.widgets.inactive.bg_fill = p.surface;
        v.widgets.inactive.weak_bg_fill = p.surface;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);
        v.widgets.hovered.bg_fill = p.hover;
        v.widgets.hovered.weak_bg_fill = p.hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);
        v.widgets.active.bg_fill = p.accent_dim;
        v.widgets.active.weak_bg_fill = p.accent_dim;
        v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
        v.widgets.active.fg_stroke = Stroke::new(1.0, p.text);
        v.widgets.inactive.corner_radius = egui::CornerRadius::same(8);
        v.widgets.hovered.corner_radius = egui::CornerRadius::same(8);
        v.widgets.active.corner_radius = egui::CornerRadius::same(8);

        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        // Every regular button gets the same height regardless of its text size.
        style.spacing.interact_size = egui::vec2(40.0, BTN_H);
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
        return if ru {
            "сейчас".into()
        } else {
            "now".into()
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> (Db, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "recallio_ui_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        (Db::open(&dir).unwrap(), dir)
    }

    #[test]
    fn every_tab_renders_without_panic() {
        let (db, dir) = temp_db();
        db.get_or_create_deck("Deck").unwrap();
        let ctx = egui::Context::default();
        let mut app = RecallioApp::with_ctx(&ctx, db);
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1200.0, 800.0),
        ));
        for tab in [
            Tab::Review,
            Tab::Browse,
            Tab::Add,
            Tab::Import,
            Tab::Settings,
        ] {
            app.tab = tab;
            let mut out = ctx.run_ui(input.clone(), |ui| {
                app.main_panel(ui);
            });
            out.textures_delta.clear();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_show_app_version() {
        let (db, dir) = temp_db();
        let ctx = egui::Context::default();
        let mut app = RecallioApp::with_ctx(&ctx, db);
        app.tab = Tab::Settings;
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1200.0, 2200.0),
        ));
        let mut out = ctx.run_ui(input, |ui| {
            app.main_panel(ui);
        });
        fn collect(shape: &egui::Shape, texts: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => texts.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => {
                    for s in v {
                        collect(s, texts);
                    }
                }
                _ => {}
            }
        }
        let mut texts = Vec::new();
        for cs in &out.shapes {
            collect(&cs.shape, &mut texts);
        }
        out.textures_delta.clear();
        let expected = app.tf("version", &[env!("CARGO_PKG_VERSION")]);
        assert!(
            texts.iter().any(|t| t.contains(&expected)),
            "settings should render {expected:?}, got {texts:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn topbar_frame(
        ctx: &egui::Context,
        app: &mut RecallioApp,
        events: Vec<egui::Event>,
        time: f64,
    ) -> Vec<egui::ViewportCommand> {
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1200.0, 780.0),
        ));
        input.time = Some(time);
        input.events = events;
        let mut out = ctx.run_ui(input, |ui| {
            egui::Panel::top("topbar")
                .frame(
                    egui::Frame::default()
                        .fill(app.palette.surface)
                        .inner_margin(egui::Margin::symmetric(14, 7)),
                )
                .show(ui, |ui| {
                    app.topbar(ui);
                });
        });
        let cmds = out
            .viewport_output
            .values()
            .flat_map(|v| v.commands.iter().cloned())
            .collect();
        out.textures_delta.clear();
        cmds
    }

    fn click_at(
        ctx: &egui::Context,
        app: &mut RecallioApp,
        pos: egui::Pos2,
        t0: f64,
    ) -> Vec<egui::ViewportCommand> {
        let mut cmds = topbar_frame(ctx, app, vec![egui::Event::PointerMoved(pos)], t0);
        cmds.extend(topbar_frame(
            ctx,
            app,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            t0 + 0.05,
        ));
        cmds.extend(topbar_frame(
            ctx,
            app,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            t0 + 0.1,
        ));
        cmds
    }

    #[test]
    fn window_buttons_emit_viewport_commands() {
        let (db, dir) = temp_db();
        let ctx = egui::Context::default();
        let mut app = RecallioApp::with_ctx(&ctx, db);
        let y = 7.0 + 18.0;
        // Close [1148..1186], Max [1102..1140], Min [1056..1094] for a 1200pt bar.
        let cmds = click_at(&ctx, &mut app, egui::pos2(1167.0, y), 0.0);
        assert!(
            cmds.iter()
                .any(|c| matches!(c, egui::ViewportCommand::Close)),
            "close click should emit Close, got {cmds:?}"
        );
        let cmds = click_at(&ctx, &mut app, egui::pos2(1121.0, y), 1.0);
        assert!(
            cmds.iter()
                .any(|c| matches!(c, egui::ViewportCommand::Maximized(true))),
            "max click should emit Maximized(true), got {cmds:?}"
        );
        let cmds = click_at(&ctx, &mut app, egui::pos2(1075.0, y), 2.0);
        assert!(
            cmds.iter()
                .any(|c| matches!(c, egui::ViewportCommand::Minimized(true))),
            "min click should emit Minimized(true), got {cmds:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn brand_area_starts_window_drag() {
        let (db, dir) = temp_db();
        let ctx = egui::Context::default();
        let mut app = RecallioApp::with_ctx(&ctx, db);
        let pos = egui::pos2(60.0, 25.0);
        let mut cmds = topbar_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)], 0.0);
        cmds.extend(topbar_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            0.05,
        ));
        assert!(
            cmds.iter()
                .any(|c| matches!(c, egui::ViewportCommand::StartDrag)),
            "pressing the brand area should start window drag, got {cmds:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn add_tab_creates_default_deck_when_empty() {
        let (db, dir) = temp_db();
        let ctx = egui::Context::default();
        let mut app = RecallioApp::with_ctx(&ctx, db);
        assert!(app.decks.is_empty());
        let mut input = egui::RawInput::default();
        input.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1200.0, 780.0),
        ));
        let mut out = ctx.run_ui(input, |ui| {
            app.add_ui(ui);
        });
        out.textures_delta.clear();
        assert_eq!(app.decks.len(), 1);
        assert_eq!(app.selected_deck, Some(app.decks[0].id));
        assert_eq!(app.decks[0].name, "Мои карточки");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
