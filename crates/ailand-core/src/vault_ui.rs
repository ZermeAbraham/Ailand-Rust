//! Pure UI projection model and layout geometry for the lazy `HubTab::Vault` view.
//! Zero secrets are stored here: password/TOTP fields expose only masked character counts.

use crate::{rounded_rect_contains, ExpandedAction, RectF};

pub const VAULT_VISIBLE_ROWS: usize = 3;

/// Current screen displayed inside `HubTab::Vault`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VaultUiScreen {
    #[default]
    Setup,
    Locked,
    Unlocked,
    Edit,
}

/// Safe non-secret projection of a single vault row rendered inside the hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultRowView {
    pub name: String,
    pub username: String,
    pub domain_badge: String,
    pub is_exact_match: bool,
    pub has_password: bool,
    pub has_totp: bool,
    pub totp_remaining_secs: u64,
    pub favorite: bool,
}

/// Lazy UI state for `HubTab::Vault` (`None` in `IslandModel` when closed = 0 bytes overhead).
/// Intentionally holds NO plaintext passwords, master password, or TOTP seeds.
#[derive(Debug, Clone, Default)]
pub struct VaultViewModel {
    pub screen: VaultUiScreen,
    pub busy: bool,
    pub status_hint: String,
    pub error_text: String,
    pub context_label: String,
    pub context_exact_count: usize,
    pub server_input: String,
    pub email_input: String,
    pub two_factor_needed: bool,
    pub two_factor_input: String,
    pub master_pass_len: usize,
    pub hello_available: bool,
    pub hello_enrolled: bool,
    pub search_query: String,
    pub search_active: bool,
    /// Logical text input index (screen-dependent).
    pub active_field: Option<u8>,
    pub scroll: usize,
    pub rows: Vec<VaultRowView>,
    pub edit_name: String,
    pub edit_uri: String,
    pub edit_user: String,
    pub edit_pass_len: usize,
    pub edit_totp_len: usize,
    pub edit_is_new: bool,
}

impl VaultViewModel {
    pub fn visible_count(&self) -> usize {
        self.rows
            .len()
            .saturating_sub(self.scroll)
            .min(VAULT_VISIBLE_ROWS)
    }

    pub fn visible_has_totp(&self) -> bool {
        self.rows
            .iter()
            .skip(self.scroll)
            .take(VAULT_VISIBLE_ROWS)
            .any(|r| r.has_totp)
    }
}

/// Action buttons inside one visible row of the unlocked Vault list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VaultRowRects {
    pub row_rect: RectF,
    pub user_btn: RectF,
    pub pass_btn: RectF,
    pub totp_btn: RectF,
    pub auto_btn: RectF,
    pub edit_btn: RectF,
}

/// Single-source layout geometry shared by `hit_test` and `ailand-render/src/views/vault.rs`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VaultLayout {
    // Setup screen
    pub setup_server: RectF,
    pub setup_email: RectF,
    pub setup_password: RectF,
    pub setup_2fa: RectF,
    pub setup_submit: RectF,
    // Locked screen
    pub locked_hello_btn: RectF,
    pub locked_password: RectF,
    pub locked_unlock_btn: RectF,
    pub locked_signout_btn: RectF,
    // Unlocked screen
    pub context_pill: RectF,
    pub search_btn: RectF,
    pub new_btn: RectF,
    pub sync_btn: RectF,
    pub lock_btn: RectF,
    pub rows: [VaultRowRects; VAULT_VISIBLE_ROWS],
    // Edit / New screen
    pub edit_name: RectF,
    pub edit_uri: RectF,
    pub edit_user: RectF,
    pub edit_password: RectF,
    pub edit_gen_btn: RectF,
    pub edit_save_btn: RectF,
    pub edit_cancel_btn: RectF,
}

impl VaultLayout {
    pub fn for_pill(pill: RectF) -> Self {
        let pad_x = 18.0;
        let inner_w = pill.w - pad_x * 2.0;
        let x0 = pill.x + pad_x;

        // Setup (4 fields + submit)
        let setup_server = RectF::new(x0, pill.y + 48.0, inner_w * 0.50 - 3.0, 26.0);
        let setup_email = RectF::new(setup_server.right() + 6.0, pill.y + 48.0, inner_w * 0.50 - 3.0, 26.0);
        let setup_password = RectF::new(x0, pill.y + 82.0, inner_w - 110.0, 26.0);
        let setup_2fa = RectF::new(setup_password.right() + 6.0, pill.y + 82.0, 104.0, 26.0);
        let setup_submit = RectF::new(pill.right() - pad_x - 120.0, pill.y + 120.0, 120.0, 28.0);

        // Locked
        let locked_hello_btn = RectF::new(x0, pill.y + 78.0, inner_w - 86.0, 28.0);
        let locked_signout_btn = RectF::new(locked_hello_btn.right() + 6.0, pill.y + 78.0, 80.0, 28.0);
        let locked_password = RectF::new(x0, pill.y + 114.0, inner_w - 112.0, 28.0);
        let locked_unlock_btn = RectF::new(locked_password.right() + 6.0, pill.y + 114.0, 106.0, 28.0);

        // Unlocked header bar
        let bar_y = pill.y + 44.0;
        let bar_h = 22.0;
        let lock_btn = RectF::new(pill.right() - pad_x - 26.0, bar_y, 26.0, bar_h);
        let sync_btn = RectF::new(lock_btn.x - 4.0 - 26.0, bar_y, 26.0, bar_h);
        let new_btn = RectF::new(sync_btn.x - 4.0 - 26.0, bar_y, 26.0, bar_h);
        let search_btn = RectF::new(new_btn.x - 5.0 - 150.0, bar_y, 150.0, bar_h);
        let context_pill = RectF::new(x0, bar_y, (search_btn.x - 6.0 - x0).max(80.0), bar_h);

        let mut rows = [VaultRowRects {
            row_rect: RectF::empty(),
            user_btn: RectF::empty(),
            pass_btn: RectF::empty(),
            totp_btn: RectF::empty(),
            auto_btn: RectF::empty(),
            edit_btn: RectF::empty(),
        }; VAULT_VISIBLE_ROWS];
        let row_h = 34.0;
        let row_gap = 4.0;
        let bh = 22.0;
        for (i, slot) in rows.iter_mut().enumerate() {
            let ry = pill.y + 72.0 + i as f32 * (row_h + row_gap);
            let row_rect = RectF::new(x0, ry, inner_w, row_h);
            let by = ry + (row_h - bh) * 0.5;
            let edit_btn = RectF::new(row_rect.right() - 4.0 - 22.0, by, 22.0, bh);
            let auto_btn = RectF::new(edit_btn.x - 3.0 - 38.0, by, 38.0, bh);
            let totp_btn = RectF::new(auto_btn.x - 3.0 - 52.0, by, 52.0, bh);
            let pass_btn = RectF::new(totp_btn.x - 3.0 - 34.0, by, 34.0, bh);
            let user_btn = RectF::new(pass_btn.x - 3.0 - 34.0, by, 34.0, bh);
            *slot = VaultRowRects { row_rect, user_btn, pass_btn, totp_btn, auto_btn, edit_btn };
        }

        // Edit / New screen
        let edit_name = RectF::new(x0, pill.y + 48.0, inner_w * 0.45 - 3.0, 26.0);
        let edit_uri = RectF::new(edit_name.right() + 6.0, pill.y + 48.0, inner_w * 0.55 - 3.0, 26.0);
        let edit_user = RectF::new(x0, pill.y + 82.0, inner_w, 26.0);
        let edit_gen_btn = RectF::new(pill.right() - pad_x - 46.0, pill.y + 116.0, 46.0, 26.0);
        let edit_password = RectF::new(x0, pill.y + 116.0, inner_w - 52.0, 26.0);
        let edit_save_btn = RectF::new(pill.right() - pad_x - 86.0, pill.y + 152.0, 86.0, 26.0);
        let edit_cancel_btn = RectF::new(edit_save_btn.x - 6.0 - 78.0, pill.y + 152.0, 78.0, 26.0);

        Self {
            setup_server,
            setup_email,
            setup_password,
            setup_2fa,
            setup_submit,
            locked_hello_btn,
            locked_password,
            locked_unlock_btn,
            locked_signout_btn,
            context_pill,
            search_btn,
            new_btn,
            sync_btn,
            lock_btn,
            rows,
            edit_name,
            edit_uri,
            edit_user,
            edit_password,
            edit_gen_btn,
            edit_save_btn,
            edit_cancel_btn,
        }
    }
}

/// Dedicated hit-tester for `HubTab::Vault` across Setup / Locked / Unlocked / Edit screens.
pub fn hit_test_vault_tab(
    pill: RectF,
    vm: &VaultViewModel,
    px: f32,
    py: f32,
) -> Option<ExpandedAction> {
    let layout = VaultLayout::for_pill(pill);
    match vm.screen {
        VaultUiScreen::Setup => {
            if rounded_rect_contains(layout.setup_submit, 10.0, px, py) {
                return Some(ExpandedAction::VaultSubmit);
            }
            if layout.setup_server.contains(px, py) {
                return Some(ExpandedAction::VaultFocusField(0));
            }
            if layout.setup_email.contains(px, py) {
                return Some(ExpandedAction::VaultFocusField(1));
            }
            if layout.setup_password.contains(px, py) {
                return Some(ExpandedAction::VaultFocusField(2));
            }
            if layout.setup_2fa.contains(px, py) {
                return Some(ExpandedAction::VaultFocusField(3));
            }
        }
        VaultUiScreen::Locked => {
            if vm.hello_available
                && vm.hello_enrolled
                && rounded_rect_contains(layout.locked_hello_btn, 10.0, px, py)
            {
                return Some(ExpandedAction::VaultHelloUnlock);
            }
            if rounded_rect_contains(layout.locked_signout_btn, 10.0, px, py) {
                return Some(ExpandedAction::VaultSignOut);
            }
            if rounded_rect_contains(layout.locked_unlock_btn, 10.0, px, py) {
                return Some(ExpandedAction::VaultSubmit);
            }
            if layout.locked_password.contains(px, py) {
                return Some(ExpandedAction::VaultFocusField(2));
            }
        }
        VaultUiScreen::Unlocked => {
            if rounded_rect_contains(layout.lock_btn, 8.0, px, py) {
                return Some(ExpandedAction::VaultLock);
            }
            if rounded_rect_contains(layout.sync_btn, 8.0, px, py) {
                return Some(ExpandedAction::VaultSync);
            }
            if rounded_rect_contains(layout.new_btn, 8.0, px, py) {
                return Some(ExpandedAction::VaultNewItem);
            }
            if rounded_rect_contains(layout.search_btn, 9.0, px, py) {
                return Some(ExpandedAction::VaultToggleSearch);
            }
            let vis = vm.visible_count();
            for (i, rr) in layout.rows.iter().enumerate().take(vis) {
                let row = &vm.rows[vm.scroll + i];
                if rounded_rect_contains(rr.edit_btn, 6.0, px, py) {
                    return Some(ExpandedAction::VaultEditItem(i));
                }
                if rounded_rect_contains(rr.auto_btn, 6.0, px, py) {
                    return Some(ExpandedAction::VaultAutoType(i));
                }
                if row.has_totp && rounded_rect_contains(rr.totp_btn, 6.0, px, py) {
                    return Some(ExpandedAction::VaultCopyTotp(i));
                }
                if row.has_password && rounded_rect_contains(rr.pass_btn, 6.0, px, py) {
                    return Some(ExpandedAction::VaultCopyPass(i));
                }
                if rounded_rect_contains(rr.user_btn, 6.0, px, py) {
                    return Some(ExpandedAction::VaultCopyUser(i));
                }
                if rr.row_rect.contains(px, py) {
                    return Some(ExpandedAction::VaultCopyPass(i));
                }
            }
        }
        VaultUiScreen::Edit => {
            if rounded_rect_contains(layout.edit_save_btn, 9.0, px, py) {
                return Some(ExpandedAction::VaultSaveEdit);
            }
            if rounded_rect_contains(layout.edit_cancel_btn, 9.0, px, py) {
                return Some(ExpandedAction::VaultCancelEdit);
            }
            if rounded_rect_contains(layout.edit_gen_btn, 8.0, px, py) {
                return Some(ExpandedAction::VaultGenPassword);
            }
            if layout.edit_name.contains(px, py) {
                return Some(ExpandedAction::VaultFocusField(10));
            }
            if layout.edit_uri.contains(px, py) {
                return Some(ExpandedAction::VaultFocusField(11));
            }
            if layout.edit_user.contains(px, py) {
                return Some(ExpandedAction::VaultFocusField(12));
            }
            if layout.edit_password.contains(px, py) {
                return Some(ExpandedAction::VaultFocusField(13));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{EXPANDED_H, EXPANDED_W};

    #[test]
    fn vault_layout_hit_tests_unlocked_rows_and_screens() {
        let pill = RectF::new(0.0, 0.0, EXPANDED_W, EXPANDED_H);
        let vl = VaultLayout::for_pill(pill);
        let mut vm = VaultViewModel {
            screen: VaultUiScreen::Unlocked,
            rows: vec![VaultRowView {
                name: "GitHub".into(),
                username: "me@gh".into(),
                domain_badge: "github.com".into(),
                is_exact_match: true,
                has_password: true,
                has_totp: true,
                totp_remaining_secs: 18,
                favorite: false,
            }],
            ..Default::default()
        };
        let r0 = vl.rows[0];
        assert_eq!(hit_test_vault_tab(pill, &vm, r0.user_btn.center_x(), r0.user_btn.center_y()), Some(ExpandedAction::VaultCopyUser(0)));
        assert_eq!(hit_test_vault_tab(pill, &vm, r0.pass_btn.center_x(), r0.pass_btn.center_y()), Some(ExpandedAction::VaultCopyPass(0)));
        assert_eq!(hit_test_vault_tab(pill, &vm, r0.totp_btn.center_x(), r0.totp_btn.center_y()), Some(ExpandedAction::VaultCopyTotp(0)));
        assert_eq!(hit_test_vault_tab(pill, &vm, r0.auto_btn.center_x(), r0.auto_btn.center_y()), Some(ExpandedAction::VaultAutoType(0)));
        assert_eq!(hit_test_vault_tab(pill, &vm, r0.edit_btn.center_x(), r0.edit_btn.center_y()), Some(ExpandedAction::VaultEditItem(0)));
        assert_eq!(hit_test_vault_tab(pill, &vm, vl.lock_btn.center_x(), vl.lock_btn.center_y()), Some(ExpandedAction::VaultLock));

        vm.screen = VaultUiScreen::Locked;
        vm.hello_available = true;
        vm.hello_enrolled = true;
        assert_eq!(hit_test_vault_tab(pill, &vm, vl.locked_hello_btn.center_x(), vl.locked_hello_btn.center_y()), Some(ExpandedAction::VaultHelloUnlock));
        assert_eq!(hit_test_vault_tab(pill, &vm, vl.locked_unlock_btn.center_x(), vl.locked_unlock_btn.center_y()), Some(ExpandedAction::VaultSubmit));
    }
}
