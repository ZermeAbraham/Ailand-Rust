//! WASAPI loopback 5-band FFT audio visualizer (0 threads and 0% CPU when paused).
//! Supports float32 and PCM 16/24/32-bit multi-channel formats, `nBlockAlign`, automatic
//! default-endpoint switching (`IMMNotificationClient`), and transient error recovery.

mod device_watch;
mod fft;

use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows_core::GUID;

use device_watch::DefaultEndpointWatcher;
use fft::SpectrumAnalyzer;

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x8889_0004u32 as i32;
const AUDCLNT_E_RESOURCES_INVALIDATED: i32 = 0x8889_0026u32 as i32;
const AUDCLNT_E_SERVICE_NOT_RUNNING: i32 = 0x8889_0010u32 as i32;
const AUDCLNT_E_ENDPOINT_CREATE_FAILED: i32 = 0x8889_000Fu32 as i32;
const E_NOTFOUND_HR: i32 = 0x8007_0490u32 as i32;

const KSDATAFORMAT_SUBTYPE_PCM: GUID =
    GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
    GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

pub struct AudioVisualizer {
    bars: Arc<[AtomicU32; 5]>,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Default for AudioVisualizer {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioVisualizer {
    pub fn new() -> Self {
        Self {
            bars: Arc::new([
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
            ]),
            stop_flag: Arc::new(AtomicBool::new(false)),
            worker: None,
        }
    }

    pub fn bars_handle(&self) -> Arc<[AtomicU32; 5]> {
        Arc::clone(&self.bars)
    }

    pub fn set_active(&mut self, playing: bool) {
        if playing {
            if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
                if let Some(done) = self.worker.take() {
                    let _ = done.join();
                }
            }
            if self.worker.is_none() {
                self.stop_flag.store(false, Ordering::Release);
                let bars = Arc::clone(&self.bars);
                let stop = Arc::clone(&self.stop_flag);
                self.worker = thread::Builder::new()
                    .name("ailand-wasapi".into())
                    .stack_size(256 * 1024)
                    .spawn(move || run_loopback(bars, stop))
                    .ok();
            }
        } else {
            self.stop();
        }
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        for bar in self.bars.iter() {
            bar.store(0.0f32.to_bits(), Ordering::Release);
        }
    }
}

impl Drop for AudioVisualizer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn is_transient_wasapi_err(hr: i32) -> bool {
    matches!(
        hr,
        AUDCLNT_E_DEVICE_INVALIDATED
            | AUDCLNT_E_RESOURCES_INVALIDATED
            | AUDCLNT_E_SERVICE_NOT_RUNNING
            | AUDCLNT_E_ENDPOINT_CREATE_FAILED
            | E_NOTFOUND_HR
    )
}

#[derive(Clone, Copy)]
enum SampleFmt {
    Float32,
    Pcm16,
    Pcm24,
    Pcm32,
    Unsupported,
}

unsafe fn detect_sample_format(fmt_ptr: *const WAVEFORMATEX) -> (usize, usize, usize, SampleFmt) {
    let channels = unsafe { (*fmt_ptr).nChannels.max(1) } as usize;
    let bps = unsafe { (*fmt_ptr).wBitsPerSample };
    let block_align = unsafe { (*fmt_ptr).nBlockAlign } as usize;
    let sample_bytes = (bps as usize / 8).max(1);
    let stride = block_align.max(channels * sample_bytes);
    let tag = unsafe { (*fmt_ptr).wFormatTag };
    let cb = unsafe { (*fmt_ptr).cbSize } as usize;

    let (is_float, is_pcm) = if tag == WAVE_FORMAT_IEEE_FLOAT {
        (true, false)
    } else if tag == WAVE_FORMAT_PCM {
        (false, true)
    } else if tag == WAVE_FORMAT_EXTENSIBLE && cb >= 22 {
        let ext = unsafe { ptr::read_unaligned(fmt_ptr.cast::<WAVEFORMATEXTENSIBLE>()) };
        let sub = ext.SubFormat;
        (sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, sub == KSDATAFORMAT_SUBTYPE_PCM)
    } else {
        (false, false)
    };

    let fmt = match (is_float, is_pcm, bps) {
        (true, _, 32) => SampleFmt::Float32,
        (_, true, 16) => SampleFmt::Pcm16,
        (_, true, 24) => SampleFmt::Pcm24,
        (_, true, 32) => SampleFmt::Pcm32,
        _ => SampleFmt::Unsupported,
    };
    (channels, stride, sample_bytes, fmt)
}

#[inline]
unsafe fn read_channel_sample(ptr: *const u8, fmt: SampleFmt) -> f32 {
    let raw = match fmt {
        SampleFmt::Float32 => unsafe { ptr::read_unaligned(ptr.cast::<f32>()) },
        SampleFmt::Pcm16 => (unsafe { ptr::read_unaligned(ptr.cast::<i16>()) }) as f32 / 32768.0,
        SampleFmt::Pcm24 => {
            let b0 = unsafe { *ptr } as i32;
            let b1 = unsafe { *ptr.add(1) } as i32;
            let b2 = unsafe { *ptr.add(2) } as i8 as i32;
            let val = (b2 << 16) | (b1 << 8) | b0;
            val as f32 / 8_388_608.0
        }
        SampleFmt::Pcm32 => (unsafe { ptr::read_unaligned(ptr.cast::<i32>()) }) as f32 / 2_147_483_648.0,
        SampleFmt::Unsupported => 0.0,
    };
    if raw.is_finite() { raw.clamp(-4.0, 4.0) } else { 0.0 }
}

fn run_loopback(bars: Arc<[AtomicU32; 5]>, stop: Arc<AtomicBool>) {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let mut retries = 0u32;
    while !stop.load(Ordering::Acquire) {
        match unsafe { run_loopback_inner(&bars, &stop, &mut retries) } {
            Ok(true) => {
                retries = 0;
                continue; // Default audio endpoint changed; immediately rebind.
            }
            Ok(false) => break,
            Err(e) if is_transient_wasapi_err(e.code().0) && retries < 10 => {
                retries += 1;
                let wait_ms = (200 * retries).min(1_000) as u64;
                let mut waited = 0u64;
                while waited < wait_ms && !stop.load(Ordering::Acquire) {
                    let step = (wait_ms - waited).min(50);
                    thread::sleep(Duration::from_millis(step));
                    waited += step;
                }
            }
            Err(_) => {
                for bar in bars.iter() {
                    bar.store(0.0f32.to_bits(), Ordering::Release);
                }
                break;
            }
        }
    }
    if com_ok {
        unsafe { CoUninitialize() };
    }
}

unsafe fn run_loopback_inner(
    bars: &Arc<[AtomicU32; 5]>,
    stop: &Arc<AtomicBool>,
    retries: &mut u32,
) -> windows::core::Result<bool> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let watcher = DefaultEndpointWatcher::register(enumerator.clone());
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
    let fmt_ptr: *mut WAVEFORMATEX = unsafe { client.GetMixFormat()? };
    if fmt_ptr.is_null() {
        return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
    }
    let (channels, block_align, sample_bytes, sample_fmt, sample_rate) = unsafe {
        let (ch, ba, sb, sf) = detect_sample_format(fmt_ptr);
        (ch, ba, sb, sf, (*fmt_ptr).nSamplesPerSec.max(8_000) as usize)
    };
    let downsample_step = (sample_rate / 16_000).max(1);
    let effective_rate = sample_rate as f32 / downsample_step as f32;
    let init_res = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            400_000,
            0,
            fmt_ptr,
            None,
        )
    };
    unsafe { CoTaskMemFree(Some(fmt_ptr.cast())) };
    init_res?;

    let capture: IAudioCaptureClient = unsafe { client.GetService()? };
    unsafe { client.Start()? };
    *retries = 0;

    let mut analyzer = SpectrumAnalyzer::with_sample_rate(effective_rate);
    let mut smoothed = [0.0f32; 5];
    let mut ds_counter = 0usize;
    let mut ds_accum = 0.0f32;
    let mut last_audio_at = std::time::Instant::now();
    let mut device_changed = false;

    while !stop.load(Ordering::Acquire) {
        if watcher.as_ref().is_some_and(DefaultEndpointWatcher::take_changed) {
            device_changed = true;
            break;
        }
        let mut got_audio = false;
        let mut raw_peak = 0.0f32;
        loop {
            let pkt_len = match unsafe { capture.GetNextPacketSize() } {
                Ok(n) => n,
                Err(e) if is_transient_wasapi_err(e.code().0) => {
                    let _ = unsafe { client.Stop() };
                    return Err(e);
                }
                Err(_) => break,
            };
            if pkt_len == 0 {
                break;
            }
            let mut data_ptr: *mut u8 = ptr::null_mut();
            let mut frames_read: u32 = 0;
            let mut flags: u32 = 0;
            match unsafe {
                capture.GetBuffer(&mut data_ptr, &mut frames_read, &mut flags, None, None)
            } {
                Ok(()) => {}
                Err(e) if is_transient_wasapi_err(e.code().0) => {
                    let _ = unsafe { client.Stop() };
                    return Err(e);
                }
                Err(_) => break,
            }

            if frames_read > 0
                && !data_ptr.is_null()
                && (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) == 0
                && !matches!(sample_fmt, SampleFmt::Unsupported)
            {
                got_audio = true;
                let fc = frames_read as usize;
                let inv_ch = 1.0 / channels as f32;
                for f in 0..fc {
                    let base = f * block_align;
                    let mut sum = 0.0f32;
                    for ch in 0..channels {
                        let offset = base + ch * sample_bytes;
                        if offset + sample_bytes <= base + block_align {
                            sum += unsafe { read_channel_sample(data_ptr.add(offset), sample_fmt) };
                        }
                    }
                    let mono = sum * inv_ch;
                    raw_peak = raw_peak.max(mono.abs());
                    ds_accum += mono;
                    ds_counter += 1;
                    if ds_counter >= downsample_step {
                        analyzer.push_sample(ds_accum / downsample_step as f32);
                        ds_counter = 0;
                        ds_accum = 0.0;
                    }
                }
            }
            let _ = unsafe { capture.ReleaseBuffer(frames_read) };
        }

        if got_audio && raw_peak >= 0.0025 {
            last_audio_at = std::time::Instant::now();
        }
        let target_bands = if (got_audio && raw_peak >= 0.0025)
            || last_audio_at.elapsed() < Duration::from_millis(120)
        {
            analyzer.compute_bands()
        } else {
            analyzer.decay_silence();
            [0.0; 5]
        };
        for i in 0..5 {
            let t = if target_bands[i].is_finite() {
                target_bands[i].clamp(0.0, 1.0)
            } else {
                0.0
            };
            let coeff = if t > smoothed[i] { 0.58 } else { 0.20 };
            let next = smoothed[i] + (t - smoothed[i]) * coeff;
            smoothed[i] = if !next.is_finite() || next < 0.012 {
                0.0
            } else {
                next.clamp(0.0, 1.0)
            };
            bars[i].store(smoothed[i].to_bits(), Ordering::Release);
        }

        thread::sleep(Duration::from_millis(24));
    }

    let _ = unsafe { client.Stop() };
    Ok(device_changed)
}
