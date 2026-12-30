use std::sync::Mutex;

use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT, SND_PURGE};

static PLAYING: Mutex<Vec<u8>> = Mutex::new(Vec::new());

#[derive(Clone, Copy)]
pub enum Chime {
    Start,
    Stop,
}

pub fn play(kind: Chime) {
    let wav = match kind {
        Chime::Start => render_chime(&[523.25, 659.25], 0.16),
        Chime::Stop => render_chime(&[659.25, 493.88], 0.14),
    };
    if let Ok(mut slot) = PLAYING.lock() {
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_PURGE);
        }
        *slot = wav;
        unsafe {
            let _ = PlaySoundW(
                PCWSTR(slot.as_ptr() as *const u16),
                None,
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            );
        }
    }
}

fn render_chime(freqs: &[f32], amp: f32) -> Vec<u8> {
    const SR: u32 = 44_100;
    let note_ms = 95u32;
    let gap_ms = 18u32;
    let total_ms = freqs.len() as u32 * note_ms + (freqs.len() as u32 - 1) * gap_ms + 30;
    let n = (SR * total_ms / 1000) as usize;
    let mut samples = vec![0.0f32; n];
    for (i, freq) in freqs.iter().enumerate() {
        let start = ((i as u32) * (note_ms + gap_ms) * SR / 1000) as usize;
        let len = (note_ms * SR / 1000) as usize;
        add_note(&mut samples[start..start + len], *freq, amp, SR);
    }
    encode_wav(&samples, SR)
}

fn add_note(buf: &mut [f32], freq: f32, amp: f32, sr: u32) {
    let n = buf.len();
    let fade_in = (sr as f32 * 0.012) as usize;
    let fade_out = (sr as f32 * 0.045) as usize;
    for i in 0..n {
        let t = i as f32 / sr as f32;
        let env = envelope(i, n, fade_in, fade_out);
        let s = (2.0 * std::f32::consts::PI * freq * t).sin()
            + 0.18 * (2.0 * std::f32::consts::PI * freq * 2.0 * t).sin()
            + 0.05 * (2.0 * std::f32::consts::PI * freq * 3.0 * t).sin();
        buf[i] += s * amp * env;
    }
}

fn envelope(i: usize, n: usize, fade_in: usize, fade_out: usize) -> f32 {
    let a = if i < fade_in {
        let x = i as f32 / fade_in.max(1) as f32;
        x * x * (3.0 - 2.0 * x)
    } else {
        1.0
    };
    let b = if i + fade_out > n {
        let x = (n - i) as f32 / fade_out.max(1) as f32;
        x * x * (3.0 - 2.0 * x)
    } else {
        1.0
    };
    a * b
}

fn encode_wav(samples: &[f32], sr: u32) -> Vec<u8> {
    let data_len = samples.len() * 2;
    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sr.to_le_bytes());
    out.extend_from_slice(&(sr * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}
