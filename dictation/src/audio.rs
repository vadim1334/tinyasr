use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Media::Audio::{
    eCapture, eConsole, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

use crate::wav::resample_linear;

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

pub struct Recorder {
    stop: Arc<AtomicBool>,
    samples: Arc<Mutex<Vec<f32>>>,
    sample_rate: Arc<Mutex<u32>>,
    error: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl Recorder {
    pub fn start(max_seconds: u32) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let samples = Arc::new(Mutex::new(Vec::new()));
        let sample_rate = Arc::new(Mutex::new(16_000));
        let error = Arc::new(Mutex::new(None));
        let stop_t = stop.clone();
        let samples_t = samples.clone();
        let rate_t = sample_rate.clone();
        let error_t = error.clone();
        let thread = thread::Builder::new()
            .name("mic".into())
            .spawn(move || {
                if let Err(e) = capture_loop(stop_t, samples_t, rate_t, max_seconds) {
                    *error_t.lock().unwrap() = Some(e);
                }
            })
            .map_err(|_| "Не удалось запустить запись с микрофона.".to_string())?;
        thread::sleep(Duration::from_millis(80));
        if let Some(err) = error.lock().unwrap().clone() {
            stop.store(true, Ordering::SeqCst);
            let _ = thread.join();
            return Err(err);
        }
        Ok(Self {
            stop,
            samples,
            sample_rate,
            error,
            thread: Some(thread),
        })
    }

    pub fn stop(mut self) -> Result<Vec<f32>, String> {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        if let Some(err) = self.error.lock().unwrap().clone() {
            return Err(err);
        }
        let native = self.samples.lock().unwrap().clone();
        let rate = *self.sample_rate.lock().unwrap();
        if rate == 16_000 {
            Ok(native)
        } else {
            Ok(resample_linear(&native, rate, 16_000))
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn capture_loop(
    stop: Arc<AtomicBool>,
    samples: Arc<Mutex<Vec<f32>>>,
    sample_rate: Arc<Mutex<u32>>,
    max_seconds: u32,
) -> Result<(), String> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|_| mic_error())?;
        let result = capture_loop_inner(&stop, &samples, &sample_rate, max_seconds);
        CoUninitialize();
        result
    }
}

unsafe fn capture_loop_inner(
    stop: &AtomicBool,
    samples: &Mutex<Vec<f32>>,
    sample_rate: &Mutex<u32>,
    max_seconds: u32,
) -> Result<(), String> {
    let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        .map_err(|_| mic_error())?;
    let device = enumerator
        .GetDefaultAudioEndpoint(eCapture, eConsole)
        .map_err(|_| mic_error())?;
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|_| mic_error())?;
    let mix = client.GetMixFormat().map_err(|_| mic_error())?;
    if mix.is_null() {
        return Err(mic_error());
    }
    let format = FormatInfo::from_wave(mix)?;
    *sample_rate.lock().unwrap() = format.sample_rate;
    let max_samples = max_seconds as usize * format.sample_rate as usize;
    let hr_init = client.Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        0,
        10_000_000,
        0,
        mix,
        None,
    );
    CoTaskMemFree(Some(mix as *const _ as *const _));
    hr_init.map_err(|_| mic_error())?;
    let capture: IAudioCaptureClient = client.GetService().map_err(|_| mic_error())?;
    client.Start().map_err(|_| mic_error())?;

    while !stop.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(20));
        loop {
            let packet = capture.GetNextPacketSize().map_err(|_| mic_error())?;
            if packet == 0 {
                break;
            }
            let mut data = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            capture
                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                .map_err(|_| mic_error())?;
            if frames > 0 {
                let mut chunk = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null()
                {
                    vec![0.0; frames as usize]
                } else {
                    let bytes = std::slice::from_raw_parts(
                        data,
                        frames as usize * format.block_align as usize,
                    );
                    format.decode_mono(bytes, frames as usize)
                };
                let mut buf = samples.lock().unwrap();
                let room = max_samples.saturating_sub(buf.len());
                if room == 0 {
                    capture.ReleaseBuffer(frames).ok();
                    let _ = client.Stop();
                    return Ok(());
                }
                if chunk.len() > room {
                    chunk.truncate(room);
                }
                update_level(&chunk);
                buf.extend(chunk);
            }
            capture.ReleaseBuffer(frames).ok();
        }
        if samples.lock().unwrap().len() >= max_samples {
            break;
        }
    }
    let _ = client.Stop();
    Ok(())
}

struct FormatInfo {
    sample_rate: u32,
    channels: u16,
    bits: u16,
    block_align: u16,
    float: bool,
}

impl FormatInfo {
    unsafe fn from_wave(ptr: *const WAVEFORMATEX) -> Result<Self, String> {
        let w = &*ptr;
        let mut float = w.wFormatTag == WAVE_FORMAT_IEEE_FLOAT;
        if w.wFormatTag == WAVE_FORMAT_EXTENSIBLE {
            let ext = ptr as *const WAVEFORMATEXTENSIBLE;
            let sub = (*ext).SubFormat;
            float = sub == windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
            if !float && w.wBitsPerSample != 16 && w.wBitsPerSample != 32 {
                return Err(mic_error());
            }
        } else if w.wFormatTag != WAVE_FORMAT_PCM && w.wFormatTag != WAVE_FORMAT_IEEE_FLOAT {
            return Err(mic_error());
        }
        Ok(Self {
            sample_rate: w.nSamplesPerSec,
            channels: w.nChannels,
            bits: w.wBitsPerSample,
            block_align: w.nBlockAlign,
            float,
        })
    }

    fn decode_mono(&self, bytes: &[u8], frames: usize) -> Vec<f32> {
        let ch = self.channels.max(1) as usize;
        let mut out = Vec::with_capacity(frames);
        if self.float && self.bits == 32 {
            for f in 0..frames {
                let mut sum = 0.0;
                for c in 0..ch {
                    let off = (f * ch + c) * 4;
                    if off + 4 <= bytes.len() {
                        sum += f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
                    }
                }
                out.push(sum / ch as f32);
            }
        } else if self.bits == 16 {
            for f in 0..frames {
                let mut sum = 0.0;
                for c in 0..ch {
                    let off = (f * ch + c) * 2;
                    if off + 2 <= bytes.len() {
                        sum += i16::from_le_bytes(bytes[off..off + 2].try_into().unwrap()) as f32
                            / 32768.0;
                    }
                }
                out.push(sum / ch as f32);
            }
        } else if self.bits == 32 {
            for f in 0..frames {
                let mut sum = 0.0;
                for c in 0..ch {
                    let off = (f * ch + c) * 4;
                    if off + 4 <= bytes.len() {
                        sum += i32::from_le_bytes(bytes[off..off + 4].try_into().unwrap()) as f32
                            / 2147483648.0;
                    }
                }
                out.push(sum / ch as f32);
            }
        }
        out
    }
}

fn update_level(chunk: &[f32]) {
    if chunk.is_empty() {
        return;
    }
    let mut sum = 0.0f32;
    for s in chunk {
        sum += s * s;
    }
    let rms = (sum / chunk.len() as f32).sqrt();
    let instant = (rms * 9.0).clamp(0.0, 1.0);
    let prev = crate::overlay::level();
    let smoothed = prev * 0.62 + instant * 0.38;
    crate::overlay::set_level(smoothed);
}

fn mic_error() -> String {
    "Не удалось открыть микрофон. Проверьте, что микрофон подключён и разрешён в параметрах конфиденциальности Windows.".into()
}
