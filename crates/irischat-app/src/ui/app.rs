use crate::allocator::trim_allocator_memory;
use crate::assets::{icon_el, icons};
use crate::images::{normalize_clipboard_image, rune_image_from_bytes};
use crate::state::{
    AppState, MOBILE_BREAKPOINT_PX, MobilePage, PendingAttachment, QueuedMedia, ReplyTarget,
    STARTUP_AVATAR_PREFETCH_LIMIT,
};
use crate::ui::chat_view::{CHAT_TIMELINE_KEY, render_chat_pane};
use crate::ui::full_message_dialog::{FullMessageState, open_full_message_window};
use crate::ui::lightbox::{LightboxState, open_lightbox_window};
use crate::ui::search_dialog::{SEARCH_QUERY_INPUT_KEY, SearchDialogState, render_search_dialog};
use crate::ui::settings_dialog::{
    SETTINGS_URL_INPUT_KEY, SettingsDialogState, render_settings_dialog,
};
use crate::ui::sidebar::render_sidebar;
use irischat_core::backend::{BackendEvent, UiCommand};
use irischat_core::config::{
    AppConfig, DEFAULT_UI_ZOOM, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH, UI_ZOOM_STEP, clamp_ui_zoom,
    normalize_base_url,
};
use irischat_core::iris::{
    ChatMessage, MessageContent, OPEN_CHAT_BIT, PhotoItem, QuotedMessage, RoomFilter, RoomKind,
    RoomSummary, ShareButton, ShareCard, UserProfile, WsState, first_line_preview,
};
use irischat_core::media::{MediaKind, cached_media_path_if_exists};
use irischat_core::notifications::send_desktop_notification;
use irischat_core::theme::AppTheme;
use rune::{
    ClipboardContent, Cursor, Cx, Drag, El, FileDialogOptions, Icon, Key, KeyEvent, Phase,
    TextEdit, Tx, Waker, WindowEvent, col, el, row, text,
};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone)]
enum ActivePopup {
    None,
    SidebarMenu,
    ChatMenu,
    RoomContext { room_id: String, position: [f32; 2] },
}

pub struct IrisChatApp {
    pub state: AppState,
    cmd_tx: async_channel::Sender<UiCommand>,
    event_rx: Option<async_channel::Receiver<BackendEvent>>,
    pending_events: Arc<Mutex<VecDeque<BackendEvent>>>,
    tokio_handle: tokio::runtime::Handle,

    pub room_search_edit: TextEdit,
    pub composer_edit: TextEdit,
    pub search_query_edit: TextEdit,
    pub settings_url_edit: TextEdit,

    pub search_dialog: SearchDialogState,
    pub settings_dialog: SettingsDialogState,
    pub lightbox: LightboxState,
    pub full_message: FullMessageState,

    active_popup: ActivePopup,
    window_active: bool,
    scale_factor: f64,
    last_physical_width: u32,

    resizing_sidebar: bool,
    resize_start_width: f32,
    sidebar_save_at: Option<f64>,
    need_initial_settings_focus: bool,
    last_system_dark: Option<bool>,
}

impl IrisChatApp {
    pub fn new(
        initial_config: AppConfig,
        cmd_tx: async_channel::Sender<UiCommand>,
        event_rx: async_channel::Receiver<BackendEvent>,
        tokio_handle: tokio::runtime::Handle,
    ) -> Self {
        let app_theme = if initial_config.system_theme_sync {
            AppTheme::load_from_system(true)
        } else {
            AppTheme::default_for_mode(true)
        };

        let mut state = AppState::new(initial_config.clone(), app_theme);
        state.is_mobile = !state.config.show_sidebar;

        let mut settings_url_edit = TextEdit::default();
        if !initial_config.iris_url.is_empty() {
            settings_url_edit.text = initial_config.iris_url.clone();
            let end = settings_url_edit.text.len();
            settings_url_edit.set_caret(end);
        }

        let mut settings_dialog = SettingsDialogState::new();
        let mut need_initial_settings_focus = false;
        if !initial_config.has_iris_url() {
            settings_dialog.open = true;
            settings_dialog.first_run = true;
            settings_dialog.test_status =
                "최초 실행입니다. Iris 서버 URL을 입력한 뒤 적용(Enter)을 눌러 연결해 주세요."
                    .to_string();
            need_initial_settings_focus = true;
        }

        Self {
            state,
            cmd_tx,
            event_rx: Some(event_rx),
            pending_events: Arc::new(Mutex::new(VecDeque::new())),
            tokio_handle,
            room_search_edit: TextEdit::default(),
            composer_edit: TextEdit::default(),
            search_query_edit: TextEdit::default(),
            settings_url_edit,
            search_dialog: SearchDialogState::new(),
            settings_dialog,
            lightbox: LightboxState::default(),
            full_message: FullMessageState::default(),
            active_popup: ActivePopup::None,
            window_active: true,
            scale_factor: 1.0,
            last_physical_width: 1140,
            resizing_sidebar: false,
            resize_start_width: 310.0,
            sidebar_save_at: None,
            need_initial_settings_focus,
            last_system_dark: None,
        }
    }

    pub fn setup(app: &mut Self, waker: Waker) {
        app.state.rebind_waker(waker.clone());
        if let Some(rx) = app.event_rx.take() {
            let queue = Arc::clone(&app.pending_events);
            app.tokio_handle.spawn(async move {
                while let Ok(ev) = rx.recv().await {
                    if let Ok(mut q) = queue.lock() {
                        q.push_back(ev);
                    }
                    waker();
                }
            });
        }
    }

    pub fn poll(app: &mut Self, clock_secs: f64, tx: &mut Tx) -> bool {
        app.state.current_clock = clock_secs;
        let mut changed = false;

        if app.need_initial_settings_focus {
            app.need_initial_settings_focus = false;
            tx.focus(SETTINGS_URL_INPUT_KEY, false);
            changed = true;
        }

        // Drain all queued backend events from Tokio
        let drained: Vec<BackendEvent> = {
            if let Ok(mut q) = app.pending_events.lock() {
                q.drain(..).collect()
            } else {
                Vec::new()
            }
        };
        if !drained.is_empty() {
            for event in drained {
                app.handle_backend_event(event, tx);
            }
            changed = true;
        }

        // Toast expiration
        if let Some(exp) = app.state.toast_expires_at
            && clock_secs >= exp
        {
            app.state.toast_message = None;
            app.state.toast_expires_at = None;
            changed = true;
        }

        // Lightbox feedback expiration
        if let Some(exp) = app.lightbox.feedback_until
            && clock_secs >= exp
        {
            app.lightbox.save_feedback = None;
            app.lightbox.feedback_until = None;
            changed = true;
        }

        // Full-message copied feedback expiration
        if let Some(exp) = app.full_message.copied_until
            && clock_secs >= exp
        {
            app.full_message.copied_feedback = false;
            app.full_message.copied_until = None;
            changed = true;
        }

        // Debounced sidebar width save
        if let Some(save_at) = app.sidebar_save_at
            && clock_secs >= save_at
        {
            app.sidebar_save_at = None;
            app.save_config();
        }

        // Shake & highlight animation timers
        if let Some(started) = app.state.shake_started_at {
            if clock_secs - started >= 0.42 {
                app.state.shake_msg_id = None;
                app.state.shake_started_at = None;
                changed = true;
            } else {
                tx.wake_after(Duration::from_millis(16));
                changed = true;
            }
        }
        if let Some(exp) = app.state.highlight_expires_at
            && clock_secs >= exp
        {
            app.state.highlight_msg_id = None;
            app.state.highlight_expires_at = None;
            changed = true;
        }

        changed
    }

    pub fn on_window_event(app: &mut Self, event: &WindowEvent, _tx: &mut Tx) -> bool {
        match event {
            WindowEvent::Focused(focused) => {
                app.window_active = *focused;
                if *focused {
                    app.send_cmd(UiCommand::CheckWsHealth);
                    app.mark_active_room_read_if_visible();
                }
            }
            WindowEvent::Resized { width, .. } => {
                app.last_physical_width = *width;
                app.sync_responsive_breakpoint();
            }
            WindowEvent::ScaleFactorChanged { scale_factor } if *scale_factor > 0.0 => {
                app.scale_factor = *scale_factor;
                app.sync_responsive_breakpoint();
            }
            _ => {}
        }
        false
    }

    fn sync_responsive_breakpoint(&mut self) {
        if self.last_physical_width == 0 {
            return;
        }
        let zoom = clamp_ui_zoom(self.state.config.ui_zoom);
        let logical_w =
            (self.last_physical_width as f64 / (self.scale_factor.max(0.5) * f64::from(zoom)))
                as f32;
        self.state.breakpoint_narrow = logical_w <= MOBILE_BREAKPOINT_PX;
        self.state.is_mobile = self.state.breakpoint_narrow || !self.state.config.show_sidebar;
    }

    fn save_config(&self) {
        #[cfg(not(test))]
        {
            let _ = self.state.config.save();
        }
    }

    pub fn adjust_ui_zoom(&mut self, delta: f32, tx: &mut Tx) {
        let next = clamp_ui_zoom(self.state.config.ui_zoom + delta);
        if (next - self.state.config.ui_zoom).abs() < 0.001 {
            self.show_toast(format!("화면 배율 {:.0}%", next * 100.0), tx);
            return;
        }
        self.state.config.ui_zoom = next;
        self.sync_responsive_breakpoint();
        self.save_config();
        self.show_toast(format!("화면 배율 {:.0}%", next * 100.0), tx);
    }

    pub fn reset_ui_zoom(&mut self, tx: &mut Tx) {
        self.state.config.ui_zoom = DEFAULT_UI_ZOOM;
        self.sync_responsive_breakpoint();
        self.save_config();
        self.show_toast("화면 배율 100%", tx);
    }

    pub fn on_key_capture(app: &mut Self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if ev.is_command('v')
            && !app.settings_dialog.open
            && !app.search_dialog.open
            && tx.focus_within("composer-card")
        {
            tx.read_clipboard(|app: &mut IrisChatApp, content, tx| {
                let had_media = content.image().is_some()
                    || content.files().iter().any(|p| is_supported_image_ext(p));
                if had_media {
                    app.handle_clipboard_paste(content, tx);
                } else if !content.text().is_empty() {
                    app.composer_edit.insert(content.text());
                }
            });
            return true;
        }
        if ev.is_command('=') || ev.is_command('+') {
            app.adjust_ui_zoom(UI_ZOOM_STEP, tx);
            return true;
        }
        if ev.is_command('-') || ev.is_command('_') {
            app.adjust_ui_zoom(-UI_ZOOM_STEP, tx);
            return true;
        }
        if ev.is_command('0') {
            app.reset_ui_zoom(tx);
            return true;
        }
        if ev.key == Key::Function(9) || ev.is_command('\\') {
            app.toggle_sidebar_or_back();
            return true;
        }
        if ev.is_command('k') {
            app.open_search_dialog(false, tx);
            return true;
        }
        if ev.is_command('f') {
            app.open_search_dialog(true, tx);
            return true;
        }
        if ev.is_command(',') {
            app.open_settings_dialog(false, tx);
            return true;
        }
        if ev.is_command('q') {
            tx.quit();
            return true;
        }
        if ev.key == Key::Escape {
            if app.search_dialog.open {
                app.search_dialog.open = false;
                return true;
            }
            if app.settings_dialog.open {
                app.settings_dialog.open = false;
                return true;
            }
            if !matches!(app.active_popup, ActivePopup::None) {
                app.active_popup = ActivePopup::None;
                return true;
            }
            if app.state.reply_target.is_some() {
                app.state.reply_target = None;
                return true;
            }
        }
        false
    }

    fn send_cmd(&self, cmd: UiCommand) {
        let _ = self.cmd_tx.send_blocking(cmd);
    }

    pub fn show_toast(&mut self, msg: impl Into<String>, tx: &mut Tx) {
        let now = self.state.current_clock;
        self.state.set_toast(msg, now);
        self.state.toast_expires_at = Some(now + 3.2);
        tx.wake_after(Duration::from_millis(3250));
    }

    pub fn toggle_sidebar_or_back(&mut self) {
        self.active_popup = ActivePopup::None;
        if self.state.is_mobile {
            if self.state.mobile_page == MobilePage::Chat {
                self.state.mobile_page = MobilePage::Rooms;
            }
        } else {
            self.state.sidebar_visible = !self.state.sidebar_visible;
        }
    }

    pub fn toggle_sidebar_menu(&mut self) {
        self.active_popup = match self.active_popup {
            ActivePopup::SidebarMenu => ActivePopup::None,
            _ => ActivePopup::SidebarMenu,
        };
    }

    pub fn toggle_chat_menu(&mut self) {
        self.active_popup = match self.active_popup {
            ActivePopup::ChatMenu => ActivePopup::None,
            _ => ActivePopup::ChatMenu,
        };
    }

    pub fn open_room_context_menu(&mut self, room_id: String, position: [f32; 2]) {
        self.active_popup = ActivePopup::RoomContext { room_id, position };
    }

    pub fn open_room(
        &mut self,
        room_id: String,
        around_log_id: Option<i64>,
        navigate_mobile: bool,
        tx: &mut Tx,
    ) {
        self.active_popup = ActivePopup::None;
        let switching = self.state.active_room_id.as_deref() != Some(room_id.as_str());
        if !switching && around_log_id.is_none() {
            if self.state.is_mobile && navigate_mobile {
                self.state.mobile_page = MobilePage::Chat;
                self.mark_active_room_read_if_visible();
            }
            return;
        }

        let room_gen = self.state.on_room_switched(&room_id);
        trim_allocator_memory();

        if self.state.is_mobile && navigate_mobile {
            self.state.mobile_page = MobilePage::Chat;
        }

        if let Some(target_id) = around_log_id {
            self.state.pending_highlight = Some((room_id.clone(), target_id));
        } else {
            self.state.pending_highlight = None;
            tx.scroll_to_bottom_instant(CHAT_TIMELINE_KEY);
        }

        let link_id = self
            .state
            .rooms_by_id
            .get(&room_id)
            .and_then(|r| r.link_id);
        let room_last_log_id = self
            .state
            .rooms_by_id
            .get(&room_id)
            .map(|r| r.last_log_id)
            .unwrap_or(0);

        let mut fetch_media: Vec<QueuedMedia> = Vec::new();
        if let Some(room) = self.state.rooms_by_id.get(&room_id).cloned()
            && let Some(u) = self.state.resolve_room_avatar_url(&room)
        {
            self.state
                .queue_media(u, MediaKind::Avatar, Some(room_gen), &mut fetch_media);
        }
        let (_, own_url, own_img) = self.state.resolve_own_profile_for_room(&room_id);
        if let Some(u) = own_url
            && own_img.is_none()
        {
            self.state
                .queue_media(u, MediaKind::Avatar, Some(room_gen), &mut fetch_media);
        }

        let can_mark_read = !self.state.is_mobile || navigate_mobile;
        if can_mark_read {
            if self.state.config.last_room_id.as_deref() != Some(room_id.as_str()) {
                self.state.config.last_room_id = Some(room_id.clone());
                self.save_config();
            }
            if room_last_log_id > 0 {
                if let Some(r) = self.state.rooms_by_id.get_mut(&room_id) {
                    r.unread_count = 0;
                }
                self.send_cmd(UiCommand::MarkRoomRead {
                    room_id: room_id.clone(),
                    last_log_id: room_last_log_id,
                });
            }
        }

        self.send_cmd(UiCommand::SetActiveRoom {
            room_id: Some(room_id.clone()),
            link_id,
            generation: room_gen,
        });
        for (url, kind, generation) in fetch_media {
            self.send_cmd(UiCommand::FetchMedia {
                url,
                kind,
                generation,
            });
        }

        let limit = self.state.config.page_size;
        if around_log_id.is_none() {
            self.send_cmd(UiCommand::LoadCachedRoom {
                room_id: room_id.clone(),
                limit,
            });
        }
        self.send_cmd(UiCommand::CheckRoomProfiles {
            room_id: room_id.clone(),
            link_id,
        });
        if let Some(around_id) = around_log_id {
            self.send_cmd(UiCommand::LoadMessagesAround {
                room_id,
                around_id,
                limit: 40,
            });
        } else {
            self.send_cmd(UiCommand::LoadMessages {
                room_id,
                before: None,
                limit,
            });
        }
        if !self.settings_dialog.open && !self.search_dialog.open && (!self.state.is_mobile || navigate_mobile) {
            tx.focus("composer-input", false);
        }
    }

    fn mark_active_room_read_if_visible(&mut self) {
        if !self.state.is_chat_pane_visible() {
            return;
        }
        let Some(rid) = self.state.active_room_id.clone() else {
            return;
        };
        let last_log_id = self
            .state
            .rooms_by_id
            .get_mut(&rid)
            .map(|r| {
                r.unread_count = 0;
                r.last_log_id
            })
            .unwrap_or(0);
        if last_log_id > 0 {
            self.send_cmd(UiCommand::MarkRoomRead {
                room_id: rid,
                last_log_id,
            });
        }
    }

    fn mark_all_rooms_read(&mut self, tx: &mut Tx) {
        self.active_popup = ActivePopup::None;
        let mut cursors = Vec::new();
        for r in self.state.rooms_by_id.values_mut() {
            if r.last_log_id > 0 {
                cursors.push((r.id.clone(), r.last_log_id));
            }
            r.unread_count = 0;
        }
        if !cursors.is_empty() {
            self.send_cmd(UiCommand::MarkAllRead {
                room_cursors: cursors,
            });
        }
        self.show_toast("모든 채팅방을 읽음으로 표시했습니다", tx);
    }

    fn mark_single_room_read(&mut self, room_id: String) {
        self.active_popup = ActivePopup::None;
        let last_log_id = self
            .state
            .rooms_by_id
            .get_mut(&room_id)
            .map(|r| {
                r.unread_count = 0;
                r.last_log_id
            })
            .unwrap_or(0);
        if last_log_id > 0 {
            self.send_cmd(UiCommand::MarkRoomRead {
                room_id,
                last_log_id,
            });
        }
    }

    pub fn request_load_older(&mut self) {
        if self.state.loading_older || !self.state.has_more {
            return;
        }
        let Some(room_id) = self.state.active_room_id.clone() else {
            return;
        };
        let Some(before) = self.state.oldest_cursor else {
            return;
        };
        self.state.loading_older = true;
        self.state.rebuild_timeline_items();
        self.send_cmd(UiCommand::LoadMessages {
            room_id,
            before: Some(before),
            limit: self.state.config.page_size,
        });
    }

    fn trigger_highlight_and_shake(&mut self, log_id: i64, tx: &mut Tx) {
        self.state.highlight_msg_id = Some(log_id);
        self.state.shake_msg_id = Some(log_id);
        self.state.shake_started_at = Some(self.state.current_clock);
        self.state.highlight_expires_at = Some(self.state.current_clock + 1.4);
        tx.wake_after(Duration::from_millis(16));
    }

    pub fn jump_to_message(&mut self, target_log_id: i64, tx: &mut Tx) {
        if let Some(rid) = self.state.active_room_id.clone() {
            self.jump_to_message_in_room(rid, target_log_id, tx);
        }
    }

    pub fn jump_to_message_in_room(&mut self, room_id: String, target_log_id: i64, tx: &mut Tx) {
        if self.state.active_room_id.as_deref() == Some(room_id.as_str())
            && self.state.timeline_index_for_log_id(target_log_id).is_some()
        {
            if self.state.is_mobile {
                self.state.mobile_page = MobilePage::Chat;
            }
            tx.scroll_center_in(CHAT_TIMELINE_KEY, format!("msg-row-{target_log_id}"));
            self.trigger_highlight_and_shake(target_log_id, tx);
            return;
        }
        self.open_room(room_id, Some(target_log_id), true, tx);
    }

    pub fn start_reply(&mut self, msg: ChatMessage, tx: &mut Tx) {
        let (sender_name, _, _) = self.state.resolve_profile_for_message(&msg);
        let preview_text = first_line_preview(&msg.preview_text(), 60);
        self.state.reply_target = Some(ReplyTarget {
            thread_id: msg.log_id.to_string(),
            sender_name,
            preview_text,
        });
        tx.focus("composer-input", false);
    }

    pub fn open_full_message(
        &mut self,
        sender_name: String,
        created_at: i64,
        full_text: String,
        tx: &mut Tx,
    ) {
        open_full_message_window(self, sender_name, created_at, full_text, tx);
    }

    pub fn open_photo_lightbox(&mut self, url: String, tx: &mut Tx) {
        if let Some(path) = cached_media_path_if_exists(&url) {
            let title = self
                .state
                .active_room()
                .map(|r| r.name.clone())
                .unwrap_or_else(|| "이미지 보기".to_string());
            open_lightbox_window(self, path, None, title, tx);
            return;
        }
        self.state.pending_lightbox_url = Some(url.clone());
        let room_gen = Some(self.state.room_generation);
        self.send_cmd(UiCommand::FetchMedia {
            url,
            kind: MediaKind::FullLightbox,
            generation: room_gen,
        });
        self.show_toast("원본 이미지를 불러오는 중...", tx);
    }

    pub fn open_search_dialog(&mut self, scope_current_room: bool, tx: &mut Tx) {
        self.active_popup = ActivePopup::None;
        let active_rid = self.state.active_room_id.clone();
        self.search_dialog.active_room_id = active_rid.clone();
        self.search_dialog.scope_current_room = scope_current_room && active_rid.is_some();
        self.search_dialog.open = true;
        tx.focus(SEARCH_QUERY_INPUT_KEY, false);
    }

    pub fn set_search_scope(&mut self, current_room: bool, tx: &mut Tx) {
        self.search_dialog.scope_current_room = current_room;
        if !self.search_query_edit.text.trim().is_empty() {
            self.execute_search(tx);
        }
    }

    pub fn execute_search(&mut self, _tx: &mut Tx) {
        let query = self.search_query_edit.text.trim().to_string();
        if query.is_empty() {
            return;
        }
        let room_id = if self.search_dialog.scope_current_room {
            self.search_dialog.active_room_id.clone()
        } else {
            None
        };
        self.search_dialog.searching = true;
        self.search_dialog.status_text = format!("'{query}' 검색 중...");
        self.search_dialog.hits.clear();
        self.send_cmd(UiCommand::SearchMessages { query, room_id });
    }

    pub fn open_settings_dialog(&mut self, first_run: bool, tx: &mut Tx) {
        self.active_popup = ActivePopup::None;
        let current_url = self.state.config.iris_url.clone();
        self.settings_url_edit.replace_text(current_url);
        self.settings_dialog.open = true;
        self.settings_dialog.first_run = first_run || !self.state.config.has_iris_url();
        if self.settings_dialog.first_run {
            self.settings_dialog.test_status =
                "최초 실행입니다. Iris 서버 URL을 입력한 뒤 적용(Enter)을 눌러 연결해 주세요."
                    .to_string();
        } else {
            self.settings_dialog.test_status.clear();
        }
        tx.focus(SETTINGS_URL_INPUT_KEY, false);
    }

    pub fn apply_settings_url(&mut self, tx: &mut Tx) {
        let raw = self.settings_url_edit.text.clone();
        let normalized = normalize_base_url(&raw);
        let url_changed = self.state.config.iris_url != normalized;
        self.state.config.iris_url = normalized.clone();
        self.save_config();

        if normalized.is_empty() {
            self.settings_dialog.test_status =
                "먼저 Iris 서버 URL을 입력해 주세요 (예: http://127.0.0.1:3000)".to_string();
            return;
        }

        if url_changed || self.settings_dialog.first_run {
            self.settings_dialog.first_run = false;
            self.state.ws_state = WsState::Connecting;
            self.send_cmd(UiCommand::ConnectAndLoad {
                iris_url: normalized.clone(),
            });
            self.settings_dialog.test_status = format!("{normalized} 연결 적용됨");
            self.show_toast(format!("Iris 서버 연결 중: {normalized}"), tx);
        } else {
            self.settings_dialog.test_status = "설정이 저장되었습니다.".to_string();
        }
    }

    pub fn test_settings_connection(&mut self) {
        let url = normalize_base_url(&self.settings_url_edit.text);
        if url.is_empty() {
            self.settings_dialog.test_status =
                "먼저 Iris 서버 URL을 입력해 주세요 (예: http://127.0.0.1:3000)".to_string();
            return;
        }
        self.settings_dialog.test_status = format!("{url} 연결 확인 중...");
        self.send_cmd(UiCommand::TestConnection { iris_url: url });
    }

    pub fn toggle_system_theme_sync(&mut self) {
        let next_val = !self.state.config.system_theme_sync;
        self.state.config.system_theme_sync = next_val;
        self.save_config();
        let prefer_dark = self.last_system_dark.unwrap_or(true);
        let next = if next_val {
            AppTheme::load_from_system(prefer_dark)
        } else {
            AppTheme::default_for_mode(true)
        };
        self.state.set_theme(next);
    }

    pub fn toggle_notifications(&mut self) {
        self.state.config.notifications_enabled = !self.state.config.notifications_enabled;
        self.save_config();
    }

    pub fn toggle_plus_chat_in_regular(&mut self) {
        self.state.config.show_plus_chat_in_regular = !self.state.config.show_plus_chat_in_regular;
        self.save_config();
    }

    pub fn toggle_show_sidebar(&mut self) {
        let next = !self.state.config.show_sidebar;
        self.state.config.show_sidebar = next;
        self.save_config();
        self.state.sidebar_visible = next;
        self.state.is_mobile = self.state.breakpoint_narrow || !next;
    }

    pub fn pick_attachments(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "이미지 첨부".to_string(),
            ..Default::default()
        }
        .filter("이미지", &["png", "jpg", "jpeg", "webp", "gif", "bmp"]);

        tx.open_files(options, |app: &mut IrisChatApp, result, tx| {
            if let Ok(Some(paths)) = result {
                app.attach_files(&paths, tx);
            }
        });
    }

    pub fn attach_files(&mut self, paths: &[PathBuf], tx: &mut Tx) {
        let mut count = 0usize;
        for path in paths {
            if !is_supported_image_ext(path) {
                continue;
            }
            if let Ok(bytes) = std::fs::read(path) {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("image.png")
                    .to_string();
                let thumb = rune_image_from_bytes(
                    self.state.media_images.image_cache(),
                    &bytes,
                    MediaKind::Thumbnail,
                );
                let id = self.state.next_attachment_id;
                self.state.next_attachment_id += 1;
                self.state.pending_attachments.push(PendingAttachment {
                    id,
                    name,
                    bytes,
                    thumb,
                });
                count += 1;
            }
        }
        if count > 0 {
            self.show_toast(format!("이미지 {count}장 첨부됨"), tx);
        }
    }

    pub fn handle_clipboard_paste(&mut self, content: &ClipboardContent, tx: &mut Tx) {
        let mut attached_any = false;
        if let Some(img) = content.image()
            && let Some((png_bytes, thumb)) =
                normalize_clipboard_image(self.state.media_images.image_cache(), img.png())
        {
            let id = self.state.next_attachment_id;
            self.state.next_attachment_id += 1;
            self.state.pending_attachments.push(PendingAttachment {
                id,
                name: format!("clipboard_{id}.png"),
                bytes: png_bytes,
                thumb: Some(thumb),
            });
            attached_any = true;
        }
        if !content.files().is_empty() {
            for path in content.files() {
                if is_supported_image_ext(path)
                    && let Ok(bytes) = std::fs::read(path)
                {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("image.png")
                        .to_string();
                    let thumb = rune_image_from_bytes(
                        self.state.media_images.image_cache(),
                        &bytes,
                        MediaKind::Thumbnail,
                    );
                    let id = self.state.next_attachment_id;
                    self.state.next_attachment_id += 1;
                    self.state.pending_attachments.push(PendingAttachment {
                        id,
                        name,
                        bytes,
                        thumb,
                    });
                    attached_any = true;
                }
            }
        }
        if attached_any {
            self.show_toast("클립보드 이미지가 첨부되었습니다", tx);
        }
    }

    pub fn send_current_message(&mut self, tx: &mut Tx) {
        if self.state.sending {
            return;
        }
        let Some(room_id) = self.state.active_room_id.clone() else {
            return;
        };

        let text = self.composer_edit.text.trim().to_string();
        let has_images = !self.state.pending_attachments.is_empty();
        if text.is_empty() && !has_images {
            return;
        }

        let thread_id = self.state.reply_target.take().map(|r| r.thread_id);
        self.composer_edit.replace_text(String::new());
        self.state.sending = true;
        // Keep focus and blinking caret inside the composer for uninterrupted follow-up typing
        // (both after Enter submit and after clicking the Send button).
        tx.focus("composer-input", false);

        if has_images {
            let mut images = Vec::with_capacity(self.state.pending_attachments.len());
            for att in self.state.pending_attachments.drain(..) {
                images.push((att.name, att.bytes));
            }
            let caption = if text.is_empty() { None } else { Some(text) };
            self.send_cmd(UiCommand::SendImages {
                room_id,
                images,
                caption,
                thread_id,
            });
        } else {
            self.send_cmd(UiCommand::SendText {
                room_id,
                text,
                thread_id,
            });
        }
    }

    fn queue_visible_message_assets(&mut self, messages: &[ChatMessage]) {
        let room_gen = Some(self.state.room_generation);
        let mut media_to_fetch: Vec<QueuedMedia> = Vec::new();
        let mut quotes_to_fetch: Vec<i64> = Vec::new();
        let mut profiles_to_fetch: Vec<i64> = Vec::new();

        for msg in messages {
            let (_, av_url, av_img) = self.state.resolve_profile_for_message(msg);
            if let Some(u) = av_url {
                if av_img.is_none() {
                    self.state
                        .queue_media(u, MediaKind::Avatar, room_gen, &mut media_to_fetch);
                }
            } else if !msg.is_mine
                && msg.user_id > 0
                && !self
                    .state
                    .room_profiles
                    .contains_key(&(msg.room_id.clone(), msg.user_id))
                && !self.state.global_profiles.contains_key(&msg.user_id)
                && self.state.mark_profile_requested(msg.user_id)
            {
                profiles_to_fetch.push(msg.user_id);
            }

            if let Some(quote) = &msg.quote
                && let Some(src_id) = quote.src_log_id.as_deref().and_then(|s| s.parse::<i64>().ok())
            {
                if let Some(orig) = self.state.messages_by_log_id.get(&src_id).cloned() {
                    if let Some(thumb) = orig.primary_thumb_url() {
                        self.state.queue_media(
                            thumb,
                            MediaKind::Thumbnail,
                            room_gen,
                            &mut media_to_fetch,
                        );
                    }
                } else if self.state.requested_quote_logs.insert(src_id) {
                    quotes_to_fetch.push(src_id);
                }
            }

            match &msg.content {
                MessageContent::Photo(item) => {
                    let url = item.thumb_url.as_deref().unwrap_or(&item.url).to_string();
                    self.state.queue_media(
                        url,
                        MediaKind::InlinePhoto,
                        room_gen,
                        &mut media_to_fetch,
                    );
                }
                MessageContent::MultiPhoto(items) => {
                    for item in items.iter().take(9) {
                        let url = item.thumb_url.as_deref().unwrap_or(&item.url).to_string();
                        self.state.queue_media(
                            url,
                            MediaKind::Thumbnail,
                            room_gen,
                            &mut media_to_fetch,
                        );
                    }
                }
                MessageContent::ShareCard(card) => {
                    if let Some(u) = &card.image_url {
                        self.state.queue_media(
                            u.clone(),
                            MediaKind::InlinePhoto,
                            room_gen,
                            &mut media_to_fetch,
                        );
                    }
                    if let Some(imt) = &card.item_header
                        && let Some(u) = &imt.thumb_url
                    {
                        self.state.queue_media(
                            u.clone(),
                            MediaKind::Thumbnail,
                            room_gen,
                            &mut media_to_fetch,
                        );
                    }
                    if let Some(u) = &card.source_icon_url {
                        self.state.queue_media(
                            u.clone(),
                            MediaKind::Thumbnail,
                            room_gen,
                            &mut media_to_fetch,
                        );
                    }
                }
                MessageContent::Emoticon { url: Some(u), .. } => {
                    if let Some(resolved) = irischat_core::iris::resolve_emoticon_url(u) {
                        self.state.queue_media(
                            resolved,
                            MediaKind::Emoticon,
                            room_gen,
                            &mut media_to_fetch,
                        );
                    }
                }
                _ => {}
            }
        }

        for (url, kind, generation) in media_to_fetch {
            self.send_cmd(UiCommand::FetchMedia {
                url,
                kind,
                generation,
            });
        }
        for log_id in quotes_to_fetch {
            self.send_cmd(UiCommand::FetchMessageById { log_id });
        }
        for user_id in profiles_to_fetch {
            self.send_cmd(UiCommand::FetchUserProfile { user_id });
        }
    }

    fn apply_member_profiles_update(
        &mut self,
        room_id: &str,
        is_open_chat: bool,
        members: Vec<UserProfile>,
    ) {
        let is_active = self.state.active_room_id.as_deref() == Some(room_id);
        let active_peer_id = self
            .state
            .rooms_by_id
            .get(room_id)
            .and_then(|r| r.peer_user_id);

        let visible_user_ids: HashSet<i64> = if is_active {
            self.state.messages.iter().map(|m| m.user_id).collect()
        } else {
            HashSet::new()
        };

        let room_gen = Some(self.state.room_generation);
        let mut media_to_fetch: Vec<QueuedMedia> = Vec::new();

        for profile in members {
            let uid = profile.user_id;
            if is_open_chat {
                if is_active {
                    self.state
                        .room_profiles
                        .insert((room_id.to_string(), uid), profile.clone());
                }
            } else {
                self.state.remember_global_profile(profile.clone());
                if is_active {
                    self.state
                        .room_profiles
                        .insert((room_id.to_string(), uid), profile.clone());
                }
            }

            let is_relevant = visible_user_ids.contains(&uid)
                || (self.state.bot_id > 0 && uid == self.state.bot_id)
                || active_peer_id == Some(uid);

            if is_relevant
                && let Some(u) = profile.profile_image_url
                && !self.state.avatar_images.contains_key(&u)
            {
                let gen_opt = if active_peer_id == Some(uid) {
                    None
                } else {
                    room_gen
                };
                self.state
                    .queue_media(u, MediaKind::Avatar, gen_opt, &mut media_to_fetch);
            }
        }

        for (url, kind, generation) in media_to_fetch {
            self.send_cmd(UiCommand::FetchMedia {
                url,
                kind,
                generation,
            });
        }
    }

    fn handle_backend_event(&mut self, event: BackendEvent, tx: &mut Tx) {
        match event {
            BackendEvent::CachedStartupLoaded(startup) => {
                if startup.bot_id > 0 && self.state.bot_id == 0 {
                    self.state.bot_id = startup.bot_id;
                }
                if let Some(bn) = startup.bot_name.filter(|s| !s.is_empty())
                    && self.state.bot_name == "나"
                {
                    self.state.bot_name = bn;
                }
                if self.state.own_open_profiles.is_empty() {
                    self.state.own_open_profiles = startup.own_profiles;
                }
                for (_, p) in startup.global_profiles {
                    self.state.remember_global_profile(p);
                }

                if self.state.rooms_by_id.is_empty() && !startup.rooms.is_empty() {
                    let mut media_to_fetch: Vec<QueuedMedia> = Vec::new();
                    for (idx, r) in startup.rooms.iter().enumerate() {
                        if idx < STARTUP_AVATAR_PREFETCH_LIMIT
                            && let Some(u) = self.state.resolve_room_avatar_url(r)
                        {
                            self.state.queue_media(
                                u,
                                MediaKind::Avatar,
                                None,
                                &mut media_to_fetch,
                            );
                        }
                    }
                    self.state.set_rooms(startup.rooms);
                    for (url, kind, generation) in media_to_fetch {
                        self.send_cmd(UiCommand::FetchMedia {
                            url,
                            kind,
                            generation,
                        });
                    }

                    if self.state.active_room_id.is_none() {
                        let auto_room = self
                            .state
                            .config
                            .last_room_id
                            .clone()
                            .filter(|id| self.state.rooms_by_id.contains_key(id))
                            .or_else(|| self.state.room_order.first().cloned());
                        if let Some(rid) = auto_room {
                            self.open_room(rid, None, false, tx);
                        }
                    }
                }
            }

            BackendEvent::CachedRoomLoaded {
                room_id,
                page,
                profiles,
            } => {
                if self.state.active_room_id.as_deref() != Some(room_id.as_str()) {
                    return;
                }
                let is_open = self
                    .state
                    .rooms_by_id
                    .get(&room_id)
                    .is_some_and(|r| r.kind.is_open_chat());

                let cached_newest = page.items.last().map(|m| m.log_id).unwrap_or(0);
                let live_newest = self.state.messages.last().map(|m| m.log_id).unwrap_or(0);
                if self.state.messages.is_empty() || cached_newest > live_newest {
                    self.state
                        .replace_messages(page.items.clone(), page.has_more, page.next_cursor);
                    tx.scroll_to_bottom_instant(CHAT_TIMELINE_KEY);
                }

                self.apply_member_profiles_update(&room_id, is_open, profiles);
                self.queue_visible_message_assets(&page.items);
            }

            BackendEvent::StatusLoaded(res) => match res {
                Ok(status) => {
                    if let Some(bid) = status.bot_id {
                        self.state.bot_id = bid;
                    }
                    if let Some(bn) = status.bot_name.filter(|s| !s.is_empty()) {
                        self.state.bot_name = bn;
                    }
                    if self.state.bot_id > 0 {
                        self.send_cmd(UiCommand::FetchUserProfile {
                            user_id: self.state.bot_id,
                        });
                    }
                }
                Err(err) => {
                    self.show_toast(format!("Iris 연결 오류: {err}"), tx);
                }
            },

            BackendEvent::ConnectionTested(res) => match res {
                Ok(status) => {
                    let bot = status.bot_name.as_deref().unwrap_or("Iris");
                    let bot_id = status
                        .bot_id
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "?".to_string());
                    let obs = if status.db_observing == Some(true) {
                        "DB 감시 중"
                    } else {
                        "DB 감시 중지"
                    };
                    let sqlc = if status.sqlcipher.as_ref().is_some_and(|s| s.loaded) {
                        "SQLCipher 활성"
                    } else {
                        "SQLCipher 미적재"
                    };
                    self.settings_dialog.test_status =
                        format!("연결 성공: {bot} (ID: {bot_id}) · {obs} · {sqlc}");
                }
                Err(err) => {
                    self.settings_dialog.test_status = format!("연결 실패: {err}");
                }
            },

            BackendEvent::RoomsLoaded {
                rooms,
                own_profiles,
            } => {
                self.state.own_open_profiles = own_profiles;
                self.state.set_rooms(rooms);

                let mut media_to_fetch: Vec<QueuedMedia> = Vec::new();
                let mut peers_to_fetch: Vec<i64> = Vec::new();

                for rid in self
                    .state
                    .room_order
                    .clone()
                    .iter()
                    .take(STARTUP_AVATAR_PREFETCH_LIMIT)
                {
                    if let Some(r) = self.state.rooms_by_id.get(rid).cloned() {
                        if let Some(u) = &r.avatar_url {
                            self.state.queue_media(
                                u.clone(),
                                MediaKind::Avatar,
                                None,
                                &mut media_to_fetch,
                            );
                        } else if let Some(peer_id) = r.peer_user_id {
                            if let Some(u) = self
                                .state
                                .global_profiles
                                .get(&peer_id)
                                .and_then(|p| p.profile_image_url.clone())
                            {
                                self.state.queue_media(
                                    u,
                                    MediaKind::Avatar,
                                    None,
                                    &mut media_to_fetch,
                                );
                            }
                            if self.state.mark_profile_requested(peer_id) {
                                peers_to_fetch.push(peer_id);
                            }
                        }
                    }
                }

                if let Some(active_rid) = self.state.active_room_id.clone() {
                    let active_gen = Some(self.state.room_generation);
                    let (_, own_url, own_img) =
                        self.state.resolve_own_profile_for_room(&active_rid);
                    if let Some(u) = own_url
                        && own_img.is_none()
                    {
                        self.state.queue_media(
                            u,
                            MediaKind::Avatar,
                            active_gen,
                            &mut media_to_fetch,
                        );
                    }
                }

                for (url, kind, generation) in media_to_fetch {
                    self.send_cmd(UiCommand::FetchMedia {
                        url,
                        kind,
                        generation,
                    });
                }
                for uid in peers_to_fetch {
                    self.send_cmd(UiCommand::FetchUserProfile { user_id: uid });
                }

                if self.state.active_room_id.is_none() {
                    let auto_room = self
                        .state
                        .config
                        .last_room_id
                        .clone()
                        .filter(|id| self.state.rooms_by_id.contains_key(id))
                        .or_else(|| self.state.room_order.first().cloned());
                    if let Some(rid) = auto_room {
                        self.open_room(rid, None, false, tx);
                    }
                } else {
                    let room_gen = Some(self.state.room_generation);
                    let mut emo_to_fetch: Vec<QueuedMedia> = Vec::new();
                    let urls: Vec<String> = self
                        .state
                        .messages
                        .iter()
                        .filter_map(|m| match &m.content {
                            MessageContent::Emoticon { url: Some(u), .. } => {
                                irischat_core::iris::resolve_emoticon_url(u)
                            }
                            _ => None,
                        })
                        .collect();
                    for url in urls {
                        self.state.queue_media(
                            url,
                            MediaKind::Emoticon,
                            room_gen,
                            &mut emo_to_fetch,
                        );
                    }
                    for (url, kind, generation) in emo_to_fetch {
                        self.send_cmd(UiCommand::FetchMedia {
                            url,
                            kind,
                            generation,
                        });
                    }
                }
            }

            BackendEvent::RoomsError(err) => {
                self.show_toast(format!("채팅방 로드 실패: {err}"), tx);
            }

            BackendEvent::MessagesLoaded {
                room_id,
                page,
                is_prepend,
                highlight_log_id,
            } => {
                if let Some((hl_room, _)) = self.state.pending_highlight.clone()
                    && hl_room == room_id
                    && self.state.active_room_id.as_deref() != Some(room_id.as_str())
                {
                    let room_gen = self.state.on_room_switched(&room_id);
                    let link_id = self
                        .state
                        .rooms_by_id
                        .get(&room_id)
                        .and_then(|r| r.link_id);
                    if self.state.is_mobile {
                        self.state.mobile_page = MobilePage::Chat;
                    }
                    self.send_cmd(UiCommand::SetActiveRoom {
                        room_id: Some(room_id.clone()),
                        link_id,
                        generation: room_gen,
                    });
                }

                if self.state.active_room_id.as_deref() != Some(room_id.as_str()) {
                    return;
                }

                let items_clone = page.items.clone();
                let target_hl = highlight_log_id.or_else(|| {
                    self.state
                        .pending_highlight
                        .as_ref()
                        .filter(|(rid, _)| rid == &room_id)
                        .map(|(_, id)| *id)
                });
                if target_hl.is_some() {
                    self.state.pending_highlight = None;
                }

                if is_prepend {
                    let prev_first_log_id = self.state.messages.first().map(|m| m.log_id);
                    self.state
                        .prepend_messages(page.items, page.has_more, page.next_cursor);
                    if let Some(anchor_log_id) = prev_first_log_id {
                        tx.scroll_center_in(CHAT_TIMELINE_KEY, format!("msg-row-{anchor_log_id}"));
                    }
                } else {
                    let same_as_current = target_hl.is_none()
                        && page.items.len() == self.state.messages.len()
                        && page
                            .items
                            .iter()
                            .zip(self.state.messages.iter())
                            .all(|(a, b)| {
                                a.log_id == b.log_id
                                    && a.is_deleted == b.is_deleted
                                    && a.content == b.content
                            });
                    if !same_as_current {
                        self.state
                            .replace_messages(page.items, page.has_more, page.next_cursor);
                        if let Some(hl_id) = target_hl
                            && self.state.timeline_index_for_log_id(hl_id).is_some()
                        {
                            tx.scroll_center_in(CHAT_TIMELINE_KEY, format!("msg-row-{hl_id}"));
                            self.trigger_highlight_and_shake(hl_id, tx);
                        } else {
                            tx.scroll_to_bottom_instant(CHAT_TIMELINE_KEY);
                        }
                    } else {
                        self.state.has_more = page.has_more;
                        self.state.loading_older = false;
                        if let Some(c) = page.next_cursor {
                            self.state.oldest_cursor = Some(c);
                        }
                    }
                }

                self.queue_visible_message_assets(&items_clone);
            }

            BackendEvent::MessagesError { room_id, error } => {
                if self.state.active_room_id.as_deref() == Some(room_id.as_str()) {
                    self.state.loading_older = false;
                    self.state.rebuild_timeline_items();
                }
                self.show_toast(format!("메시지 로드 실패: {error}"), tx);
            }

            BackendEvent::MembersLoaded {
                room_id,
                is_open_chat,
                members,
            } => {
                self.apply_member_profiles_update(&room_id, is_open_chat, members);
            }

            BackendEvent::ProfilesChecked {
                room_id,
                is_open_chat,
                members,
                own_profiles,
                bot_profile,
            } => {
                if !own_profiles.is_empty() {
                    self.state.own_open_profiles = own_profiles;
                }
                if let Some(bp) = bot_profile
                    && (bp.nickname.is_some() || bp.profile_image_url.is_some())
                {
                    self.state.remember_global_profile(bp);
                }

                let mut own_media: Vec<QueuedMedia> = Vec::new();
                if let Some(active_rid) = self.state.active_room_id.clone() {
                    let active_gen = Some(self.state.room_generation);
                    let (_, url, img) = self.state.resolve_own_profile_for_room(&active_rid);
                    if let Some(u) = url
                        && img.is_none()
                    {
                        self.state
                            .queue_media(u, MediaKind::Avatar, active_gen, &mut own_media);
                    }
                }
                for (url, kind, generation) in own_media {
                    self.send_cmd(UiCommand::FetchMedia {
                        url,
                        kind,
                        generation,
                    });
                }

                self.apply_member_profiles_update(&room_id, is_open_chat, members);
            }

            BackendEvent::MessageByIdLoaded(orig) => {
                let orig = *orig;
                if self.state.active_room_id.as_deref() != Some(orig.room_id.as_str()) {
                    return;
                }
                let thumb = orig.primary_thumb_url();
                self.state.remember_message(orig);
                if let Some(u) = thumb
                    && !self.state.media_images.contains_key(&u)
                {
                    let mut media = Vec::new();
                    let gen_opt = Some(self.state.room_generation);
                    self.state
                        .queue_media(u, MediaKind::Thumbnail, gen_opt, &mut media);
                    for (url, kind, generation) in media {
                        self.send_cmd(UiCommand::FetchMedia {
                            url,
                            kind,
                            generation,
                        });
                    }
                }
            }

            BackendEvent::ProfileLoaded(profile) => {
                let uid = profile.user_id;
                let is_bot = self.state.bot_id > 0 && uid == self.state.bot_id;
                let has_room_peer = self
                    .state
                    .rooms_by_id
                    .values()
                    .any(|r| r.peer_user_id == Some(uid) && r.avatar_url.is_none());
                let is_visible_in_active = self.state.messages.iter().any(|m| m.user_id == uid);

                let mut media_to_fetch: Vec<QueuedMedia> = Vec::new();
                if let Some(u) = &profile.profile_image_url
                    && !self.state.avatar_images.contains_key(u)
                    && (is_bot || has_room_peer || is_visible_in_active)
                {
                    let gen_opt = if has_room_peer {
                        None
                    } else {
                        Some(self.state.room_generation)
                    };
                    self.state.queue_media(
                        u.clone(),
                        MediaKind::Avatar,
                        gen_opt,
                        &mut media_to_fetch,
                    );
                }
                if profile.nickname.is_some() || profile.profile_image_url.is_some() {
                    self.state.remember_global_profile(profile);
                }
                for (url, kind, generation) in media_to_fetch {
                    self.send_cmd(UiCommand::FetchMedia {
                        url,
                        kind,
                        generation,
                    });
                }
            }

            BackendEvent::MediaReady {
                url,
                path,
                kind,
                generation,
                image,
            } => {
                self.state.requested_media.remove(&(url.clone(), kind));

                if let Some(gen_val) = generation
                    && gen_val != self.state.room_generation
                    && kind != MediaKind::Avatar
                {
                    return;
                }

                if kind == MediaKind::FullLightbox {
                    if self.state.pending_lightbox_url.as_deref() == Some(url.as_str()) {
                        self.state.pending_lightbox_url = None;
                        let title = self
                            .state
                            .active_room()
                            .map(|r| r.name.clone())
                            .unwrap_or_else(|| "이미지 보기".to_string());
                        let w = image.width.max(1) as u32;
                        let h = image.height.max(1) as u32;
                        let fallback = crate::images::decoded_to_rune_image(
                            self.state.media_images.image_cache(),
                            image,
                        )
                        .map(|img| (img, w, h));
                        open_lightbox_window(self, path, fallback, title, tx);
                    }
                    return;
                }

                match kind {
                    MediaKind::Avatar => {
                        let evicted = self
                            .state
                            .avatar_images
                            .insert_media(url, image, &path, kind);
                        for ev_url in evicted {
                            self.state
                                .requested_media
                                .remove(&(ev_url, MediaKind::Avatar));
                        }
                    }
                    MediaKind::Emoticon | MediaKind::Thumbnail | MediaKind::InlinePhoto => {
                        let evicted = self
                            .state
                            .media_images
                            .insert_media(url, image, &path, kind);
                        for ev_url in evicted {
                            self.state
                                .requested_media
                                .remove(&(ev_url.clone(), MediaKind::InlinePhoto));
                            self.state
                                .requested_media
                                .remove(&(ev_url.clone(), MediaKind::Thumbnail));
                            self.state
                                .requested_media
                                .remove(&(ev_url, MediaKind::Emoticon));
                        }
                    }
                    MediaKind::FullLightbox => {}
                }
            }

            BackendEvent::MediaFailed { url, kind } => {
                self.state.requested_media.remove(&(url.clone(), kind));
                if kind == MediaKind::FullLightbox
                    && self.state.pending_lightbox_url.as_deref() == Some(url.as_str())
                {
                    self.state.pending_lightbox_url = None;
                    self.show_toast("이미지를 불러오지 못했습니다", tx);
                }
            }

            BackendEvent::SearchResults { query, hits } => {
                self.search_dialog.searching = false;
                match hits {
                    Ok(items) => {
                        self.search_dialog.status_text =
                            format!("'{query}' 검색 결과 {}건", items.len());
                        self.search_dialog.hits = items;
                    }
                    Err(err) => {
                        self.search_dialog.status_text = format!("검색 오류: {err}");
                        self.search_dialog.hits.clear();
                    }
                }
            }

            BackendEvent::SendFinished { result } => {
                self.state.sending = false;
                if let Err(err) = result {
                    self.show_toast(format!("전송 실패: {err}"), tx);
                }
            }

            BackendEvent::WsStateChanged(ws_state) => {
                self.state.ws_state = ws_state.clone();
                match ws_state {
                    WsState::Disconnected(_) | WsState::Reconnecting(_) => {
                        self.state.ws_was_disconnected = true;
                    }
                    WsState::Connected => {
                        let should_resync =
                            std::mem::replace(&mut self.state.ws_was_disconnected, false);
                        if should_resync {
                            self.send_cmd(UiCommand::RefreshRooms);
                            if let Some(rid) = self.state.active_room_id.clone() {
                                self.send_cmd(UiCommand::LoadMessages {
                                    room_id: rid,
                                    before: None,
                                    limit: self.state.config.page_size,
                                });
                            }
                        }
                    }
                    WsState::Connecting => {}
                }
            }

            BackendEvent::NewWsMessage(msg) => {
                let msg = *msg;
                let is_active_room =
                    self.state.active_room_id.as_deref() == Some(msg.room_id.as_str());
                let window_active = self.window_active;
                let preview = msg.preview_text();
                let viewing_active = is_active_room && self.state.is_chat_pane_visible();
                let increment_unread = !msg.is_mine && (!viewing_active || !window_active);

                let mut trigger_rooms_refresh = false;
                if let Some(r) = self.state.rooms_by_id.get_mut(&msg.room_id) {
                    r.last_log_id = r.last_log_id.max(msg.log_id);
                    r.last_updated_at = r.last_updated_at.max(msg.created_at);
                    r.last_message = preview.clone();
                    if increment_unread {
                        r.unread_count = r.unread_count.saturating_add(1);
                    } else {
                        r.unread_count = 0;
                    }
                    self.state.sort_rooms();
                } else {
                    let is_open = (msg.msg_type & OPEN_CHAT_BIT) != 0;
                    let room_name = msg
                        .room_name
                        .clone()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| {
                            if !msg.is_mine && !msg.sender_name.is_empty() {
                                msg.sender_name.clone()
                            } else {
                                format!("채팅방 {}", msg.room_id)
                            }
                        });
                    let new_room = RoomSummary {
                        id: msg.room_id.clone(),
                        name: room_name,
                        kind: if is_open {
                            RoomKind::OpenMulti
                        } else {
                            RoomKind::Unknown(String::new())
                        },
                        link_id: None,
                        avatar_url: None,
                        unread_count: u64::from(increment_unread),
                        active_members_count: 0,
                        last_message: preview.clone(),
                        last_updated_at: msg.created_at,
                        last_log_id: msg.log_id,
                        peer_user_id: if !is_open && !msg.is_mine && msg.user_id > 0 {
                            Some(msg.user_id)
                        } else {
                            None
                        },
                    };
                    self.state.upsert_room(new_room);
                    trigger_rooms_refresh = self.state.should_trigger_new_room_refresh();
                }

                if trigger_rooms_refresh {
                    self.send_cmd(UiCommand::RefreshRooms);
                }

                self.send_cmd(UiCommand::RecordWsUnread {
                    room_id: msg.room_id.clone(),
                    preview: preview.clone(),
                    created_at: msg.created_at,
                    log_id: msg.log_id,
                    increment_unread,
                });

                if !msg.sender_name.is_empty() && msg.sender_name != "Iris" && msg.user_id > 0 {
                    let (cached_name, _, _) = self.state.resolve_profile_for_message(&msg);
                    if cached_name != msg.sender_name
                        && self.state.should_trigger_ws_profile_check(&msg.room_id)
                    {
                        let link_id = self
                            .state
                            .rooms_by_id
                            .get(&msg.room_id)
                            .and_then(|r| r.link_id);
                        self.send_cmd(UiCommand::CheckRoomProfiles {
                            room_id: msg.room_id.clone(),
                            link_id,
                        });
                    }
                }

                if is_active_room {
                    let near_bottom = self.state.at_bottom;
                    let inserted = self.state.append_message(msg.clone(), near_bottom);
                    if inserted {
                        if near_bottom || msg.is_mine {
                            self.state.show_jump_bottom = false;
                            tx.scroll_to_bottom(CHAT_TIMELINE_KEY);
                        } else {
                            self.state.show_jump_bottom = true;
                        }
                        self.queue_visible_message_assets(std::slice::from_ref(&msg));
                    }
                }

                if !window_active && !msg.is_mine && self.state.config.notifications_enabled {
                    let room_title = self
                        .state
                        .rooms_by_id
                        .get(&msg.room_id)
                        .map(|r| r.name.clone())
                        .or_else(|| msg.room_name.clone())
                        .unwrap_or_else(|| "IrisChat".to_string());
                    let (sender_display, av_url, _) = self.state.resolve_profile_for_message(&msg);
                    let icon_path = av_url
                        .as_deref()
                        .and_then(cached_media_path_if_exists)
                        .or_else(|| {
                            self.state
                                .rooms_by_id
                                .get(&msg.room_id)
                                .and_then(|r| self.state.resolve_room_avatar_url(r))
                                .as_deref()
                                .and_then(cached_media_path_if_exists)
                        });
                    let sender_label = if sender_display.is_empty() {
                        room_title.as_str()
                    } else {
                        sender_display.as_str()
                    };
                    send_desktop_notification(
                        &room_title,
                        sender_label,
                        &preview,
                        icon_path.as_deref(),
                    );
                }
            }

            BackendEvent::ThemeUpdated(theme) => {
                if self.state.config.system_theme_sync {
                    self.state.set_theme(*theme);
                }
            }
        }
    }

    fn render_popup_overlay(&self) -> Option<El> {
        let theme = &self.state.ui_theme;
        let hover_bg = theme.surface_container_highest.alpha(0.85);
        let border_col = theme.outline_variant.alpha(0.45);
        let sep_col = theme.outline_variant.alpha(0.40);
        let mod_label = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        };

        let make_item = |key: &'static str,
                         icon: &'static Icon,
                         label: &'static str,
                         shortcut: Option<String>,
                         on_press: fn(&mut IrisChatApp, &mut Tx)| {
            let mut r = row()
                .key(key)
                .role("menuitem")
                .label(label)
                .w_full()
                .items_center()
                .justify_between()
                .gap(14.0)
                .px(10.0)
                .py(7.0)
                .radius(9.0)
                .cursor(Cursor::Pointer)
                .hover_fill(hover_bg)
                .on_press(on_press)
                .child(
                    row()
                        .items_center()
                        .gap(8.0)
                        .child(icon_el(icon, 15.0, theme.on_surface))
                        .child(
                            text(label)
                                .font(theme.style(theme.small_px, 500.0))
                                .color(theme.on_surface),
                        ),
                );
            if let Some(sc) = shortcut {
                r = r.child(
                    text(sc)
                        .font(theme.tiny_style())
                        .color(theme.on_surface_variant),
                );
            }
            r
        };

        match &self.active_popup {
            ActivePopup::None => None,
            ActivePopup::SidebarMenu => {
                let menu = col()
                    .key("sidebar-popover-menu")
                    .role("menu")
                    .w(206.0)
                    .padding(6.0)
                    .radius(14.0)
                    .fill(theme.surface_container_high)
                    .border(1.0, border_col)
                    .gap(2.0)
                    .on_press(|_: &mut IrisChatApp| {})
                    .child(make_item(
                        "sb-menu-refresh",
                        &icons::REFRESH,
                        "채팅방 새로고침",
                        None,
                        |app, _| {
                            app.active_popup = ActivePopup::None;
                            app.send_cmd(UiCommand::RefreshRooms);
                        },
                    ))
                    .child(make_item(
                        "sb-menu-mark-all",
                        &icons::CHECK_CHECK,
                        "모두 읽음 표시",
                        None,
                        |app, tx| app.mark_all_rooms_read(tx),
                    ))
                    .child(el().w_full().h(1.0).mx(6.0).my(4.0).fill(sep_col))
                    .child(make_item(
                        "sb-menu-settings",
                        &icons::SETTINGS,
                        "설정",
                        Some(format!("{mod_label},")),
                        |app, tx| app.open_settings_dialog(false, tx),
                    ))
                    .child(el().w_full().h(1.0).mx(6.0).my(4.0).fill(sep_col))
                    .child(make_item(
                        "sb-menu-quit",
                        &icons::LOG_OUT,
                        "종료",
                        Some(format!("{mod_label}Q")),
                        |_, tx| tx.quit(),
                    ));

                let positioned = if self.state.is_mobile {
                    el().pin(None, Some(50.0), Some(12.0), None).child(menu)
                } else {
                    let lx = (self.state.sidebar_width - 210.0).max(12.0);
                    el().pin(Some(lx), Some(50.0), None, None).child(menu)
                };

                Some(
                    el().key("popup-backdrop-sb")
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .on_press(|app: &mut IrisChatApp| {
                            app.active_popup = ActivePopup::None;
                        })
                        .child(positioned),
                )
            }
            ActivePopup::ChatMenu => {
                let menu = col()
                    .key("chat-popover-menu")
                    .role("menu")
                    .w(216.0)
                    .padding(6.0)
                    .radius(14.0)
                    .fill(theme.surface_container_high)
                    .border(1.0, border_col)
                    .gap(2.0)
                    .on_press(|_: &mut IrisChatApp| {})
                    .child(make_item(
                        "chat-menu-refresh",
                        &icons::REFRESH,
                        "메시지 새로고침",
                        None,
                        |app, _| {
                            app.active_popup = ActivePopup::None;
                            if let Some(rid) = app.state.active_room_id.clone() {
                                let link_id = app
                                    .state
                                    .rooms_by_id
                                    .get(&rid)
                                    .and_then(|r| r.link_id);
                                app.send_cmd(UiCommand::CheckRoomProfiles {
                                    room_id: rid.clone(),
                                    link_id,
                                });
                                app.send_cmd(UiCommand::LoadMessages {
                                    room_id: rid,
                                    before: None,
                                    limit: app.state.config.page_size,
                                });
                            }
                        },
                    ))
                    .child(make_item(
                        "chat-menu-search-room",
                        &icons::SEARCH,
                        "이 방에서 검색",
                        Some(format!("{mod_label}F")),
                        |app, tx| app.open_search_dialog(true, tx),
                    ))
                    .child(make_item(
                        "chat-menu-search-all",
                        &icons::SEARCH,
                        "전체 메시지 검색",
                        Some(format!("{mod_label}K")),
                        |app, tx| app.open_search_dialog(false, tx),
                    ))
                    .child(el().w_full().h(1.0).mx(6.0).my(4.0).fill(sep_col))
                    .child(make_item(
                        "chat-menu-mark-all",
                        &icons::CHECK_CHECK,
                        "모두 읽음 표시",
                        None,
                        |app, tx| app.mark_all_rooms_read(tx),
                    ))
                    .child(make_item(
                        "chat-menu-settings",
                        &icons::SETTINGS,
                        "설정",
                        Some(format!("{mod_label},")),
                        |app, tx| app.open_settings_dialog(false, tx),
                    ))
                    .child(el().w_full().h(1.0).mx(6.0).my(4.0).fill(sep_col))
                    .child(make_item(
                        "chat-menu-quit",
                        &icons::LOG_OUT,
                        "종료",
                        Some(format!("{mod_label}Q")),
                        |_, tx| tx.quit(),
                    ));

                Some(
                    el().key("popup-backdrop-chat")
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .on_press(|app: &mut IrisChatApp| {
                            app.active_popup = ActivePopup::None;
                        })
                        .child(el().pin(None, Some(50.0), Some(12.0), None).child(menu)),
                )
            }
            ActivePopup::RoomContext { room_id, position } => {
                let rid = room_id.clone();
                let menu = col()
                    .key("room-ctx-menu")
                    .role("menu")
                    .w(144.0)
                    .padding(5.0)
                    .radius(12.0)
                    .fill(theme.surface_container_high)
                    .border(1.0, border_col)
                    .on_press(|_: &mut IrisChatApp| {})
                    .child(
                        row()
                            .key("room-ctx-mark-read")
                            .role("menuitem")
                            .label("읽음 표시")
                            .w_full()
                            .items_center()
                            .gap(8.0)
                            .px(10.0)
                            .py(7.0)
                            .radius(9.0)
                            .cursor(Cursor::Pointer)
                            .hover_fill(hover_bg)
                            .on_press(move |app: &mut IrisChatApp| {
                                app.mark_single_room_read(rid.clone());
                            })
                            .child(icon_el(&icons::CHECK, 15.0, theme.on_surface))
                            .child(
                                text("읽음 표시")
                                    .font(theme.style(theme.small_px, 500.0))
                                    .color(theme.on_surface),
                            ),
                    );

                Some(
                    el().key("popup-backdrop-ctx")
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .on_press(|app: &mut IrisChatApp| {
                            app.active_popup = ActivePopup::None;
                        })
                        .child(
                            el().pin(Some(position[0]), Some(position[1]), None, None)
                                .child(menu),
                        ),
                )
            }
        }
    }

    pub fn view(app: &Self, cx: &mut Cx<Self>) -> El {
        cx.zoom(clamp_ui_zoom(app.state.config.ui_zoom));
        let (vp_w, _) = cx.window_size();
        let narrow = vp_w > 0.0 && vp_w <= MOBILE_BREAKPOINT_PX;
        let is_mobile = narrow || !app.state.config.show_sidebar;
        let theme = &app.state.ui_theme;

        let main_content = if is_mobile {
            match app.state.mobile_page {
                MobilePage::Rooms => render_sidebar(app),
                MobilePage::Chat => render_chat_pane(app),
            }
        } else {
            let sidebar_width = app.state.sidebar_width;
            let div_col = theme.outline_variant.alpha(0.42);
            let div_hover = theme.primary.alpha(0.65);

            let mut split = row().w_full().h_full().min_h(0.0);
            if app.state.sidebar_visible {
                split = split
                    .child(
                        el().w(sidebar_width)
                            .h_full()
                            .min_h(0.0)
                            .child(render_sidebar(app)),
                    )
                    .child(
                        el().key("sidebar-resize-divider")
                            .w(5.0)
                            .h_full()
                            .justify_center()
                            .cursor(Cursor::ResizeColumn)
                            .on_drag(|app: &mut IrisChatApp, drag: &mut Drag, tx| {
                                match drag.phase {
                                    Phase::Down => {
                                        app.resizing_sidebar = true;
                                        app.resize_start_width = app.state.sidebar_width;
                                    }
                                    Phase::Move => {
                                        let next_w = (app.resize_start_width + drag.dx).clamp(
                                            MIN_SIDEBAR_WIDTH as f32,
                                            MAX_SIDEBAR_WIDTH as f32,
                                        );
                                        if (app.state.sidebar_width - next_w).abs() >= 0.5 {
                                            app.state.sidebar_width = next_w;
                                            app.state.config.sidebar_width = next_w.round() as i32;
                                            app.sidebar_save_at =
                                                Some(app.state.current_clock + 0.35);
                                            tx.wake_after(Duration::from_millis(360));
                                        }
                                    }
                                    Phase::Up => {
                                        app.resizing_sidebar = false;
                                        if drag.cancelled() {
                                            app.state.sidebar_width = app.resize_start_width;
                                            app.state.config.sidebar_width =
                                                app.resize_start_width.round() as i32;
                                        } else {
                                            app.save_config();
                                        }
                                        app.sidebar_save_at = None;
                                    }
                                }
                            })
                            .child(
                                el().w(1.0)
                                    .h_full()
                                    .fill(if app.resizing_sidebar {
                                        div_hover
                                    } else {
                                        div_col
                                    })
                                    .hover_fill(div_hover),
                            ),
                    );
            }
            split.child(
                el().grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .h_full()
                    .min_h(0.0)
                    .child(render_chat_pane(app)),
            )
        };

        let mut root = el()
            .key("irischat-root")
            .w_full()
            .h_full()
            .fill(theme.surface)
            .on_drop_files(|app: &mut IrisChatApp, paths, tx| {
                app.attach_files(paths, tx);
            })
            .on_paste_content(|app: &mut IrisChatApp, content, tx| {
                app.handle_clipboard_paste(content, tx);
            })
            .child(main_content);

        if let Some(popup) = app.render_popup_overlay() {
            root = root.child(popup);
        }
        if app.search_dialog.open {
            root = root.child(render_search_dialog(app));
        }
        if app.settings_dialog.open {
            root = root.child(render_settings_dialog(app));
        }
        if let Some(msg) = &app.state.toast_message {
            root = root.child(
                row()
                    .pin(Some(0.0), None, Some(0.0), Some(18.0))
                    .justify_center()
                    .child(
                        el().px(16.0)
                            .py(8.0)
                            .radius(999.0)
                            .fill(theme.surface_container_highest)
                            .border(1.0, theme.outline_variant.alpha(0.45))
                            .child(
                                text(msg.clone())
                                    .font(theme.style(theme.small_px, 600.0))
                                    .color(theme.on_surface),
                            ),
                    ),
            );
        }

        root
    }
}

/// Deterministic offline demo scene for headless visual verification (`--scene demo --snap ...`).
pub fn apply_demo_scene(app: &mut IrisChatApp) {
    app.settings_dialog.open = false;
    app.settings_dialog.first_run = false;
    app.state.config.show_sidebar = true;
    app.state.sidebar_visible = true;
    app.state.breakpoint_narrow = false;
    app.state.is_mobile = false;
    app.state.ws_state = WsState::Connected;
    app.state.bot_id = 1;
    app.state.bot_name = "나".to_string();
    app.state.config.iris_url = "http://127.0.0.1:3000".to_string();

    let now = chrono::Local::now().timestamp();
    let rooms = vec![
        RoomSummary {
            id: "1001".into(),
            name: "개발팀 오픈채팅".into(),
            kind: RoomKind::OpenMulti,
            link_id: Some(77),
            avatar_url: None,
            unread_count: 3,
            active_members_count: 14,
            last_message: "Rune 마이그레이션 UI 엄청 깔끔하네요!".into(),
            last_updated_at: now - 45,
            last_log_id: 5004,
            peer_user_id: None,
        },
        RoomSummary {
            id: "1002".into(),
            name: "김민수".into(),
            kind: RoomKind::DirectChat,
            link_id: None,
            avatar_url: None,
            unread_count: 0,
            active_members_count: 2,
            last_message: "점심 뭐 드실래요?".into(),
            last_updated_at: now - 3600,
            last_log_id: 4001,
            peer_user_id: Some(200),
        },
        RoomSummary {
            id: "1003".into(),
            name: "주말 등산 모임".into(),
            kind: RoomKind::MultiChat,
            link_id: None,
            avatar_url: None,
            unread_count: 12,
            active_members_count: 6,
            last_message: "사진 3장".into(),
            last_updated_at: now - 7200,
            last_log_id: 3001,
            peer_user_id: None,
        },
    ];
    app.state.set_rooms(rooms);
    app.state.active_room_id = Some("1001".into());
    app.state.filter = RoomFilter::All;

    let messages = vec![
        ChatMessage {
            row_id: 5001,
            log_id: 5001,
            room_id: "1001".into(),
            room_name: Some("개발팀 오픈채팅".into()),
            user_id: 201,
            sender_name: "박지현".into(),
            msg_type: 1,
            created_at: now - 420,
            is_mine: false,
            is_deleted: false,
            origin: "MSG".into(),
            content: MessageContent::Text(
                "안녕하세요! **IrisChat** Rune 포팅 진행 중이신가요?\n문서 링크도 같이 공유드립니다: https://github.com/anomalyco/rune"
                    .into(),
            ),
            quote: None,
        },
        ChatMessage {
            row_id: 5002,
            log_id: 5002,
            room_id: "1001".into(),
            room_name: Some("개발팀 오픈채팅".into()),
            user_id: 1,
            sender_name: "나".into(),
            msg_type: 1,
            created_at: now - 300,
            is_mine: true,
            is_deleted: false,
            origin: "MSG".into(),
            content: MessageContent::Text(
                "네! GPUI에서 Rune으로 완전히 교체했고, 한국어 IME랑 이모티콘/이미지 뷰어까지 모두 구현했습니다.".into(),
            ),
            quote: Some(QuotedMessage {
                src_log_id: Some("5001".into()),
                src_user_id: Some(201),
                src_message: "안녕하세요! IrisChat Rune 포팅 진행 중이신가요?".into(),
            }),
        },
        ChatMessage {
            row_id: 5003,
            log_id: 5003,
            room_id: "1001".into(),
            room_name: Some("개발팀 오픈채팅".into()),
            user_id: 202,
            sender_name: "이준호".into(),
            msg_type: 71,
            created_at: now - 120,
            is_mine: false,
            is_deleted: false,
            origin: "MSG".into(),
            content: MessageContent::ShareCard(Box::new(ShareCard {
                is_sharp: false,
                header_title: None,
                header_url: None,
                image_url: None,
                image_width: None,
                image_height: None,
                item_header: None,
                title: Some("anomalyco/rune · Native GPU UI Framework".into()),
                description: Some(
                    "Fast, lightweight Rust GUI toolkit with native Wayland/Windows/macOS IME and streaming animations."
                        .into(),
                ),
                items: Vec::new(),
                buttons_horizontal: true,
                buttons: vec![ShareButton {
                    label: "저장소 열기".into(),
                    url: Some("https://github.com/anomalyco/rune".into()),
                }],
                source_name: Some("GitHub".into()),
                source_icon_url: None,
                fallback_text: "anomalyco/rune".into(),
            })),
            quote: None,
        },
        ChatMessage {
            row_id: 5004,
            log_id: 5004,
            room_id: "1001".into(),
            room_name: Some("개발팀 오픈채팅".into()),
            user_id: 202,
            sender_name: "이준호".into(),
            msg_type: 1,
            created_at: now - 45,
            is_mine: false,
            is_deleted: false,
            origin: "MSG".into(),
            content: MessageContent::Text("Rune 마이그레이션 UI 엄청 깔끔하네요! `cargo test`도 다 통과하나요?".into()),
            quote: None,
        },
        ChatMessage {
            row_id: 5005,
            log_id: 5005,
            room_id: "1001".into(),
            room_name: Some("개발팀 오픈채팅".into()),
            user_id: 201,
            sender_name: "박지현".into(),
            msg_type: 2,
            created_at: now - 30,
            is_mine: false,
            is_deleted: false,
            origin: "MSG".into(),
            content: MessageContent::Photo(PhotoItem {
                url: "https://example.invalid/demo.png".into(),
                thumb_url: None,
                width: Some(640),
                height: Some(360),
            }),
            quote: None,
        },
    ];

    app.state.replace_messages(messages, true, Some(5000));
}

pub fn apply_demo_settings_scene(app: &mut IrisChatApp) {
    apply_demo_scene(app);
    app.settings_url_edit.text = "http://127.0.0.1:3000".to_string();
    app.settings_dialog.open = true;
    app.settings_dialog.test_status =
        "연결 성공: Iris (ID: 1) · DB 감시 중 · SQLCipher 활성".to_string();
}

fn is_supported_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
            )
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Mods, Runtime};

    #[test]
    fn composer_keeps_focus_and_accepts_typing_after_submit() {
        let rt_tokio = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("tokio");
        let (cmd_tx, cmd_rx) = async_channel::unbounded::<UiCommand>();
        let (_ev_tx, ev_rx) = async_channel::unbounded::<BackendEvent>();

        let mut app = IrisChatApp::new(
            AppConfig::default(),
            cmd_tx,
            ev_rx,
            rt_tokio.handle().clone(),
        );
        apply_demo_scene(&mut app);

        let mut rt = Runtime::new(app, IrisChatApp::view, (1140.0, 780.0), Env::new(true, 1.0));
        rt.frame(0.0);

        // Focus composer and type first message
        rt.update(|_, tx| tx.focus("composer-input", false));
        rt.frame(0.016);
        assert!(rt.state.composer_edit.focused, "composer should be focused");

        rt.key(KeyEvent {
            key: Key::Text("안녕".into()),
            mods: Mods::default(),
        });
        rt.frame(0.032);
        assert_eq!(rt.state.composer_edit.text, "안녕");

        // Press Enter to submit
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.048);

        assert!(
            matches!(cmd_rx.try_recv(), Ok(UiCommand::SendText { text, .. }) if text == "안녕"),
            "first message should be dispatched"
        );
        assert_eq!(rt.state.composer_edit.text, "");
        assert!(
            rt.state.composer_edit.focused,
            "composer must stay focused with cursor visible after sending"
        );

        // Immediately type follow-up message without re-clicking
        rt.key(KeyEvent {
            key: Key::Text("계속 입력".into()),
            mods: Mods::default(),
        });
        rt.frame(0.064);
        assert_eq!(rt.state.composer_edit.text, "계속 입력");
    }

    #[test]
    fn bubble_wraps_long_list_items_and_supports_multiline_selection() {
        let rt_tokio = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("tokio");
        let (cmd_tx, _cmd_rx) = async_channel::unbounded::<UiCommand>();
        let (_ev_tx, ev_rx) = async_channel::unbounded::<BackendEvent>();

        let mut app = IrisChatApp::new(
            AppConfig::default(),
            cmd_tx,
            ev_rx,
            rt_tokio.handle().clone(),
        );
        apply_demo_scene(&mut app);
        app.state.is_mobile = true;
        app.state.mobile_page = MobilePage::Chat;

        let now = chrono::Local::now().timestamp();
        let multi_line_body = "\
안녕하세요~\n\
오랜만에 문의드립니다..\n\
1. 첫 번째 질문 항목입니다.\n\
2. 누군가 악의적인 신고인지 아니면 정말 시스템 자체 탐지인지 구분할 수 있는 방법이 있는지 궁금합니다.\n\
3. https://example.com/very/long/unbroken/path/segment/abcdefghijklmnopqrstuvwxyz0123456789\n\
도움 주시면 감사하겠습니다.";

        app.state.replace_messages(
            vec![ChatMessage {
                row_id: 6001,
                log_id: 6001,
                room_id: "1001".into(),
                room_name: Some("개발팀 오픈채팅".into()),
                user_id: 201,
                sender_name: "박지현".into(),
                msg_type: 1,
                created_at: now,
                is_mine: false,
                is_deleted: false,
                origin: "MSG".into(),
                content: MessageContent::Text(multi_line_body.into()),
                quote: None,
            }],
            false,
            None,
        );

        let mut rt = Runtime::new(app, IrisChatApp::view, (460.0, 780.0), Env::new(true, 1.0));
        rt.frame(0.0);

        let elements = rt.elements();
        let bubble = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("bubble-6001"))
            .expect("bubble-6001 must exist");
        let bubble_right = bubble.rect[0] + bubble.rect[2];

        // 1. Verify NO block or list item overflows past the bubble's right edge
        for key in [
            "msg-txt-6001-b0",
            "msg-txt-6001-b1",
            "msg-txt-6001-b2-t",
            "msg-txt-6001-b3-t",
            "msg-txt-6001-b4-t",
            "msg-txt-6001-b5",
        ] {
            let item = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("expected element {key}"));
            let item_right = item.rect[0] + item.rect[2];
            assert!(
                item_right <= bubble_right + 0.5,
                "element {key} overflowed bubble right edge: item_right={item_right} > bubble_right={bubble_right} (rect={:?}, bubble={:?})",
                item.rect,
                bubble.rect
            );
        }

        // 2. Verify long numbered item and unbroken URL actually wrapped onto multiple lines
        let fourth = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("msg-txt-6001-b3-t"))
            .unwrap();
        let fifth = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("msg-txt-6001-b4-t"))
            .unwrap();
        assert!(
            fourth.rect[3] > 36.0,
            "long numbered item should wrap across multiple lines, rect={:?}",
            fourth.rect
        );
        assert!(
            fifth.rect[3] > 36.0,
            "long unbroken URL should wrap across multiple lines, rect={:?}",
            fifth.rect
        );

        // 3. Verify dragging from first paragraph down into numbered list item selects across lines
        let first = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("msg-txt-6001-b0"))
            .unwrap();

        rt.pointer_down(first.rect[0] + 4.0, first.rect[1] + 6.0);
        rt.frame(0.016);
        rt.pointer_move(
            fourth.rect[0] + fourth.rect[2] * 0.6,
            fourth.rect[1] + fourth.rect[3] - 4.0,
        );
        rt.frame(0.032);
        rt.pointer_up(
            fourth.rect[0] + fourth.rect[2] * 0.6,
            fourth.rect[1] + fourth.rect[3] - 4.0,
        );
        rt.frame(0.048);

        let selected = rt
            .selected_text()
            .expect("dragging inside bubble must select text");
        assert!(
            selected.contains("안녕하세요") && selected.contains("오랜만에") && selected.contains("1. "),
            "expected multi-line selection spanning paragraphs and numbered list, got: {selected:?}"
        );
    }

    #[test]
    fn command_zoom_shortcuts_scale_and_reset_ui_zoom() {
        let rt_tokio = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("tokio");
        let (cmd_tx, _cmd_rx) = async_channel::unbounded::<UiCommand>();
        let (_ev_tx, ev_rx) = async_channel::unbounded::<BackendEvent>();

        let mut app = IrisChatApp::new(
            AppConfig::default(),
            cmd_tx,
            ev_rx,
            rt_tokio.handle().clone(),
        );
        apply_demo_scene(&mut app);

        let mut rt = Runtime::new(app, IrisChatApp::view, (1140.0, 780.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!((rt.zoom() - 1.0).abs() < 0.001);

        let cmd = Mods {
            cmd: true,
            ..Mods::default()
        };
        let send_shortcut = |rt: &mut Runtime<IrisChatApp>, key: Key, t: f64| {
            let ev = KeyEvent { key, mods: cmd };
            rt.update(move |app, tx| {
                assert!(IrisChatApp::on_key_capture(app, &ev, tx));
            });
            rt.frame(t);
        };

        // Zoom in with Ctrl/Cmd+= and Ctrl/Cmd++
        send_shortcut(&mut rt, Key::Command('='), 0.016);
        assert!((rt.zoom() - 1.1).abs() < 0.001);

        send_shortcut(&mut rt, Key::Command('+'), 0.032);
        assert!((rt.zoom() - 1.2).abs() < 0.001);

        // Zoom out with Ctrl/Cmd+-
        send_shortcut(&mut rt, Key::Command('-'), 0.048);
        assert!((rt.zoom() - 1.1).abs() < 0.001);

        // Reset with Ctrl/Cmd+0
        send_shortcut(&mut rt, Key::Command('0'), 0.064);
        assert!((rt.zoom() - 1.0).abs() < 0.001);
    }
}
