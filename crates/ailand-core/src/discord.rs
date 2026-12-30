//! Pure Discord voice state model and boxless layout geometry (`524×198` island tab).

use crate::layout::RectF;

/// Connection lifecycle for the lazy Discord Local RPC worker.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DiscordStatus {
    #[default]
    Disconnected,
    DiscordClosed,
    NeedsAuth,
    Connecting,
    Connected,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscordParticipant {
    pub id: String,
    pub name: String,
    pub speaking: bool,
    pub muted: bool,
    pub deaf: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscordVoiceChannel {
    pub guild_id: String,
    pub guild_name: String,
    pub channel_id: String,
    pub channel_name: String,
}

#[derive(Debug, Clone, Default)]
pub struct DiscordModel {
    pub status: DiscordStatus,
    pub discord_running: bool,
    pub in_call: bool,
    pub guild_name: String,
    pub channel_id: String,
    pub channel_name: String,
    pub muted: bool,
    pub deaf: bool,
    pub participants: Vec<DiscordParticipant>,
    pub channels: Vec<DiscordVoiceChannel>,
    pub selected_channel_idx: usize,
    pub status_hint: String,
}

impl DiscordModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn release_cache(&mut self) {
        self.participants.clear();
        self.participants.shrink_to_fit();
        self.channels.clear();
        self.channels.shrink_to_fit();
        self.status_hint.clear();
        self.status_hint.shrink_to_fit();
    }

    pub fn status_label(&self) -> &str {
        match &self.status {
            DiscordStatus::Disconnected => "Sin conectar",
            DiscordStatus::DiscordClosed => "Discord cerrado",
            DiscordStatus::NeedsAuth => "Requiere autorización",
            DiscordStatus::Connecting => "Conectando…",
            DiscordStatus::Connected if self.in_call => "En llamada",
            DiscordStatus::Connected => "Conectado",
            DiscordStatus::Error(e) => e.as_str(),
        }
    }
}

/// Geometry for the boxless `HubTab::Discord` canvas (`524×198`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiscordTabLayout {
    pub refresh_btn: RectF,
    pub focus_btn: RectF,
    pub center_cta_btn: RectF,
    pub prev_chan_btn: RectF,
    pub channel_card: RectF,
    pub next_chan_btn: RectF,
    pub join_leave_btn: RectF,
    pub mute_btn: RectF,
    pub deaf_btn: RectF,
    pub open_btn: RectF,
}

impl DiscordTabLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 18.0;
        let top_y = pill.y + 46.0;
        let focus_btn = RectF::new(pill.right() - pad_x - 68.0, top_y, 68.0, 24.0);
        let refresh_btn = RectF::new(focus_btn.x - 6.0 - 72.0, top_y, 72.0, 24.0);

        let mid_y = pill.y + 82.0;
        let full_w = pill.w - pad_x * 2.0;
        let center_cta_btn = RectF::new(pill.x + (pill.w - 220.0) * 0.5, mid_y + 14.0, 220.0, 32.0);
        let arrow_w = 34.0;
        let arrow_gap = 8.0;
        let card_h = 54.0;
        let prev_chan_btn = RectF::new(pill.x + pad_x, mid_y, arrow_w, card_h);
        let next_chan_btn = RectF::new(pill.right() - pad_x - arrow_w, mid_y, arrow_w, card_h);
        let channel_card = RectF::new(
            prev_chan_btn.right() + arrow_gap,
            mid_y,
            (next_chan_btn.x - arrow_gap - (prev_chan_btn.right() + arrow_gap)).max(120.0),
            card_h,
        );

        let bot_y = pill.bottom() - 40.0;
        let gap = 8.0;
        let btn_w = (full_w - gap * 3.0) * 0.25;
        let join_leave_btn = RectF::new(pill.x + pad_x, bot_y, btn_w, 26.0);
        let mute_btn = RectF::new(join_leave_btn.right() + gap, bot_y, btn_w, 26.0);
        let deaf_btn = RectF::new(mute_btn.right() + gap, bot_y, btn_w, 26.0);
        let open_btn = RectF::new(deaf_btn.right() + gap, bot_y, btn_w, 26.0);

        Self {
            refresh_btn,
            focus_btn,
            center_cta_btn,
            prev_chan_btn,
            channel_card,
            next_chan_btn,
            join_leave_btn,
            mute_btn,
            deaf_btn,
            open_btn,
        }
    }
}
