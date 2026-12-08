use std::io::BufReader;
use std::path::Path;

use rodio::{Decoder, MixerDeviceSink};

/// Keeps an audio output stream alive and plays files on rodio's background thread.
pub struct Audio {
    _sink: MixerDeviceSink,
}

impl Audio {
    pub fn new() -> Option<Audio> {
        let sink = rodio::DeviceSinkBuilder::open_default_sink().ok()?;
        Some(Audio { _sink: sink })
    }

    /// Play an audio file (mp3/wav/ogg/flac). Non-blocking.
    pub fn play_file(&self, path: &Path) -> Result<(), String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let source = Decoder::try_from(BufReader::new(file)).map_err(|e| e.to_string())?;
        self._sink.mixer().add(source);
        Ok(())
    }
}
