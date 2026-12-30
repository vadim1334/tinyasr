use std::fs;
use std::path::Path;

const MAX_WAV_BYTES: usize = 64 * 1024 * 1024;
const MAX_CHANNELS: u16 = 8;
const MIN_RATE: u32 = 4_000;
const MAX_RATE: u32 = 192_000;
const MAX_OUT_SAMPLES: usize = 16_000 * 60 * 30;

pub fn read_wav_16k_mono(path: &Path) -> Result<Vec<f32>, String> {
    let meta = fs::metadata(path).map_err(|_| "Не удалось прочитать WAV-файл.".to_string())?;
    if meta.len() > MAX_WAV_BYTES as u64 {
        return Err("WAV-файл слишком большой.".into());
    }
    let bytes = fs::read(path).map_err(|_| "Не удалось прочитать WAV-файл.".to_string())?;
    parse_wav(&bytes)
}

pub fn parse_wav(bytes: &[u8]) -> Result<Vec<f32>, String> {
    if bytes.len() > MAX_WAV_BYTES {
        return Err("WAV-файл слишком большой.".into());
    }
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Файл не является WAV.".into());
    }
    let mut pos = 12usize;
    let mut fmt_audio = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits = 0u16;
    let mut block_align = 0u16;
    let mut saw_fmt = false;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(size)
            .ok_or_else(|| "Повреждённый WAV: слишком большой фрагмент.".to_string())?;
        if data_end > bytes.len() {
            return Err("Повреждённый WAV: файл обрезан.".into());
        }
        let chunk = &bytes[data_start..data_end];
        if id == b"fmt " {
            if chunk.len() < 16 {
                return Err("Некорректный заголовок WAV.".into());
            }
            fmt_audio = u16::from_le_bytes(chunk[0..2].try_into().unwrap());
            channels = u16::from_le_bytes(chunk[2..4].try_into().unwrap());
            sample_rate = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
            block_align = u16::from_le_bytes(chunk[12..14].try_into().unwrap());
            bits = u16::from_le_bytes(chunk[14..16].try_into().unwrap());
            saw_fmt = true;
        } else if id == b"data" {
            data = Some(chunk);
        }
        let padded = size
            .checked_add(size & 1)
            .ok_or_else(|| "Повреждённый WAV: слишком большой фрагмент.".to_string())?;
        pos = data_start
            .checked_add(padded)
            .ok_or_else(|| "Повреждённый WAV: слишком большой фрагмент.".to_string())?;
        if pos > bytes.len() {
            if data_end == bytes.len() {
                break;
            }
            return Err("Повреждённый WAV: файл обрезан.".into());
        }
    }
    if !saw_fmt {
        return Err("Некорректный заголовок WAV.".into());
    }
    let data = data.ok_or_else(|| "В WAV нет звуковых данных.".to_string())?;
    if channels == 0 || channels > MAX_CHANNELS || sample_rate < MIN_RATE || sample_rate > MAX_RATE {
        return Err("Некорректный заголовок WAV.".into());
    }
    let bytes_per_sample = match (fmt_audio, bits) {
        (1, 16) => 2usize,
        (1, 32) | (3, 32) => 4usize,
        _ => return Err("Нужен WAV PCM 16 бит, 32 бит или float32.".into()),
    };
    let frame = bytes_per_sample
        .checked_mul(channels as usize)
        .ok_or_else(|| "Некорректный заголовок WAV.".to_string())?;
    if block_align as usize != frame || data.len() % frame != 0 {
        return Err("Повреждённые данные WAV.".into());
    }
    let pcm = decode_pcm(data, fmt_audio, bits)?;
    let mono = downmix(&pcm, channels as usize)?;
    let out = if sample_rate == 16_000 {
        mono
    } else {
        resample_linear(&mono, sample_rate, 16_000)
    };
    if out.len() > MAX_OUT_SAMPLES {
        return Err("WAV-файл слишком длинный.".into());
    }
    Ok(out)
}

fn decode_pcm(data: &[u8], fmt: u16, bits: u16) -> Result<Vec<f32>, String> {
    match (fmt, bits) {
        (1, 16) => {
            if data.len() % 2 != 0 {
                return Err("Повреждённые 16-битные данные WAV.".into());
            }
            Ok(data
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
                .collect())
        }
        (1, 32) => {
            if data.len() % 4 != 0 {
                return Err("Повреждённые 32-битные данные WAV.".into());
            }
            Ok(data
                .chunks_exact(4)
                .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2147483648.0)
                .collect())
        }
        (3, 32) => {
            if data.len() % 4 != 0 {
                return Err("Повреждённые данные WAV float32.".into());
            }
            let mut out = Vec::with_capacity(data.len() / 4);
            for c in data.chunks_exact(4) {
                let sample = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                out.push(if sample.is_finite() { sample } else { 0.0 });
            }
            Ok(out)
        }
        _ => Err("Нужен WAV PCM 16 бит, 32 бит или float32.".into()),
    }
}

fn downmix(samples: &[f32], channels: usize) -> Result<Vec<f32>, String> {
    if channels <= 1 {
        return Ok(samples.to_vec());
    }
    if samples.len() % channels != 0 {
        return Err("Повреждённые данные WAV.".into());
    }
    Ok(samples
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm16_wav(samples: &[i16]) -> Vec<u8> {
        pcm16_wav_fmt(samples, 1, 16_000, 2, 16)
    }

    fn pcm16_wav_fmt(samples: &[i16], channels: u16, rate: u32, align: u16, bits: u16) -> Vec<u8> {
        let data_len = (samples.len() * 2) as u32;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * align as u32).to_le_bytes());
        bytes.extend_from_slice(&align.to_le_bytes());
        bytes.extend_from_slice(&bits.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn reads_16k_mono_pcm() {
        let wav = pcm16_wav(&[0, 16384, -16384]);
        let pcm = parse_wav(&wav).unwrap();
        assert_eq!(pcm.len(), 3);
        assert!((pcm[1] - 0.5).abs() < 0.01);
        assert!((pcm[2] + 0.5).abs() < 0.01);
    }

    #[test]
    fn rejects_non_wav() {
        assert!(parse_wav(b"not a wav file").is_err());
    }

    #[test]
    fn rejects_truncated_chunk() {
        let mut wav = pcm16_wav(&[0, 1, 2, 3]);
        wav.truncate(wav.len() - 2);
        assert!(parse_wav(&wav).is_err());
    }

    #[test]
    fn rejects_zero_channels_and_bad_align() {
        let zero = pcm16_wav_fmt(&[0, 1], 0, 16_000, 2, 16);
        assert!(parse_wav(&zero).is_err());
        let bad_align = pcm16_wav_fmt(&[0, 1], 1, 16_000, 4, 16);
        assert!(parse_wav(&bad_align).is_err());
    }

    #[test]
    fn rejects_huge_chunk_size() {
        let mut wav = pcm16_wav(&[0, 1]);
        let data_size_at = wav.len() - 4 - 4;
        wav[data_size_at..data_size_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_wav(&wav).is_err());
    }
}

pub fn resample_linear(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if input.is_empty() || from == 0 || to == 0 || from == to {
        return input.to_vec();
    }
    let out_len = ((input.len() as u64) * (to as u64) / (from as u64)) as usize;
    let mut out = Vec::with_capacity(out_len.min(MAX_OUT_SAMPLES));
    let ratio = from as f64 / to as f64;
    for i in 0..out_len {
        let src = i as f64 * ratio;
        let i0 = src.floor() as usize;
        let i1 = (i0 + 1).min(input.len() - 1);
        let t = (src - i0 as f64) as f32;
        let s0 = input[i0.min(input.len() - 1)];
        let s1 = input[i1];
        out.push(s0 + (s1 - s0) * t);
    }
    out
}
