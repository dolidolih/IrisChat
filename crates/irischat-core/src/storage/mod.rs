use crate::config::AppConfig;
use crate::iris::{
    ChatMessage, MessageContent, MessagesPage, QuotedMessage, RoomKind, RoomSummary, UserProfile,
    current_emoticon_cdn, register_media_cdn_from_url, set_discovered_emoticon_cdn,
};
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_CACHED_MESSAGES_PER_ROOM: i64 = 300;
const MAX_STARTUP_GLOBAL_PROFILES: i64 = 400;
pub const MESSAGE_TTL_SECS: i64 = 14 * 24 * 3600; // 14 days
pub const PROFILE_TTL_SECS: i64 = 14 * 24 * 3600; // 14 days
pub const ROOM_TTL_SECS: i64 = 30 * 24 * 3600; // 30 days
pub const READ_STATE_TTL_SECS: i64 = 180 * 24 * 3600; // 180 days

#[derive(Clone)]
pub struct LocalStore {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RoomReadState {
    pub last_read_log_id: i64,
    pub local_unread_count: u64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PruneStats {
    pub messages_deleted: usize,
    pub profiles_deleted: usize,
    pub rooms_deleted: usize,
}

#[derive(Debug, Clone)]
pub struct CachedStartupState {
    pub bot_id: i64,
    pub bot_name: Option<String>,
    pub rooms: Vec<RoomSummary>,
    pub own_profiles: HashMap<i64, UserProfile>,
    pub global_profiles: HashMap<i64, UserProfile>,
}

impl LocalStore {
    pub fn open_default() -> Result<Self> {
        let dir = AppConfig::cache_dir();
        std::fs::create_dir_all(&dir)?;
        Self::open_at(&dir.join("cache.db"))
    }

    pub fn open_at(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "cache_size", -1024)?;
        conn.pragma_update(None, "wal_autocheckpoint", 200)?;
        Self::init_schema(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_schema(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn init_schema(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS rooms (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                kind_json TEXT NOT NULL,
                link_id INTEGER,
                avatar_url TEXT,
                unread_count INTEGER NOT NULL DEFAULT 0,
                active_members_count INTEGER NOT NULL DEFAULT 0,
                last_message TEXT NOT NULL DEFAULT '',
                last_updated_at INTEGER NOT NULL DEFAULT 0,
                last_log_id INTEGER NOT NULL DEFAULT 0,
                peer_user_id INTEGER,
                synced_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_rooms_updated ON rooms(last_updated_at DESC);

            CREATE TABLE IF NOT EXISTS messages (
                log_id INTEGER PRIMARY KEY,
                row_id INTEGER NOT NULL DEFAULT 0,
                room_id TEXT NOT NULL,
                room_name TEXT,
                user_id INTEGER NOT NULL,
                sender_name TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                is_mine INTEGER NOT NULL,
                msg_type INTEGER NOT NULL,
                origin TEXT NOT NULL,
                is_deleted INTEGER NOT NULL DEFAULT 0,
                content_json TEXT NOT NULL,
                quote_json TEXT,
                cached_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_messages_room_log ON messages(room_id, log_id DESC);

            CREATE TABLE IF NOT EXISTS global_profiles (
                user_id INTEGER PRIMARY KEY,
                nickname TEXT,
                profile_image_url TEXT,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS room_profiles (
                room_id TEXT NOT NULL,
                user_id INTEGER NOT NULL,
                nickname TEXT,
                profile_image_url TEXT,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (room_id, user_id)
            );
            CREATE INDEX IF NOT EXISTS idx_room_profiles_room ON room_profiles(room_id);

            CREATE TABLE IF NOT EXISTS own_profiles (
                link_id INTEGER PRIMARY KEY,
                user_id INTEGER NOT NULL,
                nickname TEXT,
                profile_image_url TEXT,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS room_read_state (
                room_id TEXT PRIMARY KEY,
                last_read_log_id INTEGER NOT NULL DEFAULT 0,
                local_unread_count INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            "#,
        )?;

        // Safe forward migrations for databases created before TTL / read-state columns existed
        Self::ensure_column(conn, "rooms", "last_log_id", "INTEGER NOT NULL DEFAULT 0")?;
        Self::ensure_column(conn, "rooms", "synced_at", "INTEGER NOT NULL DEFAULT 0")?;
        Self::ensure_column(conn, "messages", "cached_at", "INTEGER NOT NULL DEFAULT 0")?;
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_messages_cached_at ON messages(cached_at)",
            [],
        )?;

        Ok(())
    }

    fn ensure_column(conn: &Connection, table: &str, col: &str, col_def: &str) -> Result<()> {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let exists = stmt
            .query_map([], |r| r.get::<_, String>(1))?
            .filter_map(Result::ok)
            .any(|name| name == col);
        if !exists {
            conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {col} {col_def}"), [])?;
        }
        Ok(())
    }

    /// Removes expired rows according to TTLs and reclaims unused SQLite pages automatically.
    pub fn prune_expired(&self) -> Result<PruneStats> {
        self.prune_expired_at(now_epoch())
    }

    pub fn prune_expired_at(&self, now: i64) -> Result<PruneStats> {
        let msg_cutoff = now.saturating_sub(MESSAGE_TTL_SECS);
        let prof_cutoff = now.saturating_sub(PROFILE_TTL_SECS);
        let room_cutoff = now.saturating_sub(ROOM_TTL_SECS);
        let read_cutoff = now.saturating_sub(READ_STATE_TTL_SECS);

        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;

        let messages_deleted = tx.execute(
            "DELETE FROM messages WHERE cached_at > 0 AND cached_at < ?1",
            params![msg_cutoff],
        )?;
        let rp_deleted = tx.execute(
            "DELETE FROM room_profiles WHERE updated_at > 0 AND updated_at < ?1",
            params![prof_cutoff],
        )?;
        let gp_deleted = tx.execute(
            "DELETE FROM global_profiles WHERE updated_at > 0 AND updated_at < ?1",
            params![prof_cutoff],
        )?;
        let rooms_deleted = tx.execute(
            "DELETE FROM rooms WHERE synced_at > 0 AND synced_at < ?1",
            params![room_cutoff],
        )?;
        // Clean up orphaned messages/profiles if stale rooms were pruned
        if rooms_deleted > 0 {
            tx.execute(
                "DELETE FROM messages WHERE room_id NOT IN (SELECT id FROM rooms)",
                [],
            )?;
            tx.execute(
                "DELETE FROM room_profiles WHERE room_id NOT IN (SELECT id FROM rooms)",
                [],
            )?;
        }
        tx.execute(
            "DELETE FROM room_read_state WHERE updated_at > 0 AND updated_at < ?1",
            params![read_cutoff],
        )?;
        tx.commit()?;

        let _ = conn.execute_batch(
            "PRAGMA incremental_vacuum(200); PRAGMA wal_checkpoint(TRUNCATE); PRAGMA optimize;",
        );

        Ok(PruneStats {
            messages_deleted,
            profiles_deleted: rp_deleted + gp_deleted,
            rooms_deleted,
        })
    }

    pub fn save_bot_identity(&self, bot_id: i64, bot_name: Option<&str>) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        if bot_id > 0 {
            conn.execute(
                "INSERT INTO meta (key, value) VALUES ('bot_id', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![bot_id.to_string()],
            )?;
        }
        if let Some(name) = bot_name.filter(|s| !s.is_empty()) {
            conn.execute(
                "INSERT INTO meta (key, value) VALUES ('bot_name', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![name],
            )?;
        }
        Ok(())
    }

    pub fn load_startup_state(&self) -> Result<CachedStartupState> {
        let conn = self.conn.lock().unwrap();
        let bot_id = conn
            .query_row("SELECT value FROM meta WHERE key = 'bot_id'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let bot_name = conn
            .query_row("SELECT value FROM meta WHERE key = 'bot_name'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?;
        if let Some(cdn) = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'emoticon_cdn_base'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            set_discovered_emoticon_cdn(&cdn);
        }

        let mut rooms = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, name, kind_json, link_id, avatar_url, unread_count,
                        active_members_count, last_message, last_updated_at, last_log_id, peer_user_id
                 FROM rooms
                 ORDER BY last_updated_at DESC",
            )?;
            let rows = stmt.query_map([], |r| {
                let kind_json: String = r.get(2)?;
                let kind = serde_json::from_str::<RoomKind>(&kind_json)
                    .unwrap_or_else(|_| RoomKind::Unknown(String::new()));
                Ok(RoomSummary {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    kind,
                    link_id: r.get(3)?,
                    avatar_url: r.get(4)?,
                    unread_count: r.get::<_, i64>(5)?.max(0) as u64,
                    active_members_count: r.get::<_, i64>(6)?.max(0) as u64,
                    last_message: r.get(7)?,
                    last_updated_at: r.get(8)?,
                    last_log_id: r.get(9)?,
                    peer_user_id: r.get(10)?,
                })
            })?;
            for row in rows {
                let r = row?;
                if let Some(u) = r.avatar_url.as_deref() {
                    register_media_cdn_from_url(u);
                }
                rooms.push(r);
            }
        }

        let mut own_profiles = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT link_id, user_id, nickname, profile_image_url FROM own_profiles",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    UserProfile {
                        user_id: r.get(1)?,
                        nickname: r.get(2)?,
                        profile_image_url: r.get(3)?,
                    },
                ))
            })?;
            for row in rows {
                let (lid, prof) = row?;
                if let Some(u) = prof.profile_image_url.as_deref() {
                    register_media_cdn_from_url(u);
                }
                own_profiles.insert(lid, prof);
            }
        }

        let mut global_profiles = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT user_id, nickname, profile_image_url
                 FROM global_profiles
                 ORDER BY updated_at DESC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![MAX_STARTUP_GLOBAL_PROFILES], |r| {
                Ok(UserProfile {
                    user_id: r.get(0)?,
                    nickname: r.get(1)?,
                    profile_image_url: r.get(2)?,
                })
            })?;
            for row in rows {
                let prof = row?;
                if let Some(u) = prof.profile_image_url.as_deref() {
                    register_media_cdn_from_url(u);
                }
                global_profiles.insert(prof.user_id, prof);
            }
        }

        Ok(CachedStartupState {
            bot_id,
            bot_name,
            rooms,
            own_profiles,
            global_profiles,
        })
    }

    pub fn load_read_states(&self) -> Result<HashMap<String, RoomReadState>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT room_id, last_read_log_id, local_unread_count, updated_at
             FROM room_read_state",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                RoomReadState {
                    last_read_log_id: r.get(1)?,
                    local_unread_count: r.get::<_, i64>(2)?.max(0) as u64,
                    updated_at: r.get(3)?,
                },
            ))
        })?;
        let mut out = HashMap::new();
        for row in rows {
            let (rid, st) = row?;
            out.insert(rid, st);
        }
        Ok(out)
    }

    /// Marks a single room as read up to `last_read_log_id` (monotonic) and zeroes unread count.
    pub fn mark_room_read(&self, room_id: &str, last_read_log_id: i64) -> Result<()> {
        let now = now_epoch();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO room_read_state (room_id, last_read_log_id, local_unread_count, updated_at)
             VALUES (?1, ?2, 0, ?3)
             ON CONFLICT(room_id) DO UPDATE SET
                last_read_log_id = MAX(room_read_state.last_read_log_id, excluded.last_read_log_id),
                local_unread_count = 0,
                updated_at = excluded.updated_at",
            params![room_id, last_read_log_id, now],
        )?;
        tx.execute(
            "UPDATE rooms
             SET unread_count = 0,
                 last_log_id = MAX(last_log_id, ?2)
             WHERE id = ?1",
            params![room_id, last_read_log_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Marks all provided `(room_id, last_log_id)` pairs as read in a single transaction.
    pub fn mark_all_rooms_read(&self, room_cursors: &[(String, i64)]) -> Result<()> {
        let now = now_epoch();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO room_read_state (room_id, last_read_log_id, local_unread_count, updated_at)
                 VALUES (?1, ?2, 0, ?3)
                 ON CONFLICT(room_id) DO UPDATE SET
                    last_read_log_id = MAX(room_read_state.last_read_log_id, excluded.last_read_log_id),
                    local_unread_count = 0,
                    updated_at = excluded.updated_at",
            )?;
            for (rid, log_id) in room_cursors {
                stmt.execute(params![rid, *log_id, now])?;
            }
        }
        tx.execute("UPDATE rooms SET unread_count = 0", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn update_room_on_ws_message(
        &self,
        room_id: &str,
        preview: &str,
        created_at: i64,
        log_id: i64,
        increment_unread: bool,
    ) -> Result<()> {
        let now = now_epoch();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        if increment_unread {
            tx.execute(
                "UPDATE rooms
                 SET last_message = ?2,
                     last_updated_at = MAX(last_updated_at, ?3),
                     last_log_id = MAX(last_log_id, ?4),
                     unread_count = unread_count + 1
                 WHERE id = ?1",
                params![room_id, preview, created_at, log_id],
            )?;
            tx.execute(
                "UPDATE room_read_state
                 SET local_unread_count = local_unread_count + 1,
                     updated_at = ?2
                 WHERE room_id = ?1",
                params![room_id, now],
            )?;
        } else {
            tx.execute(
                "UPDATE rooms
                 SET last_message = ?2,
                     last_updated_at = MAX(last_updated_at, ?3),
                     last_log_id = MAX(last_log_id, ?4),
                     unread_count = 0
                 WHERE id = ?1",
                params![room_id, preview, created_at, log_id],
            )?;
            tx.execute(
                "INSERT INTO room_read_state (room_id, last_read_log_id, local_unread_count, updated_at)
                 VALUES (?1, ?2, 0, ?3)
                 ON CONFLICT(room_id) DO UPDATE SET
                    last_read_log_id = MAX(room_read_state.last_read_log_id, excluded.last_read_log_id),
                    local_unread_count = 0,
                    updated_at = excluded.updated_at",
                params![room_id, log_id, now],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn save_rooms_and_own_profiles(
        &self,
        rooms: &[RoomSummary],
        own_profiles: &HashMap<i64, UserProfile>,
    ) -> Result<()> {
        let now = now_epoch();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;

        if !rooms.is_empty() {
            let mut stmt = tx.prepare(
                "INSERT INTO rooms (
                    id, name, kind_json, link_id, avatar_url, unread_count,
                    active_members_count, last_message, last_updated_at, last_log_id, peer_user_id, synced_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    kind_json = excluded.kind_json,
                    link_id = excluded.link_id,
                    avatar_url = excluded.avatar_url,
                    unread_count = excluded.unread_count,
                    active_members_count = excluded.active_members_count,
                    last_message = excluded.last_message,
                    last_updated_at = excluded.last_updated_at,
                    last_log_id = MAX(rooms.last_log_id, excluded.last_log_id),
                    peer_user_id = excluded.peer_user_id,
                    synced_at = excluded.synced_at",
            )?;
            for r in rooms {
                let kind_json = serde_json::to_string(&r.kind)?;
                stmt.execute(params![
                    r.id,
                    r.name,
                    kind_json,
                    r.link_id,
                    r.avatar_url,
                    r.unread_count as i64,
                    r.active_members_count as i64,
                    r.last_message,
                    r.last_updated_at,
                    r.last_log_id,
                    r.peer_user_id,
                    now,
                ])?;
            }
        }

        if !own_profiles.is_empty() {
            tx.execute("DELETE FROM own_profiles", [])?;
            let mut stmt = tx.prepare(
                "INSERT INTO own_profiles (link_id, user_id, nickname, profile_image_url, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (&link_id, prof) in own_profiles {
                stmt.execute(params![
                    link_id,
                    prof.user_id,
                    prof.nickname,
                    prof.profile_image_url,
                    now,
                ])?;
            }
        }

        if let Some(cdn) = current_emoticon_cdn() {
            tx.execute(
                "INSERT INTO meta (key, value) VALUES ('emoticon_cdn_base', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![cdn],
            )?;
        }

        tx.commit()?;
        Ok(())
    }

    pub fn save_own_profiles(&self, own_profiles: &HashMap<i64, UserProfile>) -> Result<()> {
        if own_profiles.is_empty() {
            return Ok(());
        }
        let now = now_epoch();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM own_profiles", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO own_profiles (link_id, user_id, nickname, profile_image_url, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (&link_id, prof) in own_profiles {
                stmt.execute(params![
                    link_id,
                    prof.user_id,
                    prof.nickname,
                    prof.profile_image_url,
                    now,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_messages(&self, room_id: &str, messages: &[ChatMessage]) -> Result<()> {
        self.upsert_messages_at(room_id, messages, now_epoch())
    }

    pub fn upsert_messages_at(
        &self,
        room_id: &str,
        messages: &[ChatMessage],
        cached_at: i64,
    ) -> Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO messages (
                    log_id, row_id, room_id, room_name, user_id, sender_name,
                    created_at, is_mine, msg_type, origin, is_deleted, content_json, quote_json, cached_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(log_id) DO UPDATE SET
                    sender_name = excluded.sender_name,
                    is_deleted = excluded.is_deleted,
                    content_json = excluded.content_json,
                    quote_json = excluded.quote_json,
                    cached_at = excluded.cached_at",
            )?;
            for m in messages {
                let content_json = serde_json::to_string(&m.content)?;
                let quote_json = m.quote.as_ref().map(serde_json::to_string).transpose()?;
                stmt.execute(params![
                    m.log_id,
                    m.row_id,
                    m.room_id,
                    m.room_name,
                    m.user_id,
                    m.sender_name,
                    m.created_at,
                    i32::from(m.is_mine),
                    m.msg_type,
                    m.origin,
                    i32::from(m.is_deleted),
                    content_json,
                    quote_json,
                    cached_at,
                ])?;
            }
        }

        tx.execute(
            "DELETE FROM messages
             WHERE room_id = ?1
               AND log_id NOT IN (
                   SELECT log_id FROM messages
                   WHERE room_id = ?1
                   ORDER BY log_id DESC
                   LIMIT ?2
               )",
            params![room_id, MAX_CACHED_MESSAGES_PER_ROOM],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn load_messages(
        &self,
        room_id: &str,
        before: Option<i64>,
        limit: usize,
    ) -> Result<MessagesPage> {
        let conn = self.conn.lock().unwrap();
        let fetch_limit = (limit as i64).saturating_add(1);
        let mut items = Vec::with_capacity(limit);

        let sql_before = "SELECT log_id, row_id, room_id, room_name, user_id, sender_name,
                                 created_at, is_mine, msg_type, origin, is_deleted, content_json, quote_json
                          FROM messages
                          WHERE room_id = ?1 AND log_id < ?2
                          ORDER BY log_id DESC
                          LIMIT ?3";
        let sql_latest = "SELECT log_id, row_id, room_id, room_name, user_id, sender_name,
                                 created_at, is_mine, msg_type, origin, is_deleted, content_json, quote_json
                          FROM messages
                          WHERE room_id = ?1
                          ORDER BY log_id DESC
                          LIMIT ?2";

        let parse_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<ChatMessage> {
            let content_json: String = r.get(11)?;
            let content = serde_json::from_str::<MessageContent>(&content_json)
                .unwrap_or_else(|_| MessageContent::Text(String::new()));
            let quote_json: Option<String> = r.get(12)?;
            let quote = quote_json
                .as_deref()
                .and_then(|s| serde_json::from_str::<QuotedMessage>(s).ok());
            Ok(ChatMessage {
                log_id: r.get(0)?,
                row_id: r.get(1)?,
                room_id: r.get(2)?,
                room_name: r.get(3)?,
                user_id: r.get(4)?,
                sender_name: r.get(5)?,
                created_at: r.get(6)?,
                is_mine: r.get::<_, i32>(7)? != 0,
                msg_type: r.get(8)?,
                origin: r.get(9)?,
                is_deleted: r.get::<_, i32>(10)? != 0,
                content,
                quote,
            })
        };

        if let Some(cursor) = before {
            let mut stmt = conn.prepare(sql_before)?;
            let rows = stmt.query_map(params![room_id, cursor, fetch_limit], parse_row)?;
            for row in rows {
                items.push(row?);
            }
        } else {
            let mut stmt = conn.prepare(sql_latest)?;
            let rows = stmt.query_map(params![room_id, fetch_limit], parse_row)?;
            for row in rows {
                items.push(row?);
            }
        }

        let has_more = items.len() > limit;
        if has_more {
            items.truncate(limit);
        }
        items.reverse();
        let next_cursor = items.first().map(|m| m.log_id);

        Ok(MessagesPage {
            items,
            next_cursor,
            has_more,
        })
    }

    pub fn load_message_by_id(&self, log_id: i64) -> Result<Option<ChatMessage>> {
        let conn = self.conn.lock().unwrap();
        let res = conn
            .query_row(
                "SELECT log_id, row_id, room_id, room_name, user_id, sender_name,
                        created_at, is_mine, msg_type, origin, is_deleted, content_json, quote_json
                 FROM messages WHERE log_id = ?1",
                params![log_id],
                |r| {
                    let content_json: String = r.get(11)?;
                    let content = serde_json::from_str::<MessageContent>(&content_json)
                        .unwrap_or_else(|_| MessageContent::Text(String::new()));
                    let quote_json: Option<String> = r.get(12)?;
                    let quote = quote_json
                        .as_deref()
                        .and_then(|s| serde_json::from_str::<QuotedMessage>(s).ok());
                    Ok(ChatMessage {
                        log_id: r.get(0)?,
                        row_id: r.get(1)?,
                        room_id: r.get(2)?,
                        room_name: r.get(3)?,
                        user_id: r.get(4)?,
                        sender_name: r.get(5)?,
                        created_at: r.get(6)?,
                        is_mine: r.get::<_, i32>(7)? != 0,
                        msg_type: r.get(8)?,
                        origin: r.get(9)?,
                        is_deleted: r.get::<_, i32>(10)? != 0,
                        content,
                        quote,
                    })
                },
            )
            .optional()?;
        Ok(res)
    }

    pub fn upsert_room_profiles(&self, room_id: &str, profiles: &[UserProfile]) -> Result<()> {
        if profiles.is_empty() {
            return Ok(());
        }
        let now = now_epoch();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO room_profiles (room_id, user_id, nickname, profile_image_url, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(room_id, user_id) DO UPDATE SET
                    nickname = excluded.nickname,
                    profile_image_url = excluded.profile_image_url,
                    updated_at = excluded.updated_at",
            )?;
            for p in profiles {
                stmt.execute(params![room_id, p.user_id, p.nickname, p.profile_image_url, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_room_profiles(&self, room_id: &str) -> Result<Vec<UserProfile>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT user_id, nickname, profile_image_url FROM room_profiles WHERE room_id = ?1",
        )?;
        let rows = stmt.query_map(params![room_id], |r| {
            Ok(UserProfile {
                user_id: r.get(0)?,
                nickname: r.get(1)?,
                profile_image_url: r.get(2)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn upsert_global_profiles(&self, profiles: &[UserProfile]) -> Result<()> {
        if profiles.is_empty() {
            return Ok(());
        }
        let now = now_epoch();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO global_profiles (user_id, nickname, profile_image_url, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(user_id) DO UPDATE SET
                    nickname = COALESCE(excluded.nickname, global_profiles.nickname),
                    profile_image_url = COALESCE(excluded.profile_image_url, global_profiles.profile_image_url),
                    updated_at = excluded.updated_at",
            )?;
            for p in profiles {
                stmt.execute(params![p.user_id, p.nickname, p.profile_image_url, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_rooms_messages_and_scoped_profiles() {
        let store = LocalStore::open_in_memory().unwrap();
        store.save_bot_identity(4480249, Some("Iris")).unwrap();

        let room = RoomSummary {
            id: "1001".into(),
            name: "테스트 오픈채팅".into(),
            kind: RoomKind::OpenMulti,
            link_id: Some(777),
            avatar_url: Some("https://example.com/room.jpg".into()),
            unread_count: 2,
            active_members_count: 10,
            last_message: "안녕".into(),
            last_updated_at: 1700000000,
            last_log_id: 5001,
            peer_user_id: None,
        };
        let mut own = HashMap::new();
        own.insert(
            777,
            UserProfile {
                user_id: 4480249,
                nickname: Some("돌다리".into()),
                profile_image_url: Some("https://example.com/me.jpg".into()),
            },
        );
        store.save_rooms_and_own_profiles(&[room], &own).unwrap();

        let msg = ChatMessage {
            log_id: 5001,
            row_id: 1,
            room_id: "1001".into(),
            room_name: Some("테스트 오픈채팅".into()),
            user_id: 99,
            sender_name: "철수".into(),
            created_at: 1700000001,
            is_mine: false,
            msg_type: 1,
            origin: "MSG".into(),
            is_deleted: false,
            content: MessageContent::Text("안녕하세요".into()),
            quote: None,
        };
        store.upsert_messages("1001", &[msg]).unwrap();

        store
            .upsert_room_profiles(
                "1001",
                &[UserProfile {
                    user_id: 99,
                    nickname: Some("새닉네임".into()),
                    profile_image_url: Some("https://example.com/u99.jpg".into()),
                }],
            )
            .unwrap();

        let startup = store.load_startup_state().unwrap();
        assert_eq!(startup.bot_id, 4480249);
        assert_eq!(startup.rooms.len(), 1);
        assert_eq!(startup.rooms[0].last_log_id, 5001);
        assert_eq!(
            startup.own_profiles.get(&777).unwrap().nickname.as_deref(),
            Some("돌다리")
        );

        let page = store.load_messages("1001", None, 20).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].log_id, 5001);

        let rps = store.load_room_profiles("1001").unwrap();
        assert_eq!(rps.len(), 1);
        assert_eq!(rps[0].nickname.as_deref(), Some("새닉네임"));
    }

    #[test]
    fn ttl_pruning_and_local_read_state() {
        let store = LocalStore::open_in_memory().unwrap();
        let old_ts = 1_000_000;
        let fresh_ts = old_ts + MESSAGE_TTL_SECS + 100;

        let old_msg = ChatMessage {
            log_id: 100,
            row_id: 1,
            room_id: "r1".into(),
            room_name: None,
            user_id: 1,
            sender_name: "A".into(),
            created_at: old_ts,
            is_mine: false,
            msg_type: 1,
            origin: "MSG".into(),
            is_deleted: false,
            content: MessageContent::Text("old".into()),
            quote: None,
        };
        let new_msg = ChatMessage {
            log_id: 200,
            row_id: 2,
            room_id: "r1".into(),
            room_name: None,
            user_id: 1,
            sender_name: "A".into(),
            created_at: fresh_ts,
            is_mine: false,
            msg_type: 1,
            origin: "MSG".into(),
            is_deleted: false,
            content: MessageContent::Text("fresh".into()),
            quote: None,
        };

        store.upsert_messages_at("r1", &[old_msg], old_ts).unwrap();
        store.upsert_messages_at("r1", &[new_msg], fresh_ts).unwrap();

        let stats = store.prune_expired_at(fresh_ts).unwrap();
        assert_eq!(stats.messages_deleted, 1);

        let remaining = store.load_messages("r1", None, 10).unwrap();
        assert_eq!(remaining.items.len(), 1);
        assert_eq!(remaining.items[0].log_id, 200);

        store.mark_room_read("r1", 200).unwrap();
        let states = store.load_read_states().unwrap();
        assert_eq!(states["r1"].last_read_log_id, 200);
        assert_eq!(states["r1"].local_unread_count, 0);
    }
}
