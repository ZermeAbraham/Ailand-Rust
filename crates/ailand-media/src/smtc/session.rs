//! SMTC session event hook lifecycle guard, COM identity comparison, and cancelable async wait.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::core::{IUnknown, Interface};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::GlobalSystemMediaTransportControlsSession as SmtcSession;
use windows_future::{AsyncOperationCompletedHandler, IAsyncOperation};

use super::SmtcMsg;

/// Compares two SMTC sessions by COM `IUnknown` identity rather than `SourceAppUserModelId`
/// (which collides when two browser windows or tabs publish sessions).
pub(super) fn same_com_object(a: &SmtcSession, b: &SmtcSession) -> bool {
    let Ok(ua) = a.cast::<IUnknown>() else {
        return false;
    };
    let Ok(ub) = b.cast::<IUnknown>() else {
        return false;
    };
    ua.as_raw() == ub.as_raw()
}

/// Waits for a WinRT `IAsyncOperation<T>` up to `timeout_ms`, aborting early when `stop` is set.
/// Calls `op.Cancel()` on timeout or shutdown so worker teardown never deadlocks.
pub(super) fn await_async_op<T>(
    op: &IAsyncOperation<T>,
    timeout_ms: u32,
    stop: &AtomicBool,
) -> Option<T>
where
    T: windows_core::RuntimeType + 'static,
{
    if stop.load(Ordering::Acquire) {
        let _ = op.Cancel();
        return None;
    }
    let state = Arc::new((Mutex::new(false), Condvar::new()));
    let state_cb = Arc::clone(&state);
    let _ = op.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
        let (lock, cvar) = &*state_cb;
        if let Ok(mut done) = lock.lock() {
            *done = true;
            cvar.notify_all();
        }
        Ok(())
    }));

    let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
    let (lock, cvar) = &*state;
    let mut guard = lock.lock().ok()?;
    while !*guard {
        if stop.load(Ordering::Acquire) {
            let _ = op.Cancel();
            return None;
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            let _ = op.Cancel();
            return None;
        }
        let slice = rem.min(Duration::from_millis(100));
        let (g, _) = cvar.wait_timeout(guard, slice).ok()?;
        guard = g;
    }
    op.GetResults().ok()
}

pub(super) struct SessionHooks {
    pub session: SmtcSession,
    tok_props: i64,
    tok_play: i64,
    tok_time: i64,
}

impl SessionHooks {
    pub fn attach(session: SmtcSession, tx: &Sender<SmtcMsg>) -> Self {
        let t1 = tx.clone();
        let tok_props = session
            .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = t1.send(SmtcMsg::Refresh);
                Ok(())
            }))
            .unwrap_or(0);
        let t2 = tx.clone();
        let tok_play = session
            .PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                let _ = t2.send(SmtcMsg::Refresh);
                Ok(())
            }))
            .unwrap_or(0);
        let t3 = tx.clone();
        let tok_time = session
            .TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = t3.send(SmtcMsg::Refresh);
                Ok(())
            }))
            .unwrap_or(0);
        Self {
            session,
            tok_props,
            tok_play,
            tok_time,
        }
    }
}

impl Drop for SessionHooks {
    fn drop(&mut self) {
        if self.tok_props != 0 {
            let _ = self.session.RemoveMediaPropertiesChanged(self.tok_props);
            self.tok_props = 0;
        }
        if self.tok_play != 0 {
            let _ = self.session.RemovePlaybackInfoChanged(self.tok_play);
            self.tok_play = 0;
        }
        if self.tok_time != 0 {
            let _ = self.session.RemoveTimelinePropertiesChanged(self.tok_time);
            self.tok_time = 0;
        }
    }
}
