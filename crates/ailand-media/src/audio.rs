//! WASAPI loopback 5-band audio visualizer (0 threads and 0% CPU when paused).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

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
    let res = unsafe { run_loopback_inner(&bars, &stop) };
    if res.is_err() {
        // Gentle idle fallback animation only if WASAPI loopback cannot open.
        let mut t = 0.0f32;
        while !stop.load(Ordering::Acquire) {
            t += 0.14;
            for (i, bar) in bars.iter().enumerate() {
                let v = 0.25 + 0.45 * ((t + i as f32 * 0.9).sin() * 0.5 + 0.5);
                bar.store(v.to_bits(), Ordering::Release);
            }
            thread::sleep(Duration::from_millis(33));
        }
    }
    if com_ok {
        unsafe { CoUninitialize() };
    }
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
        return Err(windows::core::Error::from(
            windows::Win32::Foundation::E_FAIL,
        ));
    }
    let channels = unsafe { (*fmt_ptr).nChannels.max(1) } as usize;
    let bits_per_sample = unsafe { (*fmt_ptr).wBitsPerSample };
    let format_tag = unsafe { (*fmt_ptr).wFormatTag };
    let is_float = format_tag == WAVE_FORMAT_IEEE_FLOAT
        || (format_tag == WAVE_FORMAT_EXTENSIBLE && bits_per_sample == 32);

    let init_res = unsafe {
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            400_000, // 40 ms buffer
            0,
            fmt_ptr,
            None,
        )
    };
    unsafe { CoTaskMemFree(Some(fmt_ptr.cast())) };
    init_res?;

    let capture: IAudioCaptureClient = unsafe { client.GetService()? };
    unsafe { client.Start()? };

    let mut smoothed = [0.0f32; 5];
    while !stop.load(Ordering::Acquire) {
        let mut raw_bands = [0.0f32; 5];
        let mut got_audio = false;

        loop {
            let pkt_len = unsafe { capture.GetNextPacketSize().unwrap_or(0) };
            if pkt_len == 0 {
                break;
            }
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut frames_read: u32 = 0;
            let mut flags: u32 = 0;
            if unsafe {
                capture.GetBuffer(&mut data_ptr, &mut frames_read, &mut flags, None, None)
            }
            .is_err()
            {
                break;
            }

            if frames_read > 0 && !data_ptr.is_null() && (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) == 0
            {
                got_audio = true;
                let frame_count = frames_read as usize;
                let bucket_len = (frame_count / 5).max(1);
                if is_float && bits_per_sample == 32 {
                    let samples = unsafe {
                        std::slice::from_raw_parts(
                            data_ptr.cast::<f32>(),
                            frame_count * channels,
                        )
                    };
                    for (b, band) in raw_bands.iter_mut().enumerate() {
                        let start = b * bucket_len;
                        let end = ((b + 1) * bucket_len).min(frame_count);
                        if start >= end {
                            continue;
                        }
                        let mut sum_sq = 0.0f32;
                        let mut count = 0usize;
                        for f in start..end {
                            let s = samples[f * channels];
                            sum_sq += s * s;
                            count += 1;
                        }
                        let rms = (sum_sq / count.max(1) as f32).sqrt();
                        *band = (*band).max((rms * 4.2).clamp(0.0, 1.0));
                    }
                } else if bits_per_sample == 16 {
                    let samples = unsafe {
                        std::slice::from_raw_parts(
                            data_ptr.cast::<i16>(),
                            frame_count * channels,
                        )
                    };
                    for (b, band) in raw_bands.iter_mut().enumerate() {
                        let start = b * bucket_len;
                        let end = ((b + 1) * bucket_len).min(frame_count);
                        if start >= end {
                            continue;
                        }
                        let mut sum_sq = 0.0f32;
                        let mut count = 0usize;
                        for f in start..end {
                            let s = samples[f * channels] as f32 / 32768.0;
                            sum_sq += s * s;
                            count += 1;
                        }
                        let rms = (sum_sq / count.max(1) as f32).sqrt();
                        *band = (*band).max((rms * 4.2).clamp(0.0, 1.0));
                    }
                }
            }
            let _ = unsafe { capture.ReleaseBuffer(frames_read) };
        }

        // Smooth attack / decay with pleasant wave emphasis across center bars.
        let weights = [0.85f32, 1.0, 1.15, 1.0, 0.85];
        for i in 0..5 {
            let target = if got_audio {
                (raw_bands[i] * weights[i]).clamp(0.08, 1.0)
            } else {
                0.08
            };
            let coeff = if target > smoothed[i] { 0.52 } else { 0.20 };
            smoothed[i] += (target - smoothed[i]) * coeff;
            bars[i].store(smoothed[i].to_bits(), Ordering::Release);
        }

        thread::sleep(Duration::from_millis(26));
    }

    let _ = unsafe { client.Stop() };
    Ok(())
}
