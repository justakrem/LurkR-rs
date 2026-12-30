//! Lightweight Twitch chat client.
//!
//! This is a Rust port of the parts of Chatterino2 that are needed to *display*
//! chat: the anonymous IRC connection, IRCv3 tag parsing, badge resolution,
//! native Twitch emotes, BTTV/FFZ/7TV emotes, and the moderation/sub events.
//! It intentionally has no Qt/GUI dependency and is rendered natively by
//! `chatview`. Behavior is modeled after Chatterino2 (MIT licensed,
//! https://github.com/Chatterino/chatterino2): anonymous IRC for reading, and
//! `PASS oauth:<token>` + `NICK <username>` + `PRIVMSG #channel :text` for
//! sending when a Twitch login is configured.

use crate::twitch::fetch_user_id;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use std::sync::Mutex;
use tokio::sync::{mpsc, OnceCell, RwLock, broadcast};
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

const IRC_HOST: &str = "irc.chat.twitch.tv";
const IRC_PORT: u16 = 6697;
const IDLE_STOP: Duration = Duration::from_secs(45);
const CHANNEL_EMOTE_TTL: Duration = Duration::from_secs(15 * 60);
const CHANNEL_EMOTE_CACHE_LIMIT: usize = 16;

const TWITCH_COLORS: [&str; 15] = [
    "#FF0000", "#0000FF", "#00FF00", "#B22222", "#FF7F50", "#9ACD32", "#FF4500", "#2E8B57",
    "#DAA520", "#D2691E", "#5F9EA0", "#1E90FF", "#FF69B4", "#8A2BE2", "#00FF7F",
];

// ---------------------------------------------------------------------------
// Wire types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatEvent {
    Status {
        state: String,
        detail: String,
    },
    Message {
        message: Box<ChatMessage>,
    },
    Clear {
        channel: String,
    },
    Timeout {
        login: String,
        display_name: String,
        duration: Option<u64>,
    },
    Delete {
        id: String,
    },
    Notice {
        text: String,
    },
    RoomState {
        emote_only: bool,
        subs_only: bool,
        slow: u64,
        followers_only: i64,
        room_id: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatMessage {
    pub id: String,
    pub timestamp: i64,
    pub login: String,
    pub display_name: String,
    pub color: String,
    pub badges: Vec<ChatBadge>,
    pub segments: Vec<ChatSegment>,
    pub text: String,
    pub action: bool,
    pub first: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bits: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<ChatReply>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub announce_color: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatBadge {
    pub set: String,
    pub id: String,
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatSegment {
    #[serde(rename = "type")]
    pub kind: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl ChatSegment {
    fn text(text: String) -> Self {
        Self {
            kind: "text".to_string(),
            text,
            url: None,
            title: None,
        }
    }

    fn emote(name: String, url: String) -> Self {
        Self {
            kind: "emote".to_string(),
            title: Some(name.clone()),
            text: name,
            url: Some(url),
        }
    }

    fn link(url: String) -> Self {
        Self {
            kind: "link".to_string(),
            text: url.clone(),
            url: Some(url),
            title: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ChatReply {
    pub login: String,
    pub display_name: String,
    pub body: String,
}

// ---------------------------------------------------------------------------
// Chat hub / session lifecycle
// ---------------------------------------------------------------------------

pub struct ChatHub {
    http: reqwest::Client,
    sessions: Mutex<HashMap<String, Arc<ChatSession>>>,
    global_emotes: OnceCell<Arc<HashMap<String, EmoteImage>>>,
    channel_emotes: Mutex<HashMap<String, CachedEmotes>>,
}

struct CachedEmotes {
    index: Arc<EmoteIndex>,
    fetched: Instant,
}

pub struct ChatSession {
    channel: String,
    /// OAuth token for sending chat (`oauth:` prefix stripped before use).
    oauth_token: Option<String>,
    /// Twitch login name that owns `oauth_token`. Chatterino uses this as
    /// NICK on the authenticated IRC connection.
    oauth_username: Option<String>,
    sender: broadcast::Sender<ChatEvent>,
    /// Outgoing PRIVMSG messages to send over the IRC connection.
    tx: std::sync::Mutex<Option<mpsc::UnboundedSender<String>>>,
    subscribers: AtomicUsize,
    stopped: AtomicBool,
    connected: AtomicBool,
    handle: StdMutex<Option<tokio::task::JoinHandle<()>>>,
    room_id: RwLock<Option<String>>,
    emotes: RwLock<Arc<EmoteIndex>>,
    emote_loading: AtomicBool,
    emotes_loaded: AtomicBool,
}

pub struct SubscriberGuard {
    session: Arc<ChatSession>,
}

impl Drop for SubscriberGuard {
    fn drop(&mut self) {
        let remaining = self
            .session
            .subscribers
            .fetch_sub(1, Ordering::SeqCst)
            .saturating_sub(1);
        if remaining == 0 {
            let session = Arc::clone(&self.session);
            tokio::spawn(async move {
                tokio::time::sleep(IDLE_STOP).await;
                if session.subscribers.load(Ordering::SeqCst) == 0 {
                    session.shutdown();
                }
            });
        }
    }
}

impl ChatHub {
    pub fn new(http: reqwest::Client) -> Arc<Self> {
        Arc::new(Self {
            http,
            sessions: Mutex::new(HashMap::new()),
            global_emotes: OnceCell::new(),
            channel_emotes: Mutex::new(HashMap::new()),
        })
    }

    pub async fn subscribe(
        self: &Arc<Self>,
        channel: &str,
        oauth_token: Option<String>,
        oauth_username: Option<String>,
    ) -> (
        Arc<ChatSession>,
        broadcast::Receiver<ChatEvent>,
        SubscriberGuard,
    ) {
        let mut sessions = self.sessions.lock().unwrap();

        let existing = sessions
            .get(channel)
            .filter(|session| !session.stopped.load(Ordering::SeqCst))
            .cloned();

        let session = if let Some(session) = existing {
            session
        } else {
            sessions.remove(channel);
            let session = ChatSession::new(channel, oauth_token, oauth_username);
            let task_session = Arc::clone(&session);
            let hub = Arc::clone(self);
            let handle = tokio::spawn(async move {
                run_connection(hub, task_session).await;
            });
            *session.handle.lock().unwrap() = Some(handle);
            sessions.insert(channel.to_string(), Arc::clone(&session));
            session
        };

        let guard = session.subscribe();
        let rx = session.sender.subscribe();
        drop(sessions);
        (session, rx, guard)
    }

    pub fn stop(&self, channel: &str) {
        let session = {
            let mut sessions = self.sessions.lock().unwrap();
            sessions.remove(channel)
        };
        if let Some(session) = session {
            session.shutdown();
        }
    }

    /// Sends `text` to the active session for `channel`. Returns false when no
    /// live session exists (chat not connected yet) or the writer task is gone.
    pub fn send(&self, channel: &str, text: &str) -> bool {
        let sessions = self.sessions.lock().unwrap();
        sessions
            .get(channel)
            .filter(|session| !session.stopped.load(Ordering::SeqCst))
            .is_some_and(|session| session.send_message(text))
    }

    #[allow(dead_code)] // used by the ignored live-IRC test
    pub fn stop_all(&self) {
        let sessions: Vec<Arc<ChatSession>> = {
            let mut sessions = self.sessions.lock().unwrap();
            sessions.drain().map(|(_, session)| session).collect()
        };
        for session in sessions {
            session.shutdown();
        }
    }

    async fn forget_session(&self, session: &Arc<ChatSession>) {
        let mut sessions = self.sessions.lock().unwrap();
        if sessions
            .get(&session.channel)
            .is_some_and(|current| Arc::ptr_eq(current, session))
        {
            sessions.remove(&session.channel);
        }
    }

    async fn global_emotes(&self) -> Option<Arc<HashMap<String, EmoteImage>>> {
        self.global_emotes
            .get_or_try_init(|| async {
                let map = fetch_global_emotes(&self.http).await;
                if map.is_empty() {
                    Err(())
                } else {
                    Ok(Arc::new(map))
                }
            })
            .await
            .ok()
            .cloned()
    }

    async fn channel_index(&self, room_id: &str) -> Arc<EmoteIndex> {
        {
            let cache = self.channel_emotes.lock().unwrap();
            if let Some(cached) = cache.get(room_id)
                && cached.fetched.elapsed() < CHANNEL_EMOTE_TTL
            {
                return Arc::clone(&cached.index);
            }
        }

        let global = self.global_emotes().await;
        let channel = fetch_channel_emotes(&self.http, room_id).await;
        let index = Arc::new(EmoteIndex { global, channel });

        let mut cache = self.channel_emotes.lock().unwrap();
        cache.retain(|_, cached| cached.fetched.elapsed() < CHANNEL_EMOTE_TTL);
        while cache.len() >= CHANNEL_EMOTE_CACHE_LIMIT {
            let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, cached)| cached.fetched)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            cache.remove(&oldest);
        }
        cache.insert(
            room_id.to_string(),
            CachedEmotes {
                index: Arc::clone(&index),
                fetched: Instant::now(),
            },
        );
        index
    }

    async fn ensure_emotes(&self, session: &Arc<ChatSession>) {
        let room_id = session.room_id.read().await.clone();
        let Some(room_id) = room_id else {
            return;
        };
        if session.emotes_loaded.load(Ordering::SeqCst)
            || session.emote_loading.swap(true, Ordering::SeqCst)
        {
            return;
        }

        let index = self.channel_index(&room_id).await;
        let has_emotes = !index.is_empty();
        *session.emotes.write().await = index;
        session.emote_loading.store(false, Ordering::SeqCst);
        session.emotes_loaded.store(has_emotes, Ordering::SeqCst);
    }
}

impl ChatSession {
    fn new(
        channel: &str,
        oauth_token: Option<String>,
        oauth_username: Option<String>,
    ) -> Arc<Self> {
        let (sender, _) = broadcast::channel(512);
        Arc::new(Self {
            channel: channel.to_string(),
            oauth_token,
            oauth_username,
            sender,
            tx: Mutex::new(None),
            subscribers: AtomicUsize::new(0),
            stopped: AtomicBool::new(false),
            connected: AtomicBool::new(false),
            handle: StdMutex::new(None),
            room_id: RwLock::new(None),
            emotes: RwLock::new(Arc::new(EmoteIndex::default())),
            emote_loading: AtomicBool::new(false),
            emotes_loaded: AtomicBool::new(false),
        })
    }

    /// Sets the outgoing message channel after the session is created.
    pub fn set_tx(&self, tx: mpsc::UnboundedSender<String>) {
        if let Ok(mut guard) = self.tx.lock() {
            guard.replace(tx);
        }
    }

    /// Sends a PRIVMSG to the channel. Returns false if the session isn't
    /// ready yet (no tx channel wired up) or the text is empty.
    /// Newlines are flattened (IRC is line-based) and the payload is capped at
    /// Twitch's 500-character chat limit, matching Chatterino's send path.
    pub fn send_message(&self, text: &str) -> bool {
        let flattened: String = text
            .chars()
            .map(|ch| if ch == '\r' || ch == '\n' { ' ' } else { ch })
            .collect();
        let trimmed = flattened.trim();
        if trimmed.is_empty() {
            return false;
        }
        let payload: String = trimmed.chars().take(500).collect();
        let Ok(guard) = self.tx.lock() else {
            return false;
        };
        let Some(tx) = guard.as_ref() else {
            return false;
        };
        tx.send(payload).is_ok()
    }

    fn subscribe(self: &Arc<Self>) -> SubscriberGuard {
        self.subscribers.fetch_add(1, Ordering::SeqCst);
        SubscriberGuard {
            session: Arc::clone(self),
        }
    }

    pub fn snapshot(&self) -> ChatEvent {
        let connected = self.connected.load(Ordering::SeqCst);
        ChatEvent::Status {
            state: if connected { "connected" } else { "connecting" }.to_string(),
            detail: if connected {
                format!("Connected to #{}.", self.channel)
            } else {
                format!("Connecting to #{}...", self.channel)
            },
        }
    }

    fn emit(&self, event: ChatEvent) {
        let _ = self.sender.send(event);
    }

    fn shutdown(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.lock().unwrap().take() {
            handle.abort();
        }
    }
}

// ---------------------------------------------------------------------------
// IRC connection
// ---------------------------------------------------------------------------

async fn run_connection(hub: Arc<ChatHub>, session: Arc<ChatSession>) {
    let mut attempt: u32 = 0;

    loop {
        if session.stopped.load(Ordering::SeqCst) {
            break;
        }

        session.emit(ChatEvent::Status {
            state: if attempt == 0 {
                "connecting"
            } else {
                "reconnecting"
            }
            .to_string(),
            detail: format!("Connecting to #{} chat...", session.channel),
        });

        if session.room_id.read().await.is_none() {
            match fetch_user_id(&hub.http, &session.channel).await {
                Ok(id) => {
                    *session.room_id.write().await = Some(id);
                }
                Err(_) => {
                    // ROOMSTATE will provide the id once IRC joins the channel.
                }
            }
        }

        hub.ensure_emotes(&session).await;

        match run_irc(&hub, &session).await {
            Ok(()) => {
                session.connected.store(false, Ordering::SeqCst);
            }
            Err(err) => {
                session.connected.store(false, Ordering::SeqCst);
                session.emit(ChatEvent::Status {
                    state: "disconnected".to_string(),
                    detail: err,
                });
            }
        }

        if session.stopped.load(Ordering::SeqCst) {
            break;
        }

        attempt = attempt.saturating_add(1);
        let backoff = Duration::from_secs((2u64 << attempt.min(4)).min(30));
        let deadline = Instant::now() + backoff;
        while Instant::now() < deadline {
            if session.stopped.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    session.connected.store(false, Ordering::SeqCst);
    hub.forget_session(&session).await;
}

#[allow(deprecated)] // ring provider: PQ hybrid support is not needed for IRC
fn chat_tls_config() -> Result<std::sync::Arc<ClientConfig>, String> {
    static CONFIG: OnceLock<std::sync::Arc<ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }

    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if roots.is_empty() {
        return Err("No trust anchors are available for chat TLS.".to_string());
    }
    let provider = std::sync::Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let config = std::sync::Arc::new(
        ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("Chat TLS version setup failed: {e}"))?
            .with_root_certificates(roots)
            .with_no_client_auth(),
    );
    let _ = CONFIG.set(config.clone());
    Ok(CONFIG.get().cloned().unwrap_or(config))
}

async fn open_irc_tls() -> Result<tokio_rustls::client::TlsStream<TcpStream>, String> {
    let tcp = tokio::time::timeout(
        Duration::from_secs(10),
        TcpStream::connect((IRC_HOST, IRC_PORT)),
    )
    .await
    .map_err(|_| "Timed out connecting to Twitch chat.".to_string())?
    .map_err(|e| format!("Could not reach Twitch chat: {e}"))?;
    let _ = tcp.set_nodelay(true);

    let connector = TlsConnector::from(chat_tls_config()?);
    let server_name = ServerName::try_from(IRC_HOST)
        .map_err(|e| format!("Invalid chat TLS server name: {e}"))?
        .to_owned();
    let tls = tokio::time::timeout(Duration::from_secs(10), connector.connect(server_name, tcp))
        .await
        .map_err(|_| "TLS handshake timed out.".to_string())?
        .map_err(|e| format!("TLS handshake failed: {e}"))?;
    Ok(tls)
}

async fn run_irc(hub: &Arc<ChatHub>, session: &Arc<ChatSession>) -> Result<(), String> {
    // Two connections, exactly like Chatterino's TwitchIrcServer:
    //   read  connection: authenticates + JOINs the channel, receives chat
    //   write connection: authenticates only, sends PRIVMSG
    // Twitch does not echo a PRIVMSG back to the connection that sent it, so
    // with a single connection your own messages never appear. A separate
    // write connection makes Twitch relay them to the read connection (with
    // your real badges/emotes), which is how Chatterino sees sent messages.
    let read_tls = open_irc_tls().await?;
    let (read_half, read_writer) = tokio::io::split(read_tls);
    let mut reader = BufReader::new(read_half);
    let read_writer = Arc::new(tokio::sync::Mutex::new(read_writer));

    let write_tls = open_irc_tls().await?;
    let (write_half, write_writer) = tokio::io::split(write_tls);
    let mut write_reader = BufReader::new(write_half);
    let write_writer = Arc::new(tokio::sync::Mutex::new(write_writer));

    // --- Auth: OAuth token or anonymous justinfan -------------------------
    // Mirrors Chatterino's TwitchIrcServer::initializeConnection:
    //   NICK <account login>
    //   PASS oauth:<token>   (prefix added if the pasted token lacks it)
    // and, when logged out, the anonymous justinfan / SCHMOOPIIE pair.
    let (nick, pass) = match &session.oauth_token {
        Some(token) => {
            let login = session
                .oauth_username
                .as_deref()
                .map(str::trim)
                .filter(|login| !login.is_empty())
                .unwrap_or("lurkr")
                .to_ascii_lowercase();
            let token = token.trim();
            let token = token.strip_prefix("oauth:").unwrap_or(token);
            (login, format!("oauth:{token}"))
        }
        None => {
            let nick = format!("justinfan{}", anonymous_nick());
            (nick, "SCHMOOPIIE".to_string())
        }
    };

    // Read connection: CAP + auth + JOIN.
    {
        let mut guard = read_writer.lock().await;
        send_line(&mut *guard, "CAP REQ :twitch.tv/tags twitch.tv/commands").await?;
        send_line(&mut *guard, &format!("PASS {pass}")).await?;
        send_line(&mut *guard, &format!("NICK {nick}")).await?;
        send_line(&mut *guard, "CAP END").await?;
        send_line(&mut *guard, &format!("JOIN #{}", session.channel)).await?;
    }

    // Write connection: CAP + auth, no JOIN (Chatterino's ConnectionType::Write).
    {
        let mut guard = write_writer.lock().await;
        send_line(&mut *guard, "CAP REQ :twitch.tv/tags twitch.tv/commands").await?;
        send_line(&mut *guard, &format!("PASS {pass}")).await?;
        send_line(&mut *guard, &format!("NICK {nick}")).await?;
        send_line(&mut *guard, "CAP END").await?;
    }

    // --- Outgoing message channel -----------------------------------------
    // The UI pushes text here; the write connection turns it into PRIVMSG.
    let (command_tx, mut command_rx) = mpsc::unbounded_channel::<String>();
    session.set_tx(command_tx);

    let mut read_buf = String::new();
    let mut write_buf = String::new();

    loop {
        if session.stopped.load(Ordering::SeqCst) {
            return Ok(());
        }

        tokio::select! {
            read_res = tokio::time::timeout(
                Duration::from_secs(360),
                reader.read_line(&mut read_buf),
            ) => {
                match read_res {
                    Err(_) => return Err("Timed out waiting for Twitch chat data.".to_string()),
                    Ok(Err(err)) => return Err(format!("Twitch chat read error: {err}")),
                    Ok(Ok(0)) => return Err("Twitch chat closed the connection.".to_string()),
                    Ok(Ok(_)) => {}
                }
                let line = read_buf.trim_end_matches(['\r', '\n']).to_string();
                read_buf.clear();
                if line.is_empty() {
                    continue;
                }
                if let Some(token) = line.strip_prefix("PING ") {
                    let mut guard = read_writer.lock().await;
                    let _ = send_line(&mut *guard, &format!("PONG {token}")).await;
                    continue;
                }
                process_line(hub, session, &line).await?;
            }
            maybe_msg = command_rx.recv() => {
                let Some(msg) = maybe_msg else {
                    return Ok(());
                };
                let line = format!("PRIVMSG #{} :{}", session.channel, msg);
                let mut guard = write_writer.lock().await;
                send_line(&mut *guard, &line).await?;
            }
            write_res = write_reader.read_line(&mut write_buf) => {
                match write_res {
                    Ok(0) => return Err("Twitch chat write connection closed.".to_string()),
                    Err(err) => return Err(format!("Twitch chat write error: {err}")),
                    Ok(_) => {}
                }
                let line = write_buf.trim_end_matches(['\r', '\n']).to_string();
                write_buf.clear();
                if line.is_empty() {
                    continue;
                }
                if let Some(token) = line.strip_prefix("PING ") {
                    let mut guard = write_writer.lock().await;
                    let _ = send_line(&mut *guard, &format!("PONG {token}")).await;
                    continue;
                }
                // USERSTATE / NOTICE / errors from the write side.
                let _ = process_line(hub, session, &line).await;
            }
        }
    }
}

async fn send_line<W>(writer: &mut W, line: &str) -> Result<(), String>
where
    W: tokio::io::AsyncWrite + Unpin,
{
    writer
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("Twitch chat write error: {e}"))?;
    writer
        .write_all(b"\r\n")
        .await
        .map_err(|e| format!("Twitch chat write error: {e}"))?;
    writer
        .flush()
        .await
        .map_err(|e| format!("Twitch chat write error: {e}"))?;
    Ok(())
}

fn anonymous_nick() -> u64 {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed) as u64;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    10_000 + ((nanos ^ (count.wrapping_mul(7919))) % 90_000)
}

// ---------------------------------------------------------------------------
// IRC parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct IrcLine {
    tags: HashMap<String, String>,
    prefix: Option<String>,
    command: String,
    params: Vec<String>,
}

fn parse_irc_line(line: &str) -> Option<IrcLine> {
    let mut rest = line.trim_start();
    if rest.is_empty() {
        return None;
    }

    let mut tags = HashMap::new();
    if let Some(tag_body) = rest.strip_prefix('@') {
        let end = tag_body.find(' ')?;
        for pair in tag_body[..end].split(';') {
            if pair.is_empty() {
                continue;
            }
            let (key, value) = pair
                .split_once('=')
                .map(|(key, value)| (key, unescape_tag(value)))
                .unwrap_or((pair, String::new()));
            tags.insert(key.to_string(), value);
        }
        rest = tag_body[end..].trim_start();
    }

    let mut prefix = None;
    if let Some(after_colon) = rest.strip_prefix(':') {
        let end = after_colon.find(' ')?;
        prefix = Some(after_colon[..end].to_string());
        rest = after_colon[end..].trim_start();
    }

    if rest.is_empty() {
        return None;
    }

    let (command, mut rest) = match rest.find(' ') {
        Some(index) => (&rest[..index], rest[index..].trim_start()),
        None => (rest, ""),
    };
    if command.is_empty() {
        return None;
    }

    let mut params = Vec::new();
    while !rest.is_empty() {
        if let Some(trailing) = rest.strip_prefix(':') {
            params.push(trailing.to_string());
            break;
        }
        match rest.find(' ') {
            Some(index) => {
                params.push(rest[..index].to_string());
                rest = rest[index..].trim_start();
            }
            None => {
                params.push(rest.to_string());
                break;
            }
        }
    }

    Some(IrcLine {
        tags,
        prefix,
        command: command.to_ascii_uppercase(),
        params,
    })
}

fn unescape_tag(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some(':') => out.push(';'),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some('\\') => out.push('\\'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

fn prefix_nick(prefix: &str) -> &str {
    prefix
        .split(['!', '@'])
        .next()
        .unwrap_or(prefix)
        .trim_start_matches(':')
}

async fn process_line(
    hub: &Arc<ChatHub>,
    session: &Arc<ChatSession>,
    line: &str,
) -> Result<(), String> {
    let Some(irc) = parse_irc_line(line) else {
        return Ok(());
    };

    match irc.command.as_str() {
        "PRIVMSG" => {
            let emotes = session.emotes.read().await.clone();
            if let Some(message) = build_privmsg(&irc, &emotes) {
                session.emit(ChatEvent::Message {
                    message: Box::new(message),
                });
            }
        }
        "USERNOTICE" => {
            let emotes = session.emotes.read().await.clone();
            if let Some(message) = build_usernotice(&irc, &emotes) {
                session.emit(ChatEvent::Message {
                    message: Box::new(message),
                });
            }
        }
        "CLEARCHAT" => {
            if let Some(event) = build_clear_chat(&irc, &session.channel) {
                session.emit(event);
            }
        }
        "CLEARMSG" => {
            if let Some(id) = irc.tags.get("target-msg-id") {
                session.emit(ChatEvent::Delete { id: id.clone() });
            }
        }
        "NOTICE" => {
            let text = irc.params.get(1).cloned().unwrap_or_default();
            if !text.trim().is_empty() {
                session.emit(ChatEvent::Notice { text: text.clone() });
                // Twitch sends one of these and then closes the socket when
                // the OAuth token / nick pair is rejected. Surface the real
                // reason instead of a generic "connection closed" retry loop.
                if text.contains("Login authentication failed")
                    || text.contains("Improperly formatted auth")
                {
                    return Err(text);
                }
            }
        }
        "ROOMSTATE" => {
            let room_id = irc.tags.get("room-id").cloned();
            if let Some(id) = &room_id {
                let mut guard = session.room_id.write().await;
                if guard.is_none() {
                    *guard = Some(id.clone());
                }
            }

            session.emit(ChatEvent::RoomState {
                emote_only: irc.tags.get("emote-only").is_some_and(|v| v == "1"),
                subs_only: irc.tags.get("subs-only").is_some_and(|v| v == "1"),
                slow: irc
                    .tags
                    .get("slow")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0),
                followers_only: irc
                    .tags
                    .get("followers-only")
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(-1),
                room_id,
            });

            if session.room_id.read().await.is_some()
                && !session.emotes_loaded.load(Ordering::SeqCst)
            {
                let hub = Arc::clone(hub);
                let session = Arc::clone(session);
                tokio::spawn(async move {
                    hub.ensure_emotes(&session).await;
                });
            }
        }
        "366" => {
            session.connected.store(true, Ordering::SeqCst);
            let emote_count = session.emotes.read().await.len();
            session.emit(ChatEvent::Status {
                state: "connected".to_string(),
                detail: format!(
                    "Connected to #{} ({} emotes loaded).",
                    session.channel, emote_count
                ),
            });
        }
        "RECONNECT" => return Err("Twitch asked the client to reconnect.".to_string()),
        _ => {}
    }

    Ok(())
}

fn build_clear_chat(irc: &IrcLine, channel: &str) -> Option<ChatEvent> {
    let login = irc.params.get(1).map(|login| login.to_ascii_lowercase());
    match login {
        Some(login) => Some(ChatEvent::Timeout {
            display_name: irc
                .tags
                .get("display-name")
                .cloned()
                .unwrap_or_else(|| login.clone()),
            login,
            duration: irc
                .tags
                .get("ban-duration")
                .and_then(|value| value.parse::<u64>().ok()),
        }),
        None => Some(ChatEvent::Clear {
            channel: channel.to_string(),
        }),
    }
}

// ---------------------------------------------------------------------------
// Message construction
// ---------------------------------------------------------------------------

fn build_privmsg(irc: &IrcLine, emotes: &EmoteIndex) -> Option<ChatMessage> {
    let raw_content = irc.params.get(1)?;
    let (content, action) = strip_action(raw_content);

    let login = irc
        .tags
        .get("login")
        .cloned()
        .or_else(|| {
            irc.prefix
                .as_deref()
                .map(|prefix| prefix_nick(prefix).to_string())
        })
        .unwrap_or_default()
        .to_ascii_lowercase();
    if login.is_empty() {
        return None;
    }

    let display_name = irc
        .tags
        .get("display-name")
        .filter(|name| !name.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| login.clone());
    let timestamp = tag_i64(irc, "tmi-sent-ts").unwrap_or_else(now_ms);
    let id = irc
        .tags
        .get("id")
        .filter(|id| !id.is_empty())
        .cloned()
        .unwrap_or_else(|| format!("{timestamp}-{login}"));
    let color = user_color(irc, &login);
    let badges = resolve_badges(irc);

    let kind = match irc.tags.get("msg-id").map(String::as_str) {
        Some("highlighted-message") => Some("highlighted".to_string()),
        Some("announcement") => Some("announcement".to_string()),
        _ => None,
    };

    Some(ChatMessage {
        id,
        timestamp,
        login,
        display_name,
        color,
        badges,
        segments: build_segments(content, irc.tags.get("emotes"), emotes),
        text: content.to_string(),
        action,
        first: irc.tags.get("first-msg").is_some_and(|value| value == "1"),
        bits: irc
            .tags
            .get("bits")
            .and_then(|value| value.parse::<u64>().ok()),
        reply: build_reply(irc),
        system_text: None,
        kind,
        announce_color: None,
    })
}

fn build_usernotice(irc: &IrcLine, emotes: &EmoteIndex) -> Option<ChatMessage> {
    let raw_content = irc.params.get(1).cloned().unwrap_or_default();
    let msg_id = irc.tags.get("msg-id").cloned().unwrap_or_default();

    let login = irc
        .tags
        .get("login")
        .cloned()
        .or_else(|| {
            irc.prefix
                .as_deref()
                .map(|prefix| prefix_nick(prefix).to_string())
        })
        .unwrap_or_default()
        .to_ascii_lowercase();

    let display_name = irc
        .tags
        .get("display-name")
        .filter(|name| !name.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| login.clone());

    let mut system_text = irc
        .tags
        .get("system-msg")
        .filter(|text| !text.trim().is_empty())
        .cloned();

    if system_text.is_none() {
        system_text = match msg_id.as_str() {
            "subgift" | "submysterygift" => {
                let recipient = irc
                    .tags
                    .get("msg-param-recipient-display-name")
                    .or_else(|| irc.tags.get("msg-param-recipient-user-name"))
                    .cloned()
                    .unwrap_or_else(|| "someone".to_string());
                Some(format!(
                    "{display_name} gifted a subscription to {recipient}!"
                ))
            }
            "raid" => Some(format!("{display_name} is raiding the channel!")),
            "announcement" => Some("Announcement".to_string()),
            "sub" | "resub" => Some(format!("{display_name} subscribed!")),
            _ => None,
        };
    }

    let content = raw_content.as_str();
    let has_content = !content.trim().is_empty();
    if system_text.is_none() && !has_content {
        return None;
    }

    let timestamp = tag_i64(irc, "tmi-sent-ts").unwrap_or_else(now_ms);
    let id = irc
        .tags
        .get("id")
        .filter(|id| !id.is_empty())
        .cloned()
        .unwrap_or_else(|| format!("{timestamp}-{login}"));

    let kind = match msg_id.as_str() {
        "highlighted-message" => Some("highlighted".to_string()),
        "sub" | "resub" | "subgift" | "submysterygift" | "raid" | "announcement"
        | "bitsbadgetier" | "viewermilestone" | "modiversary" | "socialsharingbadge" => {
            Some(msg_id.clone())
        }
        _ => system_text.as_ref().map(|_| "system".to_string()),
    };

    let announce_color = if msg_id == "announcement" {
        irc.tags
            .get("msg-param-color")
            .map(|color| announcement_color(color))
            .or_else(|| Some("#9146ff".to_string()))
    } else {
        None
    };

    let badges = resolve_badges(irc);
    let segments = if has_content {
        build_segments(content, irc.tags.get("emotes"), emotes)
    } else {
        Vec::new()
    };

    let text = if has_content {
        content.to_string()
    } else {
        system_text.clone().unwrap_or_default()
    };

    Some(ChatMessage {
        id,
        timestamp,
        login,
        display_name,
        color: user_color(irc, ""),
        badges,
        segments,
        text,
        action: false,
        first: false,
        bits: None,
        reply: None,
        system_text,
        kind,
        announce_color,
    })
}

fn build_reply(irc: &IrcLine) -> Option<ChatReply> {
    irc.tags.get("reply-parent-msg-id")?;
    Some(ChatReply {
        login: irc
            .tags
            .get("reply-parent-user-login")
            .cloned()
            .unwrap_or_default(),
        display_name: irc
            .tags
            .get("reply-parent-display-name")
            .cloned()
            .unwrap_or_default(),
        body: irc
            .tags
            .get("reply-parent-msg-body")
            .cloned()
            .unwrap_or_default(),
    })
}

fn strip_action(raw: &str) -> (&str, bool) {
    let Some(rest) = raw.strip_prefix('\u{1}') else {
        return (raw, false);
    };
    let Some(action) = rest.strip_prefix("ACTION ") else {
        return (raw, false);
    };
    (action.strip_suffix('\u{1}').unwrap_or(action), true)
}

fn announcement_color(raw: &str) -> String {
    match raw.to_ascii_uppercase().as_str() {
        "BLUE" => "#1e90ff",
        "GREEN" => "#00f593",
        "ORANGE" => "#ff9f1a",
        "PURPLE" => "#bf94ff",
        _ => "#9146ff",
    }
    .to_string()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn tag_i64(irc: &IrcLine, key: &str) -> Option<i64> {
    irc.tags.get(key).and_then(|value| value.parse().ok())
}

fn user_color(irc: &IrcLine, login: &str) -> String {
    if let Some(color) = irc.tags.get("color")
        && is_hex_color(color)
    {
        return color.to_ascii_uppercase();
    }

    let seed = irc
        .tags
        .get("user-id")
        .filter(|id| !id.is_empty())
        .map(String::as_str)
        .unwrap_or(login);
    let hash = seed.bytes().fold(2_166_136_261u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16_777_619)
    });
    TWITCH_COLORS[(hash as usize) % TWITCH_COLORS.len()].to_string()
}

fn is_hex_color(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

// ---------------------------------------------------------------------------
// Modes, badges
// ---------------------------------------------------------------------------

fn resolve_badges(irc: &IrcLine) -> Vec<ChatBadge> {
    let badge_info = parse_badge_info(irc.tags.get("badge-info"));
    let Some(raw_badges) = irc.tags.get("badges") else {
        return Vec::new();
    };

    let mut badges = Vec::new();
    for raw in raw_badges.split(',').filter(|entry| !entry.is_empty()) {
        let Some((set, id)) = raw.split_once('/') else {
            continue;
        };
        let Some(entry) = lookup_badge(set, id, badge_info.get(set).map(String::as_str)) else {
            continue;
        };
        let title = if set == "bits" {
            format!("Twitch cheer {id}")
        } else {
            entry.title
        };
        badges.push(ChatBadge {
            set: set.to_string(),
            id: id.to_string(),
            url: entry.image,
            title,
        });
    }

    badges
}

fn parse_badge_info(raw: Option<&String>) -> HashMap<String, String> {
    let mut info = HashMap::new();
    let Some(raw) = raw else {
        return info;
    };
    for entry in raw.split(',').filter(|entry| !entry.is_empty()) {
        if let Some((set, value)) = entry.split_once('/') {
            info.insert(set.to_string(), value.to_string());
        }
    }
    info
}

#[derive(Clone)]
struct BadgeEntry {
    id: String,
    title: String,
    image: String,
}

fn badge_data() -> &'static HashMap<String, Vec<BadgeEntry>> {
    static DATA: OnceLock<HashMap<String, Vec<BadgeEntry>>> = OnceLock::new();
    DATA.get_or_init(|| {
        let Ok(root) = serde_json::from_str::<HashMap<String, Value>>(include_str!(
            "../assets/twitch-badges.json"
        )) else {
            return HashMap::new();
        };

        let mut sets = HashMap::new();
        for (name, value) in root {
            let entries: Vec<&Value> = match &value {
                Value::Array(items) => items.iter().collect(),
                other => vec![other],
            };

            let parsed: Vec<BadgeEntry> = entries
                .into_iter()
                .filter_map(|entry| {
                    let image = entry.get("image")?.as_str()?;
                    Some(BadgeEntry {
                        id: entry.get("id")?.as_str()?.to_string(),
                        title: entry
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        // The bundled JSON stores the CDN base path; Twitch requires
                        // a size segment (`1`, `2`, or `3`) at the end.
                        image: if image.ends_with('/') {
                            format!("{image}2")
                        } else {
                            image.to_string()
                        },
                    })
                })
                .collect();

            if !parsed.is_empty() {
                sets.insert(name, parsed);
            }
        }
        sets
    })
}

fn lookup_badge(set: &str, id: &str, info: Option<&str>) -> Option<BadgeEntry> {
    let entries = badge_data().get(set)?;

    if let Some(entry) = entries.iter().find(|entry| entry.id == id) {
        return Some(entry.clone());
    }

    if set == "subscriber" {
        let months = info
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(1);
        let wanted = match months {
            0..=1 => "1",
            2 => "2",
            3..=5 => "3",
            6..=8 => "4",
            9..=11 => "5",
            _ => "6",
        };
        if let Some(entry) = entries.iter().find(|entry| entry.id == wanted) {
            return Some(entry.clone());
        }
    }

    entries.iter().find(|entry| entry.id == "1").cloned()
}

// ---------------------------------------------------------------------------
// Emotes
// ---------------------------------------------------------------------------

#[derive(Default)]
struct EmoteIndex {
    global: Option<Arc<HashMap<String, EmoteImage>>>,
    channel: HashMap<String, EmoteImage>,
}

#[derive(Clone)]
struct EmoteImage {
    url: String,
}

impl EmoteIndex {
    fn get(&self, name: &str) -> Option<&EmoteImage> {
        self.channel
            .get(name)
            .or_else(|| self.global.as_ref().and_then(|global| global.get(name)))
    }

    fn len(&self) -> usize {
        self.channel.len() + self.global.as_ref().map_or(0, |global| global.len())
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

async fn fetch_json<T: DeserializeOwned>(http: &reqwest::Client, url: &str) -> Option<T> {
    let response = http
        .get(url)
        .timeout(Duration::from_secs(5))
        .header("User-Agent", "Twitchy/0.1")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.json::<T>().await.ok()
}

async fn fetch_global_emotes(http: &reqwest::Client) -> HashMap<String, EmoteImage> {
    let (ffz, bttv, seven) = tokio::join!(
        fetch_ffz_sets(http, "https://api.frankerfacez.com/v1/set/global"),
        fetch_bttv_global(http),
        fetch_seventv_global(http),
    );

    let mut map = HashMap::new();
    if let Some(seven) = seven {
        map.extend(seven);
    }
    if let Some(bttv) = bttv {
        map.extend(bttv);
    }
    if let Some(ffz) = ffz {
        map.extend(ffz);
    }
    map
}

async fn fetch_channel_emotes(
    http: &reqwest::Client,
    room_id: &str,
) -> HashMap<String, EmoteImage> {
    let ffz_url = format!("https://api.frankerfacez.com/v1/room/id/{room_id}");
    let bttv_url = format!("https://api.betterttv.net/3/cached/users/twitch/{room_id}");
    let seventv_url = format!("https://7tv.io/v3/users/twitch/{room_id}");

    let (ffz, bttv, seven) = tokio::join!(
        fetch_ffz_sets(http, &ffz_url),
        fetch_bttv_channel(http, &bttv_url),
        fetch_seventv_channel(http, &seventv_url),
    );

    let mut map = HashMap::new();
    if let Some(seven) = seven {
        map.extend(seven);
    }
    if let Some(bttv) = bttv {
        map.extend(bttv);
    }
    if let Some(ffz) = ffz {
        map.extend(ffz);
    }
    map
}

#[derive(Debug, Deserialize)]
struct BttvEmote {
    id: String,
    code: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BttvChannel {
    #[serde(default)]
    channel_emotes: Vec<BttvEmote>,
    #[serde(default)]
    shared_emotes: Vec<BttvEmote>,
}

async fn fetch_bttv_global(http: &reqwest::Client) -> Option<HashMap<String, EmoteImage>> {
    let emotes: Vec<BttvEmote> =
        fetch_json(http, "https://api.betterttv.net/3/cached/emotes/global").await?;
    Some(bttv_map(emotes))
}

async fn fetch_bttv_channel(
    http: &reqwest::Client,
    url: &str,
) -> Option<HashMap<String, EmoteImage>> {
    let channel: BttvChannel = fetch_json(http, url).await?;
    let mut emotes = channel.channel_emotes;
    emotes.extend(channel.shared_emotes);
    Some(bttv_map(emotes))
}

fn bttv_map(emotes: Vec<BttvEmote>) -> HashMap<String, EmoteImage> {
    emotes
        .into_iter()
        .map(|emote| {
            (
                emote.code,
                EmoteImage {
                    url: format!("https://cdn.betterttv.net/emote/{}/2x", emote.id),
                },
            )
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct FfzResponse {
    #[serde(default)]
    sets: HashMap<String, FfzSet>,
}

#[derive(Debug, Deserialize)]
struct FfzSet {
    #[serde(default)]
    emoticons: Vec<FfzEmote>,
}

#[derive(Debug, Deserialize)]
struct FfzEmote {
    name: String,
    #[serde(default)]
    urls: HashMap<String, String>,
}

async fn fetch_ffz_sets(http: &reqwest::Client, url: &str) -> Option<HashMap<String, EmoteImage>> {
    let response: FfzResponse = fetch_json(http, url).await?;
    let mut map = HashMap::new();
    for emoticon in response.sets.into_values().flat_map(|set| set.emoticons) {
        let Some(url) = emoticon
            .urls
            .get("2")
            .or_else(|| emoticon.urls.get("1"))
            .or_else(|| emoticon.urls.get("4"))
        else {
            continue;
        };
        let url = normalize_url(url);
        map.insert(emoticon.name, EmoteImage { url });
    }
    Some(map)
}

#[derive(Debug, Deserialize)]
struct SeventvGlobal {
    #[serde(default)]
    emotes: Vec<SeventvEmote>,
}

#[derive(Debug, Deserialize)]
struct SeventvUser {
    emote_set: Option<SeventvEmoteSet>,
}

#[derive(Debug, Deserialize)]
struct SeventvEmoteSet {
    #[serde(default)]
    emotes: Vec<SeventvEmote>,
}

#[derive(Debug, Deserialize)]
struct SeventvEmote {
    name: String,
    data: Option<SeventvData>,
}

#[derive(Debug, Deserialize)]
struct SeventvData {
    host: Option<SeventvHost>,
}

#[derive(Debug, Deserialize)]
struct SeventvHost {
    url: String,
    #[serde(default)]
    files: Vec<SeventvFile>,
}

#[derive(Debug, Deserialize)]
struct SeventvFile {
    name: String,
}

async fn fetch_seventv_global(http: &reqwest::Client) -> Option<HashMap<String, EmoteImage>> {
    let global: SeventvGlobal = fetch_json(http, "https://7tv.io/v3/emote-sets/global").await?;
    Some(seventv_map(global.emotes))
}

async fn fetch_seventv_channel(
    http: &reqwest::Client,
    url: &str,
) -> Option<HashMap<String, EmoteImage>> {
    let user: SeventvUser = fetch_json(http, url).await?;
    Some(seventv_map(user.emote_set?.emotes))
}

fn seventv_map(emotes: Vec<SeventvEmote>) -> HashMap<String, EmoteImage> {
    let mut map = HashMap::new();
    for emote in emotes {
        let Some(host) = emote.data.and_then(|data| data.host) else {
            continue;
        };
        let Some(file) = pick_seventv_file(&host.files) else {
            continue;
        };
        let base = normalize_url(&host.url);
        map.insert(
            emote.name,
            EmoteImage {
                url: format!("{}/{}", base.trim_end_matches('/'), file),
            },
        );
    }
    map
}

fn pick_seventv_file(files: &[SeventvFile]) -> Option<&str> {
    for wanted in ["2x.webp", "2x.avif", "2x.gif"] {
        if let Some(file) = files.iter().find(|file| file.name == wanted) {
            return Some(&file.name);
        }
    }
    if let Some(file) = files.iter().find(|file| file.name.starts_with("2x.")) {
        return Some(&file.name);
    }
    files.first().map(|file| file.name.as_str())
}

fn normalize_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("//") {
        format!("https://{rest}")
    } else {
        url.to_string()
    }
}

// ---------------------------------------------------------------------------
// Message content segmentation
// ---------------------------------------------------------------------------

fn build_segments(
    content: &str,
    emotes_tag: Option<&String>,
    emotes: &EmoteIndex,
) -> Vec<ChatSegment> {
    let spans = emotes_tag
        .map(|tag| parse_emote_spans(content, tag))
        .unwrap_or_default();

    let chars: Vec<char> = content.chars().collect();
    let mut segments = Vec::new();
    let mut buffer = String::new();
    let mut cursor = 0usize;

    for span in spans {
        if span.start < cursor || span.start >= chars.len() {
            continue;
        }
        let before: String = chars[cursor..span.start].iter().collect();
        push_text(&before, emotes, &mut segments, &mut buffer);
        flush_text(&mut buffer, &mut segments);

        let end = span.end.min(chars.len());
        let name: String = chars[span.start..end].iter().collect();
        segments.push(ChatSegment::emote(
            name,
            format!(
                "https://static-cdn.jtvnw.net/emoticons/v2/{}/default/dark/2.0",
                span.id
            ),
        ));
        cursor = end;
    }

    let tail: String = chars[cursor.min(chars.len())..].iter().collect();
    push_text(&tail, emotes, &mut segments, &mut buffer);
    flush_text(&mut buffer, &mut segments);

    segments
}

#[derive(Debug)]
struct EmoteSpan {
    start: usize,
    end: usize,
    id: String,
}

fn parse_emote_spans(content: &str, tag: &str) -> Vec<EmoteSpan> {
    let mut spans = Vec::new();

    for emote in tag.split('/').filter(|entry| !entry.is_empty()) {
        let Some((id, ranges)) = emote.split_once(':') else {
            continue;
        };
        for range in ranges.split(',').filter(|entry| !entry.is_empty()) {
            let Some((start, end)) = range.split_once('-') else {
                continue;
            };
            let (Ok(start_unit), Ok(end_unit)) = (start.parse::<usize>(), end.parse::<usize>())
            else {
                continue;
            };
            if end_unit < start_unit {
                continue;
            }
            let Some(start) = char_index_at_utf16(content, start_unit) else {
                continue;
            };
            let end = char_index_at_utf16(content, end_unit + 1)
                .unwrap_or_else(|| content.chars().count());
            if end <= start {
                continue;
            }
            spans.push(EmoteSpan {
                start,
                end,
                id: id.to_string(),
            });
        }
    }

    spans.sort_by_key(|span| span.start);
    spans.dedup_by_key(|span| span.start);
    spans
}

fn char_index_at_utf16(content: &str, target: usize) -> Option<usize> {
    let mut units = 0usize;
    for (index, ch) in content.chars().enumerate() {
        if units == target {
            return Some(index);
        }
        units += ch.len_utf16();
        if units > target {
            return None;
        }
    }
    (units == target).then_some(content.chars().count())
}

fn push_text(
    text: &str,
    emotes: &EmoteIndex,
    segments: &mut Vec<ChatSegment>,
    buffer: &mut String,
) {
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !word.is_empty() {
                push_word(std::mem::take(&mut word), emotes, segments, buffer);
            }
            buffer.push(ch);
        } else {
            word.push(ch);
        }
    }
    if !word.is_empty() {
        push_word(word, emotes, segments, buffer);
    }
}

fn push_word(
    word: String,
    emotes: &EmoteIndex,
    segments: &mut Vec<ChatSegment>,
    buffer: &mut String,
) {
    if let Some(emote) = emotes.get(&word) {
        flush_text(buffer, segments);
        segments.push(ChatSegment::emote(word, emote.url.clone()));
        return;
    }

    if let Some((prefix, url, suffix)) = split_link(&word) {
        buffer.push_str(&prefix);
        flush_text(buffer, segments);
        segments.push(ChatSegment::link(url));
        buffer.push_str(&suffix);
        return;
    }

    buffer.push_str(&word);
}

fn flush_text(buffer: &mut String, segments: &mut Vec<ChatSegment>) {
    if !buffer.is_empty() {
        segments.push(ChatSegment::text(std::mem::take(buffer)));
    }
}

fn split_link(word: &str) -> Option<(String, String, String)> {
    let lower = word.to_ascii_lowercase();
    let index = lower.find("https://").or_else(|| lower.find("http://"))?;

    let prefix = word[..index].to_string();
    let mut rest = &word[index..];
    let mut suffix = String::new();

    loop {
        let trimmed =
            rest.trim_end_matches(['.', ',', '!', '?', ';', ':', ')', ']', '}', '"', '\'']);
        if trimmed.len() == rest.len() {
            break;
        }
        suffix.insert_str(0, &rest[trimmed.len()..]);
        rest = trimmed;
    }

    let scheme_end = rest.find("://")? + 3;
    let host = rest[scheme_end..]
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if host.is_empty() || !host.contains('.') {
        return None;
    }

    Some((prefix, rest.to_string(), suffix))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_privmsg(content: &str, extra_tags: &str) -> IrcLine {
        parse_irc_line(&format!(
            "@badge-info=;badges=moderator/1;color=#0000FF;display-name=Foo\\sBar;emotes=;id=abc;tmi-sent-ts=1700000000000;user-id=42{extra_tags} :foo!foo@foo.tmi.twitch.tv PRIVMSG #chan :{content}"
        ))
        .unwrap()
    }

    #[test]
    fn parses_irc_tags_prefix_and_trailing_param() {
        let irc = sample_privmsg("hello world", "");
        assert_eq!(irc.command, "PRIVMSG");
        assert_eq!(
            irc.tags.get("display-name").map(String::as_str),
            Some("Foo Bar")
        );
        assert_eq!(irc.tags.get("color").map(String::as_str), Some("#0000FF"));
        assert_eq!(irc.prefix.as_deref(), Some("foo!foo@foo.tmi.twitch.tv"));
        assert_eq!(irc.params, vec!["#chan", "hello world"]);
    }

    #[test]
    fn builds_privmsg_with_badge_and_native_emote() {
        let irc = sample_privmsg("Kappa hi", ";emotes=25:0-4");
        let message = build_privmsg(&irc, &EmoteIndex::default()).unwrap();

        assert_eq!(message.login, "foo");
        assert_eq!(message.display_name, "Foo Bar");
        assert_eq!(message.badges.len(), 1);
        assert_eq!(message.badges[0].set, "moderator");
        assert!(message.badges[0].url.contains("3267646d"));
        assert!(message.badges[0].url.ends_with("/2"));
        assert_eq!(message.segments.len(), 2);
        assert_eq!(message.segments[0].kind, "emote");
        assert_eq!(message.segments[0].text, "Kappa");
        assert!(message.segments[0].url.as_deref().unwrap().contains("/25/"));
        assert_eq!(message.segments[1].text, " hi");
    }

    #[test]
    fn emote_ranges_use_utf16_offsets() {
        // The emoji is one char but two UTF-16 code units, so "Kappa" starts at unit 3.
        let irc = sample_privmsg("😀 Kappa", ";emotes=25:3-7");
        let message = build_privmsg(&irc, &EmoteIndex::default()).unwrap();
        assert_eq!(message.segments[0].text, "😀 ");
        assert_eq!(message.segments[1].kind, "emote");
        assert_eq!(message.segments[1].text, "Kappa");
    }

    #[test]
    fn provider_emotes_and_links_are_segmented() {
        let mut index = EmoteIndex::default();
        index.channel.insert(
            "catJAM".to_string(),
            EmoteImage {
                url: "https://example.com/catjam.gif".to_string(),
            },
        );

        let segments = build_segments("catJAM https://example.com/clip, ok", None, &index);

        assert_eq!(segments[0].kind, "emote");
        assert_eq!(segments[0].text, "catJAM");
        assert_eq!(segments[1].text, " ");
        assert_eq!(segments[2].kind, "link");
        assert_eq!(segments[2].url.as_deref(), Some("https://example.com/clip"));
        assert_eq!(segments[3].text, ", ok");
    }

    #[test]
    fn strips_ctcp_action() {
        assert_eq!(strip_action("\u{1}ACTION waves\u{1}"), ("waves", true));
        assert_eq!(strip_action("normal"), ("normal", false));
    }

    #[test]
    fn clear_chat_without_target_clears_channel() {
        let irc = parse_irc_line(":tmi.twitch.tv CLEARCHAT #chan").unwrap();
        match build_clear_chat(&irc, "chan").unwrap() {
            ChatEvent::Clear { channel } => assert_eq!(channel, "chan"),
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn clear_chat_with_target_is_timeout() {
        let irc = parse_irc_line("@ban-duration=600 :tmi.twitch.tv CLEARCHAT #chan :foo").unwrap();
        match build_clear_chat(&irc, "chan").unwrap() {
            ChatEvent::Timeout {
                login, duration, ..
            } => {
                assert_eq!(login, "foo");
                assert_eq!(duration, Some(600));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn badge_fallbacks_are_available() {
        let data = badge_data();
        assert!(data.contains_key("moderator"));
        assert!(data.contains_key("subscriber"));
        assert!(lookup_badge("moderator", "1", None).is_some());
        assert!(lookup_badge("subscriber", "999", Some("24")).is_some());
    }

    #[test]
    fn serializes_events_with_stable_fields() {
        let message = ChatMessage {
            id: "abc".to_string(),
            timestamp: 1_700_000_000_000,
            login: "foo".to_string(),
            display_name: "Foo".to_string(),
            color: "#0000FF".to_string(),
            badges: Vec::new(),
            segments: Vec::new(),
            text: "hi".to_string(),
            action: false,
            first: false,
            bits: None,
            reply: None,
            system_text: None,
            kind: None,
            announce_color: None,
        };
        let json = serde_json::to_value(ChatEvent::Message {
            message: Box::new(message),
        })
        .unwrap();
        assert_eq!(json["type"], "message");
        assert_eq!(json["message"]["login"], "foo");
        assert_eq!(json["message"]["timestamp"], 1_700_000_000_000i64);

        let json = serde_json::to_value(ChatEvent::RoomState {
            emote_only: true,
            subs_only: false,
            slow: 10,
            followers_only: -1,
            room_id: Some("42".to_string()),
        })
        .unwrap();
        assert_eq!(json["type"], "room_state");
        assert_eq!(json["slow"], 10);
    }

    #[test]
    fn action_messages_keep_user_color() {
        let irc = sample_privmsg("\u{1}ACTION is typing\u{1}", "");
        let message = build_privmsg(&irc, &EmoteIndex::default()).unwrap();
        assert!(message.action);
        assert_eq!(message.segments[0].text, "is typing");
    }

    #[tokio::test]
    #[ignore = "connects to live Twitch IRC and emote APIs"]
    async fn live_twitch_chat_connects() {
        let hub = ChatHub::new(reqwest::Client::new());
        let (_session, mut rx, _guard) = hub.subscribe("xqc", None, None).await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
        let mut connected = false;
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_secs(10), rx.recv()).await {
                Ok(Ok(ChatEvent::Status { state, detail })) if state == "connected" => {
                    eprintln!("chat connected: {detail}");
                    connected = true;
                    break;
                }
                Ok(Ok(_)) => {}
                Ok(Err(_)) => break,
                Err(_) => {}
            }
        }

        hub.stop_all();
        assert!(connected, "expected Twitch IRC to report connected");
    }

    #[test]
    fn send_message_flattens_newlines_and_caps_at_500_chars() {
        let session = ChatSession::new("test", None, None);
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        session.set_tx(tx);
        assert!(session.send_message("  hello\r\nworld  "));
        assert_eq!(rx.try_recv().unwrap(), "hello  world");
        assert!(!session.send_message("   \n  "));
        let long = "a".repeat(600);
        assert!(session.send_message(&long));
        assert_eq!(rx.try_recv().unwrap().chars().count(), 500);
    }
}
