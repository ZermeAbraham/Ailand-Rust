//! Lazy event-driven Discord Local RPC worker (`0 threads / 0 MB` when tab closed & idle).
//! Voice commands always execute BEFORE channel-list fetches.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ailand_core::DiscordStatus;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent};

use super::events::{
    emit, handle_push_frame, is_urgent_cmd, push_voice, sort_discord_cmds, DiscordCmd,
    DiscordConfig, DiscordEvent, LiveVoice,
};
use super::ipc::{DiscordIpcClient, IpcError};
use super::worker::{do_launch_and_join, do_leave_and_close};
use super::worker_auth::{connect_and_auth, ensure_client, fetch_channels_if_needed, handle_authorize_cmd, sync_initial_state};
use super::is_discord_ipc_available;

const IDLE_TEARDOWN: Duration = Duration::from_secs(30);

pub struct DiscordService {
    tx: Sender<DiscordCmd>,
    rx: Receiver<DiscordEvent>,
    stop_ev: HANDLE,
    cmd_ev: HANDLE,
    tab_visible: Arc<AtomicBool>,
    urgent_pending: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

unsafe impl Send for DiscordService {}

impl DiscordService {
    pub fn start(cfg: DiscordConfig, hwnd_raw: isize, notify_msg: u32) -> Option<Self> {
        Self::start_with_mode(cfg, false, hwnd_raw, notify_msg)
    }

    pub fn start_with_mode(
        cfg: DiscordConfig,
        skip_startup_connect: bool,
        hwnd_raw: isize,
        notify_msg: u32,
    ) -> Option<Self> {
        let stop_ev = unsafe { CreateEventW(None, true, false, None).ok()? };
        let cmd_ev = unsafe { CreateEventW(None, true, false, None).ok() }.or_else(|| {
            unsafe { let _ = CloseHandle(stop_ev); }
            None
        })?;
        let stop_raw = stop_ev.0 as isize;
        let cmd_raw = cmd_ev.0 as isize;
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        let tab_visible = Arc::new(AtomicBool::new(false));
        let urgent_pending = Arc::new(AtomicBool::new(false));
        let tv_bg = Arc::clone(&tab_visible);
        let up_bg = Arc::clone(&urgent_pending);
        let worker = match thread::Builder::new()
            .name("ailand-discord".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                run_discord_worker(
                    cfg,
                    skip_startup_connect,
                    cmd_rx,
                    ev_tx,
                    HANDLE(stop_raw as *mut _),
                    HANDLE(cmd_raw as *mut _),
                    tv_bg,
                    up_bg,
                    hwnd_raw,
                    notify_msg,
                );
            }) {
            Ok(h) => h,
            Err(_) => {
                unsafe {
                    let _ = CloseHandle(cmd_ev);
                    let _ = CloseHandle(stop_ev);
                }
                return None;
            }
        };
        Some(Self {
            tx: cmd_tx,
            rx: ev_rx,
            stop_ev,
            cmd_ev,
            tab_visible,
            urgent_pending,
            worker: Some(worker),
        })
    }

    pub fn send(&self, cmd: DiscordCmd) {
        if let DiscordCmd::SetTabVisible(v) = cmd {
            self.tab_visible.store(v, Ordering::Relaxed);
        }
        if is_urgent_cmd(&cmd) {
            self.urgent_pending.store(true, Ordering::Relaxed);
        }
        let _ = self.tx.send(cmd);
        unsafe { let _ = SetEvent(self.cmd_ev); }
    }

    pub fn drain(&self) -> Vec<DiscordEvent> {
        self.rx.try_iter().collect()
    }

    pub fn is_finished(&self) -> bool {
        self.worker.as_ref().is_some_and(JoinHandle::is_finished)
    }
}

impl Drop for DiscordService {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop_ev);
            let _ = SetEvent(self.cmd_ev);
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
        unsafe {
            let _ = CloseHandle(self.cmd_ev);
            let _ = CloseHandle(self.stop_ev);
        }
    }
}

fn handle_ipc_voice_err(
    err: IpcError,
    attempt: usize,
    client: &mut Option<DiscordIpcClient>,
    tx: &Sender<DiscordEvent>,
    hwnd_raw: isize,
    msg: u32,
) -> bool {
    match err {
        IpcError::Closed if attempt == 0 => {
            *client = None;
            true
        }
        IpcError::AuthRequired(_) => {
            *client = None;
            emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                status: DiscordStatus::NeedsAuth,
                discord_running: is_discord_ipc_available(),
                hint: "Autoriza Discord RPC en Integraciones".into(),
            });
            false
        }
        e => {
            emit(tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                status: DiscordStatus::Connected,
                discord_running: is_discord_ipc_available(),
                hint: e.message(),
            });
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_discord_worker(
    mut cfg: DiscordConfig,
    skip_startup_connect: bool,
    cmd_rx: Receiver<DiscordCmd>,
    tx: Sender<DiscordEvent>,
    stop_ev: HANDLE,
    cmd_ev: HANDLE,
    tab_visible: Arc<AtomicBool>,
    urgent_pending: Arc<AtomicBool>,
    hwnd_raw: isize,
    msg: u32,
) {
    let mut client: Option<DiscordIpcClient> = None;
    let mut voice = LiveVoice::default();
    let mut hidden_since: Option<Instant> = None;
    let mut channels_loaded = false;

    if !skip_startup_connect && !urgent_pending.load(Ordering::Relaxed) {
        emit(&tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
            status: DiscordStatus::Connecting,
            discord_running: is_discord_ipc_available(),
            hint: "Conectando con Discord…".into(),
        });
        match connect_and_auth(&mut cfg, &tx, hwnd_raw, msg) {
            Ok(mut c) => {
                sync_initial_state(&mut c, &mut voice, &tx, hwnd_raw, msg);
                emit(&tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                    status: DiscordStatus::Connected,
                    discord_running: true,
                    hint: "Conectado".into(),
                });
                client = Some(c);
            }
            Err(st) => emit(&tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                discord_running: st != DiscordStatus::DiscordClosed,
                status: st,
                hint: "Autoriza Discord RPC o abre Discord".into(),
            }),
        }
    }

    loop {
        let mut ready_now = false;
        let mut arm_failed = false;
        if let Some(ref mut c) = client {
            match c.arm_header_read() {
                Ok(true) => ready_now = true,
                Ok(false) => {}
                Err(_) => arm_failed = true,
            }
        }
        if arm_failed {
            client = None;
            voice.in_call = false;
            voice.channel_id.clear();
            voice.channel_name.clear();
            voice.participants.clear();
            push_voice(&tx, hwnd_raw, msg, &voice);
            emit(&tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                status: DiscordStatus::DiscordClosed,
                discord_running: false,
                hint: "Discord se desconectó".into(),
            });
            continue;
        }
        if ready_now {
            let mut drop_client = false;
            if let Some(ref mut c) = client {
                match c.finish_armed_frame(2_000) {
                    Ok(Some((_op, raw))) => {
                        if handle_push_frame(&raw, &mut voice) {
                            push_voice(&tx, hwnd_raw, msg, &voice);
                        }
                    }
                    Ok(None) => {}
                    Err(_) => drop_client = true,
                }
            }
            if drop_client {
                client = None;
                voice.in_call = false;
                voice.channel_id.clear();
                voice.channel_name.clear();
                voice.participants.clear();
                push_voice(&tx, hwnd_raw, msg, &voice);
                emit(&tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                    status: DiscordStatus::DiscordClosed,
                    discord_running: false,
                    hint: "Discord se desconectó".into(),
                });
            }
            continue;
        }
        let wait_ms = if !tab_visible.load(Ordering::Relaxed) && !voice.in_call {
            let t0 = *hidden_since.get_or_insert_with(Instant::now);
            let rem = IDLE_TEARDOWN.saturating_sub(t0.elapsed());
            if rem.is_zero() {
                break;
            }
            rem.as_millis().min(5_000) as u32
        } else {
            hidden_since = None;
            60_000
        };

        let woke = match client.as_ref() {
            Some(c) => c.wait_or_idle(stop_ev, cmd_ev, wait_ms),
            None => unsafe {
                windows::Win32::System::Threading::WaitForMultipleObjects(&[stop_ev, cmd_ev], false, wait_ms)
            }.0,
        };
        if woke == WAIT_OBJECT_0.0 {
            break;
        }
        if woke == WAIT_OBJECT_0.0 + 1 {
            unsafe { let _ = ResetEvent(cmd_ev); }
            let batch = sort_discord_cmds(cmd_rx.try_iter().collect());
            urgent_pending.store(false, Ordering::Relaxed);
            for cmd in batch {
                match cmd {
                    DiscordCmd::SetTabVisible(v) => {
                        if v { hidden_since = None; }
                    }
                    DiscordCmd::ConnectAndRefresh => {
                        if ensure_client(&mut cfg, &mut client, &mut voice, &tx, hwnd_raw, msg) {
                            if let Some(ref mut c) = client {
                                sync_initial_state(c, &mut voice, &tx, hwnd_raw, msg);
                                fetch_channels_if_needed(c, &tx, hwnd_raw, msg, &mut channels_loaded, true, None, &urgent_pending);
                            }
                        }
                    }
                    DiscordCmd::LoadChannels => {
                        if ensure_client(&mut cfg, &mut client, &mut voice, &tx, hwnd_raw, msg) {
                            if let Some(ref mut c) = client {
                                fetch_channels_if_needed(c, &tx, hwnd_raw, msg, &mut channels_loaded, true, None, &urgent_pending);
                            }
                        }
                    }
                    DiscordCmd::Authorize => {
                        handle_authorize_cmd(&mut cfg, &mut client, &mut voice, &tx, hwnd_raw, msg);
                        if let Some(ref mut c) = client {
                            fetch_channels_if_needed(c, &tx, hwnd_raw, msg, &mut channels_loaded, true, None, &urgent_pending);
                        }
                    }
                    DiscordCmd::ToggleMute | DiscordCmd::ToggleDeaf => {
                        let is_mute = matches!(cmd, DiscordCmd::ToggleMute);
                        for attempt in 0..2 {
                            if !ensure_client(&mut cfg, &mut client, &mut voice, &tx, hwnd_raw, msg) { break; }
                            let res = if is_mute {
                                client.as_mut().unwrap().set_voice_mute(!voice.muted)
                            } else {
                                client.as_mut().unwrap().set_voice_deaf(!voice.deaf)
                            };
                            match res {
                                Ok(actual) => {
                                    if is_mute { voice.muted = actual; } else { voice.deaf = actual; }
                                    push_voice(&tx, hwnd_raw, msg, &voice);
                                    break;
                                }
                                Err(e) => {
                                    if !handle_ipc_voice_err(e, attempt, &mut client, &tx, hwnd_raw, msg) { break; }
                                }
                            }
                        }
                    }
                    DiscordCmd::JoinChannel(cid) => {
                        for attempt in 0..2 {
                            if !ensure_client(&mut cfg, &mut client, &mut voice, &tx, hwnd_raw, msg) { break; }
                            match client.as_mut().unwrap().select_voice_channel(Some(&cid)) {
                                Ok(()) => {
                                    voice.in_call = true;
                                    voice.channel_id = cid;
                                    if let Some(ref mut c) = client {
                                        sync_initial_state(c, &mut voice, &tx, hwnd_raw, msg);
                                    }
                                    break;
                                }
                                Err(e) => {
                                    if !handle_ipc_voice_err(e, attempt, &mut client, &tx, hwnd_raw, msg) { break; }
                                }
                            }
                        }
                    }
                    DiscordCmd::LeaveChannel => {
                        for attempt in 0..2 {
                            if !ensure_client(&mut cfg, &mut client, &mut voice, &tx, hwnd_raw, msg) { break; }
                            match client.as_mut().unwrap().select_voice_channel(None) {
                                Ok(()) => {
                                    voice.in_call = false;
                                    voice.channel_id.clear();
                                    voice.channel_name.clear();
                                    voice.participants.clear();
                                    push_voice(&tx, hwnd_raw, msg, &voice);
                                    emit(&tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                                        status: DiscordStatus::Connected,
                                        discord_running: true,
                                        hint: "Saliste de la llamada".into(),
                                    });
                                    break;
                                }
                                Err(e) => {
                                    if !handle_ipc_voice_err(e, attempt, &mut client, &tx, hwnd_raw, msg) { break; }
                                }
                            }
                        }
                    }
                    DiscordCmd::LeaveAndClose => {
                        do_leave_and_close(&mut cfg, &mut client, &mut voice, true, &tx, hwnd_raw, msg);
                        channels_loaded = false;
                    }
                    DiscordCmd::CloseDiscord => {
                        do_leave_and_close(&mut cfg, &mut client, &mut voice, false, &tx, hwnd_raw, msg);
                        channels_loaded = false;
                    }
                    DiscordCmd::LaunchAndConnect => {
                        do_launch_and_join(
                            &mut cfg, &mut client, &mut voice, stop_ev, None, None, true,
                            &mut channels_loaded, &urgent_pending, &tx, hwnd_raw, msg,
                        );
                    }
                    DiscordCmd::LaunchAndJoin(chan_opt) => {
                        do_launch_and_join(
                            &mut cfg, &mut client, &mut voice, stop_ev, chan_opt, None, false,
                            &mut channels_loaded, &urgent_pending, &tx, hwnd_raw, msg,
                        );
                    }
                    DiscordCmd::LaunchAndJoinInvite(url) => {
                        do_launch_and_join(
                            &mut cfg, &mut client, &mut voice, stop_ev, None, Some(url), false,
                            &mut channels_loaded, &urgent_pending, &tx, hwnd_raw, msg,
                        );
                    }
                }
            }
        } else if woke == WAIT_OBJECT_0.0 + 2 {
            let mut drop_client = false;
            if let Some(ref mut c) = client {
                match c.finish_armed_frame(2_000) {
                    Ok(Some((_op, raw))) => {
                        if handle_push_frame(&raw, &mut voice) {
                            push_voice(&tx, hwnd_raw, msg, &voice);
                        }
                    }
                    Ok(None) => {}
                    Err(_) => drop_client = true,
                }
            }
            if drop_client {
                client = None;
                voice.in_call = false;
                voice.channel_id.clear();
                voice.channel_name.clear();
                voice.participants.clear();
                push_voice(&tx, hwnd_raw, msg, &voice);
                emit(&tx, hwnd_raw, msg, DiscordEvent::StatusChanged {
                    status: DiscordStatus::DiscordClosed,
                    discord_running: false,
                    hint: "Discord se desconectó".into(),
                });
            }
        }
    }
    drop(client);
    emit(&tx, hwnd_raw, msg, DiscordEvent::WorkerExited);
}
