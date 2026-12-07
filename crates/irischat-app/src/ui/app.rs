use crate::allocator::trim_allocator_memory;
use crate::assets::{icon_svg, icons};
use crate::images::{
    decoded_to_render_image, normalize_clipboard_image, render_image_from_bytes,
};
use crate::state::{
    AppState, MOBILE_BREAKPOINT_PX, MobilePage, PendingAttachment, QueuedMedia, ReplyTarget,
    STARTUP_AVATAR_PREFETCH_LIMIT,
};
use crate::ui::chat_view::{ChatViewCallbacks, render_chat_pane, render_timeline_item};
use crate::ui::full_message_dialog::open_full_message_window;
use crate::ui::lightbox::open_lightbox;
use crate::ui::message_row::MessageRowCallbacks;
use crate::ui::search_dialog::{
    SearchDialogCallbacks, SearchDialogState, render_search_dialog,
};
use crate::ui::settings_dialog::{
    SettingsDialogCallbacks, SettingsDialogState, render_settings_dialog,
};
use crate::ui::sidebar::{SidebarCallbacks, render_sidebar};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardEntry, ClipboardItem, Context, CursorStyle, Entity,
    FocusHandle, Focusable, FollowMode, Font, InteractiveElement, IntoElement, KeyBinding,
    KeyDownEvent, ListAlignment, ListOffset, ListState, MouseButton, MouseMoveEvent, MouseUpEvent,
    ParentElement, PathPromptOptions, Pixels, Point, Render, ScrollHandle,
    StatefulInteractiveElement, Styled, Subscription, Window, WindowAppearance,
    component::input::{InputEvent, InputState, TextareaState},
    div, prelude::FluentBuilder as _, px,
};
use irischat_core::backend::{BackendEvent, UiCommand};
use irischat_core::config::{
    AppConfig, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH, normalize_base_url,
};
use irischat_core::iris::{
    ChatMessage, MessageContent, OPEN_CHAT_BIT, RoomFilter, RoomKind, RoomSummary, UserProfile,
    WsState, first_line_preview,
};
use irischat_core::media::{MediaKind, cached_media_path_if_exists};
use irischat_core::notifications::send_desktop_notification;
use irischat_core::theme::AppTheme;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

gpui_kit::actions!(
    irischat,
    [
        ToggleSidebarOrBack,
        OpenGlobalSearch,
        OpenRoomSearch,
        OpenSettings,
        DismissOverlay,
        QuitApp,
    ]
);

pub fn register_keybindings(cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("f9", ToggleSidebarOrBack, None),
        KeyBinding::new("cmd-\\", ToggleSidebarOrBack, None),
        KeyBinding::new("cmd-k", OpenGlobalSearch, None),
        KeyBinding::new("cmd-f", OpenRoomSearch, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-q", QuitApp, None),
        KeyBinding::new("escape", DismissOverlay, None),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("f9", ToggleSidebarOrBack, None),
        KeyBinding::new("ctrl-\\", ToggleSidebarOrBack, None),
        KeyBinding::new("ctrl-k", OpenGlobalSearch, None),
        KeyBinding::new("ctrl-f", OpenRoomSearch, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-q", QuitApp, None),
        KeyBinding::new("escape", DismissOverlay, None),
    ]);
}

#[derive(Debug, Clone)]
enum ActivePopup {
    None,
    SidebarMenu,
    ChatMenu,
    RoomContext {
        room_id: String,
        position: Point<Pixels>,
    },
}

pub struct IrisChatApp {
    state: AppState,
    cmd_tx: async_channel::Sender<UiCommand>,
    focus_handle: FocusHandle,

    room_search_input: Entity<InputState>,
    room_scroll_handle: ScrollHandle,
    timeline_list: ListState,
    composer_state: Entity<TextareaState>,

    search_input: Entity<InputState>,
    search_dialog: SearchDialogState,

    settings_url_input: Entity<InputState>,
    settings_dialog: SettingsDialogState,

    active_popup: ActivePopup,

    resizing_sidebar: bool,
    resize_start_x: Pixels,
    resize_start_width: f32,
    sidebar_save_generation: u64,

    _subscriptions: Vec<Subscription>,
}

impl IrisChatApp {
    pub fn new(
        initial_config: AppConfig,
        cmd_tx: async_channel::Sender<UiCommand>,
        event_rx: async_channel::Receiver<BackendEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prefer_dark = is_appearance_dark(window.appearance());
        let app_theme = if initial_config.system_theme_sync {
            AppTheme::load_from_system(prefer_dark)
        } else {
            AppTheme::default_for_mode(true)
        };

        let mut state = AppState::new(initial_config.clone(), app_theme);
        state.ui_theme.sync_gpui_component_theme(cx);
        let vp_w = f32::from(window.viewport_size().width);
        state.breakpoint_narrow = vp_w > 0.0 && vp_w <= MOBILE_BREAKPOINT_PX;
        state.is_mobile = state.breakpoint_narrow || !state.config.show_sidebar;

        let focus_handle = cx.focus_handle();

        // Sidebar room filter input
        let room_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("채팅방 이름 검색..."));

        // Chat composer textarea (multiline, IME-safe, Enter = send, Shift+Enter = newline)
        let composer_state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 5)
                .submit_on_enter(true)
                .placeholder("메시지 입력...")
        });

        // Search dialog input
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("검색어를 입력하고 Enter를 누르세요...")
        });

        // Settings Iris URL input
        let initial_url = initial_config.iris_url.clone();
        let settings_url_input = cx.new(|cx| {
            let mut input =
                InputState::new(window, cx).placeholder("http://127.0.0.1:3000");
            if !initial_url.is_empty() {
                input.set_value(initial_url, window, cx);
            }
            input
        });

        // Virtualized chat timeline ListState
        let timeline_list = ListState::new(0, ListAlignment::Bottom, px(400.));
        timeline_list.set_follow_mode(FollowMode::Tail);
        {
            let weak = cx.weak_entity();
            timeline_list.set_scroll_handler(move |_, window, cx| {
                let weak = weak.clone();
                window.defer(cx, move |window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.on_timeline_scrolled(window, cx);
                    });
                });
            });
        }

        let mut subscriptions = Vec::new();

        // Subscribe to room search input changes
        subscriptions.push(cx.subscribe_in(
            &room_search_input,
            window,
            |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.state.room_search_query = input.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));

        // Subscribe to composer PressEnter (Enter sends; Shift+Enter inserts newline)
        subscriptions.push(cx.subscribe_in(
            &composer_state,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift, .. } = event
                    && !*shift
                {
                    this.send_current_message(window, cx);
                }
            },
        ));

        // Subscribe to search dialog Enter
        subscriptions.push(cx.subscribe_in(
            &search_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.execute_search(window, cx);
                }
            },
        ));

        // Subscribe to settings URL Enter
        subscriptions.push(cx.subscribe_in(
            &settings_url_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.apply_settings_url(window, cx);
                }
            },
        ));

        // Observe window bounds for responsive desktop <-> mobile breakpoint
        subscriptions.push(cx.observe_window_bounds(window, |this, window, cx| {
            this.update_responsive_layout(window, cx);
        }));

        // Observe window activation: check WS health & auto-mark active room read
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                return;
            }
            this.send_cmd(UiCommand::CheckWsHealth);
            if this.state.is_chat_pane_visible()
                && let Some(rid) = this.state.active_room_id.clone()
            {
                let last_log_id = this
                    .state
                    .rooms_by_id
                    .get_mut(&rid)
                    .map(|r| {
                        r.unread_count = 0;
                        r.last_log_id
                    })
                    .unwrap_or(0);
                if last_log_id > 0 {
                    this.send_cmd(UiCommand::MarkRoomRead {
                        room_id: rid,
                        last_log_id,
                    });
                }
                cx.notify();
            }
        }));

        // Observe OS dark/light appearance changes
        subscriptions.push(cx.observe_window_appearance(window, |this, window, cx| {
            if !this.state.config.system_theme_sync || this.state.app_theme.from_external_palette {
                return;
            }
            let dark = is_appearance_dark(window.appearance());
            let next = AppTheme::load_from_system(dark);
            this.state.set_theme(next);
            this.state.ui_theme.sync_gpui_component_theme(cx);
            cx.notify();
        }));

        // Spawn async BackendEvent pump on GPUI foreground executor
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = event_rx.recv().await {
                let res = this.update_in(cx, |app, window, cx| {
                    app.handle_backend_event(event, window, cx);
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();

        // First-run onboarding: automatically open Settings dialog focused on Iris URL
        let mut settings_dialog = SettingsDialogState::new();
        if !initial_config.has_iris_url() {
            settings_dialog.open = true;
            settings_dialog.first_run = true;
            settings_dialog.test_status =
                "최초 실행입니다. Iris 서버 URL을 입력한 뒤 적용(Enter)을 눌러 연결해 주세요."
                    .to_string();
            let url_input_clone = settings_url_input.clone();
            window.defer(cx, move |window, cx| {
                url_input_clone.update(cx, |input, cx| input.focus(window, cx));
            });
        }

        Self {
            state,
            cmd_tx,
            focus_handle,
            room_search_input,
            room_scroll_handle: ScrollHandle::new(),
            timeline_list,
            composer_state,
            search_input,
            search_dialog: SearchDialogState::new(),
            settings_url_input,
            settings_dialog,
            active_popup: ActivePopup::None,
            resizing_sidebar: false,
            resize_start_x: px(0.),
            resize_start_width: 310.0,
            sidebar_save_generation: 0,
            _subscriptions: subscriptions,
        }
    }

    fn send_cmd(&self, cmd: UiCommand) {
        let _ = self.cmd_tx.send_blocking(cmd);
    }

    fn show_toast(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        let toast_id = self.state.set_toast(msg);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(3200))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.state.toast_id == toast_id {
                    app.state.toast_message = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn update_responsive_layout(&mut self, window: &Window, cx: &mut Context<Self>) {
        let vp_w = f32::from(window.viewport_size().width);
        if vp_w <= 0.0 {
            return;
        }
        let narrow = vp_w <= MOBILE_BREAKPOINT_PX;
        let next_mobile = narrow || !self.state.config.show_sidebar;
        let changed = self.state.breakpoint_narrow != narrow || self.state.is_mobile != next_mobile;
        self.state.breakpoint_narrow = narrow;
        self.state.is_mobile = next_mobile;
        if changed {
            cx.notify();
        }
    }

    fn toggle_sidebar_or_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active_popup = ActivePopup::None;
        if self.state.is_mobile {
            if self.state.mobile_page == MobilePage::Chat {
                self.state.mobile_page = MobilePage::Rooms;
                cx.notify();
            }
        } else {
            self.state.sidebar_visible = !self.state.sidebar_visible;
            let _ = window;
            cx.notify();
        }
    }

    fn open_room(
        &mut self,
        room_id: String,
        around_log_id: Option<i64>,
        navigate_mobile: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_popup = ActivePopup::None;
        let switching = self.state.active_room_id.as_deref() != Some(room_id.as_str());
        if !switching && around_log_id.is_none() {
            if self.state.is_mobile && navigate_mobile {
                self.state.mobile_page = MobilePage::Chat;
                self.mark_active_room_read_if_visible();
                cx.notify();
            }
            return;
        }

        let room_gen = self.state.on_room_switched(&room_id, window);
        self.timeline_list.reset(0);
        self.timeline_list.set_follow_mode(FollowMode::Tail);
        trim_allocator_memory();

        if self.state.is_mobile && navigate_mobile {
            self.state.mobile_page = MobilePage::Chat;
        }

        if let Some(target_id) = around_log_id {
            self.state.pending_highlight = Some((room_id.clone(), target_id));
        } else {
            self.state.pending_highlight = None;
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

        // Persist last opened room & mark read only when chat pane is actually visible
        let can_mark_read = !self.state.is_mobile || navigate_mobile;
        if can_mark_read {
            if self.state.config.last_room_id.as_deref() != Some(room_id.as_str()) {
                self.state.config.last_room_id = Some(room_id.clone());
                let _ = self.state.config.save();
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

        cx.notify();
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

    fn mark_all_rooms_read(&mut self, cx: &mut Context<Self>) {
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
        self.show_toast("모든 채팅방을 읽음으로 표시했습니다", cx);
    }

    fn mark_single_room_read(&mut self, room_id: String, cx: &mut Context<Self>) {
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
        cx.notify();
    }

    fn load_older_messages(&mut self, cx: &mut Context<Self>) {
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
        cx.notify();
    }

    fn is_timeline_near_bottom(&self) -> bool {
        if self.timeline_list.is_following_tail()
            || self.timeline_list.is_scrolled_to_end().unwrap_or(false)
        {
            return true;
        }
        let max_y = f32::from(self.timeline_list.max_offset_for_scrollbar().y).max(0.0);
        if max_y <= 1.0 {
            return true;
        }
        let scroll_top = (-f32::from(self.timeline_list.scroll_px_offset_for_scrollbar().y)).max(0.0);
        (max_y - scroll_top).max(0.0) < 110.0
    }

    fn on_timeline_scrolled(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let max_y = f32::from(self.timeline_list.max_offset_for_scrollbar().y).max(0.0);
        let scroll_top = (-f32::from(self.timeline_list.scroll_px_offset_for_scrollbar().y)).max(0.0);
        let dist_from_bottom = (max_y - scroll_top).max(0.0);

        if dist_from_bottom < 110.0 && self.state.show_jump_bottom {
            self.state.show_jump_bottom = false;
            cx.notify();
        }

        if max_y > 20.0
            && scroll_top < 160.0
            && self.state.has_more
            && !self.state.loading_older
        {
            self.load_older_messages(cx);
        }
    }

    fn jump_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.state.show_jump_bottom = false;
        self.timeline_list.set_follow_mode(FollowMode::Tail);
        self.timeline_list.scroll_to_end();
        cx.notify();
    }

    fn trigger_highlight_and_shake(&mut self, log_id: i64, cx: &mut Context<Self>) {
        self.state.highlight_msg_id = Some(log_id);
        self.state.shake_msg_id = Some(log_id);
        let started = Instant::now();
        self.state.shake_started_at = Some(started);
        cx.notify();

        // 420ms horizontal shake animation ticks (~60fps) + 1400ms highlight decay
        cx.spawn(async move |this, cx| {
            while started.elapsed() < Duration::from_millis(420) {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if this
                    .update(cx, |app, cx| {
                        if app.state.shake_msg_id == Some(log_id) {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |app, cx| {
                if app.state.shake_msg_id == Some(log_id) {
                    app.state.shake_msg_id = None;
                    app.state.shake_started_at = None;
                    cx.notify();
                }
            });

            cx.background_executor()
                .timer(Duration::from_millis(980))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.state.highlight_msg_id == Some(log_id) {
                    app.state.highlight_msg_id = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn current_shake_offset_px(&self) -> f32 {
        let Some(started) = self.state.shake_started_at else {
            return 0.0;
        };
        let t = (started.elapsed().as_secs_f32() / 0.42).clamp(0.0, 1.0);
        // Exact keyframes matching `main`: 0% 0, 18% -6, 36% +5, 54% -4, 72% +3, 88% -1, 100% 0
        const KEYS: &[(f32, f32)] = &[
            (0.00, 0.0),
            (0.18, -6.0),
            (0.36, 5.0),
            (0.54, -4.0),
            (0.72, 3.0),
            (0.88, -1.0),
            (1.00, 0.0),
        ];
        for pair in KEYS.windows(2) {
            let (t0, v0) = pair[0];
            let (t1, v1) = pair[1];
            if t >= t0 && t <= t1 {
                let frac = (t - t0) / (t1 - t0).max(0.0001);
                return v0 + (v1 - v0) * frac;
            }
        }
        0.0
    }

    fn jump_to_message_in_room(
        &mut self,
        room_id: String,
        target_log_id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.active_room_id.as_deref() == Some(room_id.as_str())
            && let Some(idx) = self.state.timeline_index_for_log_id(target_log_id)
        {
            if self.state.is_mobile {
                self.state.mobile_page = MobilePage::Chat;
            }
            self.timeline_list.pause_following_tail();
            self.timeline_list.scroll_to(ListOffset {
                item_ix: idx.saturating_sub(2),
                offset_in_item: px(0.),
            });
            self.trigger_highlight_and_shake(target_log_id, cx);
            return;
        }

        // Load surrounding context from Iris (exact parity with main's LoadMessagesAround(40))
        self.open_room(room_id, Some(target_log_id), true, window, cx);
    }

    fn open_photo_lightbox(&mut self, url: String, cx: &mut Context<Self>) {
        if let Some(path) = cached_media_path_if_exists(&url) {
            let title = self
                .state
                .active_room()
                .map(|r| r.name.clone())
                .unwrap_or_else(|| "이미지 보기".to_string());
            open_lightbox(path, None, title, self.state.ui_theme.clone(), cx);
            return;
        }
        self.state.pending_lightbox_url = Some(url.clone());
        let room_gen = Some(self.state.room_generation);
        self.send_cmd(UiCommand::FetchMedia {
            url,
            kind: MediaKind::FullLightbox,
            generation: room_gen,
        });
        self.show_toast("원본 이미지를 불러오는 중...", cx);
    }

    fn open_search_dialog(&mut self, scope_current_room: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.active_popup = ActivePopup::None;
        let active_rid = self.state.active_room_id.clone();
        self.search_dialog.active_room_id = active_rid.clone();
        self.search_dialog.scope_current_room = scope_current_room && active_rid.is_some();
        self.search_dialog.open = true;
        self.search_input
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn execute_search(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).value().trim().to_string();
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
        cx.notify();
    }

    fn open_settings_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active_popup = ActivePopup::None;
        let current_url = self.state.config.iris_url.clone();
        self.settings_url_input.update(cx, |input, cx| {
            input.set_value(current_url, window, cx);
            input.focus(window, cx);
        });
        self.settings_dialog.open = true;
        self.settings_dialog.first_run = !self.state.config.has_iris_url();
        if self.settings_dialog.first_run {
            self.settings_dialog.test_status =
                "최초 실행입니다. Iris 서버 URL을 입력한 뒤 적용(Enter)을 눌러 연결해 주세요."
                    .to_string();
        } else {
            self.settings_dialog.test_status.clear();
        }
        cx.notify();
    }

    fn apply_settings_url(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.settings_url_input.read(cx).value().to_string();
        let normalized = normalize_base_url(&raw);
        let url_changed = self.state.config.iris_url != normalized;
        self.state.config.iris_url = normalized.clone();
        let _ = self.state.config.save();

        if normalized.is_empty() {
            self.settings_dialog.test_status =
                "먼저 Iris 서버 URL을 입력해 주세요 (예: http://127.0.0.1:3000)".to_string();
            cx.notify();
            return;
        }

        if url_changed || self.settings_dialog.first_run {
            self.settings_dialog.first_run = false;
            self.state.ws_state = WsState::Connecting;
            self.send_cmd(UiCommand::ConnectAndLoad {
                iris_url: normalized.clone(),
            });
            self.settings_dialog.test_status = format!("{normalized} 연결 적용됨");
            self.show_toast(format!("Iris 서버 연결 중: {normalized}"), cx);
        } else {
            self.settings_dialog.test_status = "설정이 저장되었습니다.".to_string();
        }
        cx.notify();
    }

    fn test_settings_connection(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.settings_url_input.read(cx).value().to_string();
        let url = normalize_base_url(&raw);
        if url.is_empty() {
            self.settings_dialog.test_status =
                "먼저 Iris 서버 URL을 입력해 주세요 (예: http://127.0.0.1:3000)".to_string();
            cx.notify();
            return;
        }
        self.settings_dialog.test_status = format!("{url} 연결 확인 중...");
        self.send_cmd(UiCommand::TestConnection { iris_url: url });
        cx.notify();
    }

    fn pick_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("이미지 첨부".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let mut loaded = Vec::new();
                for path in paths {
                    if let Ok(bytes) = std::fs::read(&path) {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("image.png")
                            .to_string();
                        let thumb = render_image_from_bytes(&bytes, MediaKind::Thumbnail);
                        loaded.push((name, bytes, thumb));
                    }
                }
                if !loaded.is_empty() {
                    let _ = this.update(cx, |app, cx| {
                        for (name, bytes, thumb) in loaded {
                            let id = app.state.next_attachment_id;
                            app.state.next_attachment_id += 1;
                            app.state.pending_attachments.push(PendingAttachment {
                                id,
                                name,
                                bytes,
                                thumb,
                            });
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn handle_composer_paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let mut attached_any = false;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(img) => {
                    if let Some((png_bytes, thumb)) = normalize_clipboard_image(&img.bytes) {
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
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    for path in &paths.0 {
                        if is_supported_image_ext(path)
                            && let Ok(bytes) = std::fs::read(path)
                        {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("image.png")
                                .to_string();
                            let thumb = render_image_from_bytes(&bytes, MediaKind::Thumbnail);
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
                ClipboardEntry::String(_) => {}
            }
        }
        if attached_any {
            cx.notify();
        }
        attached_any
    }

    fn send_current_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.sending {
            return;
        }
        let Some(room_id) = self.state.active_room_id.clone() else {
            return;
        };

        let raw_text = self.composer_state.read(cx).value().to_string();
        let text = raw_text.trim().to_string();
        let has_images = !self.state.pending_attachments.is_empty();
        if text.is_empty() && !has_images {
            return;
        }

        let thread_id = self.state.reply_target.take().map(|r| r.thread_id);
        self.composer_state
            .update(cx, |input, cx| input.clean(window, cx));
        self.state.sending = true;

        if has_images {
            let mut images = Vec::with_capacity(self.state.pending_attachments.len());
            for att in self.state.pending_attachments.drain(..) {
                if let Some(img) = att.thumb {
                    let _ = window.drop_image(img);
                }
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
        cx.notify();
    }

    fn queue_visible_message_assets(&mut self, messages: &[ChatMessage]) {
        let room_gen = Some(self.state.room_generation);
        let mut media_to_fetch: Vec<QueuedMedia> = Vec::new();
        let mut quotes_to_fetch: Vec<i64> = Vec::new();
        let mut profiles_to_fetch: Vec<i64> = Vec::new();

        for msg in messages {
            // Queue sender avatar / missing profile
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

            // Queue quoted reply origin + thumb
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

            // Queue inline photos, thumbnails, share card media, emoticons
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

        // Exact parity with `main`: ONLY fetch avatars for users who actually appear in
        // visible messages + own bot_id + room peer_user_id (never all 500 open-chat members!)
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

    fn handle_backend_event(
        &mut self,
        event: BackendEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                            self.open_room(rid, None, false, window, cx);
                        }
                    }
                }
                cx.notify();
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

                // Exact parity with `main`: skip clobbering timeline if live messages already arrived
                let cached_newest = page.items.last().map(|m| m.log_id).unwrap_or(0);
                let live_newest = self.state.messages.last().map(|m| m.log_id).unwrap_or(0);
                if self.state.messages.is_empty() || cached_newest > live_newest {
                    self.state
                        .replace_messages(page.items.clone(), page.has_more, page.next_cursor);
                    self.timeline_list.reset(self.state.timeline_items.len());
                    self.timeline_list.set_follow_mode(FollowMode::Tail);
                    self.timeline_list.scroll_to_end();
                }

                self.apply_member_profiles_update(&room_id, is_open, profiles);
                self.queue_visible_message_assets(&page.items);
                cx.notify();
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
                    cx.notify();
                }
                Err(err) => {
                    self.show_toast(format!("Iris 연결 오류: {err}"), cx);
                }
            },

            BackendEvent::ConnectionTested(res) => {
                match res {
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
                }
                cx.notify();
            }

            BackendEvent::RoomsLoaded {
                rooms,
                own_profiles,
            } => {
                self.state.own_open_profiles = own_profiles;
                self.state.set_rooms(rooms);

                let mut media_to_fetch: Vec<QueuedMedia> = Vec::new();
                let mut peers_to_fetch: Vec<i64> = Vec::new();

                for (idx, rid) in self
                    .state
                    .room_order
                    .clone()
                    .iter()
                    .take(STARTUP_AVATAR_PREFETCH_LIMIT)
                    .enumerate()
                {
                    let _ = idx;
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
                        self.open_room(rid, None, false, window, cx);
                    }
                } else {
                    // If emoticon CDN was just discovered from room avatars, queue any
                    // previously unresolved emoticons in the active room right away.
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
                cx.notify();
            }

            BackendEvent::RoomsError(err) => {
                self.show_toast(format!("채팅방 로드 실패: {err}"), cx);
            }

            BackendEvent::MessagesLoaded {
                room_id,
                page,
                is_prepend,
                highlight_log_id,
            } => {
                // Handle search-jump target room switch
                if let Some((hl_room, _)) = self.state.pending_highlight.clone()
                    && hl_room == room_id
                    && self.state.active_room_id.as_deref() != Some(room_id.as_str())
                {
                    let room_gen = self.state.on_room_switched(&room_id, window);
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
                    let anchor_idx =
                        self.state
                            .prepend_messages(page.items, page.has_more, page.next_cursor);
                    self.timeline_list.reset(self.state.timeline_items.len());
                    self.timeline_list.pause_following_tail();
                    self.timeline_list.scroll_to(ListOffset {
                        item_ix: anchor_idx,
                        offset_in_item: px(0.),
                    });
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
                        self.timeline_list.reset(self.state.timeline_items.len());
                        if let Some(hl_id) = target_hl
                            && let Some(idx) = self.state.timeline_index_for_log_id(hl_id)
                        {
                            self.timeline_list.pause_following_tail();
                            self.timeline_list.scroll_to(ListOffset {
                                item_ix: idx.saturating_sub(2),
                                offset_in_item: px(0.),
                            });
                            self.trigger_highlight_and_shake(hl_id, cx);
                        } else {
                            self.timeline_list.set_follow_mode(FollowMode::Tail);
                            self.timeline_list.scroll_to_end();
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
                cx.notify();
            }

            BackendEvent::MessagesError { room_id, error } => {
                if self.state.active_room_id.as_deref() == Some(room_id.as_str()) {
                    self.state.loading_older = false;
                    self.state.rebuild_timeline_items();
                }
                self.show_toast(format!("메시지 로드 실패: {error}"), cx);
            }

            BackendEvent::MembersLoaded {
                room_id,
                is_open_chat,
                members,
            } => {
                self.apply_member_profiles_update(&room_id, is_open_chat, members);
                cx.notify();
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
                cx.notify();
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
                cx.notify();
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
                cx.notify();
            }

            BackendEvent::MediaReady {
                url,
                path,
                kind,
                generation,
                image,
            } => {
                self.state.requested_media.remove(&(url.clone(), kind));

                // Drop stale room-scoped media from a room we already switched away from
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
                        let fallback = {
                            let w = image.width.max(1) as u32;
                            let h = image.height.max(1) as u32;
                            decoded_to_render_image(image).map(|img| (img, w, h))
                        };
                        open_lightbox(path, fallback, title, self.state.ui_theme.clone(), cx);
                    }
                    return;
                }

                let byte_len = image.byte_len();
                let Some(render_img) = decoded_to_render_image(image) else {
                    return;
                };

                match kind {
                    MediaKind::Avatar => {
                        let evicted = self.state.avatar_images.insert_and_drop(
                            url,
                            render_img,
                            byte_len,
                            window,
                        );
                        for ev_url in evicted {
                            self.state.requested_media.remove(&(ev_url, MediaKind::Avatar));
                        }
                    }
                    MediaKind::Thumbnail | MediaKind::Emoticon | MediaKind::InlinePhoto => {
                        let evicted = self.state.media_images.insert_and_drop(
                            url,
                            render_img,
                            byte_len,
                            window,
                        );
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
                cx.notify();
            }

            BackendEvent::MediaFailed { url, kind } => {
                self.state.requested_media.remove(&(url.clone(), kind));
                if kind == MediaKind::FullLightbox
                    && self.state.pending_lightbox_url.as_deref() == Some(url.as_str())
                {
                    self.state.pending_lightbox_url = None;
                    self.show_toast("이미지를 불러오지 못했습니다", cx);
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
                cx.notify();
            }

            BackendEvent::SendFinished { result } => {
                self.state.sending = false;
                if let Err(err) = result {
                    self.show_toast(format!("전송 실패: {err}"), cx);
                }
                cx.notify();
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
                cx.notify();
            }

            BackendEvent::NewWsMessage(msg) => {
                let msg = *msg;
                let is_active_room =
                    self.state.active_room_id.as_deref() == Some(msg.room_id.as_str());
                let window_active = window.is_window_active();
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
                    // Optimistically discover new room & trigger throttled RefreshRooms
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

                // Detect live nickname change & trigger 10s-throttled CheckRoomProfiles
                if !msg.sender_name.is_empty()
                    && msg.sender_name != "Iris"
                    && msg.user_id > 0
                {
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
                    let near_bottom = self.is_timeline_near_bottom();
                    let inserted = self.state.append_message(msg.clone(), near_bottom);
                    if inserted {
                        self.timeline_list.reset(self.state.timeline_items.len());
                        if near_bottom || msg.is_mine {
                            self.state.show_jump_bottom = false;
                            self.timeline_list.set_follow_mode(FollowMode::Tail);
                            self.timeline_list.scroll_to_end();
                        } else {
                            self.state.show_jump_bottom = true;
                        }
                        self.queue_visible_message_assets(std::slice::from_ref(&msg));
                    }
                }

                // Desktop notification when window unfocused & not our own message
                if !window_active
                    && !msg.is_mine
                    && self.state.config.notifications_enabled
                {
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

                cx.notify();
            }

            BackendEvent::ThemeUpdated(theme) => {
                if self.state.config.system_theme_sync {
                    self.state.set_theme(*theme);
                    self.state.ui_theme.sync_gpui_component_theme(cx);
                    cx.notify();
                }
            }
        }
    }

    fn render_popup_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = &self.state.ui_theme;
        let hover_bg = theme.surface_container_highest.opacity(0.85);
        let border_col = theme.outline_variant.opacity(0.45);
        let sep_col = theme.outline_variant.opacity(0.40);
        let mod_label = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        };

        let make_menu_item =
            |id: &'static str,
             icon: &'static str,
             label: &'static str,
             shortcut: Option<String>,
             on_click: Rc<dyn Fn(&mut Window, &mut App)>| {
                div()
                    .id(id)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(14.))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(9.))
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(hover_bg))
                    .on_click(move |_, window, cx| on_click(window, cx))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(icon_svg(icon, px(15.), theme.on_surface))
                            .child(
                                div()
                                    .text_size(px(theme.small_px))
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(theme.on_surface)
                                    .child(label),
                            ),
                    )
                    .when_some(shortcut, |this, sc| {
                        this.child(
                            div()
                                .text_size(px(theme.tiny_px))
                                .text_color(theme.on_surface_variant)
                                .child(sc),
                        )
                    })
            };

        match &self.active_popup {
            ActivePopup::None => None,
            ActivePopup::SidebarMenu => {
                let entity = cx.entity();
                let left_pos = if self.state.is_mobile {
                    None
                } else {
                    Some((self.state.sidebar_width - 210.0).max(12.0))
                };

                let menu = div()
                    .id("sidebar-popover-menu")
                    .w(px(206.))
                    .p(px(6.))
                    .rounded(px(14.))
                    .bg(theme.surface_container_high)
                    .border_1()
                    .border_color(border_col)
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(make_menu_item(
                        "sb-menu-refresh",
                        icons::REFRESH,
                        "채팅방 새로고침",
                        None,
                        Rc::new({
                            let e = entity.clone();
                            move |_, cx| {
                                e.update(cx, |this, cx| {
                                    this.active_popup = ActivePopup::None;
                                    this.send_cmd(UiCommand::RefreshRooms);
                                    cx.notify();
                                });
                            }
                        }),
                    ))
                    .child(make_menu_item(
                        "sb-menu-mark-all",
                        icons::CHECK_CHECK,
                        "모두 읽음 표시",
                        None,
                        Rc::new({
                            let e = entity.clone();
                            move |_, cx| {
                                e.update(cx, |this, cx| this.mark_all_rooms_read(cx));
                            }
                        }),
                    ))
                    .child(div().h(px(1.)).mx(px(6.)).my(px(4.)).bg(sep_col))
                    .child(make_menu_item(
                        "sb-menu-settings",
                        icons::SETTINGS,
                        "설정",
                        Some(format!("{mod_label},")),
                        Rc::new({
                            let e = entity.clone();
                            move |window, cx| {
                                e.update(cx, |this, cx| this.open_settings_dialog(window, cx));
                            }
                        }),
                    ))
                    .child(div().h(px(1.)).mx(px(6.)).my(px(4.)).bg(sep_col))
                    .child(make_menu_item(
                        "sb-menu-quit",
                        icons::LOG_OUT,
                        "종료",
                        Some(format!("{mod_label}Q")),
                        Rc::new(|_, cx| cx.quit()),
                    ));

                let positioned = if let Some(lx) = left_pos {
                    div().absolute().top(px(50.)).left(px(lx)).child(menu)
                } else {
                    div().absolute().top(px(50.)).right(px(12.)).child(menu)
                };

                Some(
                    div()
                        .id("popup-backdrop-sb")
                        .absolute()
                        .inset_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.active_popup = ActivePopup::None;
                                cx.notify();
                            }),
                        )
                        .child(positioned)
                        .into_any_element(),
                )
            }
            ActivePopup::ChatMenu => {
                let entity = cx.entity();
                let menu = div()
                    .id("chat-popover-menu")
                    .w(px(216.))
                    .p(px(6.))
                    .rounded(px(14.))
                    .bg(theme.surface_container_high)
                    .border_1()
                    .border_color(border_col)
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(make_menu_item(
                        "chat-menu-refresh",
                        icons::REFRESH,
                        "메시지 새로고침",
                        None,
                        Rc::new({
                            let e = entity.clone();
                            move |_, cx| {
                                e.update(cx, |this, cx| {
                                    this.active_popup = ActivePopup::None;
                                    if let Some(rid) = this.state.active_room_id.clone() {
                                        let link_id = this
                                            .state
                                            .rooms_by_id
                                            .get(&rid)
                                            .and_then(|r| r.link_id);
                                        this.send_cmd(UiCommand::CheckRoomProfiles {
                                            room_id: rid.clone(),
                                            link_id,
                                        });
                                        this.send_cmd(UiCommand::LoadMessages {
                                            room_id: rid,
                                            before: None,
                                            limit: this.state.config.page_size,
                                        });
                                    }
                                    cx.notify();
                                });
                            }
                        }),
                    ))
                    .child(make_menu_item(
                        "chat-menu-search-room",
                        icons::SEARCH,
                        "이 방에서 검색",
                        Some(format!("{mod_label}F")),
                        Rc::new({
                            let e = entity.clone();
                            move |window, cx| {
                                e.update(cx, |this, cx| {
                                    this.open_search_dialog(true, window, cx)
                                });
                            }
                        }),
                    ))
                    .child(make_menu_item(
                        "chat-menu-search-all",
                        icons::SEARCH,
                        "전체 메시지 검색",
                        Some(format!("{mod_label}K")),
                        Rc::new({
                            let e = entity.clone();
                            move |window, cx| {
                                e.update(cx, |this, cx| {
                                    this.open_search_dialog(false, window, cx)
                                });
                            }
                        }),
                    ))
                    .child(div().h(px(1.)).mx(px(6.)).my(px(4.)).bg(sep_col))
                    .child(make_menu_item(
                        "chat-menu-mark-all",
                        icons::CHECK_CHECK,
                        "모두 읽음 표시",
                        None,
                        Rc::new({
                            let e = entity.clone();
                            move |_, cx| {
                                e.update(cx, |this, cx| this.mark_all_rooms_read(cx));
                            }
                        }),
                    ))
                    .child(make_menu_item(
                        "chat-menu-settings",
                        icons::SETTINGS,
                        "설정",
                        Some(format!("{mod_label},")),
                        Rc::new({
                            let e = entity.clone();
                            move |window, cx| {
                                e.update(cx, |this, cx| this.open_settings_dialog(window, cx));
                            }
                        }),
                    ))
                    .child(div().h(px(1.)).mx(px(6.)).my(px(4.)).bg(sep_col))
                    .child(make_menu_item(
                        "chat-menu-quit",
                        icons::LOG_OUT,
                        "종료",
                        Some(format!("{mod_label}Q")),
                        Rc::new(|_, cx| cx.quit()),
                    ));

                Some(
                    div()
                        .id("popup-backdrop-chat")
                        .absolute()
                        .inset_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.active_popup = ActivePopup::None;
                                cx.notify();
                            }),
                        )
                        .child(div().absolute().top(px(50.)).right(px(12.)).child(menu))
                        .into_any_element(),
                )
            }
            ActivePopup::RoomContext { room_id, position } => {
                let entity = cx.entity();
                let rid = room_id.clone();
                let menu = div()
                    .id("room-ctx-menu")
                    .w(px(144.))
                    .p(px(5.))
                    .rounded(px(12.))
                    .bg(theme.surface_container_high)
                    .border_1()
                    .border_color(border_col)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(make_menu_item(
                        "room-ctx-mark-read",
                        icons::CHECK,
                        "읽음 표시",
                        None,
                        Rc::new(move |_, cx| {
                            entity.update(cx, |this, cx| {
                                this.mark_single_room_read(rid.clone(), cx)
                            });
                        }),
                    ));

                Some(
                    div()
                        .id("popup-backdrop-ctx")
                        .absolute()
                        .inset_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.active_popup = ActivePopup::None;
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(position.x)
                                .top(position.y)
                                .child(menu),
                        )
                        .into_any_element(),
                )
            }
        }
    }
}

impl Focusable for IrisChatApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for IrisChatApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();

        // Sidebar callbacks
        let sidebar_cbs = SidebarCallbacks {
            on_select_room: Rc::new({
                let e = entity.clone();
                move |rid, window, cx| {
                    e.update(cx, |this, cx| this.open_room(rid, None, true, window, cx));
                }
            }),
            on_filter_changed: Rc::new({
                let e = entity.clone();
                move |filter: RoomFilter, _, cx| {
                    e.update(cx, |this, cx| {
                        this.state.filter = filter;
                        cx.notify();
                    });
                }
            }),
            on_open_global_search: Rc::new({
                let e = entity.clone();
                move |window, cx| {
                    e.update(cx, |this, cx| this.open_search_dialog(false, window, cx));
                }
            }),
            on_toggle_sidebar_menu: Rc::new({
                let e = entity.clone();
                move |_, cx| {
                    e.update(cx, |this, cx| {
                        this.active_popup = match this.active_popup {
                            ActivePopup::SidebarMenu => ActivePopup::None,
                            _ => ActivePopup::SidebarMenu,
                        };
                        cx.notify();
                    });
                }
            }),
            on_room_context_menu: Rc::new({
                let e = entity.clone();
                move |rid, pos, _, cx| {
                    e.update(cx, |this, cx| {
                        this.active_popup = ActivePopup::RoomContext {
                            room_id: rid,
                            position: pos,
                        };
                        cx.notify();
                    });
                }
            }),
        };

        // Message row callbacks
        let row_cbs = MessageRowCallbacks {
            on_reply: Rc::new({
                let e = entity.clone();
                move |msg: ChatMessage, window, cx| {
                    e.update(cx, |this, cx| {
                        let (sender_name, _, _) = this.state.resolve_profile_for_message(&msg);
                        let preview_text = first_line_preview(&msg.preview_text(), 60);
                        this.state.reply_target = Some(ReplyTarget {
                            thread_id: msg.log_id.to_string(),
                            sender_name,
                            preview_text,
                        });
                        this.composer_state
                            .update(cx, |input, cx| input.focus(window, cx));
                        cx.notify();
                    });
                }
            }),
            on_copy: Rc::new({
                let e = entity.clone();
                move |text: String, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    e.update(cx, |this, cx| {
                        this.show_toast("메시지가 복사되었습니다", cx);
                    });
                }
            }),
            on_open_photo: Rc::new({
                let e = entity.clone();
                move |url: String, _, cx| {
                    e.update(cx, |this, cx| this.open_photo_lightbox(url, cx));
                }
            }),
            on_jump_to_quote: Rc::new({
                let e = entity.clone();
                move |src_id: i64, window, cx| {
                    e.update(cx, |this, cx| {
                        if let Some(rid) = this.state.active_room_id.clone() {
                            this.jump_to_message_in_room(rid, src_id, window, cx);
                        }
                    });
                }
            }),
            on_open_full_message: Rc::new({
                let e = entity.clone();
                move |sender_name: String, created_at: i64, full_text: String, _, cx| {
                    let theme = e.read(cx).state.ui_theme.clone();
                    open_full_message_window(sender_name, created_at, full_text, theme, cx);
                }
            }),
        };

        let on_load_older: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new({
            let e = entity.clone();
            move |_, cx| {
                e.update(cx, |this, cx| this.load_older_messages(cx));
            }
        });

        let chat_cbs = ChatViewCallbacks {
            on_toggle_sidebar_or_back: Rc::new({
                let e = entity.clone();
                move |window, cx| {
                    e.update(cx, |this, cx| this.toggle_sidebar_or_back(window, cx));
                }
            }),
            on_open_room_search: Rc::new({
                let e = entity.clone();
                move |window, cx| {
                    e.update(cx, |this, cx| this.open_search_dialog(true, window, cx));
                }
            }),
            on_toggle_chat_menu: Rc::new({
                let e = entity.clone();
                move |_, cx| {
                    e.update(cx, |this, cx| {
                        this.active_popup = match this.active_popup {
                            ActivePopup::ChatMenu => ActivePopup::None,
                            _ => ActivePopup::ChatMenu,
                        };
                        cx.notify();
                    });
                }
            }),
            on_open_settings: Rc::new({
                let e = entity.clone();
                move |window, cx| {
                    e.update(cx, |this, cx| this.open_settings_dialog(window, cx));
                }
            }),
            on_jump_bottom: Rc::new({
                let e = entity.clone();
                move |_, cx| {
                    e.update(cx, |this, cx| this.jump_to_bottom(cx));
                }
            }),
            on_cancel_reply: Rc::new({
                let e = entity.clone();
                move |_, cx| {
                    e.update(cx, |this, cx| {
                        this.state.reply_target = None;
                        cx.notify();
                    });
                }
            }),
            on_remove_attachment: Rc::new({
                let e = entity.clone();
                move |id: u64, window, cx| {
                    e.update(cx, |this, cx| {
                        this.state.remove_pending_attachment(id, window);
                        cx.notify();
                    });
                }
            }),
            on_pick_attachments: Rc::new({
                let e = entity.clone();
                move |window, cx| {
                    e.update(cx, |this, cx| this.pick_attachments(window, cx));
                }
            }),
            on_paste_clipboard: Rc::new({
                let e = entity.clone();
                move |item: &ClipboardItem, _, cx| {
                    e.update(cx, |this, cx| this.handle_composer_paste(item, cx))
                }
            }),
            on_send: Rc::new({
                let e = entity.clone();
                move |window, cx| {
                    e.update(cx, |this, cx| this.send_current_message(window, cx));
                }
            }),
        };

        let shake_px = self.current_shake_offset_px();
        let row_entity = entity.clone();
        let row_load_older = on_load_older.clone();
        let row_cbs_for_list = row_cbs.clone();

        let render_timeline_row = move |index: usize, _window: &mut Window, cx: &mut App| {
            let app = row_entity.read(cx);
            render_timeline_item(
                &app.state,
                index,
                shake_px,
                &row_load_older,
                &row_cbs_for_list,
            )
        };

        let main_content: AnyElement = if self.state.is_mobile {
            match self.state.mobile_page {
                MobilePage::Rooms => render_sidebar(
                    &self.state,
                    &self.room_search_input,
                    &self.room_scroll_handle,
                    &sidebar_cbs,
                ),
                MobilePage::Chat => render_chat_pane(
                    &self.state,
                    &self.timeline_list,
                    &self.composer_state,
                    render_timeline_row,
                    &chat_cbs,
                ),
            }
        } else {
            let sidebar_width = self.state.sidebar_width;
            let div_col = self.state.ui_theme.outline_variant.opacity(0.42);
            let div_hover = self.state.ui_theme.primary.opacity(0.65);

            div()
                .size_full()
                .flex()
                .flex_row()
                .when(self.state.sidebar_visible, |this| {
                    this.child(
                        div()
                            .w(px(sidebar_width))
                            .h_full()
                            .flex_shrink_0()
                            .child(render_sidebar(
                                &self.state,
                                &self.room_search_input,
                                &self.room_scroll_handle,
                                &sidebar_cbs,
                            )),
                    )
                    .child(
                        // Draggable 5px resize hit-target with crisp 1px center divider
                        div()
                            .id("sidebar-resize-divider")
                            .w(px(5.))
                            .h_full()
                            .flex_shrink_0()
                            .flex()
                            .justify_center()
                            .cursor(CursorStyle::ResizeLeftRight)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, event: &gpui_kit::MouseDownEvent, _, cx| {
                                    this.resizing_sidebar = true;
                                    this.resize_start_x = event.position.x;
                                    this.resize_start_width = this.state.sidebar_width;
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .w(px(1.))
                                    .h_full()
                                    .bg(if self.resizing_sidebar {
                                        div_hover
                                    } else {
                                        div_col
                                    })
                                    .hover(move |s| s.bg(div_hover)),
                            ),
                    )
                })
                .child(
                    div().flex_1().min_w_0().h_full().child(render_chat_pane(
                        &self.state,
                        &self.timeline_list,
                        &self.composer_state,
                        render_timeline_row,
                        &chat_cbs,
                    )),
                )
                .into_any_element()
        };

        let popup_overlay = self.render_popup_overlay(cx);

        let search_overlay = if self.search_dialog.open {
            let search_cbs = SearchDialogCallbacks {
                on_set_scope: Rc::new({
                    let e = entity.clone();
                    move |cur: bool, window, cx| {
                        e.update(cx, |this, cx| {
                            this.search_dialog.scope_current_room = cur;
                            if !this.search_input.read(cx).value().trim().is_empty() {
                                this.execute_search(window, cx);
                            } else {
                                cx.notify();
                            }
                        });
                    }
                }),
                on_jump_hit: Rc::new({
                    let e = entity.clone();
                    move |rid: String, log_id: i64, window, cx| {
                        e.update(cx, |this, cx| {
                            this.search_dialog.open = false;
                            this.jump_to_message_in_room(rid, log_id, window, cx);
                        });
                    }
                }),
                on_close: Rc::new({
                    let e = entity.clone();
                    move |_, cx| {
                        e.update(cx, |this, cx| {
                            this.search_dialog.open = false;
                            cx.notify();
                        });
                    }
                }),
            };
            Some(render_search_dialog(
                &self.search_dialog,
                &self.search_input,
                &self.state.ui_theme,
                &search_cbs,
            ))
        } else {
            None
        };

        let settings_overlay = if self.settings_dialog.open {
            let settings_cbs = SettingsDialogCallbacks {
                on_apply_url: Rc::new({
                    let e = entity.clone();
                    move |window, cx| {
                        e.update(cx, |this, cx| this.apply_settings_url(window, cx));
                    }
                }),
                on_test_connection: Rc::new({
                    let e = entity.clone();
                    move |window, cx| {
                        e.update(cx, |this, cx| this.test_settings_connection(window, cx));
                    }
                }),
                on_toggle_system_theme: Rc::new({
                    let e = entity.clone();
                    move |val: bool, window, cx| {
                        e.update(cx, |this, cx| {
                            this.state.config.system_theme_sync = val;
                            let _ = this.state.config.save();
                            let next = if val {
                                AppTheme::load_from_system(is_appearance_dark(window.appearance()))
                            } else {
                                AppTheme::default_for_mode(true)
                            };
                            this.state.set_theme(next);
                            this.state.ui_theme.sync_gpui_component_theme(cx);
                            cx.notify();
                        });
                    }
                }),
                on_toggle_notifications: Rc::new({
                    let e = entity.clone();
                    move |val: bool, _, cx| {
                        e.update(cx, |this, cx| {
                            this.state.config.notifications_enabled = val;
                            let _ = this.state.config.save();
                            cx.notify();
                        });
                    }
                }),
                on_toggle_plus_chat: Rc::new({
                    let e = entity.clone();
                    move |val: bool, _, cx| {
                        e.update(cx, |this, cx| {
                            this.state.config.show_plus_chat_in_regular = val;
                            let _ = this.state.config.save();
                            cx.notify();
                        });
                    }
                }),
                on_toggle_show_sidebar: Rc::new({
                    let e = entity.clone();
                    move |val: bool, window, cx| {
                        e.update(cx, |this, cx| {
                            this.state.config.show_sidebar = val;
                            let _ = this.state.config.save();
                            this.state.sidebar_visible = val;
                            this.update_responsive_layout(window, cx);
                            cx.notify();
                        });
                    }
                }),
                on_close: Rc::new({
                    let e = entity.clone();
                    move |_, cx| {
                        e.update(cx, |this, cx| {
                            this.settings_dialog.open = false;
                            cx.notify();
                        });
                    }
                }),
            };
            Some(render_settings_dialog(
                &self.settings_dialog,
                &self.state.config,
                &self.settings_url_input,
                &self.state.ui_theme,
                &settings_cbs,
            ))
        } else {
            None
        };

        let toast_overlay = self.state.toast_message.as_ref().map(|msg| {
            let theme = &self.state.ui_theme;
            div()
                .absolute()
                .bottom(px(18.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(16.))
                        .py(px(8.))
                        .rounded(px(999.))
                        .bg(theme.surface_container_highest)
                        .border_1()
                        .border_color(theme.outline_variant.opacity(0.45))
                        .text_size(px(theme.small_px))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(theme.on_surface)
                        .child(msg.clone()),
                )
        });

        let root_font = Font {
            family: self.state.ui_theme.font_family.clone().into(),
            fallbacks: self.state.ui_theme.font_fallbacks.clone(),
            ..Default::default()
        };

        let _ = window;
        div()
            .id("irischat-root")
            .relative()
            .size_full()
            .bg(self.state.ui_theme.surface)
            .text_color(self.state.ui_theme.on_surface)
            .font(root_font)
            .text_size(px(self.state.ui_theme.base_px))
            .track_focus(&self.focus_handle)
            // Capture-phase global shortcuts so Ctrl+F / Ctrl+K / Ctrl+, / F9 / Ctrl+\ / Esc
            // ALWAYS work even while focus is inside Input or Textarea widgets!
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let mods = event.keystroke.modifiers;
                let secondary = if cfg!(target_os = "macos") {
                    mods.platform
                } else {
                    mods.control
                };
                if key == "f9" || (secondary && key == "\\") {
                    this.toggle_sidebar_or_back(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if secondary && key.eq_ignore_ascii_case("k") {
                    this.open_search_dialog(false, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if secondary && key.eq_ignore_ascii_case("f") {
                    this.open_search_dialog(true, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if secondary && key == "," {
                    this.open_settings_dialog(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if secondary && key.eq_ignore_ascii_case("q") {
                    cx.stop_propagation();
                    cx.quit();
                    return;
                }
                if key == "escape" {
                    let dismissed = if this.search_dialog.open {
                        this.search_dialog.open = false;
                        true
                    } else if this.settings_dialog.open {
                        this.settings_dialog.open = false;
                        true
                    } else if !matches!(this.active_popup, ActivePopup::None) {
                        this.active_popup = ActivePopup::None;
                        true
                    } else if this.state.reply_target.is_some() {
                        this.state.reply_target = None;
                        true
                    } else {
                        false
                    };
                    if dismissed {
                        cx.notify();
                        cx.stop_propagation();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebarOrBack, window, cx| {
                this.toggle_sidebar_or_back(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenGlobalSearch, window, cx| {
                this.open_search_dialog(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenRoomSearch, window, cx| {
                this.open_search_dialog(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings_dialog(window, cx);
            }))
            .on_action(cx.listener(|_, _: &QuitApp, _, cx| {
                cx.quit();
            }))
            .on_action(cx.listener(|this, _: &DismissOverlay, _, cx| {
                if this.search_dialog.open {
                    this.search_dialog.open = false;
                } else if this.settings_dialog.open {
                    this.settings_dialog.open = false;
                } else if !matches!(this.active_popup, ActivePopup::None) {
                    this.active_popup = ActivePopup::None;
                } else if this.state.reply_target.is_some() {
                    this.state.reply_target = None;
                }
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if !this.resizing_sidebar {
                    return;
                }
                if !event.dragging() {
                    this.resizing_sidebar = false;
                    cx.notify();
                    return;
                }
                let delta = f32::from(event.position.x - this.resize_start_x);
                let next_w = (this.resize_start_width + delta)
                    .clamp(MIN_SIDEBAR_WIDTH as f32, MAX_SIDEBAR_WIDTH as f32);
                if (this.state.sidebar_width - next_w).abs() >= 0.5 {
                    this.state.sidebar_width = next_w;
                    this.state.config.sidebar_width = next_w.round() as i32;
                    this.sidebar_save_generation = this.sidebar_save_generation.wrapping_add(1);
                    let gen_id = this.sidebar_save_generation;
                    cx.spawn(async move |weak, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(350))
                            .await;
                        let _ = weak.update(cx, |app, _| {
                            if app.sidebar_save_generation == gen_id {
                                let _ = app.state.config.save();
                            }
                        });
                    })
                    .detach();
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if this.resizing_sidebar {
                        this.resizing_sidebar = false;
                        let _ = this.state.config.save();
                        cx.notify();
                    }
                }),
            )
            .child(main_content)
            .when_some(popup_overlay, |this, el| this.child(el))
            .when_some(search_overlay, |this, el| this.child(el))
            .when_some(settings_overlay, |this, el| this.child(el))
            .when_some(toast_overlay, |this, el| this.child(el))
    }
}

fn is_appearance_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

fn is_supported_image_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp"
            )
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use gpui_kit::Keystroke;

    #[test]
    fn all_global_keystrokes_parse_cleanly() {
        for spec in [
            "f9",
            "ctrl-\\",
            "ctrl-k",
            "ctrl-f",
            "ctrl-,",
            "ctrl-q",
            "cmd-\\",
            "cmd-k",
            "cmd-f",
            "cmd-,",
            "cmd-q",
            "escape",
        ] {
            assert!(
                Keystroke::parse(spec).is_ok(),
                "Failed to parse keystroke: {spec}"
            );
        }
    }
}
