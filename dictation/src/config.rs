use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Config {
    pub hotkey: String,
    pub language: String,
    pub max_seconds: u32,
    pub threads: usize,
    pub beep: bool,
    pub overlay: bool,
    pub overlay_x: Option<i32>,
    pub overlay_y: Option<i32>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "Ctrl+Alt+D".into(),
            language: "ru".into(),
            max_seconds: 120,
            threads: 2,
            beep: true,
            overlay: true,
            overlay_x: None,
            overlay_y: None,
        }
    }
}

impl Config {
    pub fn load(path: &Path) -> Self {
        let mut cfg = Self::default();
        let Ok(text) = fs::read_to_string(path) else {
            let _ = cfg.save(path);
            return cfg;
        };
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match key.as_str() {
                "hotkey" if !val.is_empty() => cfg.hotkey = val.to_string(),
                "language" => {
                    let lang = val.to_ascii_lowercase();
                    if lang == "en" || lang == "ru" {
                        cfg.language = lang;
                    }
                }
                "max_seconds" => {
                    if let Ok(n) = val.parse::<u32>() {
                        cfg.max_seconds = n.clamp(5, 600);
                    }
                }
                "threads" => {
                    if let Ok(n) = val.parse::<usize>() {
                        cfg.threads = n.clamp(1, 4);
                    }
                }
                "beep" => cfg.beep = parse_bool(val, true),
                "overlay" => cfg.overlay = parse_bool(val, true),
                "overlay_x" => cfg.overlay_x = val.parse().ok(),
                "overlay_y" => cfg.overlay_y = val.parse().ok(),
                _ => {}
            }
        }
        cfg
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = format!(
            "# Настройки диктовки. Сохраните файл и перезапустите программу.\r\n\
             \r\n\
             # Горячая клавиша: Ctrl, Alt, Shift, Win и клавиша. Пример: Ctrl+Alt+D\r\n\
             hotkey={}\r\n\
             \r\n\
             # Язык распознавания: ru или en\r\n\
             language={}\r\n\
             \r\n\
             # Максимальная длина одной записи, секунды\r\n\
             max_seconds={}\r\n\
             \r\n\
             # Число потоков распознавания (1–4)\r\n\
             threads={}\r\n\
             \r\n\
             # Звуковой сигнал при старте и остановке: 1 или 0\r\n\
             beep={}\r\n\
             \r\n\
             # Индикатор записи на экране: 1 или 0\r\n\
             overlay={}\r\n",
            self.hotkey,
            self.language,
            self.max_seconds,
            self.threads,
            if self.beep { 1 } else { 0 },
            if self.overlay { 1 } else { 0 },
        );
        let mut text = text;
        if let (Some(x), Some(y)) = (self.overlay_x, self.overlay_y) {
            text.push_str(&format!("\r\n# Положение плашки\r\noverlay_x={x}\r\noverlay_y={y}\r\n"));
        }
        fs::write(path, text)
    }
}

fn parse_bool(val: &str, default: bool) -> bool {
    match val.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" | "да" => true,
        "0" | "false" | "no" | "off" | "нет" => false,
        _ => default,
    }
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    exe_dir().join("dictation.ini")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gets_defaults() {
        let path = std::env::temp_dir().join("dictation-config-missing-test.ini");
        let _ = std::fs::remove_file(&path);
        let cfg = Config::load(&path);
        assert_eq!(cfg.hotkey, "Ctrl+Alt+D");
        assert_eq!(cfg.language, "ru");
        assert_eq!(cfg.max_seconds, 120);
        assert!(path.is_file());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn clamps_and_keeps_overlay_position() {
        let path = std::env::temp_dir().join("dictation-config-clamp-test.ini");
        std::fs::write(
            &path,
            "hotkey=Ctrl+Shift+F8\nlanguage=en\nmax_seconds=2\nthreads=9\nbeep=0\noverlay_x=40\noverlay_y=80\n",
        )
        .unwrap();
        let cfg = Config::load(&path);
        assert_eq!(cfg.hotkey, "Ctrl+Shift+F8");
        assert_eq!(cfg.language, "en");
        assert_eq!(cfg.max_seconds, 5);
        assert_eq!(cfg.threads, 4);
        assert!(!cfg.beep);
        assert_eq!(cfg.overlay_x, Some(40));
        assert_eq!(cfg.overlay_y, Some(80));
        let _ = std::fs::remove_file(&path);
    }
}
