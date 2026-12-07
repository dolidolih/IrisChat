use crate::iris::models::{ChatMessage, parse_frame};
use futures_util::{SinkExt, StreamExt};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::{Notify, watch};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const WS_WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const WS_PING_INTERVAL: Duration = Duration::from_secs(20);
const WS_PONG_TIMEOUT: Duration = Duration::from_secs(10);
const WS_POKE_PONG_TIMEOUT: Duration = Duration::from_secs(4);
const WS_IDLE_DEAD_TIMEOUT: Duration = Duration::from_secs(45);
const WS_WALL_JUMP_THRESHOLD: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsState {
    Connecting,
    Connected,
    Reconnecting(u64),
    Disconnected(String),
}

pub enum WsEvent {
    State(WsState),
    Message(Box<ChatMessage>),
}

#[derive(Debug, Clone, Copy)]
struct WsTimeouts {
    connect: Duration,
    write: Duration,
    ping_interval: Duration,
    pong_timeout: Duration,
    poke_pong_timeout: Duration,
    idle_dead: Duration,
}

impl Default for WsTimeouts {
    fn default() -> Self {
        Self {
            connect: WS_CONNECT_TIMEOUT,
            write: WS_WRITE_TIMEOUT,
            ping_interval: WS_PING_INTERVAL,
            pong_timeout: WS_PONG_TIMEOUT,
            poke_pong_timeout: WS_POKE_PONG_TIMEOUT,
            idle_dead: WS_IDLE_DEAD_TIMEOUT,
        }
    }
}

pub fn spawn_ws_loop(
    url_rx: watch::Receiver<(String, i64)>,
    poke: Arc<Notify>,
    tx: async_channel::Sender<WsEvent>,
) {
    spawn_ws_loop_with_timeouts(url_rx, poke, tx, WsTimeouts::default());
}

fn spawn_ws_loop_with_timeouts(
    mut url_rx: watch::Receiver<(String, i64)>,
    poke: Arc<Notify>,
    tx: async_channel::Sender<WsEvent>,
    timeouts: WsTimeouts,
) {
    tokio::spawn(async move {
        let mut backoff_secs: u64 = 1;

        loop {
            let (ws_url, bot_id) = url_rx.borrow().clone();
            if ws_url.trim().is_empty() {
                let _ = tx
                    .send(WsEvent::State(WsState::Disconnected("서버 미설정".to_string())))
                    .await;
                if url_rx.changed().await.is_err() {
                    return;
                }
                backoff_secs = 1;
                continue;
            }
            let _ = tx.send(WsEvent::State(WsState::Connecting)).await;
            info!(%ws_url, "Connecting to Iris WebSocket");

            let connect_res = tokio::select! {
                res = tokio::time::timeout(timeouts.connect, connect_async(&ws_url)) => Some(res),
                changed = url_rx.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    backoff_secs = 1;
                    None
                }
            };

            let Some(connect_res) = connect_res else {
                continue;
            };

            match connect_res {
                Ok(Ok((ws_stream, _))) => {
                    backoff_secs = 1;
                    let _ = tx.send(WsEvent::State(WsState::Connected)).await;
                    info!("Connected to Iris WebSocket");

                    let (mut write, mut read) = ws_stream.split();
                    let mut last_rx = tokio::time::Instant::now();
                    let mut last_wall = SystemTime::now();
                    let mut pending_pong_deadline: Option<tokio::time::Instant> = None;

                    let mut ping_ticker = tokio::time::interval(timeouts.ping_interval);
                    ping_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    // Skip the immediate first tick
                    ping_ticker.tick().await;

                    let mut url_changed = false;
                    let mut disconnect_reason: Option<String> = None;

                    loop {
                        let pong_sleep = async {
                            match pending_pong_deadline {
                                Some(dl) => tokio::time::sleep_until(dl).await,
                                None => std::future::pending::<()>().await,
                            }
                        };

                        tokio::select! {
                            changed = url_rx.changed() => {
                                if changed.is_err() {
                                    return;
                                }
                                backoff_secs = 1;
                                url_changed = true;
                                break;
                            }
                            _ = pong_sleep => {
                                warn!("Iris WS pong timeout — zombie connection detected, reconnecting");
                                disconnect_reason = Some("응답 시간 초과".to_string());
                                break;
                            }
                            _ = ping_ticker.tick() => {
                                let mono_elapsed = last_rx.elapsed();
                                let wall_jumped = SystemTime::now()
                                    .duration_since(last_wall)
                                    .map(|w| w > mono_elapsed + WS_WALL_JUMP_THRESHOLD)
                                    .unwrap_or(false);

                                if mono_elapsed >= timeouts.idle_dead {
                                    warn!("Iris WS idle timeout ({mono_elapsed:?}) — reconnecting");
                                    disconnect_reason = Some("연결 유휴 시간 초과".to_string());
                                    break;
                                }

                                let send_res = tokio::time::timeout(
                                    timeouts.write,
                                    write.send(Message::Ping(b"irischat".to_vec().into())),
                                )
                                .await;
                                match send_res {
                                    Ok(Ok(())) => {
                                        let wait = if wall_jumped {
                                            info!("System resume / wall-clock jump detected; probing Iris WS");
                                            timeouts.poke_pong_timeout
                                        } else {
                                            timeouts.pong_timeout
                                        };
                                        let new_dl = tokio::time::Instant::now() + wait;
                                        pending_pong_deadline = Some(match pending_pong_deadline {
                                            Some(existing) => existing.min(new_dl),
                                            None => new_dl,
                                        });
                                    }
                                    Ok(Err(err)) => {
                                        warn!("Iris WS ping write error: {err}");
                                        disconnect_reason = Some(err.to_string());
                                        break;
                                    }
                                    Err(_) => {
                                        warn!("Iris WS ping write timed out");
                                        disconnect_reason = Some("Ping 전송 시간 초과".to_string());
                                        break;
                                    }
                                }
                            }
                            _ = poke.notified() => {
                                // Fast liveness probe triggered by UI refresh or window wake
                                let mono_elapsed = last_rx.elapsed();
                                let wall_jumped = SystemTime::now()
                                    .duration_since(last_wall)
                                    .map(|w| w > mono_elapsed + WS_WALL_JUMP_THRESHOLD)
                                    .unwrap_or(false);
                                if wall_jumped || mono_elapsed >= Duration::from_secs(3) {
                                    let send_res = tokio::time::timeout(
                                        timeouts.write,
                                        write.send(Message::Ping(b"probe".to_vec().into())),
                                    )
                                    .await;
                                    match send_res {
                                        Ok(Ok(())) => {
                                            let new_dl = tokio::time::Instant::now()
                                                + timeouts.poke_pong_timeout;
                                            pending_pong_deadline = Some(match pending_pong_deadline {
                                                Some(existing) => existing.min(new_dl),
                                                None => new_dl,
                                            });
                                        }
                                        Ok(Err(err)) => {
                                            warn!("Iris WS probe ping error: {err}");
                                            disconnect_reason = Some(err.to_string());
                                            break;
                                        }
                                        Err(_) => {
                                            warn!("Iris WS probe ping timed out");
                                            disconnect_reason = Some("연결 확인 시간 초과".to_string());
                                            break;
                                        }
                                    }
                                }
                            }
                            next = read.next() => {
                                match next {
                                    Some(Ok(msg)) => {
                                        last_rx = tokio::time::Instant::now();
                                        last_wall = SystemTime::now();
                                        pending_pong_deadline = None;

                                        match msg {
                                            Message::Text(text) => {
                                                if let Ok(val) = serde_json::from_str::<serde_json::Value>(text.as_str()) {
                                                    let cur_bot_id = url_rx.borrow().1;
                                                    if let Some(parsed) = parse_frame(&val, cur_bot_id.max(bot_id)) {
                                                        let _ = tx.send(WsEvent::Message(Box::new(parsed))).await;
                                                    }
                                                }
                                            }
                                            Message::Ping(payload) => {
                                                let pong_res = tokio::time::timeout(
                                                    timeouts.write,
                                                    write.send(Message::Pong(payload)),
                                                )
                                                .await;
                                                if !matches!(pong_res, Ok(Ok(()))) {
                                                    warn!("Failed to reply Pong to Iris server");
                                                    disconnect_reason = Some("Pong 응답 실패".to_string());
                                                    break;
                                                }
                                            }
                                            Message::Pong(_) => {
                                                debug!("Iris WS pong received");
                                            }
                                            Message::Close(_) => {
                                                debug!("Iris WS closed by server");
                                                disconnect_reason = Some("서버에서 연결 종료".to_string());
                                                break;
                                            }
                                            Message::Binary(_) | Message::Frame(_) => {}
                                        }
                                    }
                                    Some(Err(err)) => {
                                        warn!("Iris WS read error: {err}");
                                        disconnect_reason = Some(err.to_string());
                                        break;
                                    }
                                    None => {
                                        debug!("Iris WS stream closed by server");
                                        disconnect_reason = Some("연결 종료됨".to_string());
                                        break;
                                    }
                                }
                            }
                        }
                    }

                    if url_changed {
                        continue;
                    }
                    if let Some(reason) = disconnect_reason {
                        let _ = tx.send(WsEvent::State(WsState::Disconnected(reason))).await;
                    }
                }
                Ok(Err(err)) => {
                    warn!("Iris WS connect failed: {err}");
                    let _ = tx
                        .send(WsEvent::State(WsState::Disconnected(err.to_string())))
                        .await;
                }
                Err(_) => {
                    warn!("Iris WS connect timed out after {:?}", timeouts.connect);
                    let _ = tx
                        .send(WsEvent::State(WsState::Disconnected(
                            "WebSocket 연결 시간 초과".to_string(),
                        )))
                        .await;
                }
            }

            let _ = tx
                .send(WsEvent::State(WsState::Reconnecting(backoff_secs)))
                .await;
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                _ = poke.notified() => {
                    // User refreshed or window woke up during backoff — retry right away!
                    backoff_secs = 1;
                    continue;
                }
                changed = url_rx.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    backoff_secs = 1;
                    continue;
                }
            }
            backoff_secs = (backoff_secs * 2).min(30);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    #[tokio::test]
    async fn responds_to_server_ping_and_reconnects_on_zombie_socket() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr2 = listener.local_addr().unwrap();
        let conn_count = Arc::new(AtomicUsize::new(0));
        let pong_received = Arc::new(AtomicUsize::new(0));
        let conn_c = conn_count.clone();
        let pong_c = pong_received.clone();

        tokio::spawn(async move {
            // Connection #1: check Pong reply, then hold socket open silently (zombie)
            let (s1, _) = listener.accept().await.unwrap();
            conn_c.fetch_add(1, Ordering::SeqCst);
            let mut ws1 = accept_async(s1).await.unwrap();
            ws1.send(Message::Ping(b"srv".to_vec().into()))
                .await
                .unwrap();
            while let Some(Ok(msg)) = ws1.next().await {
                if let Message::Pong(data) = msg
                    && data.as_ref() == b"srv"
                {
                    pong_c.fetch_add(1, Ordering::SeqCst);
                    break;
                }
            }
            // Keep ws1 alive in background without reading/answering Pings (blackhole!)
            tokio::spawn(async move {
                let _hold = ws1;
                tokio::time::sleep(Duration::from_secs(10)).await;
            });

            // Connection #2: should be accepted after client detects zombie via Ping/Pong timeout!
            let (s2, _) = listener.accept().await.unwrap();
            conn_c.fetch_add(1, Ordering::SeqCst);
            let mut ws2 = accept_async(s2).await.unwrap();
            let _ = ws2.next().await;
        });

        let (_url_tx, url_rx) = watch::channel((format!("ws://{addr2}/ws"), 0_i64));
        let poke = Arc::new(Notify::new());
        let (evt_tx, evt_rx) = async_channel::unbounded();

        let fast_timeouts = WsTimeouts {
            connect: Duration::from_secs(2),
            write: Duration::from_secs(1),
            ping_interval: Duration::from_millis(120),
            pong_timeout: Duration::from_millis(150),
            poke_pong_timeout: Duration::from_millis(100),
            idle_dead: Duration::from_secs(5),
        };
        spawn_ws_loop_with_timeouts(url_rx, poke.clone(), evt_tx, fast_timeouts);

        // Wait until we see Connected twice (initial + after zombie reconnect)
        let mut connected_times = 0;
        let mut saw_disconnected = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
        while tokio::time::Instant::now() < deadline && connected_times < 2 {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            match tokio::time::timeout(rem, evt_rx.recv()).await {
                Ok(Ok(WsEvent::State(WsState::Connected))) => connected_times += 1,
                Ok(Ok(WsEvent::State(WsState::Disconnected(_)))) => {
                    saw_disconnected = true;
                    // Poke during backoff so test finishes immediately
                    poke.notify_one();
                }
                Ok(Ok(WsEvent::State(WsState::Reconnecting(_)))) => {
                    poke.notify_one();
                }
                Ok(Ok(_)) => {}
                _ => break,
            }
        }

        assert_eq!(
            pong_received.load(Ordering::SeqCst),
            1,
            "client should reply Pong to server Ping"
        );
        assert!(
            saw_disconnected,
            "client should detect silent zombie socket and transition to Disconnected"
        );
        assert_eq!(
            connected_times, 2,
            "client should automatically reconnect after zombie detection"
        );
        assert_eq!(conn_count.load(Ordering::SeqCst), 2);
    }
}
