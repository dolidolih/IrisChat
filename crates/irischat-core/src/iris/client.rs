use crate::config::normalize_base_url;
use crate::iris::models::*;
use anyhow::{Context, Result, anyhow};
use futures_util::stream::{self, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct IrisClient {
    base_url: String,
    http: reqwest::Client,
}

#[derive(Debug, Deserialize)]
struct RoomListResponse {
    #[serde(default)]
    rooms: Vec<SimpleRoom>,
}

#[derive(Debug, Deserialize)]
struct SimpleRoom {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BulkQueryResponse {
    #[serde(default)]
    data: Vec<Vec<HashMap<String, Option<String>>>>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PayloadResponse {
    #[serde(default)]
    payload: Value,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    hits: Vec<SearchHit>,
    #[serde(default)]
    error: Option<String>,
}

impl IrisClient {
    pub fn new(base_url: &str) -> Result<Self> {
        let normalized = normalize_base_url(base_url);
        if normalized.is_empty() {
            return Err(anyhow!("Iris 서버 URL이 설정되어 있지 않습니다"));
        }
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self {
            base_url: normalized,
            http,
        })
    }

    pub fn ws_url(&self) -> String {
        if let Some(rest) = self.base_url.strip_prefix("https://") {
            format!("wss://{rest}/ws")
        } else if let Some(rest) = self.base_url.strip_prefix("http://") {
            format!("ws://{rest}/ws")
        } else {
            format!("ws://{}/ws", self.base_url)
        }
    }

    pub async fn get_status(&self) -> Result<ServerStatus> {
        let url = format!("{}/process-status", self.base_url);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("Iris 서버에 연결할 수 없습니다 ({url})"))?;
        if !resp.status().is_success() {
            return Err(anyhow!("HTTP {} from /process-status", resp.status()));
        }
        let status: ServerStatus = resp.json().await?;
        Ok(status)
    }

    /// Fetches rooms by merging `GET /rooms?limit=100` (which resolves SQLCipher user names)
    /// with a read-only `POST /query` bulk SELECT for room types, open_link icons, unread counts,
    /// last messages, and our own per-room open profiles (`db2.open_profile`).
    pub async fn fetch_rooms_and_own_profiles(
        &self,
        bot_id: i64,
    ) -> Result<(Vec<RoomSummary>, HashMap<i64, UserProfile>)> {
        let rooms_url = format!("{}/rooms?limit=100", self.base_url);
        let query_url = format!("{}/query", self.base_url);

        let rooms_fut = self.http.get(&rooms_url).send();
        let bulk_body = json!({
            "queries": [
                {
                    "query": "SELECT r.id, r.type, r.link_id, r.active_member_ids, r.active_members_count, r.unread_count, r.last_updated_at, r.last_log_id, r.private_meta, r.meta, l.name AS open_name, l.image_url AS open_image_url FROM chat_rooms r LEFT JOIN db2.open_link l ON r.link_id = l.id WHERE r.last_log_id IS NOT NULL ORDER BY r.last_updated_at DESC LIMIT 100",
                    "bind": []
                },
                {
                    "query": "SELECT l.chat_id, l.user_id, l.type, l.message, l.v, l.created_at FROM chat_logs l INNER JOIN chat_rooms r ON l.id = r.last_log_id WHERE r.last_log_id IS NOT NULL",
                    "bind": []
                },
                {
                    "query": "SELECT link_id, user_id, nickname, profile_image_url FROM db2.open_profile WHERE user_id = ?",
                    "bind": [bot_id.to_string()]
                }
            ]
        });
        let query_fut = self.http.post(&query_url).json(&bulk_body).send();

        let (rooms_res, query_res) = tokio::join!(rooms_fut, query_fut);

        let simple_rooms: Vec<SimpleRoom> = match rooms_res {
            Ok(resp) if resp.status().is_success() => resp
                .json::<RoomListResponse>()
                .await
                .map(|r| r.rooms)
                .unwrap_or_default(),
            _ => Vec::new(),
        };

        let mut resolved_names: HashMap<String, String> = HashMap::new();
        for sr in &simple_rooms {
            if let Some(name) = sr.name.as_ref().filter(|n| !n.trim().is_empty()) {
                resolved_names.insert(sr.id.clone(), name.clone());
            }
        }

        let bulk: BulkQueryResponse = match query_res {
            Ok(resp) if resp.status().is_success() => resp.json().await?,
            Ok(resp) => return Err(anyhow!("HTTP {} from /query", resp.status())),
            Err(e) => return Err(e.into()),
        };

        if let Some(err) = bulk.error {
            return Err(anyhow!("Iris /query error: {err}"));
        }

        let room_rows = bulk.data.first().cloned().unwrap_or_default();
        let last_msg_rows = bulk.data.get(1).cloned().unwrap_or_default();
        let own_profile_rows = bulk.data.get(2).cloned().unwrap_or_default();

        // Map chat_id -> last message preview
        let mut last_msg_map: HashMap<String, String> = HashMap::new();
        for row in last_msg_rows {
            if let Some(chat_id) = row.get("chat_id").and_then(|v| v.clone()) {
                let msg_type = row
                    .get("type")
                    .and_then(|v| v.as_deref())
                    .and_then(|s| s.parse::<i32>().ok())
                    .unwrap_or(1);
                let text = row
                    .get("message")
                    .and_then(|v| v.clone())
                    .unwrap_or_default();
                let preview = match base_type(msg_type) {
                    2 => "사진".to_string(),
                    27 => "사진 묶음".to_string(),
                    12 | 20 | 22 | 25 => "(이모티콘)".to_string(),
                    3 => "동영상".to_string(),
                    5 => "음성 메시지".to_string(),
                    6 => "파일".to_string(),
                    0 => String::new(),
                    _ => first_line_preview(&text, 60),
                };
                last_msg_map.insert(chat_id, preview);
            }
        }

        // Map link_id -> own open profile
        let mut own_profiles: HashMap<i64, UserProfile> = HashMap::new();
        for row in own_profile_rows {
            if let Some(link_id) = row
                .get("link_id")
                .and_then(|v| v.as_deref())
                .and_then(|s| s.parse::<i64>().ok())
            {
                let nickname = row
                    .get("nickname")
                    .and_then(|v| v.clone())
                    .filter(|s| !s.is_empty());
                let profile_image_url = row
                    .get("profile_image_url")
                    .and_then(|v| v.clone())
                    .filter(|s| !s.is_empty());
                if let Some(u) = profile_image_url.as_deref() {
                    register_media_cdn_from_url(u);
                }
                own_profiles.insert(
                    link_id,
                    UserProfile {
                        user_id: bot_id,
                        nickname,
                        profile_image_url,
                    },
                );
            }
        }

        let mut summaries = Vec::with_capacity(room_rows.len());
        let mut unnamed_group_indices: Vec<(usize, String, u64)> = Vec::new();
        for row in room_rows {
            let Some(id) = row.get("id").and_then(|v| v.clone()) else {
                continue;
            };
            let link_id = row
                .get("link_id")
                .and_then(|v| v.as_deref())
                .and_then(|s| s.parse::<i64>().ok());
            let type_str = row.get("type").and_then(|v| v.as_deref());
            let kind = RoomKind::from_db(type_str, link_id);

            let private_name = row
                .get("private_meta")
                .and_then(|v| v.as_deref())
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .and_then(|v| v.get("name").and_then(Value::as_str).map(str::trim).map(ToString::to_string))
                .filter(|s| !s.is_empty());
            let meta_raw = row.get("meta").and_then(|v| v.as_deref());
            let meta_name = meta_raw.and_then(parse_meta_room_name);
            let meta_image_url = meta_raw.and_then(parse_meta_room_image);
            let open_name = row
                .get("open_name")
                .and_then(|v| v.clone())
                .filter(|s| !s.trim().is_empty());

            let active_members_count = row
                .get("active_members_count")
                .and_then(|v| v.as_deref())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);

            let needs_group_member_names =
                matches!(kind, RoomKind::MultiChat) && private_name.is_none() && meta_name.is_none();

            let name = match &kind {
                RoomKind::MultiChat => private_name
                    .or(meta_name)
                    .or_else(|| resolved_names.get(&id).cloned())
                    .unwrap_or_else(|| format!("채팅방 {id}")),
                RoomKind::OpenDirect | RoomKind::OpenMulti => private_name
                    .or(open_name)
                    .or_else(|| resolved_names.get(&id).cloned())
                    .unwrap_or_else(|| format!("채팅방 {id}")),
                _ => private_name
                    .or_else(|| resolved_names.get(&id).cloned())
                    .or(meta_name)
                    .or(open_name)
                    .unwrap_or_else(|| format!("채팅방 {id}")),
            };

            let avatar_url = row
                .get("open_image_url")
                .and_then(|v| v.clone())
                .filter(|s| !s.is_empty())
                .or(meta_image_url);
            if let Some(u) = avatar_url.as_deref() {
                register_media_cdn_from_url(u);
            }
            let unread_count = row
                .get("unread_count")
                .and_then(|v| v.as_deref())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let last_updated_at = row
                .get("last_updated_at")
                .and_then(|v| v.as_deref())
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);
            let last_log_id = row
                .get("last_log_id")
                .and_then(|v| v.as_deref())
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);

            let peer_user_id = if !kind.is_open_chat() {
                row.get("active_member_ids")
                    .and_then(|v| v.as_deref())
                    .and_then(|raw| parse_first_non_bot_member(raw, bot_id))
            } else {
                None
            };

            let last_message = last_msg_map.remove(&id).unwrap_or_default();

            if needs_group_member_names {
                unnamed_group_indices.push((summaries.len(), id.clone(), active_members_count));
            }

            summaries.push(RoomSummary {
                id,
                name,
                kind,
                link_id,
                avatar_url,
                unread_count,
                active_members_count,
                last_message,
                last_updated_at,
                last_log_id,
                peer_user_id,
            });
        }

        // For general group chats (MultiChat) without a custom private_meta or meta title,
        // fetch member names concurrently so the room displays multiple participant names
        // (e.g., "A, B, C...") instead of just one member's name from `/rooms`.
        if !unnamed_group_indices.is_empty() {
            let resolved_group_names: Vec<(usize, Option<String>)> =
                stream::iter(unnamed_group_indices)
                    .map(|(idx, room_id, members_count)| async move {
                        let name = match self.fetch_room_members(&room_id, None).await {
                            Ok(members) => {
                                format_group_member_names(&members, bot_id, members_count)
                            }
                            Err(_) => None,
                        };
                        (idx, name)
                    })
                    .buffer_unordered(8)
                    .collect()
                    .await;

            for (idx, maybe_name) in resolved_group_names {
                if let Some(group_name) = maybe_name
                    && let Some(room) = summaries.get_mut(idx)
                {
                    room.name = group_name;
                }
            }
        }

        // If query returned nothing (e.g., older Iris build), fallback to /rooms list
        if summaries.is_empty() && !simple_rooms.is_empty() {
            for sr in simple_rooms {
                let updated = sr
                    .updated_at
                    .as_deref()
                    .and_then(|s| s.parse::<i64>().ok())
                    .unwrap_or(0);
                summaries.push(RoomSummary {
                    id: sr.id.clone(),
                    name: sr.name.unwrap_or_else(|| format!("채팅방 {}", sr.id)),
                    kind: RoomKind::Unknown(String::new()),
                    link_id: None,
                    avatar_url: None,
                    unread_count: 0,
                    active_members_count: 0,
                    last_message: String::new(),
                    last_updated_at: updated,
                    last_log_id: 0,
                    peer_user_id: None,
                });
            }
        }

        summaries.sort_by_key(|a| std::cmp::Reverse(a.last_updated_at));
        Ok((summaries, own_profiles))
    }

    /// Computes exact unread counts since each room's locally-saved `last_read_log_id`
    /// in a single bulk `/query` call — works even when Redroid's `unread_count` is stuck at `300+`.
    pub async fn count_unread_since(
        &self,
        room_cursors: &[(String, i64)],
        bot_id: i64,
    ) -> Result<HashMap<String, u64>> {
        if room_cursors.is_empty() {
            return Ok(HashMap::new());
        }
        let query_url = format!("{}/query", self.base_url);
        let queries: Vec<Value> = room_cursors
            .iter()
            .map(|(rid, after_log_id)| {
                json!({
                    "query": "SELECT COUNT(*) AS cnt FROM chat_logs WHERE chat_id = ? AND id > ? AND user_id != ? AND deleted_at = 0 AND type != 0",
                    "bind": [rid, after_log_id.to_string(), bot_id.to_string()]
                })
            })
            .collect();

        let resp = self
            .http
            .post(&query_url)
            .json(&json!({ "queries": queries }))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(anyhow!("HTTP {} from /query (unread count)", resp.status()));
        }
        let bulk: BulkQueryResponse = resp.json().await?;
        if let Some(err) = bulk.error {
            return Err(anyhow!("Iris unread /query error: {err}"));
        }

        let mut counts = HashMap::with_capacity(room_cursors.len());
        for (idx, (rid, _)) in room_cursors.iter().enumerate() {
            let cnt = bulk
                .data
                .get(idx)
                .and_then(|rows| rows.first())
                .and_then(|row| row.get("cnt"))
                .and_then(|v| v.as_deref())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            counts.insert(rid.clone(), cnt);
        }
        Ok(counts)
    }

    pub async fn fetch_messages(
        &self,
        room_id: &str,
        before: Option<i64>,
        limit: usize,
        bot_id: i64,
    ) -> Result<MessagesPage> {
        let mut url = format!("{}/chat/{room_id}/messages?limit={limit}", self.base_url);
        if let Some(cursor) = before {
            url.push_str(&format!("&before={cursor}"));
        }
        self.fetch_messages_from_url(&url, bot_id).await
    }

    pub async fn fetch_messages_around(
        &self,
        room_id: &str,
        around_id: i64,
        limit: usize,
        bot_id: i64,
    ) -> Result<MessagesPage> {
        let url = format!(
            "{}/chat/{room_id}/messages?around={around_id}&limit={limit}",
            self.base_url
        );
        self.fetch_messages_from_url(&url, bot_id).await
    }

    async fn fetch_messages_from_url(&self, url: &str, bot_id: i64) -> Result<MessagesPage> {
        let resp = self.http.get(url).send().await?;
        if !resp.status().is_success() {
            return Err(anyhow!("HTTP {} from {url}", resp.status()));
        }
        let body: PayloadResponse = resp.json().await?;
        if let Some(err) = body.error {
            return Err(anyhow!("Iris messages error: {err}"));
        }

        let items_arr = body
            .payload
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut items: Vec<ChatMessage> = items_arr
            .iter()
            .filter_map(|v| parse_frame(v, bot_id))
            .collect();

        // Iris returns DESC order (newest first); reverse to chronological (oldest -> newest)
        items.reverse();

        let next_cursor = body
            .payload
            .get("next_cursor")
            .and_then(val_as_opt_i64)
            .or_else(|| items.first().map(|m| m.log_id));
        let has_more = body
            .payload
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        Ok(MessagesPage {
            items,
            next_cursor,
            has_more,
        })
    }

    pub async fn fetch_message_by_id(
        &self,
        log_id: i64,
        bot_id: i64,
    ) -> Result<Option<ChatMessage>> {
        let url = format!("{}/chat/{log_id}", self.base_url);
        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            return Ok(None);
        }
        let body: PayloadResponse = resp.json().await?;
        if body.payload.is_null() {
            return Ok(None);
        }
        Ok(parse_frame(&body.payload, bot_id))
    }

    pub async fn fetch_own_open_profiles(&self, bot_id: i64) -> Result<HashMap<i64, UserProfile>> {
        if bot_id <= 0 {
            return Ok(HashMap::new());
        }
        let query_url = format!("{}/query", self.base_url);
        let body = json!({
            "query": "SELECT link_id, user_id, nickname, profile_image_url FROM db2.open_profile WHERE user_id = ?",
            "bind": [bot_id.to_string()]
        });
        let resp = self.http.post(&query_url).json(&body).send().await?;
        if !resp.status().is_success() {
            return Err(anyhow!("HTTP {} from /query (open_profile)", resp.status()));
        }
        let val: Value = resp.json().await?;
        let rows = val
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut own_profiles = HashMap::new();
        for row in rows {
            let Some(link_id) = row.get("link_id").and_then(val_as_opt_i64) else {
                continue;
            };
            let nickname = row
                .get("nickname")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let profile_image_url = row
                .get("profile_image_url")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    register_media_cdn_from_url(s);
                    s.to_string()
                });
            own_profiles.insert(
                link_id,
                UserProfile {
                    user_id: bot_id,
                    nickname,
                    profile_image_url,
                },
            );
        }
        Ok(own_profiles)
    }

    pub async fn fetch_room_members(
        &self,
        room_id: &str,
        link_id: Option<i64>,
    ) -> Result<Vec<UserProfile>> {
        // For OpenChat rooms, query db2.open_chat_member directly (with `enc` so Iris decrypts)
        // to avoid the 256-member cap on `/room/{id}/members` and always get fresh nicknames/avatars.
        if let Some(lid) = link_id
            && let Ok(members) = self.fetch_open_chat_members_by_link(lid).await
            && !members.is_empty()
        {
            return Ok(members);
        }

        let url = format!("{}/room/{room_id}/members", self.base_url);
        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            return Err(anyhow!("HTTP {} from {url}", resp.status()));
        }
        let body: PayloadResponse = resp.json().await?;
        let arr = body
            .payload
            .get("members")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut profiles = Vec::with_capacity(arr.len());
        for m in arr {
            let Some(user_id) = m.get("user_id").and_then(val_as_opt_i64) else {
                continue;
            };
            let nickname = m
                .get("nickname")
                .or_else(|| m.get("name"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let profile_image_url = m
                .get("profile_image_url")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    register_media_cdn_from_url(s);
                    s.to_string()
                });
            profiles.push(UserProfile {
                user_id,
                nickname,
                profile_image_url,
            });
        }
        Ok(profiles)
    }

    async fn fetch_open_chat_members_by_link(&self, link_id: i64) -> Result<Vec<UserProfile>> {
        let query_url = format!("{}/query", self.base_url);
        let body = json!({
            "query": "SELECT user_id, nickname, profile_image_url, enc FROM db2.open_chat_member WHERE link_id = ? ORDER BY _id DESC LIMIT 1000",
            "bind": [link_id.to_string()]
        });
        let resp = self.http.post(&query_url).json(&body).send().await?;
        if !resp.status().is_success() {
            return Err(anyhow!(
                "HTTP {} from /query (open_chat_member)",
                resp.status()
            ));
        }
        let val: Value = resp.json().await?;
        let rows = val
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut profiles = Vec::with_capacity(rows.len());
        let mut seen = std::collections::HashSet::with_capacity(rows.len());
        for row in rows {
            let Some(user_id) = row.get("user_id").and_then(val_as_opt_i64) else {
                continue;
            };
            if !seen.insert(user_id) {
                continue;
            }
            let nickname = row
                .get("nickname")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let profile_image_url = row
                .get("profile_image_url")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    register_media_cdn_from_url(s);
                    s.to_string()
                });
            profiles.push(UserProfile {
                user_id,
                nickname,
                profile_image_url,
            });
        }
        Ok(profiles)
    }

    pub async fn fetch_user_profile(&self, user_id: i64) -> Result<UserProfile> {
        let url = format!("{}/user/{user_id}", self.base_url);
        let resp = self.http.get(&url).send().await?;
        if !resp.status().is_success() {
            return Err(anyhow!("HTTP {} from {url}", resp.status()));
        }
        let body: PayloadResponse = resp.json().await?;
        let nickname = body
            .payload
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let profile_image_url = body
            .payload
            .get("profile_image_url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| {
                register_media_cdn_from_url(s);
                s.to_string()
            });
        Ok(UserProfile {
            user_id,
            nickname,
            profile_image_url,
        })
    }

    pub async fn search_messages(
        &self,
        query: &str,
        room_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchHit>> {
        let url = format!("{}/search", self.base_url);
        let mut body = json!({
            "query": query,
            "limit": limit,
        });
        if let Some(rid) = room_id.and_then(|r| r.parse::<i64>().ok()) {
            body["room"] = json!(rid);
        }
        let resp = self.http.post(&url).json(&body).send().await?;
        if !resp.status().is_success() {
            return Err(anyhow!("HTTP {} from /search", resp.status()));
        }
        let parsed: SearchResponse = resp.json().await?;
        if let Some(err) = parsed.error {
            return Err(anyhow!("Iris /search error: {err}"));
        }
        Ok(parsed.hits)
    }

    pub async fn send_text(
        &self,
        room_id: &str,
        text: &str,
        thread_id: Option<String>,
    ) -> Result<()> {
        let payload = ReplyRequest::text(room_id, text, thread_id);
        self.post_reply(&payload).await
    }

    pub async fn send_images(
        &self,
        room_id: &str,
        images: Vec<(String, Vec<u8>)>,
    ) -> Result<()> {
        let Some(payload) = ReplyRequest::images(room_id, images) else {
            return Ok(());
        };
        self.post_reply(&payload).await
    }

    async fn post_reply(&self, payload: &ReplyRequest) -> Result<()> {
        let url = format!("{}/reply", self.base_url);
        let resp = self.http.post(&url).json(payload).send().await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("전송 실패 (HTTP {status}): {text}"));
        }
        let val: Value = resp.json().await.unwrap_or(Value::Null);
        if val.get("success").and_then(Value::as_bool) == Some(false) {
            let msg = val
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(anyhow!("Iris 답장 실패: {msg}"));
        }
        Ok(())
    }
}

fn parse_first_non_bot_member(raw_json: &str, bot_id: i64) -> Option<i64> {
    let arr: Vec<i64> = serde_json::from_str(raw_json).ok()?;
    arr.into_iter().find(|&id| id != bot_id)
}

/// Extracts the group chat's title (`type == 3`) from Iris `chat_rooms.meta` JSON array.
fn parse_meta_room_name(meta_json: &str) -> Option<String> {
    let items: Vec<Value> = serde_json::from_str(meta_json).ok()?;
    for item in items {
        if item.get("type").and_then(Value::as_i64) == Some(3)
            && let Some(content) = item.get("content").and_then(Value::as_str)
        {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Extracts a custom group chat avatar URL (`type == 4`) from `chat_rooms.meta`.
fn parse_meta_room_image(meta_json: &str) -> Option<String> {
    let items: Vec<Value> = serde_json::from_str(meta_json).ok()?;
    for item in items {
        if item.get("type").and_then(Value::as_i64) == Some(4)
            && let Some(content) = item.get("content").and_then(Value::as_str)
            && let Ok(parsed) = serde_json::from_str::<Value>(content)
        {
            let url = parsed
                .get("imageUrl")
                .or_else(|| parsed.get("fullImageUrl"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"));
            if let Some(u) = url {
                return Some(u.to_string());
            }
        }
    }
    None
}

/// Builds a readable group chat title from member profiles (up to 3 names, plus `...` if more).
fn format_group_member_names(
    members: &[UserProfile],
    bot_id: i64,
    active_members_count: u64,
) -> Option<String> {
    const MAX_NAMES: usize = 3;
    let names: Vec<&str> = members
        .iter()
        .filter(|m| bot_id <= 0 || m.user_id != bot_id)
        .filter_map(|m| m.nickname.as_deref().map(str::trim))
        .filter(|s| !s.is_empty())
        .collect();

    if names.is_empty() {
        return None;
    }

    let shown_count = names.len().min(MAX_NAMES);
    let mut joined = names[..shown_count].join(", ");
    let other_members_total = active_members_count.saturating_sub(1) as usize;
    let has_more = names.len() > MAX_NAMES || other_members_total > shown_count;
    if has_more {
        joined.push_str("...");
    }
    Some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn start_mock_reply_server() -> (String, tokio::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::mpsc::channel(4);

        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16384];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let body = req.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                    let _ = tx.send(body).await;

                    let response = concat!(
                        "HTTP/1.1 200 OK\r\n",
                        "Content-Type: application/json\r\n",
                        "Content-Length: 39\r\n",
                        "Connection: close\r\n\r\n",
                        "{\"success\":true,\"message\":\"Enqueued\"}"
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });

        (format!("http://{addr}"), rx)
    }

    #[tokio::test]
    async fn mock_reply_text_and_images() {
        let (base_url, mut rx) = start_mock_reply_server().await;
        let client = IrisClient::new(&base_url).unwrap();

        client
            .send_text("123456", "테스트 메시지", Some("777".to_string()))
            .await
            .unwrap();
        let body: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(body["type"], "text");
        assert_eq!(body["room"], "123456");
        assert_eq!(body["data"], "테스트 메시지");
        assert_eq!(body["threadId"], "777");

        client
            .send_images("123456", vec![("clip.png".into(), vec![0x89, 0x50])])
            .await
            .unwrap();
        let img_body: Value = serde_json::from_str(&rx.recv().await.unwrap()).unwrap();
        assert_eq!(img_body["type"], "image");
        assert_eq!(img_body["data"]["name"], "clip.png");
    }

    #[test]
    fn parses_meta_room_name_and_image() {
        let meta = r#"[{"type":1,"content":"공지사항"},{"type":3,"content":"  개발자 모임  "},{"type":4,"content":"{\"imageUrl\":\"https://cdn.example.com/icon.jpg\"}"}]"#;
        assert_eq!(
            parse_meta_room_name(meta).as_deref(),
            Some("개발자 모임")
        );
        assert_eq!(
            parse_meta_room_image(meta).as_deref(),
            Some("https://cdn.example.com/icon.jpg")
        );

        let notice_only = r#"[{"type":1,"content":"Notice only"}]"#;
        assert_eq!(parse_meta_room_name(notice_only), None);
        assert_eq!(parse_meta_room_image(notice_only), None);
    }

    #[test]
    fn formats_group_member_names_cleanly() {
        let mk = |id: i64, name: &str| UserProfile {
            user_id: id,
            nickname: Some(name.to_string()),
            profile_image_url: None,
        };
        let bot = 999;

        assert_eq!(format_group_member_names(&[], bot, 1), None);

        let two = vec![mk(bot, "나"), mk(1, "철수"), mk(2, "영희")];
        assert_eq!(
            format_group_member_names(&two, bot, 3).as_deref(),
            Some("철수, 영희")
        );

        let three = vec![mk(1, "철수"), mk(2, "영희"), mk(3, "민수")];
        assert_eq!(
            format_group_member_names(&three, bot, 4).as_deref(),
            Some("철수, 영희, 민수")
        );

        let four = vec![mk(1, "문선미"), mk(2, "나야나"), mk(3, "HJ"), mk(4, "가보선")];
        assert_eq!(
            format_group_member_names(&four, bot, 5).as_deref(),
            Some("문선미, 나야나, HJ...")
        );

        // Fewer fetched than active_members_count - 1
        assert_eq!(
            format_group_member_names(&two, bot, 10).as_deref(),
            Some("철수, 영희...")
        );
    }

    /// Read-only integration test against a live Iris server (`IRISCHAT_URL` env or config.toml).
    /// Strictly NEVER calls `/reply` or any mutating endpoint.
    #[tokio::test]
    #[ignore]
    async fn live_readonly_iris_smoke_test() {
        let url = std::env::var("IRISCHAT_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| crate::config::AppConfig::load().iris_url);
        assert!(!url.is_empty(), "Set IRISCHAT_URL to run live smoke test");
        let client = IrisClient::new(&url).unwrap();
        let status = client.get_status().await.unwrap();
        assert_eq!(status.server_running, Some(true));
        let bot_id = status.bot_id.unwrap_or(0);
        assert!(bot_id > 0);

        let (rooms, own_profiles) = client.fetch_rooms_and_own_profiles(bot_id).await.unwrap();
        assert!(!rooms.is_empty(), "expected at least 1 room");
        assert!(
            rooms.iter().any(|r| r.kind.is_open_chat()),
            "expected at least 1 open chat"
        );
        assert!(
            rooms.iter().any(|r| !r.kind.is_open_chat()),
            "expected at least 1 regular chat"
        );
        assert!(!own_profiles.is_empty(), "expected own open profiles");

        let first_room = &rooms[0];
        let page1 = client
            .fetch_messages(&first_room.id, None, 20, bot_id)
            .await
            .unwrap();
        assert!(!page1.items.is_empty());

        if let Some(cursor) = page1.next_cursor
            && page1.has_more
        {
            let page2 = client
                .fetch_messages(&first_room.id, Some(cursor), 20, bot_id)
                .await
                .unwrap();
            assert!(!page2.items.is_empty());
            assert!(
                page2.items.last().unwrap().log_id < page1.items.first().unwrap().log_id,
                "older page should strictly precede newer page"
            );
        }

        let _members = client
            .fetch_room_members(&first_room.id, first_room.link_id)
            .await
            .unwrap();
        let _hits = client.search_messages("카톡", None, 5).await.unwrap();
    }
}
