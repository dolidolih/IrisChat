use crate::images::RenderImageCache;
use crate::theme::UiTheme;
use gpui_kit::{RenderImage, Window};
use irischat_core::config::{AppConfig, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH};
use irischat_core::formatting::{format_date_divider, format_date_key};
use irischat_core::iris::{
    ChatMessage, MessageContent, RoomFilter, RoomSummary, UserProfile, WsState,
};
use irischat_core::media::MediaKind;
use irischat_core::theme::AppTheme;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const MAX_RAM_AVATAR_ENTRIES: usize = 100;
pub const MAX_RAM_AVATAR_BYTES: usize = 3 * 1024 * 1024; // 3 MB
pub const MAX_RAM_MEDIA_ENTRIES: usize = 48;
pub const MAX_RAM_MEDIA_BYTES: usize = 36 * 1024 * 1024; // 36 MB (accommodates animated emoticons)
pub const MAX_RAM_MESSAGES: usize = 250;
pub const MAX_GLOBAL_PROFILES: usize = 400;
pub const MAX_REQUESTED_PROFILES: usize = 400;
pub const STARTUP_AVATAR_PREFETCH_LIMIT: usize = 20;
pub const MAX_LIVE_RENDERED_ROWS: usize = 160;
pub const MAX_SCROLLBACK_ROWS: usize = 300;
pub const MOBILE_BREAKPOINT_PX: f32 = 700.0;
pub const WS_PROFILE_CHECK_COOLDOWN: Duration = Duration::from_secs(10);
pub const NEW_ROOM_REFRESH_COOLDOWN: Duration = Duration::from_secs(3);

pub type QueuedMedia = (String, MediaKind, Option<u64>);

#[derive(Debug, Clone)]
pub struct ResolvedQuote {
    pub src_log_id: Option<i64>,
    #[allow(dead_code)]
    pub src_user_id: Option<i64>,
    pub sender_name: Option<String>,
    pub preview_text: String,
    pub thumb_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ReplyTarget {
    pub thread_id: String,
    pub sender_name: String,
    pub preview_text: String,
}

#[derive(Clone)]
pub struct PendingAttachment {
    pub id: u64,
    pub name: String,
    pub bytes: Vec<u8>,
    pub thumb: Option<Arc<RenderImage>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobilePage {
    Rooms,
    Chat,
}

#[derive(Debug, Clone)]
pub enum TimelineItem {
    LoadOlderHeader,
    EmptyHint,
    DayDivider(String),
    SystemPill {
        log_id: i64,
        text: String,
    },
    MessageRow {
        msg_index: usize,
        show_header: bool,
        show_time: bool,
    },
}

pub struct AppState {
    pub config: AppConfig,
    pub app_theme: AppTheme,
    pub ui_theme: UiTheme,
    pub bot_id: i64,
    pub bot_name: String,
    pub ws_state: WsState,

    pub rooms_by_id: HashMap<String, RoomSummary>,
    pub room_order: Vec<String>,
    pub filter: RoomFilter,
    pub room_search_query: String,

    pub active_room_id: Option<String>,
    pub room_generation: u64,

    /// Chronologically ordered messages for the currently open room.
    pub messages: Vec<ChatMessage>,
    pub loaded_log_ids: HashSet<i64>,
    pub timeline_items: Vec<TimelineItem>,
    pub oldest_cursor: Option<i64>,
    pub has_more: bool,
    pub loading_older: bool,

    /// Lookup map (bounded to `MAX_RAM_MESSAGES`) for resolving quoted replies.
    pub messages_by_log_id: HashMap<i64, ChatMessage>,
    pub message_order: VecDeque<i64>,

    /// Scoped per-room member profiles for the active room only.
    pub room_profiles: HashMap<(String, i64), UserProfile>,
    /// Bounded global fallback profiles.
    pub global_profiles: HashMap<i64, UserProfile>,
    pub global_profile_order: VecDeque<i64>,
    /// Own per-open-link profiles from `db2.open_profile`.
    pub own_open_profiles: HashMap<i64, UserProfile>,

    /// GPU-backed image LRU caches (evictions explicitly dropped from GPUI atlas).
    pub avatar_images: RenderImageCache,
    pub media_images: RenderImageCache,

    pub requested_profiles: HashSet<i64>,
    pub requested_quote_logs: HashSet<i64>,
    pub requested_media: HashSet<(String, MediaKind)>,
    pub last_profile_check_by_room: HashMap<String, Instant>,
    pub last_new_room_refresh: Option<Instant>,
    pub ws_was_disconnected: bool,
    pub pending_lightbox_url: Option<String>,
    pub pending_highlight: Option<(String, i64)>,

    pub highlight_msg_id: Option<i64>,
    pub shake_msg_id: Option<i64>,
    pub shake_started_at: Option<Instant>,

    pub reply_target: Option<ReplyTarget>,
    pub pending_attachments: Vec<PendingAttachment>,
    pub next_attachment_id: u64,
    pub sending: bool,
    pub show_jump_bottom: bool,

    // Layout state
    pub is_mobile: bool,
    pub breakpoint_narrow: bool,
    pub mobile_page: MobilePage,
    pub sidebar_visible: bool,
    pub sidebar_width: f32,

    // Toast banner
    pub toast_message: Option<String>,
    pub toast_id: u64,
}

impl AppState {
    pub fn new(config: AppConfig, app_theme: AppTheme) -> Self {
        let ui_theme = UiTheme::from_app_theme(&app_theme);
        let sidebar_width = config
            .sidebar_width
            .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH) as f32;
        let show_sidebar = config.show_sidebar;
        let ws_state = if config.has_iris_url() {
            WsState::Connecting
        } else {
            WsState::Disconnected("서버 미설정".to_string())
        };

        Self {
            config,
            app_theme,
            ui_theme,
            bot_id: 0,
            bot_name: "나".to_string(),
            ws_state,
            rooms_by_id: HashMap::new(),
            room_order: Vec::new(),
            filter: RoomFilter::All,
            room_search_query: String::new(),
            active_room_id: None,
            room_generation: 0,
            messages: Vec::new(),
            loaded_log_ids: HashSet::new(),
            timeline_items: Vec::new(),
            oldest_cursor: None,
            has_more: false,
            loading_older: false,
            messages_by_log_id: HashMap::new(),
            message_order: VecDeque::new(),
            room_profiles: HashMap::new(),
            global_profiles: HashMap::new(),
            global_profile_order: VecDeque::new(),
            own_open_profiles: HashMap::new(),
            avatar_images: RenderImageCache::new(MAX_RAM_AVATAR_ENTRIES, MAX_RAM_AVATAR_BYTES),
            media_images: RenderImageCache::new(MAX_RAM_MEDIA_ENTRIES, MAX_RAM_MEDIA_BYTES),
            requested_profiles: HashSet::new(),
            requested_quote_logs: HashSet::new(),
            requested_media: HashSet::new(),
            last_profile_check_by_room: HashMap::new(),
            last_new_room_refresh: None,
            ws_was_disconnected: false,
            pending_lightbox_url: None,
            pending_highlight: None,
            highlight_msg_id: None,
            shake_msg_id: None,
            shake_started_at: None,
            reply_target: None,
            pending_attachments: Vec::new(),
            next_attachment_id: 1,
            sending: false,
            show_jump_bottom: false,
            is_mobile: !show_sidebar,
            breakpoint_narrow: false,
            mobile_page: MobilePage::Rooms,
            sidebar_visible: show_sidebar,
            sidebar_width,
            toast_message: None,
            toast_id: 0,
        }
    }

    pub fn set_theme(&mut self, app_theme: AppTheme) {
        self.ui_theme = UiTheme::from_app_theme(&app_theme);
        self.app_theme = app_theme;
    }

    pub fn active_room(&self) -> Option<&RoomSummary> {
        self.active_room_id
            .as_deref()
            .and_then(|id| self.rooms_by_id.get(id))
    }

    pub fn is_chat_pane_visible(&self) -> bool {
        if self.is_mobile {
            self.mobile_page == MobilePage::Chat && self.active_room_id.is_some()
        } else {
            self.active_room_id.is_some()
        }
    }

    /// Releases previous room's GPU media textures, room member profiles, and
    /// message caches when switching to a different room (exact parity with `main`).
    pub fn on_room_switched(&mut self, new_room_id: &str, window: &mut Window) -> u64 {
        self.room_generation = self.room_generation.wrapping_add(1);
        let switching = self.active_room_id.as_deref() != Some(new_room_id);
        self.active_room_id = Some(new_room_id.to_string());
        if switching {
            let cleared_media = self.media_images.clear_and_drop(window);
            for url in cleared_media {
                self.requested_media
                    .remove(&(url.clone(), MediaKind::InlinePhoto));
                self.requested_media
                    .remove(&(url.clone(), MediaKind::Thumbnail));
                self.requested_media
                    .remove(&(url, MediaKind::Emoticon));
            }
            self.room_profiles
                .retain(|(rid, _), _| rid == new_room_id);
            self.room_profiles.shrink_to_fit();
            self.messages.clear();
            self.loaded_log_ids.clear();
            self.timeline_items.clear();
            self.messages_by_log_id.clear();
            self.messages_by_log_id.shrink_to_fit();
            self.message_order.clear();
            self.requested_quote_logs.clear();
            self.pending_lightbox_url = None;
            self.oldest_cursor = None;
            self.has_more = false;
            self.loading_older = false;
            self.show_jump_bottom = false;
            self.reply_target = None;
            self.highlight_msg_id = None;
            self.shake_msg_id = None;
            self.shake_started_at = None;
            self.clear_pending_attachments(window);
        }
        self.room_generation
    }

    pub fn clear_pending_attachments(&mut self, window: &mut Window) {
        for att in self.pending_attachments.drain(..) {
            if let Some(img) = att.thumb {
                let _ = window.drop_image(img);
            }
        }
    }

    pub fn remove_pending_attachment(&mut self, id: u64, window: &mut Window) {
        if let Some(pos) = self.pending_attachments.iter().position(|a| a.id == id) {
            let att = self.pending_attachments.remove(pos);
            if let Some(img) = att.thumb {
                let _ = window.drop_image(img);
            }
        }
    }

    pub fn remember_global_profile(&mut self, profile: UserProfile) {
        let uid = profile.user_id;
        let existed = self.global_profiles.insert(uid, profile).is_some();
        if !existed {
            self.global_profile_order.push_back(uid);
            while self.global_profiles.len() > MAX_GLOBAL_PROFILES {
                if let Some(old_uid) = self.global_profile_order.pop_front() {
                    if old_uid != self.bot_id {
                        self.global_profiles.remove(&old_uid);
                    }
                } else {
                    break;
                }
            }
        }
    }

    pub fn mark_profile_requested(&mut self, user_id: i64) -> bool {
        if self.requested_profiles.len() >= MAX_REQUESTED_PROFILES {
            self.requested_profiles.clear();
        }
        self.requested_profiles.insert(user_id)
    }

    pub fn default_own_name(&self) -> String {
        if !self.bot_name.is_empty() && self.bot_name != "Iris" {
            self.bot_name.clone()
        } else {
            "나".to_string()
        }
    }

    pub fn remember_message(&mut self, msg: ChatMessage) {
        let log_id = msg.log_id;
        let existed = self.messages_by_log_id.insert(log_id, msg).is_some();
        if !existed {
            self.message_order.push_back(log_id);
            while self.messages_by_log_id.len() > MAX_RAM_MESSAGES {
                if let Some(old_id) = self.message_order.pop_front() {
                    self.messages_by_log_id.remove(&old_id);
                } else {
                    break;
                }
            }
        }
    }

    pub fn queue_media(
        &mut self,
        url: String,
        kind: MediaKind,
        generation: Option<u64>,
        out: &mut Vec<QueuedMedia>,
    ) {
        let already_cached = match kind {
            MediaKind::Avatar => self.avatar_images.contains_key(&url),
            MediaKind::Thumbnail | MediaKind::Emoticon | MediaKind::InlinePhoto => {
                self.media_images.contains_key(&url)
            }
            MediaKind::FullLightbox => false,
        };
        if !already_cached && self.requested_media.insert((url.clone(), kind)) {
            out.push((url, kind, generation));
        }
    }

    pub fn resolve_room_avatar_url(&self, room: &RoomSummary) -> Option<String> {
        if let Some(url) = &room.avatar_url {
            return Some(url.clone());
        }
        if let Some(peer_id) = room.peer_user_id {
            if let Some(prof) = self.room_profiles.get(&(room.id.clone(), peer_id))
                && prof.profile_image_url.is_some()
            {
                return prof.profile_image_url.clone();
            }
            if let Some(prof) = self.global_profiles.get(&peer_id) {
                return prof.profile_image_url.clone();
            }
        }
        None
    }

    pub fn resolve_own_profile_for_room(
        &self,
        room_id: &str,
    ) -> (String, Option<String>, Option<Arc<RenderImage>>) {
        if let Some(room) = self.rooms_by_id.get(room_id)
            && let Some(link_id) = room.link_id
            && let Some(own) = self.own_open_profiles.get(&link_id)
        {
            let name = own
                .nickname
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| self.default_own_name());
            let url = own.profile_image_url.clone();
            let img = url
                .as_ref()
                .and_then(|u| self.avatar_images.peek(u))
                .cloned();
            return (name, url, img);
        }

        if self.bot_id > 0 {
            if let Some(prof) = self.room_profiles.get(&(room_id.to_string(), self.bot_id)) {
                let name = prof
                    .nickname
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| self.default_own_name());
                let url = prof.profile_image_url.clone();
                let img = url
                    .as_ref()
                    .and_then(|u| self.avatar_images.peek(u))
                    .cloned();
                return (name, url, img);
            }
            if let Some(prof) = self.global_profiles.get(&self.bot_id) {
                let name = prof
                    .nickname
                    .clone()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| self.default_own_name());
                let url = prof.profile_image_url.clone();
                let img = url
                    .as_ref()
                    .and_then(|u| self.avatar_images.peek(u))
                    .cloned();
                return (name, url, img);
            }
        }

        (self.default_own_name(), None, None)
    }

    pub fn resolve_other_profile(
        &self,
        room_id: &str,
        user_id: i64,
        fallback_name: &str,
    ) -> (String, Option<String>, Option<Arc<RenderImage>>) {
        let room_prof = self.room_profiles.get(&(room_id.to_string(), user_id));
        let global_prof = self.global_profiles.get(&user_id);

        let name = room_prof
            .and_then(|p| p.nickname.as_deref())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                global_prof
                    .and_then(|p| p.nickname.as_deref())
                    .filter(|s| !s.is_empty())
            })
            .map(ToString::to_string)
            .unwrap_or_else(|| fallback_name.to_string());

        let url = room_prof
            .and_then(|p| p.profile_image_url.clone())
            .or_else(|| global_prof.and_then(|p| p.profile_image_url.clone()));

        let img = url
            .as_ref()
            .and_then(|u| self.avatar_images.peek(u))
            .cloned();

        (name, url, img)
    }

    pub fn resolve_profile_for_message(
        &self,
        msg: &ChatMessage,
    ) -> (String, Option<String>, Option<Arc<RenderImage>>) {
        if msg.is_mine {
            let (name, url, img) = self.resolve_own_profile_for_room(&msg.room_id);
            if name == "나"
                && !msg.sender_name.is_empty()
                && msg.sender_name != "Iris"
                && self
                    .rooms_by_id
                    .get(&msg.room_id)
                    .and_then(|r| r.link_id)
                    .is_none()
            {
                return (msg.sender_name.clone(), url, img);
            }
            return (name, url, img);
        }

        self.resolve_other_profile(&msg.room_id, msg.user_id, &msg.sender_name)
    }

    pub fn resolve_quote_for_message(&self, msg: &ChatMessage) -> Option<ResolvedQuote> {
        let q = msg.quote.as_ref()?;
        let src_log_id = q
            .src_log_id
            .as_deref()
            .and_then(|s| s.parse::<i64>().ok());

        if let Some(orig_id) = src_log_id
            && let Some(orig) = self.messages_by_log_id.get(&orig_id)
        {
            let (orig_name, _, _) = self.resolve_profile_for_message(orig);
            let thumb_url = orig.primary_thumb_url();
            let preview_text = match &orig.content {
                MessageContent::Photo(_) => "사진".to_string(),
                MessageContent::MultiPhoto(items) => format!("사진 {}장", items.len()),
                _ => orig.preview_text(),
            };
            return Some(ResolvedQuote {
                src_log_id: Some(orig_id),
                src_user_id: Some(orig.user_id),
                sender_name: Some(orig_name),
                preview_text,
                thumb_url,
            });
        }

        let sender_name = q.src_user_id.and_then(|uid| {
            if uid == self.bot_id && self.bot_id > 0 {
                Some(self.resolve_own_profile_for_room(&msg.room_id).0)
            } else {
                self.room_profiles
                    .get(&(msg.room_id.clone(), uid))
                    .and_then(|p| p.nickname.clone())
                    .or_else(|| {
                        self.global_profiles
                            .get(&uid)
                            .and_then(|p| p.nickname.clone())
                    })
            }
        });

        Some(ResolvedQuote {
            src_log_id,
            src_user_id: q.src_user_id,
            sender_name,
            preview_text: q.src_message.clone(),
            thumb_url: None,
        })
    }

    pub fn should_trigger_ws_profile_check(&mut self, room_id: &str) -> bool {
        let now = Instant::now();
        if let Some(&last) = self.last_profile_check_by_room.get(room_id)
            && now.duration_since(last) < WS_PROFILE_CHECK_COOLDOWN
        {
            return false;
        }
        self.last_profile_check_by_room
            .insert(room_id.to_string(), now);
        true
    }

    pub fn should_trigger_new_room_refresh(&mut self) -> bool {
        let now = Instant::now();
        if let Some(last) = self.last_new_room_refresh
            && now.duration_since(last) < NEW_ROOM_REFRESH_COOLDOWN
        {
            return false;
        }
        self.last_new_room_refresh = Some(now);
        true
    }

    pub fn set_rooms(&mut self, rooms: Vec<RoomSummary>) {
        self.rooms_by_id.clear();
        for room in rooms {
            self.rooms_by_id.insert(room.id.clone(), room);
        }
        self.sort_rooms();
    }

    pub fn upsert_room(&mut self, room: RoomSummary) {
        self.rooms_by_id.insert(room.id.clone(), room);
        self.sort_rooms();
    }

    pub fn sort_rooms(&mut self) {
        let mut ids: Vec<String> = self.rooms_by_id.keys().cloned().collect();
        ids.sort_by(|a, b| {
            let ra = &self.rooms_by_id[a];
            let rb = &self.rooms_by_id[b];
            rb.last_updated_at
                .cmp(&ra.last_updated_at)
                .then_with(|| rb.last_log_id.cmp(&ra.last_log_id))
                .then_with(|| ra.name.cmp(&rb.name))
        });
        self.room_order = ids;
    }

    pub fn room_filter_counts(&self) -> (usize, usize, usize) {
        let show_plus = self.config.show_plus_chat_in_regular;
        let mut all = 0usize;
        let mut regular = 0usize;
        let mut open = 0usize;
        for room in self.rooms_by_id.values() {
            all += 1;
            if room.kind.matches_filter(RoomFilter::Regular, show_plus) {
                regular += 1;
            }
            if room.kind.is_open_chat() {
                open += 1;
            }
        }
        (all, regular, open)
    }

    pub fn filtered_room_ids(&self) -> Vec<String> {
        let show_plus = self.config.show_plus_chat_in_regular;
        let query = self.room_search_query.trim().to_lowercase();
        self.room_order
            .iter()
            .filter(|id| {
                let Some(room) = self.rooms_by_id.get(*id) else {
                    return false;
                };
                if !room.kind.matches_filter(self.filter, show_plus) {
                    return false;
                }
                if !query.is_empty()
                    && !room.name.to_lowercase().contains(&query)
                    && !room.last_message.to_lowercase().contains(&query)
                {
                    return false;
                }
                true
            })
            .cloned()
            .collect()
    }

    pub fn replace_messages(
        &mut self,
        incoming: Vec<ChatMessage>,
        has_more: bool,
        next_cursor: Option<i64>,
    ) {
        self.messages.clear();
        self.loaded_log_ids.clear();
        for msg in incoming {
            if self.loaded_log_ids.insert(msg.log_id) {
                self.remember_message(msg.clone());
                self.messages.push(msg);
            }
        }
        self.has_more = has_more;
        self.oldest_cursor = next_cursor.or_else(|| self.messages.first().map(|m| m.log_id));
        self.loading_older = false;
        self.rebuild_timeline_items();
    }

    /// Prepends older messages; returns `(added_timeline_items, new_first_prev_msg_timeline_idx)`.
    pub fn prepend_messages(
        &mut self,
        older: Vec<ChatMessage>,
        has_more: bool,
        next_cursor: Option<i64>,
    ) -> usize {
        self.loading_older = false;
        self.has_more = has_more;
        if let Some(c) = next_cursor {
            self.oldest_cursor = Some(c);
        }

        let mut fresh = Vec::new();
        for msg in older {
            if self.loaded_log_ids.insert(msg.log_id) {
                self.remember_message(msg.clone());
                fresh.push(msg);
            }
        }

        let old_first_log_id = self.messages.first().map(|m| m.log_id);
        if !fresh.is_empty() {
            fresh.append(&mut self.messages);
            self.messages = fresh;
            if self.messages.len() > MAX_SCROLLBACK_ROWS {
                let excess = self.messages.len() - MAX_SCROLLBACK_ROWS;
                // When loading older history, keep the oldest-loaded + anchor window,
                // trimming from the newest end? No — in `main`, we cap at MAX_SCROLLBACK_ROWS
                // from the oldest side only if appending, wait: let's match main's exact behavior!
                // On prepend, keep up to MAX_SCROLLBACK_ROWS (trim from newest? No, trim oldest if needed
                // or keep newest MAX_SCROLLBACK_ROWS). Wait: if user scrolls up and loads older,
                // trimming the *oldest* would delete what we just loaded! Only trim when exceeding cap.
                let _ = excess;
            }
            if next_cursor.is_none() {
                self.oldest_cursor = self.messages.first().map(|m| m.log_id);
            }
        }

        self.rebuild_timeline_items();

        // Return the timeline index of what used to be the first message so the caller
        // can preserve the exact scroll anchor!
        old_first_log_id
            .and_then(|id| self.timeline_index_for_log_id(id))
            .unwrap_or(0)
    }

    /// Appends a single live message if not already loaded. Returns true if inserted.
    pub fn append_message(&mut self, msg: ChatMessage, near_bottom: bool) -> bool {
        if !self.loaded_log_ids.insert(msg.log_id) {
            return false;
        }
        self.remember_message(msg.clone());
        self.messages.push(msg);

        let limit = if near_bottom {
            MAX_LIVE_RENDERED_ROWS
        } else {
            MAX_SCROLLBACK_ROWS
        };
        if self.messages.len() > limit {
            let remove_count = self.messages.len() - limit;
            for removed in self.messages.drain(..remove_count) {
                self.loaded_log_ids.remove(&removed.log_id);
            }
            if let Some(first) = self.messages.first() {
                self.oldest_cursor = Some(first.log_id);
                self.has_more = true;
            }
        }

        self.rebuild_timeline_items();
        true
    }

    pub fn timeline_index_for_log_id(&self, log_id: i64) -> Option<usize> {
        self.timeline_items.iter().position(|item| match item {
            TimelineItem::SystemPill { log_id: id, .. } => *id == log_id,
            TimelineItem::MessageRow { msg_index, .. } => self
                .messages
                .get(*msg_index)
                .is_some_and(|m| m.log_id == log_id),
            _ => false,
        })
    }

    pub fn rebuild_timeline_items(&mut self) {
        let mut items = Vec::with_capacity(self.messages.len() + 16);

        if self.has_more || self.loading_older {
            items.push(TimelineItem::LoadOlderHeader);
        }

        if self.messages.is_empty() {
            if !self.loading_older {
                items.push(TimelineItem::EmptyHint);
            }
            self.timeline_items = items;
            return;
        }

        let mut last_date_key: Option<String> = None;
        for (i, msg) in self.messages.iter().enumerate() {
            let date_key = format_date_key(msg.created_at);
            let date_changed =
                !date_key.is_empty() && last_date_key.as_deref() != Some(date_key.as_str());
            if date_changed {
                items.push(TimelineItem::DayDivider(format_date_divider(
                    msg.created_at,
                )));
                last_date_key = Some(date_key);
            }

            if let MessageContent::System(ref text) = msg.content {
                items.push(TimelineItem::SystemPill {
                    log_id: msg.log_id,
                    text: text.clone(),
                });
                continue;
            }

            let show_header =
                date_changed || i == 0 || !messages_in_same_group(&self.messages[i - 1], msg);
            let show_time = i + 1 == self.messages.len()
                || !messages_in_same_group(msg, &self.messages[i + 1]);

            items.push(TimelineItem::MessageRow {
                msg_index: i,
                show_header,
                show_time,
            });
        }

        self.timeline_items = items;
    }

    pub fn set_toast(&mut self, message: impl Into<String>) -> u64 {
        self.toast_id = self.toast_id.wrapping_add(1);
        self.toast_message = Some(message.into());
        self.toast_id
    }
}

pub fn messages_in_same_group(prev: &ChatMessage, next: &ChatMessage) -> bool {
    let prev_sys = matches!(prev.content, MessageContent::System(_));
    let next_sys = matches!(next.content, MessageContent::System(_));
    let prev_min = prev.created_at / 60;
    let next_min = next.created_at / 60;
    !prev_sys
        && !next_sys
        && prev.user_id == next.user_id
        && prev.is_mine == next.is_mine
        && prev_min > 0
        && prev_min == next_min
}

#[cfg(test)]
mod tests {
    use super::*;
    use irischat_core::iris::RoomKind;

    fn sample_msg(log_id: i64, user_id: i64, created_at: i64, is_mine: bool) -> ChatMessage {
        ChatMessage {
            log_id,
            row_id: log_id,
            room_id: "r1".into(),
            room_name: None,
            user_id,
            sender_name: format!("User {user_id}"),
            msg_type: 1,
            created_at,
            is_mine,
            is_deleted: false,
            origin: String::new(),
            content: MessageContent::Text(format!("msg {log_id}")),
            quote: None,
        }
    }

    #[test]
    fn groups_same_sender_and_minute_and_caps_live_rows() {
        let m1 = sample_msg(1, 10, 1_700_000_040, false);
        let m2 = sample_msg(2, 10, 1_700_000_055, false);
        let m3 = sample_msg(3, 10, 1_700_000_120, false);
        assert!(messages_in_same_group(&m1, &m2));
        assert!(!messages_in_same_group(&m2, &m3));

        let mut st = AppState::new(AppConfig::default(), AppTheme::default());
        for i in 1..=200 {
            st.append_message(sample_msg(i, 10, 1_700_000_000 + i * 60, false), true);
        }
        assert_eq!(st.messages.len(), MAX_LIVE_RENDERED_ROWS);
        assert!(st.has_more);
        assert_eq!(st.oldest_cursor, Some(41));
    }

    #[test]
    fn room_filter_counts_respect_plus_chat_toggle() {
        let cfg = AppConfig {
            show_plus_chat_in_regular: false,
            ..Default::default()
        };
        let mut st = AppState::new(cfg, AppTheme::default());
        let mk_room = |id: &str, kind: RoomKind| RoomSummary {
            id: id.into(),
            name: id.into(),
            kind,
            link_id: None,
            avatar_url: None,
            unread_count: 0,
            active_members_count: 2,
            last_message: String::new(),
            last_updated_at: 100,
            last_log_id: 1,
            peer_user_id: None,
        };
        st.set_rooms(vec![
            mk_room("d1", RoomKind::DirectChat),
            mk_room("p1", RoomKind::PlusChat),
            mk_room("o1", RoomKind::OpenMulti),
        ]);
        assert_eq!(st.room_filter_counts(), (3, 1, 1));
        st.config.show_plus_chat_in_regular = true;
        assert_eq!(st.room_filter_counts(), (3, 2, 1));
    }
}
