use flate2::read::GzDecoder;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use tinyasr::{Models, Transcription, Word};

use crate::config::exe_dir;

const MAX_MODEL_FILE: u64 = 80 * 1024 * 1024;
const MAX_MODEL_RAW: u64 = 128 * 1024 * 1024;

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
    let meta = fs::metadata(&path).map_err(|_| format!("Не удалось прочитать {}", path.display()))?;
    if meta.len() > MAX_MODEL_FILE {
        return Err(format!("Файл модели слишком большой: {}", path.display()));
    }
    let raw = fs::read(&path).map_err(|_| format!("Не удалось прочитать {}", path.display()))?;
    if is_gzip(&raw) || path.extension().and_then(|e| e.to_str()) == Some("gz") {
        gunzip_limited(&raw, MAX_MODEL_RAW).map_err(|_| format!("Не удалось распаковать {}", path.display()))
    } else if raw.len() as u64 > MAX_MODEL_RAW {
        Err(format!("Файл модели слишком большой: {}", path.display()))
    } else {
        Ok(raw)
    }
}

fn model_dirs() -> Vec<PathBuf> {
    vec![exe_dir().join("models"), exe_dir()]
}

fn find_model(names: &[&str]) -> Option<PathBuf> {
    for dir in model_dirs() {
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

fn gunzip_limited(bytes: &[u8], max: u64) -> std::io::Result<Vec<u8>> {
    let mut dec = GzDecoder::new(bytes).take(max.saturating_add(1));
    let mut out = Vec::new();
    dec.read_to_end(&mut out)?;
    if out.len() as u64 > max {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "модель после распаковки слишком большая",
        ));
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn model_search_stays_next_to_the_program() {
        let exe = exe_dir();
        let dirs = model_dirs();
        assert_eq!(dirs, vec![exe.join("models"), exe.clone()]);
        if let Ok(cwd) = std::env::current_dir() {
            if cwd != exe && cwd.join("models") != exe.join("models") {
                assert!(!dirs.contains(&cwd));
                assert!(!dirs.contains(&cwd.join("models")));
            }
        }
    }

    #[test]
    fn gzip_limit_rejects_oversized_output() {
        let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&[7u8; 64]).unwrap();
        let gz = enc.finish().unwrap();
        assert!(gunzip_limited(&gz, 16).is_err());
        assert_eq!(gunzip_limited(&gz, 64).unwrap().len(), 64);
    }

    #[test]
    fn rejects_truncated_gzip() {
        assert!(gunzip_limited(&[0x1f, 0x8b, 0x08, 0x00], 1024).is_err());
    }
}
