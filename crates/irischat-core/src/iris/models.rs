use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{OnceLock, RwLock};

pub const OPEN_CHAT_BIT: i32 = 16384;

static CONFIGURED_EMOTICON_CDN: OnceLock<RwLock<Option<String>>> = OnceLock::new();
static DISCOVERED_EMOTICON_CDN: OnceLock<RwLock<Option<String>>> = OnceLock::new();

fn configured_cdn_lock() -> &'static RwLock<Option<String>> {
    CONFIGURED_EMOTICON_CDN.get_or_init(|| RwLock::new(None))
}

fn discovered_cdn_lock() -> &'static RwLock<Option<String>> {
    DISCOVERED_EMOTICON_CDN.get_or_init(|| RwLock::new(None))
}

fn normalize_cdn_base(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        Some(trimmed.to_string())
    } else {
        None
    }
}

/// Sets an explicit user-configured emoticon CDN base URL (e.g. from `config.toml`).
pub fn set_configured_emoticon_cdn(url: Option<&str>) {
    let normalized = url.and_then(normalize_cdn_base);
    if let Ok(mut guard) = configured_cdn_lock().write() {
        *guard = normalized;
    }
}

/// Stores a runtime-discovered or cache-restored emoticon CDN base URL.
pub fn set_discovered_emoticon_cdn(url: &str) {
    if let Some(normalized) = normalize_cdn_base(url)
        && let Ok(mut guard) = discovered_cdn_lock().write()
        && guard.as_deref() != Some(normalized.as_str())
    {
        *guard = Some(normalized);
    }
}

/// Inspects any media/avatar URL returned by the Iris server at runtime and derives
/// the companion `https://item.<cdn_root>/dw` base URL automatically when a matching
/// CDN host is observed. Returns `Some(base)` when newly discovered or updated.
pub fn register_media_cdn_from_url(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?.trim();
    let host_no_port = host.split(':').next()?.to_ascii_lowercase();
    let parts: Vec<&str> = host_no_port.split('.').filter(|s| !s.is_empty()).collect();
    if parts.len() < 3 {
        return None;
    }
    let root = format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1]);
    if !root.ends_with("cdn.net") {
        return None;
    }
    let base = format!("https://item.{root}/dw");
    if let Ok(mut guard) = discovered_cdn_lock().write() {
        if guard.as_deref() == Some(base.as_str()) {
            return None;
        }
        *guard = Some(base.clone());
        return Some(base);
    }
    None
}

/// Returns the active emoticon CDN base URL using precedence:
/// 1) `IRISCHAT_EMOTICON_CDN` environment variable
/// 2) User-configured `emoticon_cdn_url` in `AppConfig`
/// 3) Runtime-discovered (or cache-restored) CDN base from Iris media URLs
pub fn current_emoticon_cdn() -> Option<String> {
    if let Ok(env_val) = std::env::var("IRISCHAT_EMOTICON_CDN")
        && let Some(base) = normalize_cdn_base(&env_val)
    {
        return Some(base);
    }
    if let Ok(guard) = configured_cdn_lock().read()
        && let Some(base) = guard.as_ref()
    {
        return Some(base.clone());
    }
    if let Ok(guard) = discovered_cdn_lock().read()
        && let Some(base) = guard.as_ref()
    {
        return Some(base.clone());
    }
    None
}

/// Resolves an emoticon URL or relative asset path (e.g. `4444960.emot_017.webp`)
/// into a full HTTP(S) URL if either already absolute or an emoticon CDN base is known.
pub fn resolve_emoticon_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    let base = current_emoticon_cdn()?;
    Some(format!("{}/{}", base.trim_end_matches('/'), trimmed.trim_start_matches('/')))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomFilter {
    All,
    Regular,
    OpenChat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoomKind {
    DirectChat,
    MultiChat,
    MemoChat,
    PlusChat,
    OpenDirect,
    OpenMulti,
    Unknown(String),
}

impl RoomKind {
    pub fn from_db(type_str: Option<&str>, link_id: Option<i64>) -> Self {
        match type_str.unwrap_or("") {
            "OM" => Self::OpenMulti,
            "OD" => Self::OpenDirect,
            "DirectChat" => Self::DirectChat,
            "MultiChat" => Self::MultiChat,
            "MemoChat" => Self::MemoChat,
            "PlusChat" => Self::PlusChat,
            other => {
                if link_id.is_some() {
                    Self::OpenMulti
                } else if other.is_empty() {
                    Self::Unknown("".to_string())
                } else {
                    Self::Unknown(other.to_string())
                }
            }
        }
    }

    pub fn is_open_chat(&self) -> bool {
        matches!(self, Self::OpenDirect | Self::OpenMulti)
    }

    pub fn badge_label(&self) -> &'static str {
        match self {
            Self::OpenDirect | Self::OpenMulti => "오픈",
            Self::DirectChat => "1:1",
            Self::MultiChat => "그룹",
            Self::MemoChat => "나",
            Self::PlusChat => "채널",
            Self::Unknown(_) => "일반",
        }
    }

    pub fn matches_filter(&self, filter: RoomFilter, include_plus_in_regular: bool) -> bool {
        match filter {
            RoomFilter::All => true,
            RoomFilter::OpenChat => self.is_open_chat(),
            RoomFilter::Regular => {
                !self.is_open_chat()
                    && (include_plus_in_regular || !matches!(self, Self::PlusChat))
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomSummary {
    pub id: String,
    pub name: String,
    pub kind: RoomKind,
    pub link_id: Option<i64>,
    pub avatar_url: Option<String>,
    pub unread_count: u64,
    pub active_members_count: u64,
    pub last_message: String,
    pub last_updated_at: i64,
    #[serde(default)]
    pub last_log_id: i64,
    pub peer_user_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserProfile {
    pub user_id: i64,
    pub nickname: Option<String>,
    pub profile_image_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoItem {
    pub url: String,
    pub thumb_url: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotedMessage {
    pub src_log_id: Option<String>,
    pub src_user_id: Option<i64>,
    pub src_message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareButton {
    pub label: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareListItem {
    pub title: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareItemHeader {
    pub title: String,
    pub description: Option<String>,
    pub thumb_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareCard {
    pub is_sharp: bool,
    pub header_title: Option<String>,
    pub header_url: Option<String>,
    pub image_url: Option<String>,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    pub item_header: Option<ShareItemHeader>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub items: Vec<ShareListItem>,
    pub buttons_horizontal: bool,
    pub buttons: Vec<ShareButton>,
    pub source_name: Option<String>,
    pub source_icon_url: Option<String>,
    pub fallback_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MessageContent {
    Text(String),
    Photo(PhotoItem),
    MultiPhoto(Vec<PhotoItem>),
    ShareCard(Box<ShareCard>),
    Emoticon {
        url: Option<String>,
        alt: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        is_large: bool,
    },
    System(String),
    Deleted,
    Other { label: String, text: String },
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub log_id: i64,
    pub row_id: i64,
    pub room_id: String,
    pub room_name: Option<String>,
    pub user_id: i64,
    pub sender_name: String,
    pub created_at: i64,
    pub is_mine: bool,
    pub msg_type: i32,
    pub origin: String,
    pub is_deleted: bool,
    pub content: MessageContent,
    pub quote: Option<QuotedMessage>,
}

impl ChatMessage {
    pub fn preview_text(&self) -> String {
        match &self.content {
            MessageContent::Text(t) => first_line_preview(t, 80),
            MessageContent::Photo(_) => "사진을 보냈습니다".to_string(),
            MessageContent::MultiPhoto(items) => format!("사진 {}장을 보냈습니다", items.len()),
            MessageContent::ShareCard(card) => {
                if let Some(t) = card
                    .header_title
                    .as_deref()
                    .or_else(|| card.item_header.as_ref().map(|h| h.title.as_str()))
                    .or(card.title.as_deref())
                {
                    if card.is_sharp {
                        format!("#{t}")
                    } else {
                        first_line_preview(t, 80)
                    }
                } else {
                    first_line_preview(&card.fallback_text, 80)
                }
            }
            MessageContent::Emoticon { alt, text, .. } => {
                if let Some(t) = text.as_deref().filter(|s| !s.trim().is_empty()) {
                    format!("(이모티콘) {}", first_line_preview(t, 60))
                } else if alt.is_empty() {
                    "(이모티콘)".to_string()
                } else {
                    format!("({alt})")
                }
            }
            MessageContent::Deleted => "삭제된 메시지입니다".to_string(),
            MessageContent::System(s) => first_line_preview(s, 80),
            MessageContent::Other { label, text } => {
                if text.is_empty() {
                    label.clone()
                } else {
                    first_line_preview(text, 80)
                }
            }
        }
    }

    pub fn copyable_text(&self) -> Option<String> {
        match &self.content {
            MessageContent::Text(t) => Some(t.clone()),
            MessageContent::Other { text, .. } if !text.is_empty() => Some(text.clone()),
            MessageContent::Photo(p) => Some(p.url.clone()),
            MessageContent::ShareCard(c) => c
                .buttons
                .first()
                .and_then(|b| b.url.clone())
                .or_else(|| c.header_url.clone())
                .or_else(|| Some(c.fallback_text.clone())),
            MessageContent::Emoticon { text: Some(t), .. } if !t.is_empty() => Some(t.clone()),
            _ => None,
        }
    }

    pub fn primary_thumb_url(&self) -> Option<String> {
        match &self.content {
            MessageContent::Photo(p) => p.thumb_url.clone().or_else(|| Some(p.url.clone())),
            MessageContent::MultiPhoto(items) => items
                .first()
                .map(|p| p.thumb_url.clone().unwrap_or_else(|| p.url.clone())),
            MessageContent::ShareCard(c) => c.image_url.clone(),
            MessageContent::Emoticon { url: Some(u), .. } => resolve_emoticon_url(u),
            _ => None,
        }
    }
}

pub fn first_line_preview(text: &str, max_chars: usize) -> String {
    let cleaned = text.replace(['\r', '\n'], " ");
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut s: String = trimmed.chars().take(max_chars).collect();
        s.push('…');
        s
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessagesPage {
    pub items: Vec<ChatMessage>,
    pub next_cursor: Option<i64>,
    pub has_more: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerStatus {
    #[serde(default)]
    pub server_running: Option<bool>,
    #[serde(default)]
    pub db_observing: Option<bool>,
    #[serde(default)]
    pub bot_id: Option<i64>,
    #[serde(default)]
    pub bot_id_resolved: Option<bool>,
    #[serde(default)]
    pub bot_name: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub ws_subscribers: Option<i64>,
    #[serde(default)]
    pub sqlcipher: Option<SqlCipherStatus>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SqlCipherStatus {
    #[serde(default)]
    pub loaded: bool,
    #[serde(default)]
    pub crypto_database_readable: Option<bool>,
    #[serde(default)]
    pub crypto_user_database_readable: Option<bool>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub id: i64,
    pub preview: String,
    #[serde(default)]
    pub chat_id: Option<String>,
    #[serde(default)]
    pub room_id: Option<i64>,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub type_name: Option<String>,
    #[serde(default)]
    pub room_name: Option<String>,
    #[serde(default)]
    pub sender_name: Option<String>,
}

impl SearchHit {
    pub fn resolved_room_id(&self) -> Option<String> {
        self.chat_id
            .clone()
            .or_else(|| self.room_id.map(|id| id.to_string()))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplyRequest {
    #[serde(rename = "type")]
    pub kind: String,
    pub room: String,
    pub data: Value,
    #[serde(rename = "threadId", skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
}

impl ReplyRequest {
    pub fn text(room: impl Into<String>, text: impl Into<String>, thread_id: Option<String>) -> Self {
        Self {
            kind: "text".to_string(),
            room: room.into(),
            data: Value::String(text.into()),
            thread_id,
        }
    }

    pub fn images(room: impl Into<String>, items: Vec<(String, Vec<u8>)>) -> Option<Self> {
        if items.is_empty() {
            return None;
        }
        if items.len() == 1 {
            let (name, bytes) = &items[0];
            Some(Self {
                kind: "image".to_string(),
                room: room.into(),
                data: json!({
                    "name": name,
                    "b64": B64.encode(bytes),
                }),
                thread_id: None,
            })
        } else {
            let arr: Vec<Value> = items
                .into_iter()
                .map(|(name, bytes)| {
                    json!({
                        "name": name,
                        "b64": B64.encode(bytes),
                    })
                })
                .collect();
            Some(Self {
                kind: "image_multiple".to_string(),
                room: room.into(),
                data: Value::Array(arr),
                thread_id: None,
            })
        }
    }
}

pub fn base_type(raw_type: i32) -> i32 {
    raw_type & !OPEN_CHAT_BIT
}

pub fn parse_frame(frame: &Value, bot_id: i64) -> Option<ChatMessage> {
    let raw = frame.get("json")?;
    let room_id = val_as_string(raw.get("chat_id"))?;
    let row_id = val_as_i64(raw.get("_id")).unwrap_or(0);
    let log_id = val_as_i64(raw.get("id")).unwrap_or(row_id);
    let user_id = val_as_i64(raw.get("user_id")).unwrap_or(0);
    let msg_type = val_as_i64(raw.get("type")).unwrap_or(1) as i32;
    let created_at = val_as_i64(raw.get("created_at")).unwrap_or(0);
    let deleted_at = val_as_i64(raw.get("deleted_at")).unwrap_or(0);

    let v_str = val_as_string(raw.get("v")).unwrap_or_default();
    let v_json: Value = serde_json::from_str(&v_str).unwrap_or(Value::Null);
    let origin = v_json
        .get("origin")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let v_is_mine = v_json
        .get("isMine")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let is_mine = v_is_mine || (bot_id > 0 && user_id == bot_id) || origin == "WRITE";

    let raw_msg = frame
        .get("msg")
        .and_then(Value::as_str)
        .or_else(|| raw.get("message").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();

    let room_name = frame
        .get("room")
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let sender_name = frame
        .get("sender")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            if is_mine {
                "나".to_string()
            } else {
                format!("사용자 {user_id}")
            }
        });

    let att_str = val_as_string(raw.get("attachment")).unwrap_or_default();
    let att_json: Value = serde_json::from_str(&att_str).unwrap_or(Value::Null);

    let is_deletion_origin = origin == "SYNCDLMSG" || origin == "SYNCMODMSG";
    let is_deleted = is_deletion_origin || deleted_at > 0;

    let quote = parse_quote(&att_json);
    let content = parse_content(msg_type, &origin, is_deleted, &raw_msg, &att_json);

    Some(ChatMessage {
        log_id,
        row_id,
        room_id,
        room_name,
        user_id,
        sender_name,
        created_at,
        is_mine,
        msg_type,
        origin,
        is_deleted,
        content,
        quote,
    })
}

fn parse_quote(att: &Value) -> Option<QuotedMessage> {
    let src_log_id = att.get("src_logId").and_then(val_as_opt_string).filter(|s| !s.is_empty());
    let src_message = att
        .get("src_message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let src_user_id = att.get("src_userId").and_then(val_as_opt_i64);

    if src_log_id.is_some() || !src_message.is_empty() {
        Some(QuotedMessage {
            src_log_id,
            src_user_id,
            src_message: if src_message.is_empty() {
                "메시지에 답장".to_string()
            } else {
                src_message
            },
        })
    } else {
        None
    }
}

fn parse_content(
    msg_type: i32,
    origin: &str,
    is_deleted: bool,
    raw_msg: &str,
    att: &Value,
) -> MessageContent {
    if is_deleted {
        return MessageContent::Deleted;
    }

    let bt = base_type(msg_type);

    // Feed / system events (type 0 or non-message origins like NEWMEM/DELMEM/FEED)
    if bt == 0
        || (!origin.is_empty()
            && !matches!(
                origin,
                "MSG" | "WRITE" | "POST" | "MCHATLOGS" | "SYNCMSG" | "SYNCREWR" | "CHATINFO"
            ))
    {
        return MessageContent::System(format_system_message(raw_msg, origin));
    }

    match bt {
        1 | 26 => MessageContent::Text(raw_msg.to_string()),
        2 => {
            if let Some(url) = att.get("url").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                register_media_cdn_from_url(url);
                let thumb_url = att
                    .get("thumbnailUrl")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(|u| {
                        register_media_cdn_from_url(u);
                        u.to_string()
                    });
                let width = att.get("w").and_then(Value::as_u64).map(|v| v as u32);
                let height = att.get("h").and_then(Value::as_u64).map(|v| v as u32);
                MessageContent::Photo(PhotoItem {
                    url: url.to_string(),
                    thumb_url,
                    width,
                    height,
                })
            } else {
                MessageContent::Other {
                    label: "사진".to_string(),
                    text: raw_msg.to_string(),
                }
            }
        }
        27 => {
            let urls = att
                .get("imageUrls")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let thumbs = att
                .get("thumbnailUrls")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let widths = att
                .get("wl")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let heights = att
                .get("hl")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();

            let items: Vec<PhotoItem> = urls
                .iter()
                .enumerate()
                .filter_map(|(i, u)| {
                    let url = u.as_str()?.to_string();
                    if url.is_empty() {
                        return None;
                    }
                    register_media_cdn_from_url(&url);
                    let thumb_url = thumbs
                        .get(i)
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(|t| {
                            register_media_cdn_from_url(t);
                            t.to_string()
                        });
                    let width = widths.get(i).and_then(Value::as_u64).map(|v| v as u32);
                    let height = heights.get(i).and_then(Value::as_u64).map(|v| v as u32);
                    Some(PhotoItem {
                        url,
                        thumb_url,
                        width,
                        height,
                    })
                })
                .collect();

            if items.is_empty() {
                MessageContent::Other {
                    label: "사진 묶음".to_string(),
                    text: raw_msg.to_string(),
                }
            } else {
                MessageContent::MultiPhoto(items)
            }
        }
        12 | 20 | 22 | 25 => {
            let path = att
                .get("path")
                .and_then(Value::as_str)
                .or_else(|| att.get("url").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty());
            // Keep the resolved URL if a CDN base is already known; otherwise preserve
            // the relative path so the UI/media loader can resolve it as soon as the CDN
            // base is discovered from room/profile/photo URLs.
            let url = path.map(|p| resolve_emoticon_url(p).unwrap_or_else(|| p.to_string()));
            let alt = att
                .get("alt")
                .and_then(Value::as_str)
                .or_else(|| att.get("name").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("이모티콘")
                .to_string();
            let trimmed_msg = raw_msg.trim();
            let text = if !trimmed_msg.is_empty()
                && trimmed_msg != "(이모티콘)"
                && trimmed_msg != alt
            {
                Some(raw_msg.to_string())
            } else {
                None
            };
            let att_w = att.get("width").and_then(val_as_opt_i64).unwrap_or(0);
            let att_h = att.get("height").and_then(val_as_opt_i64).unwrap_or(0);
            let is_large = bt == 25 || att_w >= 500 || att_h >= 500;
            MessageContent::Emoticon {
                url,
                alt,
                text,
                is_large,
            }
        }
        3 => MessageContent::Other {
            label: "동영상".to_string(),
            text: raw_msg.to_string(),
        },
        5 => MessageContent::Other {
            label: "음성 메시지".to_string(),
            text: raw_msg.to_string(),
        },
        6 | 18 => MessageContent::Other {
            label: "파일".to_string(),
            text: att
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(raw_msg)
                .to_string(),
        },
        71 | 72 => {
            if let Some(card) = parse_share_card(att, raw_msg) {
                MessageContent::ShareCard(Box::new(card))
            } else {
                MessageContent::Other {
                    label: "공유".to_string(),
                    text: raw_msg.to_string(),
                }
            }
        }
        _ => {
            if raw_msg.is_empty() {
                MessageContent::Other {
                    label: format!("메시지 (type {bt})"),
                    text: String::new(),
                }
            } else {
                MessageContent::Text(raw_msg.to_string())
            }
        }
    }
}

fn extract_link_url(obj: Option<&Value>) -> Option<String> {
    let l = obj?;
    for key in ["LPC", "LMO", "LA", "LI", "LCA", "LCI"] {
        if let Some(u) = l.get(key).and_then(Value::as_str).map(str::trim)
            && (u.starts_with("http://") || u.starts_with("https://"))
        {
            return Some(u.to_string());
        }
    }
    None
}

fn parse_share_card(att: &Value, fallback_msg: &str) -> Option<ShareCard> {
    let c = att.get("C")?;
    let p = att.get("P");

    let is_sharp = p
        .and_then(|v| v.get("SID"))
        .and_then(Value::as_str)
        .map(|s| s == "sharp")
        .unwrap_or(false)
        || fallback_msg.starts_with("샵검색:");

    let header_title = c
        .get("HD")
        .and_then(|hd| hd.get("TD"))
        .and_then(|td| td.get("T"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let header_url = extract_link_url(c.get("HD").and_then(|hd| hd.get("L")))
        .or_else(|| extract_link_url(p.and_then(|v| v.get("L"))))
        .or_else(|| {
            p.and_then(|v| v.get("DID"))
                .and_then(Value::as_str)
                .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
                .map(ToString::to_string)
        });

    let first_th = c
        .get("THL")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|el| el.get("TH"));
    let image_url = first_th
        .and_then(|th| th.get("THU"))
        .and_then(Value::as_str)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        .map(|s| {
            register_media_cdn_from_url(s);
            s.to_string()
        });
    let image_width = first_th
        .and_then(|th| th.get("W"))
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let image_height = first_th
        .and_then(|th| th.get("H"))
        .and_then(Value::as_u64)
        .map(|v| v as u32);

    let ti_td = c.get("TI").and_then(|ti| ti.get("TD"));
    let title = ti_td
        .and_then(|td| td.get("T"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let description = ti_td
        .and_then(|td| td.get("D"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let items: Vec<ShareListItem> = c
        .get("ITL")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let td = item.get("TD")?;
                    let t = td.get("T").and_then(Value::as_str)?.trim();
                    if t.is_empty() {
                        return None;
                    }
                    let d = td
                        .get("D")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    Some(ShareListItem {
                        title: t.to_string(),
                        description: d,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let buttons: Vec<ShareButton> = c
        .get("BUL")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|b| {
                    let label = b
                        .get("BU")
                        .and_then(|bu| bu.get("T"))
                        .and_then(Value::as_str)?
                        .trim();
                    if label.is_empty() {
                        return None;
                    }
                    let url = extract_link_url(b.get("L")).or_else(|| header_url.clone());
                    Some(ShareButton {
                        label: label.to_string(),
                        url,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let item_header = c.get("IMT").and_then(|imt| {
        let td = imt.get("TD")?;
        let t = td
            .get("T")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let d = td
            .get("D")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let thu = imt
            .get("THU")
            .and_then(Value::as_str)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            .map(ToString::to_string);
        Some(ShareItemHeader {
            title: t.to_string(),
            description: d,
            thumb_url: thu,
        })
    });

    let buttons_horizontal = c.get("BUT").and_then(Value::as_i64).unwrap_or(1) == 0;

    let source_name = p
        .and_then(|v| v.get("SNM"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let source_icon_url = p
        .and_then(|v| v.get("SIC"))
        .and_then(Value::as_str)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        .map(ToString::to_string);

    if header_title.is_none()
        && item_header.is_none()
        && title.is_none()
        && description.is_none()
        && image_url.is_none()
        && items.is_empty()
        && buttons.is_empty()
    {
        return None;
    }

    Some(ShareCard {
        is_sharp,
        header_title,
        header_url,
        image_url,
        image_width,
        image_height,
        item_header,
        title,
        description,
        items,
        buttons_horizontal,
        buttons,
        source_name,
        source_icon_url,
        fallback_text: fallback_msg.to_string(),
    })
}

fn format_system_message(raw_msg: &str, origin: &str) -> String {
    if let Ok(obj) = serde_json::from_str::<Value>(raw_msg) {
        let feed_type = obj.get("feedType").and_then(Value::as_i64).unwrap_or(-1);
        match feed_type {
            14 => return "메시지가 삭제되었습니다".to_string(),
            4 => {
                if let Some(members) = obj.get("members").and_then(Value::as_array) {
                    let names: Vec<&str> = members
                        .iter()
                        .filter_map(|m| m.get("nickName").and_then(Value::as_str))
                        .collect();
                    if !names.is_empty() {
                        return format!("{}님이 들어왔습니다", names.join(", "));
                    }
                }
                return "새 멤버가 입장했습니다".to_string();
            }
            2 => {
                if let Some(member) = obj
                    .get("member")
                    .and_then(|m| m.get("nickName"))
                    .and_then(Value::as_str)
                {
                    return format!("{member}님이 나갔습니다");
                }
                return "멤버가 퇴장했습니다".to_string();
            }
            _ => {}
        }
    }
    if !raw_msg.is_empty() && !raw_msg.starts_with('{') {
        raw_msg.to_string()
    } else if !origin.is_empty() {
        format!("시스템 이벤트 ({origin})")
    } else {
        "시스템 알림".to_string()
    }
}

pub fn val_as_string(v: Option<&Value>) -> Option<String> {
    v.and_then(val_as_opt_string)
}

pub fn val_as_opt_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub fn val_as_i64(v: Option<&Value>) -> Option<i64> {
    v.and_then(val_as_opt_i64)
}

pub fn val_as_opt_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.parse::<i64>().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_kind_classification() {
        assert_eq!(RoomKind::from_db(Some("OM"), Some(123)), RoomKind::OpenMulti);
        assert_eq!(RoomKind::from_db(Some("OD"), Some(456)), RoomKind::OpenDirect);
        assert_eq!(RoomKind::from_db(Some("DirectChat"), None), RoomKind::DirectChat);
        assert_eq!(RoomKind::from_db(Some("MultiChat"), None), RoomKind::MultiChat);
        assert_eq!(RoomKind::from_db(Some("PlusChat"), None), RoomKind::PlusChat);

        assert!(RoomKind::OpenMulti.matches_filter(RoomFilter::OpenChat, true));
        assert!(!RoomKind::OpenMulti.matches_filter(RoomFilter::Regular, true));
        assert!(RoomKind::DirectChat.matches_filter(RoomFilter::Regular, true));
        assert!(!RoomKind::DirectChat.matches_filter(RoomFilter::OpenChat, true));
        assert!(RoomKind::PlusChat.matches_filter(RoomFilter::Regular, true));
        assert!(!RoomKind::PlusChat.matches_filter(RoomFilter::Regular, false));
        assert!(RoomKind::PlusChat.matches_filter(RoomFilter::All, false));
    }

    #[test]
    fn parse_text_and_is_mine() {
        let frame = json!({
            "msg": "안녕하세요",
            "room": "테스트방",
            "sender": "Iris",
            "json": {
                "_id": "100",
                "id": "3987707298589882369",
                "type": "1",
                "chat_id": "18398338829933617",
                "user_id": "422174234",
                "message": "안녕하세요",
                "attachment": "{}",
                "created_at": "1796308954",
                "deleted_at": "0",
                "v": "{\"origin\":\"WRITE\",\"isMine\":true,\"enc\":31}"
            }
        });
        let msg = parse_frame(&frame, 422174234).expect("should parse");
        assert!(msg.is_mine);
        assert_eq!(msg.log_id, 3987707298589882369);
        assert_eq!(msg.content, MessageContent::Text("안녕하세요".to_string()));
    }

    #[test]
    fn parse_photo_and_quote() {
        let photo_frame = json!({
            "msg": "사진",
            "room": "방",
            "sender": "유저",
            "json": {
                "_id": "101",
                "id": "1010",
                "type": "2",
                "chat_id": "123",
                "user_id": "999",
                "message": "사진",
                "attachment": "{\"url\":\"https://example.com/a.png\",\"thumbnailUrl\":\"https://example.com/t.png\",\"w\":800,\"h\":600}",
                "created_at": "1796308954",
                "deleted_at": "0",
                "v": "{\"origin\":\"MSG\",\"isMine\":false}"
            }
        });
        let photo_msg = parse_frame(&photo_frame, 422174234).unwrap();
        assert!(!photo_msg.is_mine);
        match photo_msg.content {
            MessageContent::Photo(p) => {
                assert_eq!(p.url, "https://example.com/a.png");
                assert_eq!(p.thumb_url.as_deref(), Some("https://example.com/t.png"));
            }
            other => panic!("expected Photo, got {other:?}"),
        }

        let quote_frame = json!({
            "msg": "동의합니다",
            "room": "방",
            "sender": "유저2",
            "json": {
                "_id": "102",
                "id": "1020",
                "type": "26",
                "chat_id": "123",
                "user_id": "888",
                "message": "동의합니다",
                "attachment": "{\"src_logId\":1010,\"src_userId\":999,\"src_message\":\"원본 메시지\"}",
                "created_at": "1796308960",
                "deleted_at": "0",
                "v": "{\"origin\":\"MSG\",\"isMine\":false}"
            }
        });
        let quote_msg = parse_frame(&quote_frame, 422174234).unwrap();
        let quote = quote_msg.quote.expect("should parse quote");
        assert_eq!(quote.src_log_id.as_deref(), Some("1010"));
        assert_eq!(quote.src_message, "원본 메시지");
    }

    #[test]
    fn reply_payload_serialization() {
        let req = ReplyRequest::text("12345", "hello", Some("9999".to_string()));
        let val = serde_json::to_value(&req).unwrap();
        assert_eq!(val["type"], "text");
        assert_eq!(val["room"], "12345");
        assert_eq!(val["data"], "hello");
        assert_eq!(val["threadId"], "9999");

        let img_req = ReplyRequest::images("12345", vec![("pic.png".into(), vec![1, 2, 3])]).unwrap();
        let img_val = serde_json::to_value(&img_req).unwrap();
        assert_eq!(img_val["type"], "image");
        assert_eq!(img_val["data"]["name"], "pic.png");
        assert_eq!(img_val["data"]["b64"], "AQID");

        let multi_req = ReplyRequest::images(
            "12345",
            vec![("a.png".into(), vec![1]), ("b.png".into(), vec![2])],
        )
        .unwrap();
        let multi_val = serde_json::to_value(&multi_req).unwrap();
        assert_eq!(multi_val["type"], "image_multiple");
        assert_eq!(multi_val["data"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn parse_share_card_payloads() {
        let share_frame = json!({
            "msg": "샵검색: #미국 환율",
            "room": "방",
            "sender": "돌다리",
            "json": {
                "_id": "200",
                "id": "2000",
                "type": "71",
                "chat_id": "123",
                "user_id": "777",
                "message": "샵검색: #미국 환율",
                "attachment": "{\"P\":{\"SID\":\"sharp\"},\"C\":{\"HD\":{\"TD\":{\"T\":\"미국 환율\"}},\"TI\":{\"TD\":{\"T\":\"1달러\\n = 1,321.70원\",\"D\":\"USD→KRW 하나은행\"}},\"BUL\":[{\"BU\":{\"T\":\"검색 결과 더보기\"},\"L\":{\"LPC\":\"https://search.daum.net/search?q=1\"}}]}}",
                "created_at": "1796311224",
                "deleted_at": "0",
                "v": "{\"origin\":\"MSG\",\"isMine\":false}"
            }
        });
        let msg = parse_frame(&share_frame, 422174234).unwrap();
        match msg.content {
            MessageContent::ShareCard(card) => {
                assert!(card.is_sharp);
                assert_eq!(card.header_title.as_deref(), Some("미국 환율"));
                assert_eq!(card.title.as_deref(), Some("1달러\n = 1,321.70원"));
                assert_eq!(card.description.as_deref(), Some("USD→KRW 하나은행"));
                assert_eq!(card.buttons.len(), 1);
                assert_eq!(card.buttons[0].label, "검색 결과 더보기");
                assert_eq!(
                    card.buttons[0].url.as_deref(),
                    Some("https://search.daum.net/search?q=1")
                );
            }
            other => panic!("expected ShareCard, got {other:?}"),
        }

        let feed_v2 = json!({
            "msg": "메시지",
            "room": "방",
            "sender": "SampleBot",
            "json": {
                "_id": "201",
                "id": "2001",
                "type": "71",
                "chat_id": "123",
                "user_id": "777",
                "message": "메시지",
                "attachment": "{\"P\":{\"SNM\":\"SampleBot\",\"SIC\":\"https://example.com/icon.jpg\"},\"C\":{\"THL\":[{\"TH\":{\"THU\":\"https://example.com/banner.jpg\",\"W\":420,\"H\":200}}],\"IMT\":{\"TD\":{\"T\":\"Alex\",\"D\":\"UID 100001\"},\"THU\":\"https://example.com/av.png\"},\"ITL\":[{\"TD\":{\"T\":\"레벨\",\"D\":\"60Lv\"}},{\"TD\":{\"T\":\"기록\",\"D\":\"258초\"}}],\"BUT\":0,\"BUL\":[{\"BU\":{\"T\":\"프로필\"},\"L\":{\"LPC\":\"https://example.com/profile\"}},{\"BU\":{\"T\":\"상세\"},\"L\":{\"LPC\":\"https://example.com/detail\"}}]}}",
                "created_at": "1796312884",
                "deleted_at": "0",
                "v": "{\"origin\":\"MSG\",\"isMine\":false}"
            }
        });
        let msg2 = parse_frame(&feed_v2, 999999).unwrap();
        match msg2.content {
            MessageContent::ShareCard(card) => {
                let imt = card.item_header.expect("should parse IMT");
                assert_eq!(imt.title, "Alex");
                assert_eq!(imt.description.as_deref(), Some("UID 100001"));
                assert_eq!(imt.thumb_url.as_deref(), Some("https://example.com/av.png"));
                assert_eq!(card.items.len(), 2);
                assert!(card.buttons_horizontal);
                assert_eq!(card.buttons.len(), 2);
                assert_eq!(card.source_name.as_deref(), Some("SampleBot"));
                assert_eq!(card.source_icon_url.as_deref(), Some("https://example.com/icon.jpg"));
            }
            other => panic!("expected ShareCard Feed v2, got {other:?}"),
        }
    }

    #[test]
    fn parse_emoticons_all_types_and_cdn_discovery() {
        let discovered = register_media_cdn_from_url("https://open.examplecdn.net/room/avatar.png");
        assert_eq!(discovered.as_deref(), Some("https://item.examplecdn.net/dw"));
        assert_eq!(
            resolve_emoticon_url("4444960.emot_017.webp").as_deref(),
            Some("https://item.examplecdn.net/dw/4444960.emot_017.webp")
        );

        let emo12 = json!({
            "msg": "같이 보낸 텍스트",
            "room": "방",
            "sender": "유저",
            "json": {
                "_id": "301",
                "id": "3001",
                "type": "12",
                "chat_id": "123",
                "user_id": "777",
                "message": "같이 보낸 텍스트",
                "attachment": "{\"path\":\"2221409.emot_028.png\",\"alt\":\"스티커\"}",
                "created_at": "1796312900",
                "deleted_at": "0",
                "v": "{\"origin\":\"MSG\",\"isMine\":false}"
            }
        });
        let m12 = parse_frame(&emo12, 999).unwrap();
        match m12.content {
            MessageContent::Emoticon {
                url,
                alt,
                text,
                is_large,
            } => {
                assert_eq!(
                    url.as_deref(),
                    Some("https://item.examplecdn.net/dw/2221409.emot_028.png")
                );
                assert_eq!(alt, "스티커");
                assert_eq!(text.as_deref(), Some("같이 보낸 텍스트"));
                assert!(!is_large);
            }
            other => panic!("expected Emoticon, got {other:?}"),
        }

        let emo25 = json!({
            "msg": "",
            "room": "방",
            "sender": "유저",
            "json": {
                "_id": "302",
                "id": "3002",
                "type": "16409",
                "chat_id": "123",
                "user_id": "777",
                "message": "",
                "attachment": "{\"path\":\"9000639.emot_001.webp\",\"width\":540,\"height\":540,\"alt\":\"큰 이모티콘\"}",
                "created_at": "1796312901",
                "deleted_at": "0",
                "v": "{\"origin\":\"MSG\",\"isMine\":false}"
            }
        });
        let m25 = parse_frame(&emo25, 999).unwrap();
        match m25.content {
            MessageContent::Emoticon {
                url,
                text,
                is_large,
                ..
            } => {
                assert_eq!(
                    url.as_deref(),
                    Some("https://item.examplecdn.net/dw/9000639.emot_001.webp")
                );
                assert!(text.is_none());
                assert!(is_large);
            }
            other => panic!("expected large Emoticon, got {other:?}"),
        }
    }
}
