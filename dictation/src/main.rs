#![windows_subsystem = "windows"]

mod asr;
mod audio;
mod chime;
mod config;
mod diag;
mod gui;
mod hotkey;
mod insert;
mod overlay;
mod wav;

use std::env;
use std::fs;
use std::path::PathBuf;

use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::core::w;

use crate::asr::{models_present, Engine};
use crate::config::{config_path, Config};
use crate::wav::read_wav_16k_mono;

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        attach_console();
        print_help();
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--self-test") {
        attach_console();
        let code = run_self_test(&args, i);
        std::process::exit(code);
    }
    if let Some(i) = args.iter().position(|a| a == "--overlay-preview") {
        let mode = match args.get(i + 1).map(|s| s.as_str()) {
            Some("processing") => overlay::Mode::Processing,
            Some("idle") => overlay::Mode::Idle,
            Some("result") => overlay::Mode::Result,
            _ => overlay::Mode::Recording,
        };
        unsafe {
            overlay::preview_loop(mode);
        }
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--paste-test") {
        attach_console();
        let text = args.get(i + 1..).unwrap_or(&[]).join(" ");
        std::thread::sleep(std::time::Duration::from_secs(2));
        let target = insert::capture_target();
        let result = match target {
            Some(target) => insert::insert_text(&text, target),
            None => Err("Нет окна для вставки.".into()),
        };
        match result {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
    }

    unsafe {
        let mutex = CreateMutexW(None, true, w!("Local\\TinyDictationSingleton"));
        if mutex.is_err() {
            gui::message("Программа уже запущена.", false);
            return;
        }
        if windows::Win32::Foundation::GetLastError()
            == windows::Win32::Foundation::ERROR_ALREADY_EXISTS
        {
            let _ = gui::request_show_existing();
            return;
        }
    }

    let cfg = Config::load(&config_path());
    if !models_present() {
        gui::message(
            "Не найдены файлы модели.\nПоложите рядом с программой папку models с файлами:\n  en-ru-uk.tzf.gz\n  silero_vad.onnx.gz",
            true,
        );
        return;
    }
    let engine = match Engine::load(cfg.threads) {
        Ok(e) => e,
        Err(e) => {
            gui::message(&e, true);
            return;
        }
    };
    if let Err(e) = gui::run(cfg, engine) {
        gui::message(&e, true);
    }
}

fn run_self_test(args: &[String], i: usize) -> i32 {
    let wav = args.get(i + 1).map(PathBuf::from);
    let out = args.get(i + 2).map(PathBuf::from);
    let (Some(wav), Some(out)) = (wav, out) else {
        eprintln!("Использование: dictation.exe --self-test вход.wav результат.txt");
        return 2;
    };
    let mut lang = "ru".to_string();
    if let Some(p) = args.iter().position(|a| a == "--lang") {
        if let Some(v) = args.get(p + 1) {
            lang = v.clone();
        }
    }
    let cfg = Config::load(&config_path());
    let engine = match Engine::load(cfg.threads) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let pcm = match read_wav_16k_mono(&wav) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    match engine.transcribe(&pcm, &lang) {
        Ok(text) => {
            if let Err(e) = fs::write(&out, text.as_bytes()) {
                eprintln!("Не удалось записать результат: {e}");
                return 1;
            }
            println!("{text}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn print_help() {
    println!(
        "Диктовка — офлайн-распознавание речи.\n\
         Запуск без параметров показывает плашку.\n\
         Горячая клавиша по умолчанию: Ctrl+Alt+D\n\
         Проверка: dictation.exe --self-test вход.wav результат.txt [--lang ru|en]"
    );
}

fn attach_console() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
