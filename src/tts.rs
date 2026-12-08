use std::path::{Path, PathBuf};
use std::process::Command;

use crate::lang::Lang;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TtsMode {
    /// Prefer online Google TTS, fall back to espeak-ng.
    Both,
    OnlineOnly,
    EspeakOnly,
}

impl TtsMode {
    pub fn label(self) -> &'static str {
        match self {
            TtsMode::Both => "Online + espeak-ng fallback",
            TtsMode::OnlineOnly => "Online only",
            TtsMode::EspeakOnly => "espeak-ng only",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            TtsMode::Both => "both",
            TtsMode::OnlineOnly => "online",
            TtsMode::EspeakOnly => "espeak",
        }
    }

    pub fn from_code(s: &str) -> TtsMode {
        match s {
            "online" => TtsMode::OnlineOnly,
            "espeak" => TtsMode::EspeakOnly,
            _ => TtsMode::Both,
        }
    }
}

/// Generate (and cache) an audio file for `word` in `lang`.
/// Returns the absolute path to the audio file on success.
pub fn generate_audio(
    word: &str,
    lang: Lang,
    data_dir: &Path,
    mode: TtsMode,
) -> Result<PathBuf, String> {
    let word = word.trim();
    if word.is_empty() {
        return Err("empty word".to_string());
    }
    let lang = lang.resolve(word);
    let audio_dir = data_dir.join("audio");
    std::fs::create_dir_all(&audio_dir).map_err(|e| e.to_string())?;

    let cache_mp3 = audio_dir.join(format!("{}_{}.mp3", lang.code(), hash(word, lang.code())));
    let cache_wav = audio_dir.join(format!("{}_{}.wav", lang.code(), hash(word, lang.code())));

    if usable(&cache_mp3) {
        return Ok(cache_mp3);
    }
    if usable(&cache_wav) {
        return Ok(cache_wav);
    }
    // Drop empty/corrupt leftovers so they don't get served as cache hits.
    let _ = std::fs::remove_file(&cache_mp3);
    let _ = std::fs::remove_file(&cache_wav);

    let mut errors: Vec<String> = Vec::new();

    if mode != TtsMode::EspeakOnly {
        match google_tts(word, lang) {
            Ok(bytes) => {
                match std::fs::write(&cache_mp3, &bytes) {
                    Ok(()) => return Ok(cache_mp3),
                    Err(e) => errors.push(format!("cache write failed: {e}")),
                }
            }
            Err(e) => errors.push(format!("online TTS: {e}")),
        }
    }

    #[cfg(windows)]
    if mode != TtsMode::EspeakOnly {
        match sapi_tts(word, lang, &cache_wav) {
            Ok(path) => return Ok(path),
            Err(e) => errors.push(format!("Windows SAPI: {e}")),
        }
    }

    if mode != TtsMode::OnlineOnly {
        match espeak_tts(word, lang, &cache_wav) {
            Ok(path) => return Ok(path),
            Err(e) => errors.push(format!("espeak-ng: {e}")),
        }
    }

    if errors.is_empty() {
        Err("no audio backend available".to_string())
    } else {
        Err(errors.join("; "))
    }
}

fn google_tts(word: &str, lang: Lang) -> Result<Vec<u8>, String> {
    let url = format!(
        "https://translate.googleapis.com/translate_tts?ie=UTF-8&client=gtx&tl={}&q={}",
        lang.tts_code(),
        urlencoding::encode(word)
    );
    let mut resp = ureq::get(&url)
        .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
        .call()
        .map_err(|e| e.to_string())?;
    let buf = resp.body_mut().read_to_vec().map_err(|e| e.to_string())?;
    if buf.len() < 200 {
        return Err("empty or invalid response".to_string());
    }
    Ok(buf)
}

/// Offline fallback that uses the Windows speech engine through PowerShell, so
/// pronunciation works without installing espeak-ng.
#[cfg(windows)]
fn sapi_tts(word: &str, lang: Lang, out: &Path) -> Result<PathBuf, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let text_path = out.with_extension("txt");
    std::fs::write(&text_path, word).map_err(|e| format!("cannot write TTS text: {e}"))?;
    let quote = |p: &Path| p.to_string_lossy().replace('\'', "''");
    let script = r#"Add-Type -AssemblyName System.Speech
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer
try { $s.SelectVoiceByHints([System.Speech.Synthesis.VoiceGender]::NotSet, [System.Speech.Synthesis.VoiceAge]::NotSet, 0, [System.Globalization.CultureInfo]::GetCultureInfo('__CULTURE__')) } catch {}
$s.SetOutputToWaveFile('__OUT__')
$text = [System.IO.File]::ReadAllText('__TEXT__', [System.Text.Encoding]::UTF8)
$s.Speak($text)
$s.Dispose()
"#
    .replace("__CULTURE__", bcp47(lang))
    .replace("__OUT__", &quote(out))
    .replace("__TEXT__", &quote(&text_path));

    let result = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    let _ = std::fs::remove_file(&text_path);

    let status = result.map_err(|e| format!("cannot run PowerShell: {e}"))?;
    if !status.success() {
        return Err(format!("PowerShell exited with {status}"));
    }
    if !out.exists() {
        return Err("no audio file was produced".to_string());
    }
    if !usable(out) {
        return Err("the produced audio file is empty".to_string());
    }
    Ok(out.to_path_buf())
}

#[cfg(windows)]
fn bcp47(lang: Lang) -> &'static str {
    match lang {
        Lang::Ru => "ru-RU",
        Lang::De => "de-DE",
        Lang::Fr => "fr-FR",
        Lang::Es => "es-ES",
        Lang::It => "it-IT",
        Lang::Ja => "ja-JP",
        Lang::Ko => "ko-KR",
        Lang::Pt => "pt-BR",
        Lang::Ar => "ar-SA",
        Lang::Tr => "tr-TR",
        Lang::Zh => "zh-CN",
        Lang::He => "he-IL",
        Lang::Hi => "hi-IN",
        Lang::En | Lang::Auto => "en-US",
    }
}

fn espeak_tts(word: &str, lang: Lang, out: &Path) -> Result<PathBuf, String> {
    let voice = lang.espeak_code();
    let bin = ["espeak-ng", "espeak"]
        .iter()
        .find(|b| command_exists(b))
        .ok_or("espeak-ng is not installed")?;

    let status = Command::new(bin)
        .args(["-v", voice, "-w"])
        .arg(out)
        .arg(word)
        .status()
        .map_err(|e| format!("could not run {bin}: {e}"))?;

    if !status.success() {
        return Err(format!("{bin} exited with {status}"));
    }
    if !out.exists() {
        return Err(format!("{bin} did not produce an audio file"));
    }
    if !usable(out) {
        return Err(format!("{bin} produced an empty audio file"));
    }
    Ok(out.to_path_buf())
}

fn command_exists(name: &str) -> bool {
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    Command::new(&exe)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// A cache file only counts when it actually contains audio data.
fn usable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.len() > 200)
        .unwrap_or(false)
}

/// Stable, short hash used for cache filenames.
fn hash(word: &str, lang: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in format!("{}|{}", lang, word).bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}
