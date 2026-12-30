//! SMTC session event hook lifecycle guard.

use std::sync::mpsc::Sender;

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::GlobalSystemMediaTransportControlsSession as SmtcSession;

use super::SmtcMsg;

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

    pub fn detach(self) {
        if self.tok_props != 0 {
            let _ = self.session.RemoveMediaPropertiesChanged(self.tok_props);
        }
        if self.tok_play != 0 {
            let _ = self.session.RemovePlaybackInfoChanged(self.tok_play);
        }
        if self.tok_time != 0 {
            let _ = self.session.RemoveTimelinePropertiesChanged(self.tok_time);
        }
    }
}
