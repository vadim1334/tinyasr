use flate2::read::GzDecoder;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use tinyasr::{Models, Transcription, Word};

use crate::config::exe_dir;

pub struct Engine {
    models: Models,
}

impl Engine {
    pub fn load(threads: usize) -> Result<Self, String> {
        let asr = read_model(&["en-ru-uk.tzf", "en-ru-uk.tzf.gz"])?;
        let vad = read_model(&["silero_vad.onnx", "silero_vad.onnx.gz"])?;
        let mut models = Models::load(tinyasr::Files {
            asr: &asr,
            vad: &vad,
        })
        .map_err(|e| format!("Не удалось загрузить модель распознавания: {e}"))?;
        models.set_threads(threads.max(1));
        Ok(Self { models })
    }

    pub fn transcribe(&self, pcm: &[f32], lang: &str) -> Result<String, String> {
        if pcm.len() < 1600 {
            return Ok(String::new());
        }
        let mut tr = Transcription::new(&self.models, lang, tinyasr::DEFAULT_BEAM)
            .map_err(|e| format!("Ошибка распознавания: {e}"))?;
        const CHUNK: usize = 16_000;
        for piece in pcm.chunks(CHUNK) {
            tr.push(piece);
        }
        tr.finish();
        let mut words: Vec<Word> = Vec::new();
        for part in tr {
            words.extend(part);
        }
        Ok(join_words(&words))
    }
}

fn join_words(words: &[Word]) -> String {
    let mut out = String::new();
    for w in words {
        if w.text == "\n" || w.text == "\n\n" {
            out.push_str(&w.text);
            continue;
        }
        if !out.is_empty() && !w.join && !out.ends_with('\n') {
            out.push(' ');
        }
        out.push_str(&w.text);
    }
    out.trim().to_string()
}

fn read_model(names: &[&str]) -> Result<Vec<u8>, String> {
    let path = find_model(names).ok_or_else(|| {
        format!(
            "Не найден файл модели {}. Положите файлы из папки models рядом с программой.",
            names[0]
        )
    })?;
    let raw = fs::read(&path).map_err(|_| format!("Не удалось прочитать {}", path.display()))?;
    if is_gzip(&raw) || path.extension().and_then(|e| e.to_str()) == Some("gz") {
        gunzip(&raw).map_err(|_| format!("Не удалось распаковать {}", path.display()))
    } else {
        Ok(raw)
    }
}

fn find_model(names: &[&str]) -> Option<PathBuf> {
    let mut dirs = vec![exe_dir().join("models"), exe_dir()];
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("models"));
        dirs.push(cwd);
    }
    for dir in dirs {
        for name in names {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn is_gzip(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b
}

fn gunzip(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut dec = GzDecoder::new(bytes);
    let mut out = Vec::new();
    dec.read_to_end(&mut out)?;
    Ok(out)
}

pub fn models_present() -> bool {
    find_model(&["en-ru-uk.tzf", "en-ru-uk.tzf.gz"]).is_some()
        && find_model(&["silero_vad.onnx", "silero_vad.onnx.gz"]).is_some()
}

#[allow(dead_code)]
pub fn model_hint_paths() -> (PathBuf, PathBuf) {
    (
        Path::new("models").join("en-ru-uk.tzf.gz"),
        Path::new("models").join("silero_vad.onnx.gz"),
    )
}
