# Recallio

[Русский](#русский) | [English](#english)

Приложение для интервальных повторений (spaced repetition) на Rust с нативным GUI:
импорт и экспорт колод Anki, автоподбор транскрипции, озвучка слов и версия для Android.

A spaced-repetition app written in Rust with a native GUI: Anki deck import/export,
automatic transcription lookup, word pronunciation and an Android build.

---

## Русский

### О проекте

Recallio — настольное и мобильное приложение для заучивания слов и фактов методом
интервальных повторений. Хранит карточки в локальной базе SQLite, поддерживает картинки
и аудио, импортирует и экспортирует пакеты Anki (`.apkg`). Десктопная и Android-версии
используют общее ядро и одинаковый функционал; на Android интерфейс адаптирован под
узкий экран, а работа с файлами идёт через системный выбор документов.

### Возможности

- **Интервальные повторения** — упрощённый алгоритм SM-2 с оценками `Again / Hard / Good / Easy`
  и шагами обучения (1 день → 6 дней → интервал × коэффициент лёгкости).
- **Настраиваемые интервалы** — в настройках задаются шаги «Снова»/«Трудно» (в минутах),
  интервалы «Хорошо» после первого и второго успешного повтора и интервал «Легко» (в днях).
  Подсказки на кнопках оценок пересчитываются по заданным значениям.
- **Управление с клавиатуры** — пробел переворачивает карточку и по умолчанию ставит
  «Хорошо» (поведение настраивается); `Ctrl+Z` или кнопка «↶ Отменить» возвращают карточку
  к состоянию до последней оценки.
- **Сброс прогресса** — кнопка «Начать заново» на экране «Всё повторено» и
  «↺ Прогресс колоды» в обзоре (с подтверждением) сбрасывают расписание колоды.
- **Темы оформления** — светлая и тёмная «Полночь», применяются мгновенно и запоминаются.
- **Импорт из Anki** — `.apkg` (`collection.anki2` / `collection.anki21` / `collection.anki21b`,
  включая zstd-сжатие и schema 18 с таблицами `notetypes`/`decks`):
  - заметки, карточки, колоды и шаблоны; обычные, cloze- и обратные карточки;
  - отображение картинок и воспроизведение звука прямо в карточках;
  - перенос расписания (интервал, лёгкость, повторы, задержки); приостановленные карточки
    импортируются, но не попадают в очередь до сброса;
  - повторный импорт обновляет существующие карточки по GUID.
- **Экспорт в Anki** — выбранная колода сохраняется в `.apkg` (schema 11, `collection.anki2`)
  с расписанием и медиафайлами; файл открывается в Anki.
- **Автоподбор транскрипции** — Free Dictionary API (11 языков) с фолбэком на английский
  Викисловарь (IPA); результат кэшируется в базе. Транскрипция и озвучка применяются
  к ответу (скрытой стороне) карточки.
- **Озвучка слов** — Google TTS онлайн; при недоступности сети на десктопе используется
  локальный `espeak-ng`, на Windows — встроенный SAPI. Аудио кэшируется на диск и
  воспроизводится через `rodio`. Кнопка «Прослушать» появляется у карточек с готовым аудио.
- **Свои карточки** — можно прикрепить картинку и аудиофайл (копируется в медиатеку и
  встраивается в ответ как `[sound:…]`), а кнопка «✨ Озвучить» генерирует произношение
  и добавляет его к карточке.
- **Обзор карточек** — поиск и постраничный просмотр (50 карточек на страницу); страница
  сбрасывается при смене колоды.
- **Автоопределение языка** по скрипту текста (кириллица, кана, хангыль, хань, арабский,
  иврит, деванагари и др.).
- **Локализация** — интерфейс на русском и английском.
- **Управление данными** — очистка всех данных приложения из настроек.
- **Android-версия** — то же ядро и функционал в `GameActivity`; компактная раскладка
  (боковая панель сверху, прокручиваемые вкладки), файлы открываются через Storage Access
  Framework, данные хранятся во внутреннем каталоге приложения.

### Сборка и запуск

Нужен Rust (stable) и компилятор C/C++ для сборки SQLite из исходников: на Windows — MSVC
(Visual Studio Build Tools), на Linux/macOS — системный clang/gcc.

```bash
cargo run --release
```

### Сборка для Android

Требования:

- Rust targets: `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android`
- [cargo-ndk](https://github.com/bbqsrc/cargo-ndk): `cargo install cargo-ndk`
- Android SDK (platform 35, build-tools 35.0.0), NDK 27 (`ndk;27.2.12479018`) и JDK 17
- Gradle 8.9

```bash
cargo ndk --platform 26 -t arm64-v8a -t armeabi-v7a -t x86_64 \
  -o android/app/src/main/jniLibs build --release --lib
cd android
gradle assembleDebug
```

APK появится в `android/app/build/outputs/apk/debug/app-debug.apk` (подписан debug-ключом).
Для публикации нужен собственный release-ключ и `gradle assembleRelease` с настроенной подписью.

### Релизы

Новая версия публикуется тегом `vX.Y.Z`, совпадающим с `version` в `Cargo.toml`:

```bash
git tag v0.1.2
git push origin v0.1.2
```

GitHub Actions (`.github/workflows/release.yml`) собирает и прикладывает к одному GitHub Release:

- `recallio-vX.Y.Z-windows-x64.zip` — `recallio.exe` для Windows x64 (иконка и версия
  вшиваются через `build.rs`);
- `recallio-vX.Y.Z-android.apk` — debug-подписанный APK с библиотеками под `arm64-v8a`,
  `armeabi-v7a` и `x86_64`.

Windows binaries are code-signed by the [SignPath Foundation](https://signpath.org/).

### Структура

- `src/db.rs` — хранилище SQLite (`rusqlite`, bundled), схема и запросы.
- `src/srs.rs` — алгоритм SM-2 и настраиваемые интервалы.
- `src/anki.rs` — импорт/экспорт `.apkg`, шаблоны и cloze-карточки Anki.
- `src/richtext.rs` — разбор HTML карточек на текст, картинки и звук.
- `src/transcribe.rs` — транскрипция (Dictionary API + Викисловарь).
- `src/tts.rs` — озвучка (Google TTS, `espeak-ng`, SAPI на Windows).
- `src/audio.rs` — воспроизведение через `rodio`.
- `src/app.rs` — GUI на `eframe`/`egui`, включая компактный Android-режим.
- `src/platform/` — платформенный слой: `desktop.rs` (диалоги `rfd`, `ProjectDirs`)
  и `android.rs` (`android_main`, JNI-мост к системному выбору файлов).
- `src/lang.rs` — языки и автоопределение по скрипту.
- `android/` — Gradle-проект (`MainActivity` на `GameActivity`, манифест, ресурсы, иконки).

### Где хранятся данные

- Windows: `%APPDATA%\recallio\Recallio\data`
- Linux/macOS: каталог данных ОС через `directories::ProjectDirs`
- Android: внутренний каталог приложения (`AndroidApp::internal_data_path()`)

Внутри: `recallio.db`, аудио в `audio/`, медиафайлы в `media/`.

### Тесты

```bash
cargo test
```

### Ограничения

- Транскрипция и онлайн-озвучка требуют интернет; на Android доступна только онлайн-озвучка
  Google TTS (локальные `espeak-ng`/SAPI есть только на десктопе).
- Анимированные GIF показываются первым кадром.
- Android-APK в релизах подписан debug-ключом и предназначен для установки вручную.

---

## English

### About

Recallio is a desktop and Android spaced-repetition application written in Rust with a native
GUI (`eframe`/`egui`). Cards are stored in a local SQLite database; images and audio are
supported; Anki packages (`.apkg`) can be imported and exported. Both platforms share the
same core and feature set — the Android build uses a compact layout, opens files through the
Storage Access Framework and stores data in the app's internal directory.

### Features

- **Spaced repetition** — simplified SM-2 scheduling with `Again / Hard / Good / Easy` grades
  and learning steps (1 day → 6 days → interval × ease factor).
- **Configurable intervals** — re-learn/hard steps (minutes), good intervals after the first
  and second successful review, and the easy interval (days). Grade button hints update
  accordingly.
- **Keyboard control** — `Space` flips the card and by default grades it `Good` (configurable);
  `Ctrl+Z` or the “↶ Undo” button reverts the last grade.
- **Progress reset** — “Start over” on the all-done screen and “↺ Deck progress” in the
  browser (with confirmation) reschedule the deck.
- **Themes** — light and dark “Midnight”, applied instantly and remembered.
- **Anki import** — `.apkg` files (`collection.anki2` / `collection.anki21` /
  `collection.anki21b`, including zstd compression and schema 18 with `notetypes`/`decks`):
  - notes, cards, decks and templates; basic, cloze and reversed cards;
  - images and audio playback inside cards;
  - scheduling is preserved (interval, ease, reps, lapses); suspended cards are imported
    but stay out of the review queue until reset;
  - re-importing updates existing cards by GUID.
- **Anki export** — saves the selected deck as `.apkg` (schema 11, `collection.anki2`) with
  schedule and media files; the result opens in Anki.
- **Automatic transcription** — Free Dictionary API (11 languages) with a fallback to
  English Wiktionary (IPA), cached in the database; transcription and audio target the
  answer (hidden) side of cards.
- **Word pronunciation** — online Google TTS; offline fallback to `espeak-ng` on desktop and
  built-in SAPI on Windows. Audio is cached on disk and played via `rodio`. The “Listen”
  button appears only when audio exists.
- **Custom cards** — attach an image and an audio file (copied to media and embedded as
  `[sound:…]`); the “✨ Voice” button generates pronunciation and adds it to the card.
- **Card browser** — search and paginated browsing (50 cards per page), reset on deck change.
- **Language detection** — by script (Cyrillic, kana, Hangul, Han, Arabic, Hebrew,
  Devanagari, etc.).
- **Localization** — Russian and English UI.
- **Data management** — wipe all application data from Settings.
- **Android build** — same core in `GameActivity`; compact top-panel layout with scrollable
  tabs, SAF file picker/save dialog, internal storage.

### Build and run

Requirements: Rust (stable) and a C/C++ compiler for bundled SQLite — MSVC (Visual Studio
Build Tools) on Windows, system clang/gcc on Linux/macOS.

```bash
cargo run --release
```

### Android build

Requirements:

- Rust targets: `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android`
- [cargo-ndk](https://github.com/bbqsrc/cargo-ndk): `cargo install cargo-ndk`
- Android SDK (platform 35, build-tools 35.0.0), NDK 27 (`ndk;27.2.12479018`) and JDK 17
- Gradle 8.9

```bash
cargo ndk --platform 26 -t arm64-v8a -t armeabi-v7a -t x86_64 \
  -o android/app/src/main/jniLibs build --release --lib
cd android
gradle assembleDebug
```

The APK is written to `android/app/build/outputs/apk/debug/app-debug.apk` (debug-signed).
Store distribution requires your own release key and `gradle assembleRelease` with signing
configured.

### Releases

Versions are released by pushing a tag `vX.Y.Z` that matches `version` in `Cargo.toml`:

```bash
git tag v0.1.2
git push origin v0.1.2
```

GitHub Actions (`.github/workflows/release.yml`) builds and attaches to a single GitHub Release:

- `recallio-vX.Y.Z-windows-x64.zip` — `recallio.exe` for Windows x64 (icon and version
  embedded via `build.rs`);
- `recallio-vX.Y.Z-android.apk` — debug-signed APK with `arm64-v8a`, `armeabi-v7a` and
  `x86_64` libraries.

Windows binaries are code-signed by the [SignPath Foundation](https://signpath.org/).

### Project layout

- `src/db.rs` — SQLite storage (`rusqlite`, bundled), schema and queries.
- `src/srs.rs` — SM-2 algorithm and configurable intervals.
- `src/anki.rs` — `.apkg` import/export, Anki templates and cloze cards.
- `src/richtext.rs` — card HTML parsing into text, images and sound.
- `src/transcribe.rs` — transcription lookup (Dictionary API + Wiktionary).
- `src/tts.rs` — text-to-speech (Google TTS, `espeak-ng`, Windows SAPI).
- `src/audio.rs` — playback via `rodio`.
- `src/app.rs` — `eframe`/`egui` GUI, including the compact Android layout.
- `src/platform/` — platform layer: `desktop.rs` (`rfd` dialogs, `ProjectDirs`) and
  `android.rs` (`android_main`, JNI bridge to SAF file dialogs).
- `src/lang.rs` — languages and script-based detection.
- `android/` — Gradle project (`MainActivity` on `GameActivity`, manifest, resources, icons).

### Data location

- Windows: `%APPDATA%\recallio\Recallio\data`
- Linux/macOS: OS data directory via `directories::ProjectDirs`
- Android: app internal directory (`AndroidApp::internal_data_path()`)

Contains `recallio.db`, cached audio in `audio/`, and media in `media/`.

### Tests

```bash
cargo test
```

### Limitations

- Transcription and online TTS require internet; on Android only online Google TTS is
  available (local `espeak-ng`/SAPI fallbacks are desktop-only).
- Animated GIFs are rendered as their first frame.
- Release Android APKs are debug-signed and intended for manual installation.
