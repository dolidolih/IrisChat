use crate::config::AppConfig;
use crate::iris::ws::{WsEvent, spawn_ws_loop};
use crate::iris::{
    ChatMessage, IrisClient, MessagesPage, RoomSummary, SearchHit, ServerStatus, UserProfile,
    WsState, set_configured_emoticon_cdn,
};
use crate::media::{DecodedImage, MediaCache, MediaKind};
use crate::storage::{CachedStartupState, LocalStore};
use crate::theme::{AppTheme, spawn_theme_watcher};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{RwLock, watch};
use tracing::{debug, info, warn};

const PROFILE_CHECK_INTERVAL_SECS: u64 = 180;

#[derive(Debug, Clone)]
pub enum UiCommand {
    ConnectAndLoad { iris_url: String },
    CheckWsHealth,
    RefreshRooms,
    LoadCachedRoom { room_id: String, limit: usize },
    LoadMessages { room_id: String, before: Option<i64>, limit: usize },
    LoadMessagesAround { room_id: String, around_id: i64, limit: usize },
    LoadRoomMembers { room_id: String, link_id: Option<i64> },
    CheckRoomProfiles { room_id: String, link_id: Option<i64> },
    SetActiveRoom { room_id: Option<String>, link_id: Option<i64>, generation: u64 },
    MarkRoomRead { room_id: String, last_log_id: i64 },
    MarkAllRead { room_cursors: Vec<(String, i64)> },
    RecordWsUnread {
        room_id: String,
        preview: String,
        created_at: i64,
        log_id: i64,
        increment_unread: bool,
    },
    FetchMessageById { log_id: i64 },
    FetchUserProfile { user_id: i64 },
    FetchMedia { url: String, kind: MediaKind, generation: Option<u64> },
    SearchMessages { query: String, room_id: Option<String> },
    TestConnection { iris_url: String },
    SendText { room_id: String, text: String, thread_id: Option<String> },
    SendImages {
        room_id: String,
        images: Vec<(String, Vec<u8>)>,
        caption: Option<String>,
        thread_id: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub enum BackendEvent {
    CachedStartupLoaded(CachedStartupState),
    CachedRoomLoaded {
        room_id: String,
        page: MessagesPage,
        profiles: Vec<UserProfile>,
    },
    StatusLoaded(Result<ServerStatus, String>),
    ConnectionTested(Result<ServerStatus, String>),
    RoomsLoaded {
        rooms: Vec<RoomSummary>,
        own_profiles: HashMap<i64, UserProfile>,
    },
    RoomsError(String),
    MessagesLoaded {
        room_id: String,
        page: MessagesPage,
        is_prepend: bool,
        highlight_log_id: Option<i64>,
    },
    MessagesError {
        room_id: String,
        error: String,
    },
    MembersLoaded {
        room_id: String,
        is_open_chat: bool,
        members: Vec<UserProfile>,
    },
    ProfilesChecked {
        room_id: String,
        is_open_chat: bool,
        members: Vec<UserProfile>,
        own_profiles: HashMap<i64, UserProfile>,
        bot_profile: Option<UserProfile>,
    },
    MessageByIdLoaded(Box<ChatMessage>),
    ProfileLoaded(UserProfile),
    MediaReady {
        url: String,
        path: PathBuf,
        kind: MediaKind,
        generation: Option<u64>,
        image: DecodedImage,
    },
    MediaFailed {
        url: String,
        kind: MediaKind,
    },
    SearchResults {
        query: String,
        hits: Result<Vec<SearchHit>, String>,
    },
    SendFinished {
        result: Result<(), String>,
    },
    WsStateChanged(WsState),
    NewWsMessage(Box<ChatMessage>),
    ThemeUpdated(Box<AppTheme>),
}

/// Spawns the complete IrisChat background engine (SQLite cache, WebSocket loop w/ heartbeat,
/// periodic profile sync, theme file watcher, and UiCommand dispatcher) onto `rt`.
pub fn spawn_backend(
    rt: &tokio::runtime::Runtime,
    initial_config: &AppConfig,
    cmd_rx: async_channel::Receiver<UiCommand>,
    event_tx: async_channel::Sender<BackendEvent>,
) {
    set_configured_emoticon_cdn(initial_config.emoticon_cdn_url.as_deref());
    let initial_client = if initial_config.has_iris_url() {
        IrisClient::new(&initial_config.iris_url).ok()
    } else {
        None
    };
    let ws_init_url = initial_client
        .as_ref()
        .map(IrisClient::ws_url)
        .unwrap_or_default();

    rt.spawn(async move {
        let media_cache = Arc::new(MediaCache::new().expect("Failed to initialize media cache"));
        let store = match LocalStore::open_default() {
            Ok(s) => Some(s),
            Err(err) => {
                warn!("Failed to open local SQLite cache: {err}");
                None
            }
        };

        let client_lock = Arc::new(RwLock::new(initial_client));
        let bot_id_lock = Arc::new(RwLock::new(0_i64));
        let active_room_gen = Arc::new(AtomicU64::new(0));
        let (active_room_tx, active_room_rx) =
            watch::channel::<Option<(String, Option<i64>)>>(None);

        // Prune expired cache rows (TTL) & emit cached startup state immediately from SQLite
        if let Some(s) = store.clone() {
            let startup_res = tokio::task::spawn_blocking(move || {
                if let Ok(stats) = s.prune_expired()
                    && (stats.messages_deleted > 0
                        || stats.profiles_deleted > 0
                        || stats.rooms_deleted > 0)
                {
                    info!(
                        messages = stats.messages_deleted,
                        profiles = stats.profiles_deleted,
                        rooms = stats.rooms_deleted,
                        "Pruned expired SQLite cache entries"
                    );
                }
                s.load_startup_state()
            })
            .await;
            if let Ok(Ok(cached)) = startup_res {
                if cached.bot_id > 0 {
                    *bot_id_lock.write().await = cached.bot_id;
                }
                let _ = event_tx
                    .send(BackendEvent::CachedStartupLoaded(cached))
                    .await;
            }
        }

        // WebSocket loop
        let init_bid = *bot_id_lock.read().await;
        let (ws_url_tx, ws_url_rx) = watch::channel((ws_init_url, init_bid));
        let ws_poke = Arc::new(tokio::sync::Notify::new());
        let (ws_evt_tx, ws_evt_rx) = async_channel::unbounded::<WsEvent>();
        spawn_ws_loop(ws_url_rx, ws_poke.clone(), ws_evt_tx);
        {
            let evt_tx = event_tx.clone();
            let store_ws = store.clone();
            tokio::spawn(async move {
                while let Ok(ev) = ws_evt_rx.recv().await {
                    match ev {
                        WsEvent::State(s) => {
                            let _ = evt_tx.send(BackendEvent::WsStateChanged(s)).await;
                        }
                        WsEvent::Message(m) => {
                            if let Some(s) = store_ws.clone() {
                                let msg_clone = (*m).clone();
                                let room_id = msg_clone.room_id.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    let _ = s.upsert_messages(&room_id, &[msg_clone]);
                                })
                                .await;
                            }
                            let _ = evt_tx.send(BackendEvent::NewWsMessage(m)).await;
                        }
                    }
                }
            });
        }

        // Periodic profile/name change checker for active room + own open profiles
        {
            let client_lock = client_lock.clone();
            let bot_id_lock = bot_id_lock.clone();
            let store_p = store.clone();
            let evt_tx = event_tx.clone();
            let mut active_rx = active_room_rx;
            tokio::spawn(async move {
                let mut ticker =
                    tokio::time::interval(Duration::from_secs(PROFILE_CHECK_INTERVAL_SECS));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                // First tick fires immediately; skip it so initial room open handles first sync
                ticker.tick().await;
                loop {
                    ticker.tick().await;
                    let current = active_rx.borrow_and_update().clone();
                    let Some((room_id, link_id)) = current else {
                        continue;
                    };
                    let Some(client) = client_lock.read().await.clone() else {
                        continue;
                    };
                    let bid = *bot_id_lock.read().await;
                    run_profile_check(&client, bid, &room_id, link_id, store_p.as_ref(), &evt_tx)
                        .await;
                }
            });
        }

        // Desktop theme palette live watcher (optional external palette files)
        let (theme_tx, theme_rx) = async_channel::unbounded::<AppTheme>();
        spawn_theme_watcher(theme_tx);
        {
            let evt_tx = event_tx.clone();
            tokio::spawn(async move {
                while let Ok(theme) = theme_rx.recv().await {
                    let _ = evt_tx
                        .send(BackendEvent::ThemeUpdated(Box::new(theme)))
                        .await;
                }
            });
        }

        // Command dispatcher
        while let Ok(cmd) = cmd_rx.recv().await {
            let client_lock = client_lock.clone();
            let bot_id_lock = bot_id_lock.clone();
            let active_room_gen = active_room_gen.clone();
            let media_cache = media_cache.clone();
            let store_c = store.clone();
            let event_tx = event_tx.clone();
            let ws_url_tx = ws_url_tx.clone();
            let ws_poke = ws_poke.clone();
            let active_room_tx = active_room_tx.clone();

            tokio::spawn(async move {
                match cmd {
                    UiCommand::SetActiveRoom {
                        room_id,
                        link_id,
                        generation,
                    } => {
                        active_room_gen.store(generation, Ordering::Relaxed);
                        let val = room_id.map(|r| (r, link_id));
                        let _ = active_room_tx.send(val);
                    }

                    UiCommand::MarkRoomRead {
                        room_id,
                        last_log_id,
                    } => {
                        if let Some(s) = store_c {
                            let _ = tokio::task::spawn_blocking(move || {
                                let _ = s.mark_room_read(&room_id, last_log_id);
                            })
                            .await;
                        }
                    }

                    UiCommand::MarkAllRead { room_cursors } => {
                        if let Some(s) = store_c {
                            let _ = tokio::task::spawn_blocking(move || {
                                let _ = s.mark_all_rooms_read(&room_cursors);
                            })
                            .await;
                        }
                    }

                    UiCommand::RecordWsUnread {
                        room_id,
                        preview,
                        created_at,
                        log_id,
                        increment_unread,
                    } => {
                        if let Some(s) = store_c {
                            let _ = tokio::task::spawn_blocking(move || {
                                let _ = s.update_room_on_ws_message(
                                    &room_id,
                                    &preview,
                                    created_at,
                                    log_id,
                                    increment_unread,
                                );
                            })
                            .await;
                        }
                    }

                    UiCommand::LoadCachedRoom { room_id, limit } => {
                        let Some(s) = store_c else {
                            return;
                        };
                        let rid = room_id.clone();
                        let loaded = tokio::task::spawn_blocking(move || {
                            let page = s.load_messages(&rid, None, limit)?;
                            let profiles = s.load_room_profiles(&rid)?;
                            anyhow::Ok((page, profiles))
                        })
                        .await;
                        if let Ok(Ok((page, profiles))) = loaded
                            && (!page.items.is_empty() || !profiles.is_empty())
                        {
                            let _ = event_tx
                                .send(BackendEvent::CachedRoomLoaded {
                                    room_id,
                                    page,
                                    profiles,
                                })
                                .await;
                        }
                    }

                    UiCommand::ConnectAndLoad { iris_url } => {
                        let new_client = match IrisClient::new(&iris_url) {
                            Ok(c) => c,
                            Err(err) => {
                                *client_lock.write().await = None;
                                let _ = ws_url_tx.send((String::new(), 0));
                                let _ = event_tx
                                    .send(BackendEvent::StatusLoaded(Err(err.to_string())))
                                    .await;
                                return;
                            }
                        };
                        let ws_url = new_client.ws_url();
                        *client_lock.write().await = Some(new_client.clone());

                        match new_client.get_status().await {
                            Ok(status) => {
                                let bid = status.bot_id.unwrap_or(0);
                                if bid > 0 {
                                    *bot_id_lock.write().await = bid;
                                }
                                if let Some(s) = store_c.clone() {
                                    let bname = status.bot_name.clone();
                                    let _ = tokio::task::spawn_blocking(move || {
                                        let _ = s.save_bot_identity(bid, bname.as_deref());
                                    })
                                    .await;
                                }
                                let _ = ws_url_tx.send((ws_url, bid));
                                let _ = event_tx
                                    .send(BackendEvent::StatusLoaded(Ok(status)))
                                    .await;

                                match new_client.fetch_rooms_and_own_profiles(bid).await {
                                    Ok((mut rooms, own_profiles)) => {
                                        reconcile_rooms_unread(
                                            &new_client,
                                            bid,
                                            &mut rooms,
                                            store_c.as_ref(),
                                        )
                                        .await;
                                        if let Some(s) = store_c.clone() {
                                            let r_c = rooms.clone();
                                            let o_c = own_profiles.clone();
                                            let _ = tokio::task::spawn_blocking(move || {
                                                let _ = s.save_rooms_and_own_profiles(&r_c, &o_c);
                                            })
                                            .await;
                                        }
                                        let _ = event_tx
                                            .send(BackendEvent::RoomsLoaded {
                                                rooms,
                                                own_profiles,
                                            })
                                            .await;
                                    }
                                    Err(err) => {
                                        let _ = event_tx
                                            .send(BackendEvent::RoomsError(err.to_string()))
                                            .await;
                                    }
                                }
                            }
                            Err(err) => {
                                let _ = ws_url_tx.send((ws_url, 0));
                                let _ = event_tx
                                    .send(BackendEvent::StatusLoaded(Err(err.to_string())))
                                    .await;
                            }
                        }
                    }

                    UiCommand::CheckWsHealth => {
                        ws_poke.notify_one();
                    }

                    UiCommand::RefreshRooms => {
                        ws_poke.notify_one();
                        let Some(client) = client_lock.read().await.clone() else {
                            return;
                        };
                        let bid = *bot_id_lock.read().await;
                        match client.fetch_rooms_and_own_profiles(bid).await {
                            Ok((mut rooms, own_profiles)) => {
                                reconcile_rooms_unread(&client, bid, &mut rooms, store_c.as_ref())
                                    .await;
                                if let Some(s) = store_c.clone() {
                                    let r_c = rooms.clone();
                                    let o_c = own_profiles.clone();
                                    let _ = tokio::task::spawn_blocking(move || {
                                        let _ = s.save_rooms_and_own_profiles(&r_c, &o_c);
                                    })
                                    .await;
                                }
                                let _ = event_tx
                                    .send(BackendEvent::RoomsLoaded {
                                        rooms,
                                        own_profiles,
                                    })
                                    .await;
                            }
                            Err(err) => {
                                let _ = event_tx
                                    .send(BackendEvent::RoomsError(err.to_string()))
                                    .await;
                            }
                        }
                    }

                    UiCommand::LoadMessages {
                        room_id,
                        before,
                        limit,
                    } => {
                        if before.is_none() {
                            ws_poke.notify_one();
                        }
                        let Some(client) = client_lock.read().await.clone() else {
                            return;
                        };
                        let bid = *bot_id_lock.read().await;
                        let is_prepend = before.is_some();
                        match client.fetch_messages(&room_id, before, limit, bid).await {
                            Ok(page) => {
                                if let Some(s) = store_c.clone() {
                                    let rid = room_id.clone();
                                    let items = page.items.clone();
                                    let _ = tokio::task::spawn_blocking(move || {
                                        let _ = s.upsert_messages(&rid, &items);
                                    })
                                    .await;
                                }
                                let _ = event_tx
                                    .send(BackendEvent::MessagesLoaded {
                                        room_id,
                                        page,
                                        is_prepend,
                                        highlight_log_id: None,
                                    })
                                    .await;
                            }
                            Err(err) => {
                                // Fallback to local SQLite cache on older page if Iris is unreachable
                                if is_prepend
                                    && let Some(s) = store_c.clone()
                                {
                                    let rid = room_id.clone();
                                    if let Ok(Ok(page)) = tokio::task::spawn_blocking(move || {
                                        s.load_messages(&rid, before, limit)
                                    })
                                    .await
                                        && !page.items.is_empty()
                                    {
                                        let _ = event_tx
                                            .send(BackendEvent::MessagesLoaded {
                                                room_id,
                                                page,
                                                is_prepend: true,
                                                highlight_log_id: None,
                                            })
                                            .await;
                                        return;
                                    }
                                }
                                let _ = event_tx
                                    .send(BackendEvent::MessagesError {
                                        room_id,
                                        error: err.to_string(),
                                    })
                                    .await;
                            }
                        }
                    }

                    UiCommand::LoadMessagesAround {
                        room_id,
                        around_id,
                        limit,
                    } => {
                        let Some(client) = client_lock.read().await.clone() else {
                            return;
                        };
                        let bid = *bot_id_lock.read().await;
                        match client
                            .fetch_messages_around(&room_id, around_id, limit, bid)
                            .await
                        {
                            Ok(page) => {
                                if let Some(s) = store_c.clone() {
                                    let rid = room_id.clone();
                                    let items = page.items.clone();
                                    let _ = tokio::task::spawn_blocking(move || {
                                        let _ = s.upsert_messages(&rid, &items);
                                    })
                                    .await;
                                }
                                let _ = event_tx
                                    .send(BackendEvent::MessagesLoaded {
                                        room_id,
                                        page,
                                        is_prepend: false,
                                        highlight_log_id: Some(around_id),
                                    })
                                    .await;
                            }
                            Err(err) => {
                                let _ = event_tx
                                    .send(BackendEvent::MessagesError {
                                        room_id,
                                        error: err.to_string(),
                                    })
                                    .await;
                            }
                        }
                    }

                    UiCommand::LoadRoomMembers { room_id, link_id } => {
                        let Some(client) = client_lock.read().await.clone() else {
                            return;
                        };
                        if let Ok(members) = client.fetch_room_members(&room_id, link_id).await {
                            let is_open_chat = link_id.is_some();
                            if let Some(s) = store_c.clone() {
                                let rid = room_id.clone();
                                let m_c = members.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    let _ = s.upsert_room_profiles(&rid, &m_c);
                                    if !is_open_chat {
                                        let _ = s.upsert_global_profiles(&m_c);
                                    }
                                })
                                .await;
                            }
                            let _ = event_tx
                                .send(BackendEvent::MembersLoaded {
                                    room_id,
                                    is_open_chat,
                                    members,
                                })
                                .await;
                        }
                    }

                    UiCommand::CheckRoomProfiles { room_id, link_id } => {
                        let Some(client) = client_lock.read().await.clone() else {
                            return;
                        };
                        let bid = *bot_id_lock.read().await;
                        run_profile_check(
                            &client,
                            bid,
                            &room_id,
                            link_id,
                            store_c.as_ref(),
                            &event_tx,
                        )
                        .await;
                    }

                    UiCommand::FetchMessageById { log_id } => {
                        if let Some(s) = store_c.clone()
                            && let Ok(Ok(Some(cached_msg))) =
                                tokio::task::spawn_blocking(move || s.load_message_by_id(log_id))
                                    .await
                        {
                            let _ = event_tx
                                .send(BackendEvent::MessageByIdLoaded(Box::new(cached_msg)))
                                .await;
                            return;
                        }
                        let Some(client) = client_lock.read().await.clone() else {
                            return;
                        };
                        let bid = *bot_id_lock.read().await;
                        if let Ok(Some(msg)) = client.fetch_message_by_id(log_id, bid).await {
                            if let Some(s) = store_c.clone() {
                                let m_c = msg.clone();
                                let rid = msg.room_id.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    let _ = s.upsert_messages(&rid, &[m_c]);
                                })
                                .await;
                            }
                            let _ = event_tx
                                .send(BackendEvent::MessageByIdLoaded(Box::new(msg)))
                                .await;
                        }
                    }

                    UiCommand::FetchUserProfile { user_id } => {
                        let Some(client) = client_lock.read().await.clone() else {
                            return;
                        };
                        if let Ok(profile) = client.fetch_user_profile(user_id).await {
                            if let Some(s) = store_c.clone() {
                                let p_c = profile.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    let _ = s.upsert_global_profiles(&[p_c]);
                                })
                                .await;
                            }
                            let _ = event_tx.send(BackendEvent::ProfileLoaded(profile)).await;
                        }
                    }

                    UiCommand::FetchMedia {
                        url,
                        kind,
                        generation,
                    } => {
                        match media_cache
                            .fetch_decoded_if_current(&url, kind, &active_room_gen, generation)
                            .await
                        {
                            Ok(Some((path, image))) => {
                                let _ = event_tx
                                    .send(BackendEvent::MediaReady {
                                        url,
                                        path,
                                        kind,
                                        generation,
                                        image,
                                    })
                                    .await;
                            }
                            Ok(None) => {
                                let _ = event_tx
                                    .send(BackendEvent::MediaFailed { url, kind })
                                    .await;
                            }
                            Err(err) => {
                                debug!(%url, ?kind, "Media fetch/decode failed: {err}");
                                let _ = event_tx
                                    .send(BackendEvent::MediaFailed { url, kind })
                                    .await;
                            }
                        }
                    }

                    UiCommand::SearchMessages { query, room_id } => {
                        let Some(client) = client_lock.read().await.clone() else {
                            let _ = event_tx
                                .send(BackendEvent::SearchResults {
                                    query,
                                    hits: Err("Iris 서버 URL이 설정되어 있지 않습니다".to_string()),
                                })
                                .await;
                            return;
                        };
                        let res = client
                            .search_messages(&query, room_id.as_deref(), 30)
                            .await
                            .map_err(|e| e.to_string());
                        let _ = event_tx
                            .send(BackendEvent::SearchResults { query, hits: res })
                            .await;
                    }

                    UiCommand::TestConnection { iris_url } => {
                        let res = match IrisClient::new(&iris_url) {
                            Ok(c) => c.get_status().await.map_err(|e| e.to_string()),
                            Err(e) => Err(e.to_string()),
                        };
                        let _ = event_tx.send(BackendEvent::ConnectionTested(res)).await;
                    }

                    UiCommand::SendText {
                        room_id,
                        text,
                        thread_id,
                    } => {
                        let Some(client) = client_lock.read().await.clone() else {
                            let _ = event_tx
                                .send(BackendEvent::SendFinished {
                                    result: Err(
                                        "Iris 서버 URL이 설정되어 있지 않습니다".to_string()
                                    ),
                                })
                                .await;
                            return;
                        };
                        let res = client
                            .send_text(&room_id, &text, thread_id)
                            .await
                            .map_err(|e| e.to_string());
                        let _ = event_tx
                            .send(BackendEvent::SendFinished { result: res })
                            .await;
                    }

                    UiCommand::SendImages {
                        room_id,
                        images,
                        caption,
                        thread_id,
                    } => {
                        let Some(client) = client_lock.read().await.clone() else {
                            let _ = event_tx
                                .send(BackendEvent::SendFinished {
                                    result: Err(
                                        "Iris 서버 URL이 설정되어 있지 않습니다".to_string()
                                    ),
                                })
                                .await;
                            return;
                        };
                        let mut res = client
                            .send_images(&room_id, images)
                            .await
                            .map_err(|e| e.to_string());
                        if res.is_ok()
                            && let Some(text) = caption
                            && !text.is_empty()
                        {
                            res = client
                                .send_text(&room_id, &text, thread_id)
                                .await
                                .map_err(|e| e.to_string());
                        }
                        let _ = event_tx
                            .send(BackendEvent::SendFinished { result: res })
                            .await;
                    }
                }
            });
        }
    });
}

pub async fn reconcile_rooms_unread(
    client: &IrisClient,
    bot_id: i64,
    rooms: &mut [RoomSummary],
    store: Option<&LocalStore>,
) {
    let Some(s) = store.cloned() else {
        return;
    };
    let read_states = match tokio::task::spawn_blocking(move || s.load_read_states()).await {
        Ok(Ok(map)) => map,
        _ => return,
    };

    let mut need_exact_count: Vec<(String, i64)> = Vec::new();
    let mut synced_zero_on_server: Vec<(String, i64)> = Vec::new();

    for room in rooms.iter_mut() {
        if room.unread_count == 0 {
            // User already read this room on phone/Redroid; keep local cursor synced!
            if room.last_log_id > 0 {
                synced_zero_on_server.push((room.id.clone(), room.last_log_id));
            }
            continue;
        }
        if let Some(rs) = read_states.get(&room.id)
            && rs.last_read_log_id > 0
        {
            if room.last_log_id <= rs.last_read_log_id {
                room.unread_count = 0;
            } else {
                need_exact_count.push((room.id.clone(), rs.last_read_log_id));
            }
        }
    }

    if !synced_zero_on_server.is_empty()
        && let Some(s) = store.cloned()
    {
        let _ = tokio::task::spawn_blocking(move || {
            for (rid, lid) in synced_zero_on_server {
                let _ = s.mark_room_read(&rid, lid);
            }
        })
        .await;
    }

    if !need_exact_count.is_empty()
        && let Ok(exact_counts) = client.count_unread_since(&need_exact_count, bot_id).await
    {
        for room in rooms.iter_mut() {
            if let Some(&cnt) = exact_counts.get(&room.id) {
                // If server unread is below the 300 cap, never exceed server unread;
                // if server is stuck at 300+, trust the exact count since our local read cursor.
                room.unread_count = if room.unread_count < 300 {
                    cnt.min(room.unread_count)
                } else {
                    cnt
                };
            }
        }
    }
}

async fn run_profile_check(
    client: &IrisClient,
    bot_id: i64,
    room_id: &str,
    link_id: Option<i64>,
    store: Option<&LocalStore>,
    event_tx: &async_channel::Sender<BackendEvent>,
) {
    let members_fut = client.fetch_room_members(room_id, link_id);
    let own_fut = client.fetch_own_open_profiles(bot_id);
    let bot_fut = async {
        if bot_id > 0 {
            client.fetch_user_profile(bot_id).await.ok()
        } else {
            None
        }
    };

    let (members_res, own_res, bot_profile) = tokio::join!(members_fut, own_fut, bot_fut);
    let members = members_res.unwrap_or_default();
    let own_profiles = own_res.unwrap_or_default();
    let is_open_chat = link_id.is_some();

    if members.is_empty() && own_profiles.is_empty() && bot_profile.is_none() {
        return;
    }

    if let Some(s) = store.cloned() {
        let rid = room_id.to_string();
        let m_c = members.clone();
        let o_c = own_profiles.clone();
        let b_c = bot_profile.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _ = s.upsert_room_profiles(&rid, &m_c);
            if !is_open_chat {
                let _ = s.upsert_global_profiles(&m_c);
            }
            let _ = s.save_own_profiles(&o_c);
            if let Some(bp) = b_c {
                let _ = s.upsert_global_profiles(&[bp]);
            }
        })
        .await;
    }

    let _ = event_tx
        .send(BackendEvent::ProfilesChecked {
            room_id: room_id.to_string(),
            is_open_chat,
            members,
            own_profiles,
            bot_profile,
        })
        .await;
}
