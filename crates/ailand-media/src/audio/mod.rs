//! WASAPI loopback 5-band FFT audio visualizer (0 threads and 0% CPU when paused).
//! Supports `WAVE_FORMAT_EXTENSIBLE` SubFormat GUIDs, unaligned reads, and automatic
//! recovery on `AUDCLNT_E_DEVICE_INVALIDATED`.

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

use fft::SpectrumAnalyzer;

const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x8889_0004u32 as i32;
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

    pub fn set_active(&mut self, playing: bool) {
        if playing {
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

    pub fn read_bars(&self) -> [f32; 5] {
        [
            f32::from_bits(self.bars[0].load(Ordering::Acquire)),
            f32::from_bits(self.bars[1].load(Ordering::Acquire)),
            f32::from_bits(self.bars[2].load(Ordering::Acquire)),
            f32::from_bits(self.bars[3].load(Ordering::Acquire)),
            f32::from_bits(self.bars[4].load(Ordering::Acquire)),
        ]
    }
}

impl Drop for AudioVisualizer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_loopback(bars: Arc<[AtomicU32; 5]>, stop: Arc<AtomicBool>) {
    let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let mut retries = 0u32;
    while !stop.load(Ordering::Acquire) {
        match unsafe { run_loopback_inner(&bars, &stop) } {
            Ok(()) => break,
            Err(e) if e.code().0 == AUDCLNT_E_DEVICE_INVALIDATED && retries < 8 => {
                retries += 1;
                thread::sleep(Duration::from_millis(250));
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

unsafe fn detect_is_ieee_float(fmt_ptr: *const WAVEFORMATEX) -> (usize, u16, bool) {
    let channels = unsafe { (*fmt_ptr).nChannels.max(1) } as usize;
    let bps = unsafe { (*fmt_ptr).wBitsPerSample };
    let tag = unsafe { (*fmt_ptr).wFormatTag };
    let cb = unsafe { (*fmt_ptr).cbSize } as usize;
    let is_float = if tag == WAVE_FORMAT_IEEE_FLOAT {
        bps == 32
    } else if tag == WAVE_FORMAT_EXTENSIBLE && cb >= 22 {
        let ext = unsafe { ptr::read_unaligned(fmt_ptr.cast::<WAVEFORMATEXTENSIBLE>()) };
        let sub = ext.SubFormat;
        sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bps == 32
    } else {
        false
    };
    (channels, bps, is_float)
}

unsafe fn run_loopback_inner(
    bars: &Arc<[AtomicU32; 5]>,
    stop: &Arc<AtomicBool>,
) -> windows::core::Result<()> {
    let enumerator: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? };
    let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
    let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None)? };
    let fmt_ptr: *mut WAVEFORMATEX = unsafe { client.GetMixFormat()? };
    if fmt_ptr.is_null() {
        return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
    }
    let (channels, sample_rate, bits_per_sample, is_float) = unsafe {
        let (ch, bps, flt) = detect_is_ieee_float(fmt_ptr);
        (ch, (*fmt_ptr).nSamplesPerSec.max(8_000) as usize, bps, flt)
    };
    let downsample_step = (sample_rate / 16_000).max(1);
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

    let mut analyzer = SpectrumAnalyzer::new();
    let mut smoothed = [0.0f32; 5];
    let mut ds_counter = 0usize;
    let mut ds_accum = 0.0f32;
    let mut last_audio_at = std::time::Instant::now();

    while !stop.load(Ordering::Acquire) {
        let mut got_audio = false;
        let mut raw_peak = 0.0f32;
        loop {
            let pkt_len = match unsafe { capture.GetNextPacketSize() } {
                Ok(n) => n,
                Err(e) if e.code().0 == AUDCLNT_E_DEVICE_INVALIDATED => {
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
                Err(e) if e.code().0 == AUDCLNT_E_DEVICE_INVALIDATED => {
                    let _ = unsafe { client.Stop() };
                    return Err(e);
                }
                Err(_) => break,
            }

            if frames_read > 0
                && !data_ptr.is_null()
                && (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) == 0
            {
                got_audio = true;
                let fc = frames_read as usize;
                if is_float && bits_per_sample == 32 {
                    for f in 0..fc {
                        let base = f * channels * 4;
                        let l = unsafe { ptr::read_unaligned(data_ptr.add(base).cast::<f32>()) };
                        let r = if channels > 1 {
                            unsafe { ptr::read_unaligned(data_ptr.add(base + 4).cast::<f32>()) }
                        } else {
                            l
                        };
                        let mono = (l + r) * 0.5;
                        raw_peak = raw_peak.max(mono.abs());
                        ds_accum += mono;
                        ds_counter += 1;
                        if ds_counter >= downsample_step {
                            analyzer.push_sample(ds_accum / downsample_step as f32);
                            ds_counter = 0;
                            ds_accum = 0.0;
                        }
                    }
                } else if bits_per_sample == 16 {
                    for f in 0..fc {
                        let base = f * channels * 2;
                        let l = unsafe { ptr::read_unaligned(data_ptr.add(base).cast::<i16>()) } as f32 / 32768.0;
                        let r = if channels > 1 {
                            (unsafe { ptr::read_unaligned(data_ptr.add(base + 2).cast::<i16>()) }) as f32 / 32768.0
                        } else {
                            l
                        };
                        let mono = (l + r) * 0.5;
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
            }
            let _ = unsafe { capture.ReleaseBuffer(frames_read) };
        }

        if got_audio && raw_peak >= 0.0025 {
            last_audio_at = std::time::Instant::now();
        }
        // Hold ring spectrum across brief WASAPI packet gaps (no sawtooth flicker);
        // only decay to silence after ~120 ms with no non-silent audio.
        let target_bands = if got_audio && raw_peak >= 0.0025 {
            analyzer.compute_bands()
        } else if last_audio_at.elapsed() < Duration::from_millis(120) {
            analyzer.compute_bands()
        } else {
            analyzer.decay_silence();
            [0.0; 5]
        };
        for i in 0..5 {
            let t = target_bands[i];
            let coeff = if t > smoothed[i] { 0.58 } else { 0.20 };
            smoothed[i] += (t - smoothed[i]) * coeff;
            if smoothed[i] < 0.012 {
                smoothed[i] = 0.0;
            }
            bars[i].store(smoothed[i].to_bits(), Ordering::Release);
        }

        thread::sleep(Duration::from_millis(24));
    }

    let _ = unsafe { client.Stop() };
    Ok(())
}
