use std::fs;
use std::path::Path;

pub fn read_wav_16k_mono(path: &Path) -> Result<Vec<f32>, String> {
    let bytes = fs::read(path).map_err(|_| "Не удалось прочитать WAV-файл.".to_string())?;
    parse_wav(&bytes)
}

pub fn parse_wav(bytes: &[u8]) -> Result<Vec<f32>, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Файл не является WAV.".into());
    }
    let mut pos = 12usize;
    let mut fmt_audio = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits = 0u16;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        if pos + size > bytes.len() {
            break;
        }
        let chunk = &bytes[pos..pos + size];
        if id == b"fmt " && chunk.len() >= 16 {
            fmt_audio = u16::from_le_bytes(chunk[0..2].try_into().unwrap());
            channels = u16::from_le_bytes(chunk[2..4].try_into().unwrap());
            sample_rate = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
            bits = u16::from_le_bytes(chunk[14..16].try_into().unwrap());
        } else if id == b"data" {
            data = Some(chunk);
        }
        pos += size + (size & 1);
    }
    let data = data.ok_or_else(|| "В WAV нет звуковых данных.".to_string())?;
    if channels == 0 || sample_rate == 0 {
        return Err("Некорректный заголовок WAV.".into());
    }
    let pcm = decode_pcm(data, fmt_audio, bits)?;
    let mono = downmix(&pcm, channels as usize);
    if sample_rate == 16_000 {
        Ok(mono)
    } else {
        Ok(resample_linear(&mono, sample_rate, 16_000))
    }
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
            Ok(data
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect())
        }
        _ => Err("Нужен WAV PCM 16 бит, 32 бит или float32.".into()),
    }
}

fn downmix(samples: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return samples.to_vec();
    }
    samples
        .chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm16_wav(samples: &[i16]) -> Vec<u8> {
        let data_len = (samples.len() * 2) as u32;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&16_000u32.to_le_bytes());
        bytes.extend_from_slice(&32_000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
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
}

pub fn resample_linear(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if input.is_empty() || from == 0 || from == to {
        return input.to_vec();
    }
    let out_len = ((input.len() as u64) * (to as u64) / (from as u64)) as usize;
    let mut out = Vec::with_capacity(out_len);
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
