use crate::config::{AppConfig, normalize_base_url};
use crate::iris::{
    ChatMessage, IrisClient, ShareCard, MessageContent, MessagesPage, RoomFilter, RoomKind,
    RoomSummary, SearchHit, ServerStatus, UserProfile, first_line_preview, parse_frame,
};
use crate::reconcile_rooms_unread;
use crate::storage::LocalStore;
use anyhow::{Context, Result, anyhow, bail};
use chrono::{Duration as ChronoDuration, Local, NaiveDate, NaiveDateTime, TimeZone};
use clap::{Args, Parser, Subcommand, ValueEnum};
use futures_util::SinkExt;
use futures_util::stream::{self, StreamExt};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::time::Duration;
use tokio_tungstenite::connect_async;

const MAX_PAGINATION_PAGES: usize = 12;
const PAGE_FETCH_SIZE: usize = 100;

#[derive(Parser, Debug)]
#[command(
    name = "irischat",
    version,
    about = "IrisChat — Native GPUI messenger & headless CLI for Iris",
    long_about = "인자 없이 실행하면 GPUI 네이티브 GUI가 열리고, 서브커맨드를 주면 헤드리스 CLI 모드로 동작합니다."
)]
pub struct Cli {
    /// Iris 서버 URL 오버라이드 (기본값: config.toml)
    #[arg(long, global = true, env = "IRISCHAT_URL")]
    pub url: Option<String>,

    /// 사람/LLM용 텍스트 대신 JSON 형식으로 출력
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Iris 서버 연결 상태, 봇 계정, 로컬 캐시 정보 확인
    Status,

    /// 채팅방 목록 조회 (로컬 읽음 상태 반영)
    Rooms(RoomsArgs),

    /// 특정 채팅방의 메시지 조회 (방 ID 또는 방 이름 부분 일치)
    #[command(visible_aliases = ["msg", "msgs", "history"])]
    Messages(MessagesArgs),

    /// 안 읽은 방들과 안 읽은 메시지만 한 번에 모아서 출력 (AI 요약용)
    Unread(UnreadArgs),

    /// 전체 또는 특정 채팅방 메시지 검색
    Search(SearchArgs),

    /// 특정 채팅방의 참여자 목록 조회
    Members(MembersArgs),

    /// 사용자 ID로 프로필 조회
    User(UserArgs),

    /// 채팅방에 텍스트 또는 이미지 전송
    Send(SendArgs),

    /// 로컬 읽음 상태(room_read_state) 갱신
    Read(ReadArgs),

    /// Iris WebSocket으로 실시간 메시지 스트리밍 수신
    Watch(WatchArgs),
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomKindArg {
    All,
    Regular,
    Open,
    Direct,
    Group,
    Memo,
    Plus,
}

impl RoomKindArg {
    pub fn matches(self, kind: &RoomKind) -> bool {
        match self {
            Self::All => true,
            Self::Regular => kind.matches_filter(RoomFilter::Regular, true),
            Self::Open => kind.is_open_chat(),
            Self::Direct => matches!(kind, RoomKind::DirectChat),
            Self::Group => matches!(kind, RoomKind::MultiChat),
            Self::Memo => matches!(kind, RoomKind::MemoChat),
            Self::Plus => matches!(kind, RoomKind::PlusChat),
        }
    }
}

#[derive(Args, Debug)]
pub struct RoomsArgs {
    /// 안 읽은 메시지가 있는 방만 표시
    #[arg(short, long)]
    pub unread: bool,

    /// 방 종류 필터
    #[arg(long, value_enum, default_value_t = RoomKindArg::All)]
    pub kind: RoomKindArg,

    /// 방 이름 또는 ID 부분 일치 필터
    #[arg(short, long)]
    pub filter: Option<String>,

    /// 최대 표시 개수 (0이면 제한 없음)
    #[arg(short = 'n', long, default_value_t = 30)]
    pub limit: usize,

    /// Iris에 요청하지 않고 로컬 SQLite 캐시에서만 조회
    #[arg(long)]
    pub cached: bool,
}

#[derive(Args, Debug)]
pub struct MessagesArgs {
    /// 채팅방 ID 또는 방 이름(부분 일치)
    pub room: String,

    /// 가져올 최대 메시지 개수 (기본 30, --since/--unread 지정 시 기본 200)
    #[arg(short = 'n', long)]
    pub limit: Option<usize>,

    /// 지정한 log_id 이전(더 오래된) 메시지 조회
    #[arg(long)]
    pub before: Option<i64>,

    /// 지정한 log_id 전후 문맥 메시지 조회
    #[arg(long, conflicts_with = "before")]
    pub around: Option<i64>,

    /// 지정 시각 이후 메시지만 조회 (예: 30m, 2h, 1d, today, yesterday, 2026-12-05, 2026-12-05 09:00)
    #[arg(long)]
    pub since: Option<String>,

    /// 로컬 읽음 커서 이후의 안 읽은 메시지만 조회
    #[arg(short, long)]
    pub unread: bool,

    /// 텍스트 출력에 각 메시지의 log_id 표시
    #[arg(long)]
    pub show_ids: bool,

    /// 발신자 닉네임 보강 조회 건너뛰기
    #[arg(long)]
    pub no_resolve_names: bool,

    /// Iris에 요청하지 않고 로컬 SQLite 캐시에서만 조회
    #[arg(long)]
    pub cached: bool,
}

#[derive(Args, Debug)]
pub struct UnreadArgs {
    /// 방 종류 필터
    #[arg(long, value_enum, default_value_t = RoomKindArg::All)]
    pub kind: RoomKindArg,

    /// 방 이름 또는 ID 부분 일치 필터
    #[arg(short, long)]
    pub filter: Option<String>,

    /// 최대 방 개수
    #[arg(long, default_value_t = 20)]
    pub max_rooms: usize,

    /// 방당 가져올 최대 안 읽은 메시지 개수
    #[arg(long, default_value_t = 50)]
    pub limit_per_room: usize,

    /// 텍스트 출력에 각 메시지의 log_id 표시
    #[arg(long)]
    pub show_ids: bool,

    /// 출력한 방들을 로컬 읽음 상태로 표시
    #[arg(long)]
    pub mark_read: bool,
}

#[derive(Args, Debug)]
pub struct SearchArgs {
    /// 검색할 키워드
    pub query: String,

    /// 특정 채팅방(ID 또는 이름)으로 검색 제한
    #[arg(short, long)]
    pub room: Option<String>,

    /// 최대 검색 결과 개수
    #[arg(short = 'n', long, default_value_t = 20)]
    pub limit: usize,
}

#[derive(Args, Debug)]
pub struct MembersArgs {
    /// 채팅방 ID 또는 방 이름(부분 일치)
    pub room: String,

    /// 닉네임 또는 user_id 필터
    #[arg(short, long)]
    pub filter: Option<String>,

    /// 최대 표시 개수 (0이면 제한 없음)
    #[arg(short = 'n', long, default_value_t = 100)]
    pub limit: usize,
}

#[derive(Args, Debug)]
pub struct UserArgs {
    /// 조회할 사용자 ID
    pub user_id: i64,
}

#[derive(Args, Debug)]
pub struct SendArgs {
    /// 대상 채팅방 ID 또는 방 이름(부분 일치)
    pub room: String,

    /// 보낼 텍스트 메시지 ('-'를 주면 stdin에서 읽음)
    pub text: Option<String>,

    /// stdin에서 메시지 텍스트 읽기
    #[arg(long)]
    pub stdin: bool,

    /// 함께 전송할 이미지 파일 경로 (여러 번 지정 가능)
    #[arg(short, long = "image")]
    pub images: Vec<PathBuf>,

    /// 답장/스레드 대상 ID (Iris threadId)
    #[arg(long, visible_alias = "thread")]
    pub reply: Option<String>,

    /// 실제로 전송하지 않고 대상 방과 페이로드만 검증·출력
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Args, Debug)]
pub struct ReadArgs {
    /// 읽음 처리할 채팅방 ID 또는 방 이름(부분 일치)
    pub room: Option<String>,

    /// 모든 채팅방을 읽음 처리
    #[arg(long, conflicts_with = "room")]
    pub all: bool,

    /// 지정한 log_id까지 읽음 처리 (생략 시 방의 최신 메시지까지)
    #[arg(long, conflicts_with = "all")]
    pub up_to: Option<i64>,
}

#[derive(Args, Debug)]
pub struct WatchArgs {
    /// 특정 채팅방(ID 또는 이름) 메시지만 수신
    #[arg(short, long)]
    pub room: Option<String>,

    /// 지정한 개수의 메시지를 받으면 종료
    #[arg(short = 'n', long)]
    pub count: Option<usize>,

    /// 지정한 초가 지나면 종료
    #[arg(long)]
    pub timeout: Option<u64>,

    /// 텍스트 출력에 각 메시지의 log_id 표시
    #[arg(long)]
    pub show_ids: bool,
}

#[derive(Serialize)]
struct StatusOutput {
    iris_url: String,
    config_path: String,
    cache_db_path: String,
    cached_rooms: usize,
    status: ServerStatus,
}

#[derive(Serialize)]
struct RoomMessagesOutput {
    room: RoomSummary,
    messages: Vec<ChatMessage>,
    next_cursor: Option<i64>,
    has_more: bool,
}

#[derive(Serialize)]
struct UnreadRoomDigest {
    room: RoomSummary,
    unread_messages: Vec<ChatMessage>,
}

#[derive(Serialize)]
struct UnreadDigestOutput {
    total_unread_rooms: usize,
    total_unread_messages: u64,
    rooms: Vec<UnreadRoomDigest>,
}

#[derive(Serialize)]
struct SendOutput {
    dry_run: bool,
    room_id: String,
    room_name: String,
    text: Option<String>,
    images: Vec<String>,
    thread_id: Option<String>,
}

#[derive(Serialize)]
struct ReadOutput {
    marked_rooms: usize,
    room_id: Option<String>,
    room_name: Option<String>,
    last_read_log_id: Option<i64>,
}

struct CliContext {
    iris_url: String,
    client: IrisClient,
    store: Option<LocalStore>,
    json: bool,
}

impl CliContext {
    fn new(url_override: Option<String>, json: bool) -> Result<Self> {
        let cfg = AppConfig::load();
        let iris_url = url_override
            .as_deref()
            .map(normalize_base_url)
            .filter(|u| !u.is_empty())
            .unwrap_or(cfg.iris_url);
        if iris_url.is_empty() {
            let cfg_path = AppConfig::config_path();
            bail!(
                "Iris 서버 URL이 설정되어 있지 않습니다.\n\
                 --url http://<호스트>:<포트> 옵션이나 IRISCHAT_URL 환경변수를 지정하거나,\n\
                 GUI 설정 또는 {} 의 iris_url 을 설정해 주세요.",
                cfg_path.display()
            );
        }
        let client = IrisClient::new(&iris_url)?;
        let store = LocalStore::open_default().ok();
        Ok(Self {
            iris_url,
            client,
            store,
            json,
        })
    }

    async fn resolve_bot_id(&self) -> i64 {
        if let Ok(status) = self.client.get_status().await
            && let Some(bid) = status.bot_id
            && bid > 0
        {
            return bid;
        }
        if let Some(store) = self.store.clone()
            && let Ok(Ok(startup)) =
                tokio::task::spawn_blocking(move || store.load_startup_state()).await
            && startup.bot_id > 0
        {
            return startup.bot_id;
        }
        0
    }

    async fn fetch_reconciled_rooms(
        &self,
        bot_id: i64,
        cached_only: bool,
    ) -> Result<(Vec<RoomSummary>, HashMap<i64, UserProfile>)> {
        if cached_only {
            let store = self
                .store
                .clone()
                .ok_or_else(|| anyhow!("로컬 SQLite 캐시를 열 수 없습니다"))?;
            let startup = tokio::task::spawn_blocking(move || store.load_startup_state())
                .await
                .context("로컬 캐시 로드 실패")??;
            return Ok((startup.rooms, startup.own_profiles));
        }

        let (mut rooms, own_profiles) = self.client.fetch_rooms_and_own_profiles(bot_id).await?;
        reconcile_rooms_unread(&self.client, bot_id, &mut rooms, self.store.as_ref()).await;
        Ok((rooms, own_profiles))
    }

    async fn resolve_room(
        &self,
        query: &str,
        bot_id: i64,
        cached_only: bool,
    ) -> Result<(RoomSummary, HashMap<i64, UserProfile>)> {
        let (rooms, own_profiles) = self.fetch_reconciled_rooms(bot_id, cached_only).await?;
        let room = resolve_room_from_list(query, &rooms)?;
        Ok((room, own_profiles))
    }
}

pub fn run(cli: Cli, command: Command) -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(4)
        .enable_all()
        .build()
        .context("Tokio 런타임 생성 실패")?;

    let ctx = CliContext::new(cli.url, cli.json)?;
    rt.block_on(dispatch(&ctx, command))
}

async fn dispatch(ctx: &CliContext, command: Command) -> Result<()> {
    match command {
        Command::Status => cmd_status(ctx).await,
        Command::Rooms(args) => cmd_rooms(ctx, args).await,
        Command::Messages(args) => cmd_messages(ctx, args).await,
        Command::Unread(args) => cmd_unread(ctx, args).await,
        Command::Search(args) => cmd_search(ctx, args).await,
        Command::Members(args) => cmd_members(ctx, args).await,
        Command::User(args) => cmd_user(ctx, args).await,
        Command::Send(args) => cmd_send(ctx, args).await,
        Command::Read(args) => cmd_read(ctx, args).await,
        Command::Watch(args) => cmd_watch(ctx, args).await,
    }
}

async fn cmd_status(ctx: &CliContext) -> Result<()> {
    let status = ctx.client.get_status().await?;
    let cached_rooms = if let Some(store) = ctx.store.clone() {
        tokio::task::spawn_blocking(move || store.load_startup_state().map(|s| s.rooms.len()))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(0)
    } else {
        0
    };

    let config_path = AppConfig::config_path().display().to_string();
    let cache_db_path = AppConfig::cache_dir().join("cache.db").display().to_string();

    if ctx.json {
        let out = StatusOutput {
            iris_url: ctx.iris_url.clone(),
            config_path,
            cache_db_path,
            cached_rooms,
            status,
        };
        print_json(&out)?;
        return Ok(());
    }

    println!("Iris URL     : {}", ctx.iris_url);
    println!(
        "서버 상태    : running={}, db_observing={}, ws_subscribers={}",
        opt_bool(status.server_running),
        opt_bool(status.db_observing),
        status
            .ws_subscribers
            .map(|n| n.to_string())
            .unwrap_or_else(|| "?".into())
    );
    println!(
        "계정(봇)     : {} (id={})",
        status.bot_name.as_deref().unwrap_or("(알 수 없음)"),
        status
            .bot_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "?".into())
    );
    if let Some(sc) = &status.sqlcipher {
        println!(
            "SQLCipher    : loaded={}, db_readable={}, user_db_readable={}",
            sc.loaded,
            opt_bool(sc.crypto_database_readable),
            opt_bool(sc.crypto_user_database_readable)
        );
    }
    println!("설정 파일    : {config_path}");
    println!("로컬 캐시    : {cache_db_path} ({cached_rooms}개 방 캐시됨)");
    Ok(())
}

async fn cmd_rooms(ctx: &CliContext, args: RoomsArgs) -> Result<()> {
    let bot_id = if args.cached {
        0
    } else {
        ctx.resolve_bot_id().await
    };
    let (mut rooms, _) = ctx.fetch_reconciled_rooms(bot_id, args.cached).await?;

    let filter_lc = args.filter.as_deref().map(str::to_lowercase);
    rooms.retain(|r| {
        if args.unread && r.unread_count == 0 {
            return false;
        }
        if !args.kind.matches(&r.kind) {
            return false;
        }
        if let Some(q) = &filter_lc {
            let name_match = r.name.to_lowercase().contains(q);
            let id_match = r.id.contains(q.as_str());
            if !name_match && !id_match {
                return false;
            }
        }
        true
    });

    if args.limit > 0 && rooms.len() > args.limit {
        rooms.truncate(args.limit);
    }

    if ctx.json {
        print_json(&rooms)?;
        return Ok(());
    }

    if rooms.is_empty() {
        println!("조건에 맞는 채팅방이 없습니다.");
        return Ok(());
    }

    for r in &rooms {
        let unread_part = if r.unread_count > 0 {
            format!(" [안읽음 {}]", r.unread_count)
        } else {
            String::new()
        };
        let ts = format_timestamp(r.last_updated_at);
        let preview = first_line_preview(&r.last_message, 60);
        println!(
            "[{}] {} (id={}, {}명){} · {}",
            r.kind.badge_label(),
            r.name,
            r.id,
            r.active_members_count,
            unread_part,
            ts
        );
        if !preview.is_empty() {
            println!("    {preview}");
        }
    }
    Ok(())
}

async fn cmd_messages(ctx: &CliContext, args: MessagesArgs) -> Result<()> {
    let since_ts = match &args.since {
        Some(spec) => Some(parse_since_spec(spec, Local::now().timestamp())?),
        None => None,
    };

    let bot_id = if args.cached {
        0
    } else {
        ctx.resolve_bot_id().await
    };
    let (room, own_profiles) = ctx.resolve_room(&args.room, bot_id, args.cached).await?;

    let limit = args.limit.unwrap_or_else(|| {
        if since_ts.is_some() || args.unread {
            200
        } else {
            30
        }
    });

    let read_cursor = if args.unread {
        load_room_read_cursor(ctx.store.as_ref(), &room.id).await
    } else {
        None
    };

    let mut page = if args.cached {
        let store = ctx
            .store
            .clone()
            .ok_or_else(|| anyhow!("로컬 SQLite 캐시를 열 수 없습니다"))?;
        let rid = room.id.clone();
        let before = args.before;
        tokio::task::spawn_blocking(move || store.load_messages(&rid, before, limit)).await??
    } else if let Some(around_id) = args.around {
        ctx.client
            .fetch_messages_around(&room.id, around_id, limit, bot_id)
            .await?
    } else {
        fetch_messages_paginated(
            &ctx.client,
            &room.id,
            args.before,
            limit,
            bot_id,
            since_ts,
            read_cursor,
        )
        .await?
    };

    if let Some(ts) = since_ts {
        page.items.retain(|m| m.created_at >= ts);
    }

    if args.unread {
        if let Some(cursor) = read_cursor {
            page.items.retain(|m| m.log_id > cursor);
        } else if room.unread_count > 0 {
            let take_n = (room.unread_count as usize).min(limit);
            if page.items.len() > take_n {
                let start = page.items.len() - take_n;
                page.items = page.items.split_off(start);
            }
        } else {
            page.items.clear();
        }
    }

    if page.items.len() > limit {
        let start = page.items.len() - limit;
        page.items = page.items.split_off(start);
    }

    if !args.no_resolve_names && !page.items.is_empty() {
        enrich_sender_names(
            &ctx.client,
            ctx.store.as_ref(),
            &room,
            &own_profiles,
            &mut page.items,
            args.cached,
        )
        .await;
    }

    if ctx.json {
        let out = RoomMessagesOutput {
            room,
            messages: page.items,
            next_cursor: page.next_cursor,
            has_more: page.has_more,
        };
        print_json(&out)?;
        return Ok(());
    }

    println!(
        "=== {} (id={}, {}, {}개 메시지) ===",
        room.name,
        room.id,
        room.kind.badge_label(),
        page.items.len()
    );
    if page.items.is_empty() {
        println!("(메시지가 없습니다)");
        return Ok(());
    }

    for msg in &page.items {
        println!("{}", format_message_line(msg, args.show_ids));
    }
    if page.has_more
        && let Some(cursor) = page.next_cursor
    {
        println!("--- 이전 메시지 더 있음 (--before {cursor}) ---");
    }
    Ok(())
}

async fn cmd_unread(ctx: &CliContext, args: UnreadArgs) -> Result<()> {
    let bot_id = ctx.resolve_bot_id().await;
    let (mut rooms, own_profiles) = ctx.fetch_reconciled_rooms(bot_id, false).await?;

    let filter_lc = args.filter.as_deref().map(str::to_lowercase);
    rooms.retain(|r| {
        if r.unread_count == 0 {
            return false;
        }
        if !args.kind.matches(&r.kind) {
            return false;
        }
        if let Some(q) = &filter_lc
            && !r.name.to_lowercase().contains(q)
            && !r.id.contains(q.as_str())
        {
            return false;
        }
        true
    });

    if args.max_rooms > 0 && rooms.len() > args.max_rooms {
        rooms.truncate(args.max_rooms);
    }

    let read_states = if let Some(store) = ctx.store.clone() {
        tokio::task::spawn_blocking(move || store.load_read_states())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    } else {
        HashMap::new()
    };

    let limit_per_room = args.limit_per_room.max(1);
    let client = ctx.client.clone();
    let store_opt = ctx.store.clone();
    let own_profiles = std::sync::Arc::new(own_profiles);
    let read_states = std::sync::Arc::new(read_states);

    let mut ordered: Vec<(usize, UnreadRoomDigest)> = stream::iter(rooms.into_iter().enumerate())
        .map(|(idx, room)| {
            let client = client.clone();
            let store_opt = store_opt.clone();
            let own_profiles = own_profiles.clone();
            let read_states = read_states.clone();
            async move {
                let cursor = read_states
                    .get(&room.id)
                    .map(|rs| rs.last_read_log_id)
                    .filter(|&id| id > 0);
                let fetch_n = (room.unread_count as usize).clamp(1, limit_per_room);
                let mut items = match fetch_messages_paginated(
                    &client,
                    &room.id,
                    None,
                    fetch_n.max(20).min(limit_per_room),
                    bot_id,
                    None,
                    cursor,
                )
                .await
                {
                    Ok(page) => page.items,
                    Err(_) => Vec::new(),
                };

                if let Some(c) = cursor {
                    items.retain(|m| m.log_id > c);
                } else if items.len() > fetch_n {
                    let start = items.len() - fetch_n;
                    items = items.split_off(start);
                }

                if items.len() > limit_per_room {
                    let start = items.len() - limit_per_room;
                    items = items.split_off(start);
                }

                if !items.is_empty() {
                    enrich_sender_names(
                        &client,
                        store_opt.as_ref(),
                        &room,
                        &own_profiles,
                        &mut items,
                        false,
                    )
                    .await;
                }

                (
                    idx,
                    UnreadRoomDigest {
                        room,
                        unread_messages: items,
                    },
                )
            }
        })
        .buffer_unordered(6)
        .collect()
        .await;

    ordered.sort_by_key(|(idx, _)| *idx);
    let rooms_digest: Vec<UnreadRoomDigest> = ordered.into_iter().map(|(_, d)| d).collect();

    if args.mark_read
        && let Some(store) = ctx.store.clone()
    {
        let cursors: Vec<(String, i64)> = rooms_digest
            .iter()
            .filter_map(|d| {
                let max_log = d
                    .unread_messages
                    .last()
                    .map(|m| m.log_id)
                    .unwrap_or(0)
                    .max(d.room.last_log_id);
                if max_log > 0 {
                    Some((d.room.id.clone(), max_log))
                } else {
                    None
                }
            })
            .collect();
        if !cursors.is_empty() {
            let _ = tokio::task::spawn_blocking(move || {
                for (rid, lid) in cursors {
                    let _ = store.mark_room_read(&rid, lid);
                }
            })
            .await;
        }
    }

    let total_unread_rooms = rooms_digest.len();
    let total_unread_messages: u64 = rooms_digest.iter().map(|d| d.room.unread_count).sum();

    if ctx.json {
        let out = UnreadDigestOutput {
            total_unread_rooms,
            total_unread_messages,
            rooms: rooms_digest,
        };
        print_json(&out)?;
        return Ok(());
    }

    if rooms_digest.is_empty() {
        println!("안 읽은 메시지가 없습니다.");
        return Ok(());
    }

    println!(
        "안 읽은 채팅방 {total_unread_rooms}개 (총 {total_unread_messages}개 안 읽음)\n"
    );
    for digest in &rooms_digest {
        println!(
            "=== {} (id={}, {}, 안읽음 {}) ===",
            digest.room.name,
            digest.room.id,
            digest.room.kind.badge_label(),
            digest.room.unread_count
        );
        if digest.unread_messages.is_empty() {
            let preview = first_line_preview(&digest.room.last_message, 80);
            if !preview.is_empty() {
                println!("  (최근 미리보기) {preview}");
            }
        } else {
            for msg in &digest.unread_messages {
                println!("{}", format_message_line(msg, args.show_ids));
            }
        }
        println!();
    }
    Ok(())
}

async fn cmd_search(ctx: &CliContext, args: SearchArgs) -> Result<()> {
    let room_id = if let Some(room_query) = &args.room {
        let bot_id = ctx.resolve_bot_id().await;
        let (room, _) = ctx.resolve_room(room_query, bot_id, false).await?;
        Some(room.id)
    } else {
        None
    };

    let hits: Vec<SearchHit> = ctx
        .client
        .search_messages(&args.query, room_id.as_deref(), args.limit)
        .await?;

    if ctx.json {
        print_json(&hits)?;
        return Ok(());
    }

    if hits.is_empty() {
        println!("'{}' 검색 결과가 없습니다.", args.query);
        return Ok(());
    }

    for hit in &hits {
        let room_label = hit
            .room_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(hit.chat_id.as_deref())
            .unwrap_or("?");
        let room_id_str = hit.resolved_room_id().unwrap_or_else(|| "?".to_string());
        let sender = hit
            .sender_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(hit.user_id.as_deref())
            .unwrap_or("?");
        let ts = hit
            .created_at
            .as_deref()
            .and_then(|s| s.parse::<i64>().ok())
            .map(format_timestamp)
            .or_else(|| hit.created_at.clone())
            .unwrap_or_else(|| "-".into());
        println!(
            "[{ts}] {room_label} (room={room_id_str}, log_id={}) · {sender}: {}",
            hit.id,
            first_line_preview(&hit.preview, 120)
        );
    }
    Ok(())
}

async fn cmd_members(ctx: &CliContext, args: MembersArgs) -> Result<()> {
    let bot_id = ctx.resolve_bot_id().await;
    let (room, _) = ctx.resolve_room(&args.room, bot_id, false).await?;
    let mut members = ctx
        .client
        .fetch_room_members(&room.id, room.link_id)
        .await?;

    if let Some(filter) = args.filter.as_deref().map(str::to_lowercase) {
        members.retain(|m| {
            let name_match = m
                .nickname
                .as_deref()
                .map(|n| n.to_lowercase().contains(&filter))
                .unwrap_or(false);
            let id_match = m.user_id.to_string().contains(filter.as_str());
            name_match || id_match
        });
    }

    if args.limit > 0 && members.len() > args.limit {
        members.truncate(args.limit);
    }

    if ctx.json {
        print_json(&members)?;
        return Ok(());
    }

    println!(
        "=== {} (id={}, 참여자 {}명 표시) ===",
        room.name,
        room.id,
        members.len()
    );
    for m in &members {
        let name = m.nickname.as_deref().unwrap_or("(이름 없음)");
        println!("- {name} (user_id={})", m.user_id);
    }
    Ok(())
}

async fn cmd_user(ctx: &CliContext, args: UserArgs) -> Result<()> {
    let profile = ctx.client.fetch_user_profile(args.user_id).await?;
    if ctx.json {
        print_json(&profile)?;
        return Ok(());
    }
    println!("user_id : {}", profile.user_id);
    println!("닉네임  : {}", profile.nickname.as_deref().unwrap_or("(없음)"));
    if let Some(url) = &profile.profile_image_url {
        println!("프로필  : {url}");
    }
    Ok(())
}

async fn cmd_send(ctx: &CliContext, args: SendArgs) -> Result<()> {
    let text = if args.stdin || args.text.as_deref() == Some("-") {
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .context("stdin에서 메시지 읽기 실패")?;
        let trimmed = buf.trim_end_matches(['\r', '\n']).to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    } else {
        args.text.filter(|t| !t.is_empty())
    };

    if text.is_none() && args.images.is_empty() {
        bail!("보낼 텍스트 메시지 또는 --image 중 하나 이상을 지정해야 합니다.");
    }

    let mut loaded_images: Vec<(String, Vec<u8>)> = Vec::with_capacity(args.images.len());
    let mut image_names: Vec<String> = Vec::with_capacity(args.images.len());
    for path in &args.images {
        let bytes = std::fs::read(path)
            .with_context(|| format!("이미지 파일을 읽을 수 없습니다: {}", path.display()))?;
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("image.png")
            .to_string();
        image_names.push(name.clone());
        loaded_images.push((name, bytes));
    }

    let bot_id = ctx.resolve_bot_id().await;
    let (room, _) = ctx.resolve_room(&args.room, bot_id, false).await?;

    if !args.dry_run {
        if !loaded_images.is_empty() {
            ctx.client.send_images(&room.id, loaded_images).await?;
        }
        if let Some(body) = &text {
            ctx.client
                .send_text(&room.id, body, args.reply.clone())
                .await?;
        }
    }

    if ctx.json {
        let out = SendOutput {
            dry_run: args.dry_run,
            room_id: room.id,
            room_name: room.name,
            text,
            images: image_names,
            thread_id: args.reply,
        };
        print_json(&out)?;
        return Ok(());
    }

    if args.dry_run {
        println!("[DRY-RUN] 실제 전송하지 않음");
    }
    println!("대상 방 : {} (id={})", room.name, room.id);
    if !image_names.is_empty() {
        println!("이미지  : {}", image_names.join(", "));
    }
    if let Some(body) = &text {
        println!("텍스트  : {body}");
    }
    if let Some(tid) = &args.reply {
        println!("답장 ID : {tid}");
    }
    if !args.dry_run {
        println!("전송 완료.");
    }
    Ok(())
}

async fn cmd_read(ctx: &CliContext, args: ReadArgs) -> Result<()> {
    let store = ctx
        .store
        .clone()
        .ok_or_else(|| anyhow!("로컬 SQLite 캐시를 열 수 없습니다"))?;

    let bot_id = ctx.resolve_bot_id().await;

    if args.all {
        let (rooms, _) = ctx.fetch_reconciled_rooms(bot_id, false).await?;
        let cursors: Vec<(String, i64)> = rooms
            .iter()
            .filter(|r| r.last_log_id > 0)
            .map(|r| (r.id.clone(), r.last_log_id))
            .collect();
        let count = cursors.len();
        tokio::task::spawn_blocking(move || store.mark_all_rooms_read(&cursors)).await??;

        if ctx.json {
            print_json(&ReadOutput {
                marked_rooms: count,
                room_id: None,
                room_name: None,
                last_read_log_id: None,
            })?;
        } else {
            println!("{count}개 채팅방을 모두 읽음 처리했습니다.");
        }
        return Ok(());
    }

    let Some(room_query) = args.room.as_deref() else {
        bail!("읽음 처리할 채팅방 또는 --all 옵션을 지정해 주세요.");
    };

    let (room, _) = ctx.resolve_room(room_query, bot_id, false).await?;
    let target_log_id = if let Some(explicit) = args.up_to {
        explicit
    } else if room.last_log_id > 0 {
        room.last_log_id
    } else {
        ctx.client
            .fetch_messages(&room.id, None, 1, bot_id)
            .await?
            .items
            .last()
            .map(|m| m.log_id)
            .unwrap_or(0)
    };

    if target_log_id <= 0 {
        bail!("방 '{}'의 최신 log_id를 확인할 수 없습니다.", room.name);
    }

    let rid = room.id.clone();
    tokio::task::spawn_blocking(move || store.mark_room_read(&rid, target_log_id)).await??;

    if ctx.json {
        print_json(&ReadOutput {
            marked_rooms: 1,
            room_id: Some(room.id),
            room_name: Some(room.name),
            last_read_log_id: Some(target_log_id),
        })?;
    } else {
        println!(
            "'{}' (id={}) 읽음 처리 완료 (log_id={target_log_id}).",
            room.name, room.id
        );
    }
    Ok(())
}

async fn cmd_watch(ctx: &CliContext, args: WatchArgs) -> Result<()> {
    let bot_id = ctx.resolve_bot_id().await;
    let room_filter = if let Some(q) = &args.room {
        let (room, _) = ctx.resolve_room(q, bot_id, false).await?;
        Some(room)
    } else {
        None
    };

    let ws_url = ctx.client.ws_url();
    let (ws_stream, _) = connect_async(&ws_url)
        .await
        .with_context(|| format!("Iris WebSocket 연결 실패 ({ws_url})"))?;
    let (mut write, mut read) = ws_stream.split();

    if !ctx.json {
        if let Some(r) = &room_filter {
            eprintln!("실시간 수신 시작: {} (id={}) — {ws_url}", r.name, r.id);
        } else {
            eprintln!("실시간 수신 시작 (전체 방) — {ws_url}");
        }
    }

    let deadline = args
        .timeout
        .map(|secs| tokio::time::Instant::now() + Duration::from_secs(secs));
    let mut received: usize = 0;

    loop {
        let next_frame = match deadline {
            Some(dl) => match tokio::time::timeout_at(dl, read.next()).await {
                Ok(item) => item,
                Err(_) => break,
            },
            None => read.next().await,
        };

        let Some(frame_res) = next_frame else {
            break;
        };
        let msg = frame_res.context("WebSocket 수신 오류")?;
        if let tokio_tungstenite::tungstenite::Message::Ping(payload) = msg {
            let _ = write
                .send(tokio_tungstenite::tungstenite::Message::Pong(payload))
                .await;
            continue;
        }
        if !msg.is_text() {
            continue;
        }
        let Ok(text) = msg.to_text() else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(text) else {
            continue;
        };
        let Some(parsed) = parse_frame(&val, bot_id) else {
            continue;
        };

        if let Some(rf) = &room_filter
            && parsed.room_id != rf.id
        {
            continue;
        }

        if ctx.json {
            let line = serde_json::to_string(&parsed)?;
            println!("{line}");
        } else {
            let room_tag = parsed
                .room_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&parsed.room_id);
            println!("[{room_tag}] {}", format_message_line(&parsed, args.show_ids));
        }
        let _ = io::stdout().flush();

        received += 1;
        if let Some(max_n) = args.count
            && received >= max_n
        {
            break;
        }
    }

    Ok(())
}

async fn load_room_read_cursor(store: Option<&LocalStore>, room_id: &str) -> Option<i64> {
    let store = store.cloned()?;
    let rid = room_id.to_string();
    tokio::task::spawn_blocking(move || {
        store
            .load_read_states()
            .ok()
            .and_then(|map| map.get(&rid).map(|rs| rs.last_read_log_id))
            .filter(|&id| id > 0)
    })
    .await
    .ok()
    .flatten()
}

async fn fetch_messages_paginated(
    client: &IrisClient,
    room_id: &str,
    initial_before: Option<i64>,
    limit: usize,
    bot_id: i64,
    since_ts: Option<i64>,
    stop_after_log_id: Option<i64>,
) -> Result<MessagesPage> {
    let target = limit.max(1);
    let mut cursor = initial_before;
    let mut pages_desc: Vec<Vec<ChatMessage>> = Vec::new();
    let mut total_collected = 0usize;
    let mut last_next_cursor = None;
    let mut last_has_more = false;

    for _ in 0..MAX_PAGINATION_PAGES {
        let remaining = target.saturating_sub(total_collected);
        let page_size = if since_ts.is_some() || stop_after_log_id.is_some() {
            PAGE_FETCH_SIZE.min(target.max(50))
        } else {
            remaining.clamp(1, PAGE_FETCH_SIZE)
        };

        let page = client
            .fetch_messages(room_id, cursor, page_size, bot_id)
            .await?;

        last_next_cursor = page.next_cursor;
        last_has_more = page.has_more;

        if page.items.is_empty() {
            break;
        }

        let oldest_ts = page.items.first().map(|m| m.created_at).unwrap_or(0);
        let oldest_log = page.items.first().map(|m| m.log_id).unwrap_or(0);
        total_collected += page.items.len();
        pages_desc.push(page.items);

        let reached_since = since_ts.map(|ts| oldest_ts < ts).unwrap_or(false);
        let reached_cursor = stop_after_log_id
            .map(|stop_id| oldest_log <= stop_id)
            .unwrap_or(false);

        if reached_since || reached_cursor || total_collected >= target || !last_has_more {
            break;
        }

        if let Some(next_c) = last_next_cursor
            && Some(next_c) != cursor
        {
            cursor = Some(next_c);
        } else {
            break;
        }
    }

    // Pages were fetched newest -> oldest; reverse page order to restore chronological order
    pages_desc.reverse();
    let mut items: Vec<ChatMessage> = Vec::with_capacity(total_collected);
    for mut p in pages_desc {
        items.append(&mut p);
    }

    // Deduplicate in case overlapping cursors returned a boundary item
    let mut seen = std::collections::HashSet::with_capacity(items.len());
    items.retain(|m| seen.insert(m.log_id));

    Ok(MessagesPage {
        items,
        next_cursor: last_next_cursor,
        has_more: last_has_more,
    })
}

async fn enrich_sender_names(
    client: &IrisClient,
    store: Option<&LocalStore>,
    room: &RoomSummary,
    own_profiles: &HashMap<i64, UserProfile>,
    messages: &mut [ChatMessage],
    cached_only: bool,
) {
    let mut name_map: HashMap<i64, String> = HashMap::new();

    if let Some(store) = store.cloned() {
        let rid = room.id.clone();
        if let Ok(Ok(cached_profiles)) =
            tokio::task::spawn_blocking(move || store.load_room_profiles(&rid)).await
        {
            for p in cached_profiles {
                if let Some(nick) = p.nickname.filter(|s| !s.is_empty()) {
                    name_map.insert(p.user_id, nick);
                }
            }
        }
    }

    if !cached_only
        && let Ok(members) = client.fetch_room_members(&room.id, room.link_id).await
    {
        for p in members {
            if let Some(nick) = p.nickname.filter(|s| !s.is_empty()) {
                name_map.insert(p.user_id, nick);
            }
        }
    }

    if let Some(lid) = room.link_id
        && let Some(own) = own_profiles.get(&lid)
        && let Some(nick) = own.nickname.as_ref().filter(|s| !s.is_empty())
    {
        name_map.insert(own.user_id, nick.clone());
    }

    for msg in messages.iter_mut() {
        if let Some(nick) = name_map.get(&msg.user_id) {
            msg.sender_name = nick.clone();
        }
    }
}

pub fn resolve_room_from_list(query: &str, rooms: &[RoomSummary]) -> Result<RoomSummary> {
    let q = query.trim();
    if q.is_empty() {
        bail!("채팅방 ID 또는 이름을 입력해 주세요.");
    }

    // 1. Exact ID match
    if let Some(r) = rooms.iter().find(|r| r.id == q) {
        return Ok(r.clone());
    }

    // 2. Exact name match (case-insensitive)
    let q_lc = q.to_lowercase();
    let exact_name: Vec<&RoomSummary> = rooms
        .iter()
        .filter(|r| r.name.to_lowercase() == q_lc)
        .collect();
    if exact_name.len() == 1 {
        return Ok(exact_name[0].clone());
    }

    // 3. Substring match on name (case-insensitive)
    let partial: Vec<&RoomSummary> = rooms
        .iter()
        .filter(|r| r.name.to_lowercase().contains(&q_lc))
        .collect();
    if partial.len() == 1 {
        return Ok(partial[0].clone());
    }
    if partial.len() > 1 {
        let candidates = partial
            .iter()
            .take(10)
            .map(|r| format!("  - {} (id={}, {})", r.name, r.id, r.kind.badge_label()))
            .collect::<Vec<_>>()
            .join("\n");
        bail!(
            "'{}'에 해당하는 채팅방이 {}개 있습니다. 정확한 ID나 이름을 지정해 주세요:\n{}",
            q,
            partial.len(),
            candidates
        );
    }

    // 4. Direct numeric room ID fallback (e.g. room older than top 100)
    if q.chars().all(|c| c.is_ascii_digit()) {
        return Ok(RoomSummary {
            id: q.to_string(),
            name: format!("채팅방 {q}"),
            kind: RoomKind::Unknown(String::new()),
            link_id: None,
            avatar_url: None,
            unread_count: 0,
            active_members_count: 0,
            last_message: String::new(),
            last_updated_at: 0,
            last_log_id: 0,
            peer_user_id: None,
        });
    }

    bail!("'{}'에 해당하는 채팅방을 찾을 수 없습니다. (`irischat rooms`로 목록을 확인해 주세요)", q)
}

pub fn parse_since_spec(spec: &str, now_ts: i64) -> Result<i64> {
    let s = spec.trim();
    if s.is_empty() {
        bail!("--since 값이 비어 있습니다.");
    }

    let lower = s.to_lowercase();
    if lower == "today" {
        let dt = Local
            .timestamp_opt(now_ts, 0)
            .single()
            .ok_or_else(|| anyhow!("현재 시각 변환 실패"))?;
        let start = dt
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .ok_or_else(|| anyhow!("자정 시각 계산 실패"))?;
        return Ok(local_naive_to_ts(start));
    }
    if lower == "yesterday" {
        let dt = Local
            .timestamp_opt(now_ts, 0)
            .single()
            .ok_or_else(|| anyhow!("현재 시각 변환 실패"))?;
        let yday = dt.date_naive() - ChronoDuration::days(1);
        let start = yday
            .and_hms_opt(0, 0, 0)
            .ok_or_else(|| anyhow!("어제 자정 시각 계산 실패"))?;
        return Ok(local_naive_to_ts(start));
    }

    // Relative duration: 30s, 15m, 2h, 7d, 2w
    if let Some((num_part, unit)) = split_duration(&lower)
        && let Ok(val) = num_part.parse::<i64>()
        && val >= 0
    {
        let secs = match unit {
            's' => val,
            'm' => val.saturating_mul(60),
            'h' => val.saturating_mul(3600),
            'd' => val.saturating_mul(86400),
            'w' => val.saturating_mul(7 * 86400),
            _ => bail!("지원하지 않는 시간 단위입니다: {spec}"),
        };
        return Ok(now_ts.saturating_sub(secs));
    }

    // Pure Unix timestamp
    if let Ok(ts) = s.parse::<i64>()
        && ts > 0
    {
        return Ok(ts);
    }

    // RFC3339 (e.g. 2026-12-05T09:00:00+09:00)
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return Ok(dt.timestamp());
    }

    // Local naive datetime formats
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Ok(local_naive_to_ts(ndt));
        }
    }

    // Local date (YYYY-MM-DD)
    if let Ok(nd) = NaiveDate::parse_from_str(s, "%Y-%m-%d")
        && let Some(ndt) = nd.and_hms_opt(0, 0, 0)
    {
        return Ok(local_naive_to_ts(ndt));
    }

    bail!(
        "--since 형식을 해석할 수 없습니다: '{spec}' (예: 30m, 2h, 1d, today, yesterday, 2026-12-05, '2026-12-05 09:00')"
    )
}

fn split_duration(s: &str) -> Option<(&str, char)> {
    let last = s.chars().last()?;
    if matches!(last, 's' | 'm' | 'h' | 'd' | 'w') {
        let num = &s[..s.len() - last.len_utf8()];
        if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
            return Some((num, last));
        }
    }
    None
}

fn local_naive_to_ts(ndt: NaiveDateTime) -> i64 {
    Local
        .from_local_datetime(&ndt)
        .earliest()
        .map(|dt| dt.timestamp())
        .unwrap_or_else(|| ndt.and_utc().timestamp())
}

pub fn format_message_line(msg: &ChatMessage, show_ids: bool) -> String {
    let ts = format_timestamp(msg.created_at);
    let id_part = if show_ids {
        format!(" (#{})", msg.log_id)
    } else {
        String::new()
    };

    if let MessageContent::System(text) = &msg.content {
        return format!("[{ts}]{id_part} [시스템] {text}");
    }

    let sender = if msg.is_mine && msg.sender_name.is_empty() {
        "나"
    } else {
        msg.sender_name.as_str()
    };

    let quote_prefix = msg
        .quote
        .as_ref()
        .map(|q| format!("[답장: {}] ", first_line_preview(&q.src_message, 40)))
        .unwrap_or_default();

    let body = format_message_content(&msg.content);
    format!("[{ts}] {sender}{id_part}: {quote_prefix}{body}")
}

pub fn format_message_content(content: &MessageContent) -> String {
    match content {
        MessageContent::Text(t) => t.clone(),
        MessageContent::Photo(p) => format!("[사진] {}", p.url),
        MessageContent::MultiPhoto(items) => {
            let urls: Vec<&str> = items.iter().map(|p| p.url.as_str()).collect();
            format!("[사진 {}장] {}", items.len(), urls.join(", "))
        }
        MessageContent::ShareCard(card) => format_share_card(card),
        MessageContent::Emoticon { alt, text, .. } => {
            let tag = if alt.is_empty() {
                "[이모티콘]".to_string()
            } else {
                format!("[이모티콘: {alt}]")
            };
            if let Some(t) = text.as_deref().filter(|s| !s.trim().is_empty()) {
                format!("{tag} {t}")
            } else {
                tag
            }
        }
        MessageContent::System(s) => format!("[시스템] {s}"),
        MessageContent::Deleted => "[삭제된 메시지]".to_string(),
        MessageContent::Other { label, text } => {
            if text.is_empty() {
                format!("[{label}]")
            } else {
                format!("[{label}] {text}")
            }
        }
    }
}

fn format_share_card(card: &ShareCard) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(h) = &card.header_title {
        if card.is_sharp {
            parts.push(format!("#{h}"));
        } else {
            parts.push(h.clone());
        }
    }
    if let Some(ih) = &card.item_header {
        if let Some(desc) = &ih.description {
            parts.push(format!("{} ({desc})", ih.title));
        } else {
            parts.push(ih.title.clone());
        }
    }
    if let Some(t) = &card.title {
        parts.push(t.replace('\n', " "));
    }
    if let Some(d) = &card.description {
        parts.push(d.replace('\n', " "));
    }
    for item in &card.items {
        if let Some(d) = &item.description {
            parts.push(format!("{}: {d}", item.title));
        } else {
            parts.push(item.title.clone());
        }
    }
    if let Some(url) = card
        .buttons
        .first()
        .and_then(|b| b.url.as_deref())
        .or(card.header_url.as_deref())
    {
        parts.push(url.to_string());
    }

    if parts.is_empty() {
        format!("[공유] {}", card.fallback_text)
    } else {
        format!("[공유] {}", parts.join(" | "))
    }
}

fn format_timestamp(ts: i64) -> String {
    if ts <= 0 {
        return "-".to_string();
    }
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| ts.to_string())
}

fn opt_bool(val: Option<bool>) -> &'static str {
    match val {
        Some(true) => "true",
        Some(false) => "false",
        None => "?",
    }
}

fn print_json<T: Serialize>(value: &T) -> Result<()> {
    let s = serde_json::to_string_pretty(value)?;
    println!("{s}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iris::{PhotoItem, QuotedMessage, ShareButton};

    fn sample_rooms() -> Vec<RoomSummary> {
        vec![
            RoomSummary {
                id: "1001".into(),
                name: "개발팀 단톡방".into(),
                kind: RoomKind::MultiChat,
                link_id: None,
                avatar_url: None,
                unread_count: 3,
                active_members_count: 5,
                last_message: "배포 완료".into(),
                last_updated_at: 1700000100,
                last_log_id: 9001,
                peer_user_id: None,
            },
            RoomSummary {
                id: "1002".into(),
                name: "Rust 오픈채팅".into(),
                kind: RoomKind::OpenMulti,
                link_id: Some(555),
                avatar_url: None,
                unread_count: 0,
                active_members_count: 120,
                last_message: "clap 좋네요".into(),
                last_updated_at: 1700000200,
                last_log_id: 9002,
                peer_user_id: None,
            },
            RoomSummary {
                id: "1003".into(),
                name: "Rust 스터디".into(),
                kind: RoomKind::OpenMulti,
                link_id: Some(556),
                avatar_url: None,
                unread_count: 1,
                active_members_count: 15,
                last_message: "내일 8시".into(),
                last_updated_at: 1700000300,
                last_log_id: 9003,
                peer_user_id: None,
            },
        ]
    }

    #[test]
    fn resolves_room_by_id_name_and_reports_ambiguity() {
        let rooms = sample_rooms();

        // Exact ID
        assert_eq!(resolve_room_from_list("1001", &rooms).unwrap().name, "개발팀 단톡방");

        // Exact name (case-insensitive)
        assert_eq!(resolve_room_from_list("rust 스터디", &rooms).unwrap().id, "1003");

        // Unique substring
        assert_eq!(resolve_room_from_list("개발팀", &rooms).unwrap().id, "1001");

        // Ambiguous substring
        let err = resolve_room_from_list("rust", &rooms).unwrap_err().to_string();
        assert!(err.contains("2개"));
        assert!(err.contains("1002"));
        assert!(err.contains("1003"));

        // Numeric fallback for room outside top 100
        let fallback = resolve_room_from_list("999999999", &rooms).unwrap();
        assert_eq!(fallback.id, "999999999");

        // Missing name
        assert!(resolve_room_from_list("없는방이름", &rooms).is_err());
    }

    #[test]
    fn parses_since_specs() {
        let now = 1_796_430_000; // arbitrary epoch
        assert_eq!(parse_since_spec("30m", now).unwrap(), now - 1800);
        assert_eq!(parse_since_spec("2h", now).unwrap(), now - 7200);
        assert_eq!(parse_since_spec("1d", now).unwrap(), now - 86400);
        assert_eq!(parse_since_spec("1w", now).unwrap(), now - 7 * 86400);
        assert_eq!(parse_since_spec("1700000000", now).unwrap(), 1700000000);
        assert!(parse_since_spec("today", now).unwrap() <= now);
        assert!(parse_since_spec("yesterday", now).unwrap() < parse_since_spec("today", now).unwrap());
        assert!(parse_since_spec("2026-12-05", now).is_ok());
        assert!(parse_since_spec("2026-12-05 09:30", now).is_ok());
        assert!(parse_since_spec("2026-12-05T09:30:00+09:00", now).is_ok());
        assert!(parse_since_spec("not-a-time", now).is_err());
    }

    #[test]
    fn formats_various_message_contents() {
        let msg = ChatMessage {
            log_id: 42,
            row_id: 1,
            room_id: "1001".into(),
            room_name: None,
            user_id: 7,
            sender_name: "철수".into(),
            created_at: 1_700_000_000,
            is_mine: false,
            msg_type: 26,
            origin: "MSG".into(),
            is_deleted: false,
            content: MessageContent::Text("좋아요!".into()),
            quote: Some(QuotedMessage {
                src_log_id: Some("41".into()),
                src_user_id: Some(8),
                src_message: "점심 먹을까요?".into(),
            }),
        };
        let line = format_message_line(&msg, false);
        assert!(line.contains("철수: [답장: 점심 먹을까요?] 좋아요!"));
        assert!(!line.contains("#42"));

        let line_with_id = format_message_line(&msg, true);
        assert!(line_with_id.contains("(#42)"));

        let photo = format_message_content(&MessageContent::Photo(PhotoItem {
            url: "https://example.com/a.jpg".into(),
            thumb_url: None,
            width: None,
            height: None,
        }));
        assert_eq!(photo, "[사진] https://example.com/a.jpg");

        let share = format_message_content(&MessageContent::ShareCard(Box::new(ShareCard {
            is_sharp: true,
            header_title: Some("미국 환율".into()),
            header_url: None,
            image_url: None,
            image_width: None,
            image_height: None,
            item_header: None,
            title: Some("1달러 = 1,320원".into()),
            description: None,
            items: vec![],
            buttons_horizontal: false,
            buttons: vec![ShareButton {
                label: "보기".into(),
                url: Some("https://example.com/fx".into()),
            }],
            source_name: None,
            source_icon_url: None,
            fallback_text: "샵검색".into(),
        })));
        assert_eq!(share, "[공유] #미국 환율 | 1달러 = 1,320원 | https://example.com/fx");
    }

    #[test]
    fn clap_parses_gui_and_cli_modes() {
        let gui = Cli::try_parse_from(["irischat"]).unwrap();
        assert!(gui.command.is_none());

        let rooms = Cli::try_parse_from(["irischat", "rooms", "--unread", "--json"]).unwrap();
        assert!(rooms.json);
        assert!(matches!(rooms.command, Some(Command::Rooms(RoomsArgs { unread: true, .. }))));

        let send = Cli::try_parse_from([
            "irischat",
            "send",
            "개발팀",
            "안녕하세요",
            "--dry-run",
            "-i",
            "a.png",
        ])
        .unwrap();
        match send.command {
            Some(Command::Send(s)) => {
                assert_eq!(s.room, "개발팀");
                assert_eq!(s.text.as_deref(), Some("안녕하세요"));
                assert!(s.dry_run);
                assert_eq!(s.images.len(), 1);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let msgs = Cli::try_parse_from(["irischat", "msg", "1001", "--since", "2h"]).unwrap();
        assert!(matches!(msgs.command, Some(Command::Messages(_))));
    }
}
