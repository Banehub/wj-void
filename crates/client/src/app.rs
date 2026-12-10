//! Pure state machine for The Void client. No I/O lives here: `update`
//! mutates state and returns an `Effect` the runtime (net.rs/main.rs)
//! performs, feeding results back in as `Msg`s.

use std::collections::{HashMap, HashSet};

use shared::{ClientMessage, GuildInfo, ServerMessage, UserPublic};

#[derive(Debug, Clone, PartialEq)]
pub struct ChatMessage {
    pub id: i64,
    pub author: UserPublic,
    pub content: String,
    /// Unix seconds from `created_at`; None when unparseable (then grouping
    /// must not merge this message with anything).
    pub sent_at: Option<i64>,
}

#[derive(Default)]
pub struct LoginModel {
    pub username: String,
    pub password: String,
}

pub struct MainModel {
    // Kept on the model for later tasks (E2EE key exchange, profile calls);
    // the net bridge holds its own copy for now.
    #[allow(dead_code)]
    pub token: String,
    pub user: UserPublic,
    pub guilds: Vec<GuildInfo>,
    pub active_channel: Option<i64>,
    /// Guild owning [`Self::active_channel`]; kept in sync by `select_channel`
    /// so the chip row can highlight the right orb.
    pub active_guild: Option<i64>,
    /// Messages per channel id, oldest first.
    pub messages: HashMap<i64, Vec<ChatMessage>>,
    pub unread: HashMap<i64, u32>,
    pub composer: String,
    /// Dedupe guard keyed by client_msg_id (or server id when absent).
    seen: HashSet<String>,
}

impl MainModel {
    fn new(token: String, user: UserPublic) -> Self {
        MainModel {
            token,
            user,
            guilds: Vec::new(),
            active_channel: None,
            active_guild: None,
            messages: HashMap::new(),
            unread: HashMap::new(),
            composer: String::new(),
            seen: HashSet::new(),
        }
    }
}

pub enum Screen {
    Login(LoginModel),
    // Boxed: MainModel is much larger than LoginModel and clippy's
    // large_enum_variant would otherwise fire on every Screen move.
    Main(Box<MainModel>),
}

impl Default for Screen {
    fn default() -> Self {
        Screen::Login(LoginModel::default())
    }
}

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub download_url: Option<String>,
}

#[derive(Default)]
pub struct App {
    pub screen: Screen,
    pub status: Option<String>,
    /// Set when the server reports a newer client; drives the "Update ready"
    /// banner. Cleared by [`Msg::DismissUpdate`].
    pub update: Option<UpdateInfo>,
    /// Transport liveness for the status orb: true on sign-in/Ready, false on
    /// WsGone. A bool, never a parsed reason string — the orb has exactly two
    /// states (green live / amber reconnecting).
    pub ws_live: bool,
}

impl App {
    /// Symmetric counterpart of [`App::main`]; exercised by tests and future
    /// screens, not yet read by the shell view.
    #[allow(dead_code)]
    pub fn login(&self) -> Option<&LoginModel> {
        match &self.screen {
            Screen::Login(m) => Some(m),
            Screen::Main(_) => None,
        }
    }

    pub fn main(&self) -> Option<&MainModel> {
        match &self.screen {
            Screen::Login(_) => None,
            Screen::Main(m) => Some(m),
        }
    }

    pub fn me(&self) -> Option<&UserPublic> {
        self.main().map(|m| &m.user)
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    UsernameChanged(String),
    PasswordChanged(String),
    ComposerChanged(String),
    ChannelSelected(i64),
    /// A guild orb was clicked: select that guild's first text channel.
    GuildSelected(i64),
    SubmitLogin,
    SubmitRegister,
    LoggedIn {
        token: String,
        user: UserPublic,
    },
    LoginFailed(String),
    Ready(UserPublic, Vec<GuildInfo>),
    Incoming(ServerMessage),
    UnreadCounts(HashMap<i64, u32>),
    ComposerSubmitted(String),
    WsGone(String),
    UpdateAvailable {
        version: String,
        download_url: Option<String>,
    },
    DismissUpdate,
    OpenUpdateUrl,
}

#[derive(Debug, Clone)]
pub enum Effect {
    HttpLogin {
        username: String,
        password: String,
    },
    HttpRegister {
        username: String,
        password: String,
    },
    WsConnect {
        token: String,
    },
    WsSend(ClientMessage),
    HttpUnread,
    /// Hand the URL to the OS (open in default browser); the runtime does it
    /// on a blocking thread via the `open` crate.
    OpenUrl(String),
}

/// Pure transition: mutate `app` per `msg`, returning the effect (if any)
/// the runtime must perform.
pub fn update(app: &mut App, msg: Msg) -> Option<Effect> {
    match msg {
        Msg::UsernameChanged(v) => {
            if let Screen::Login(m) = &mut app.screen {
                m.username = v;
            }
            None
        }
        Msg::PasswordChanged(v) => {
            if let Screen::Login(m) = &mut app.screen {
                m.password = v;
            }
            None
        }
        Msg::ComposerChanged(v) => {
            if let Screen::Main(m) = &mut app.screen {
                m.composer = v;
            }
            None
        }
        Msg::SubmitLogin => submit_credentials(app, true),
        Msg::SubmitRegister => submit_credentials(app, false),
        Msg::ChannelSelected(id) => select_channel(app, id),
        Msg::GuildSelected(guild_id) => {
            let first = app
                .main()
                .and_then(|m| m.guilds.iter().find(|g| g.id == guild_id))
                .and_then(|g| g.channels.iter().find(|c| c.kind == "text"))
                .map(|c| c.id);
            match first {
                Some(id) => select_channel(app, id),
                None => None,
            }
        }
        Msg::LoggedIn { token, user } => {
            app.screen = Screen::Main(Box::new(MainModel::new(token.clone(), user)));
            app.status = None;
            app.ws_live = true;
            Some(Effect::WsConnect { token })
        }
        Msg::LoginFailed(reason) => {
            app.status = Some(reason);
            None
        }
        Msg::Ready(user, guilds) => {
            app.ws_live = true;
            if let Screen::Main(m) = &mut app.screen {
                m.user = user;
                m.guilds = guilds;
                app.status = None;
            }
            // Land on the first text channel, Discord-style.
            let first = app.main().and_then(|m| {
                m.guilds
                    .iter()
                    .flat_map(|g| g.channels.iter())
                    .find(|c| c.kind == "text")
                    .map(|c| c.id)
            });
            first.and_then(|id| select_channel(app, id))
        }
        Msg::Incoming(sm) => incoming(app, sm),
        Msg::UnreadCounts(map) => {
            if let Screen::Main(m) = &mut app.screen {
                // The channel being viewed is never shown as unread, even if
                // the server has not seen a Read for it yet.
                let active = m.active_channel;
                m.unread = map;
                if let Some(active) = active {
                    m.unread.remove(&active);
                }
            }
            None
        }
        Msg::ComposerSubmitted(text) => {
            if let Screen::Main(m) = &mut app.screen {
                let content = text.trim().to_string();
                if content.is_empty() {
                    return None;
                }
                match m.active_channel {
                    Some(channel_id) => {
                        m.composer.clear();
                        Some(Effect::WsSend(ClientMessage::SendMessage {
                            channel_id,
                            content,
                            client_msg_id: uuid::Uuid::new_v4().to_string(),
                        }))
                    }
                    None => {
                        app.status = Some("Select a channel first.".into());
                        None
                    }
                }
            } else {
                None
            }
        }
        Msg::WsGone(reason) => {
            app.status = Some(reason);
            app.ws_live = false;
            None
        }
        Msg::UpdateAvailable {
            version,
            download_url,
        } => {
            app.update = Some(UpdateInfo {
                version,
                download_url,
            });
            None
        }
        Msg::DismissUpdate => {
            app.update = None;
            None
        }
        Msg::OpenUpdateUrl => app
            .update
            .as_ref()
            .and_then(|u| u.download_url.clone())
            .map(Effect::OpenUrl),
    }
}

/// Marks `channel_id` active, clears its badge, and asks the server to read
/// up to the latest message we know about. Shared by channel clicks, guild
/// orb clicks, and the post-Ready auto-selection so all three stay in sync
/// (including which guild orb is highlighted).
fn select_channel(app: &mut App, channel_id: i64) -> Option<Effect> {
    if let Screen::Main(m) = &mut app.screen {
        m.active_channel = Some(channel_id);
        m.unread.remove(&channel_id);
        m.active_guild = m
            .guilds
            .iter()
            .find(|g| g.channels.iter().any(|c| c.id == channel_id))
            .map(|g| g.id);
        let last = m
            .messages
            .get(&channel_id)
            .and_then(|v| v.last())
            .map(|c| c.id)
            .unwrap_or(0);
        Some(Effect::WsSend(ClientMessage::Read {
            channel_id,
            last_read_message_id: last,
        }))
    } else {
        None
    }
}

fn submit_credentials(app: &mut App, login: bool) -> Option<Effect> {
    let (username, password) = match &app.screen {
        Screen::Login(m) => (m.username.trim().to_string(), m.password.clone()),
        Screen::Main(_) => return None,
    };
    if username.is_empty() || password.is_empty() {
        app.status = Some("Enter your username and password.".into());
        return None;
    }
    app.status = None;
    Some(if login {
        Effect::HttpLogin { username, password }
    } else {
        Effect::HttpRegister { username, password }
    })
}

fn incoming(app: &mut App, sm: ServerMessage) -> Option<Effect> {
    match sm {
        ServerMessage::Error { message, .. } => {
            app.status = Some(message);
            None
        }
        // Typing/Pong carry nothing the shell needs yet.
        ServerMessage::Typing { .. } | ServerMessage::Pong => None,
        ServerMessage::Ready { .. } | ServerMessage::MessageAck { .. } => None,
        ServerMessage::Message {
            id,
            channel_id,
            author,
            content,
            created_at,
            client_msg_id,
            ..
        } => {
            let m = main_mut(app)?;
            let key = client_msg_id.unwrap_or_else(|| format!("srv:{id}"));
            if !m.seen.insert(key) {
                return None; // duplicate delivery — ignore
            }
            m.messages.entry(channel_id).or_default().push(ChatMessage {
                id,
                author,
                content,
                sent_at: crate::stamps::parse_created_at(&created_at),
            });
            if m.active_channel == Some(channel_id) {
                // Being viewed: keep any stale badge at zero.
                if let Some(n) = m.unread.get_mut(&channel_id) {
                    *n = n.saturating_sub(1);
                    if *n == 0 {
                        m.unread.remove(&channel_id);
                    }
                }
                None
            } else {
                *m.unread.entry(channel_id).or_insert(0) += 1;
                Some(Effect::HttpUnread)
            }
        }
    }
}

fn main_mut(app: &mut App) -> Option<&mut MainModel> {
    match &mut app.screen {
        Screen::Main(m) => Some(m),
        Screen::Login(_) => None,
    }
}

/// OS-notification decision, pure: notify for messages outside the active
/// channel, or for anything while the window is unfocused. The runtime also
/// skips a user's own echoed messages before calling this.
pub fn should_notify(
    msg: &ServerMessage,
    active_channel_id: Option<i64>,
    window_focused: bool,
) -> bool {
    match msg {
        ServerMessage::Message { channel_id, .. } => {
            !window_focused || active_channel_id != Some(*channel_id)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::{ChannelInfo, GuildInfo};

    fn user(id: i64, name: &str) -> UserPublic {
        UserPublic {
            id,
            username: name.into(),
            avatar_url: None,
        }
    }

    fn guild_with_text(text_channels: &[(i64, &str)]) -> Vec<GuildInfo> {
        vec![GuildInfo {
            id: 1,
            name: "Welcome".into(),
            channels: text_channels
                .iter()
                .map(|(id, name)| ChannelInfo {
                    id: *id,
                    name: (*name).into(),
                    kind: "text".into(),
                })
                .collect(),
        }]
    }

    /// App that is logged in as `me` and has received `Ready` with the given
    /// guilds (first text channel auto-selected).
    fn logged_in_app(me: UserPublic, guilds: Vec<GuildInfo>) -> App {
        let mut app = App::default();
        let token = "tok".to_string();
        assert!(matches!(
            update(
                &mut app,
                Msg::LoggedIn {
                    token: token.clone(),
                    user: me.clone()
                }
            ),
            Some(Effect::WsConnect { .. })
        ));
        assert!(update(&mut app, Msg::Ready(me, guilds)).is_some());
        debug_assert_eq!(token, "tok");
        app
    }

    fn message(
        id: i64,
        channel_id: i64,
        author: UserPublic,
        content: &str,
        client_msg_id: Option<&str>,
    ) -> ServerMessage {
        ServerMessage::Message {
            id,
            channel_id,
            author,
            content: content.into(),
            created_at: "2026-12-10T00:00:00Z".into(),
            client_msg_id: client_msg_id.map(|s| s.to_string()),
        }
    }

    #[test]
    fn submit_login_trims_and_produces_http_login_effect() {
        let mut app = App::default();
        update(&mut app, Msg::UsernameChanged("  JohnDoe ".into()));
        update(&mut app, Msg::PasswordChanged("hunter2hunter2".into()));
        match update(&mut app, Msg::SubmitLogin) {
            Some(Effect::HttpLogin { username, password }) => {
                assert_eq!(username, "JohnDoe", "trimmed but case preserved");
                assert_eq!(password, "hunter2hunter2");
            }
            other => panic!("expected HttpLogin, got {other:?}"),
        }
    }

    #[test]
    fn logged_in_switches_to_main_and_connects_ws() {
        let mut app = App::default();
        let effect = update(
            &mut app,
            Msg::LoggedIn {
                token: "abc".into(),
                user: user(7, "john"),
            },
        );
        assert!(matches!(effect, Some(Effect::WsConnect { token }) if token == "abc"));
        let m = app.main().expect("screen is Main");
        assert_eq!(m.user.username, "john");
        assert_eq!(m.token, "abc");
        assert!(app.login().is_none());
    }

    #[test]
    fn ready_populates_guilds_and_selects_first_text_channel() {
        let mut app = App::default();
        update(
            &mut app,
            Msg::LoggedIn {
                token: "t".into(),
                user: user(1, "a"),
            },
        );
        let effect = update(
            &mut app,
            Msg::Ready(user(1, "a"), guild_with_text(&[(11, "general")])),
        );
        let m = app.main().unwrap();
        assert_eq!(m.guilds.len(), 1);
        assert_eq!(m.active_channel, Some(11));
        match effect {
            Some(Effect::WsSend(ClientMessage::Read { channel_id, .. })) => {
                assert_eq!(channel_id, 11)
            }
            other => panic!("expected Read for the auto-selected channel, got {other:?}"),
        }
    }

    #[test]
    fn duplicate_client_msg_id_appends_exactly_once() {
        let mut app = logged_in_app(user(1, "a"), guild_with_text(&[(7, "general")]));
        let msg = message(42, 7, user(2, "b"), "hey", Some("cid-1"));
        assert!(update(&mut app, Msg::Incoming(msg.clone())).is_none());
        assert!(update(&mut app, Msg::Incoming(msg)).is_none());
        let m = app.main().unwrap();
        assert_eq!(
            m.messages[&7].len(),
            1,
            "duplicate delivery must be ignored"
        );
    }

    #[test]
    fn login_failed_sets_status_shown_in_ui() {
        let mut app = App::default();
        update(&mut app, Msg::LoginFailed("bad password".into()));
        assert_eq!(app.status.as_deref(), Some("bad password"));
        assert!(app.login().is_some(), "still on the login screen");
    }

    #[test]
    fn empty_credentials_never_produce_an_effect() {
        let mut app = App::default();
        update(&mut app, Msg::UsernameChanged("   ".into()));
        update(&mut app, Msg::PasswordChanged("".into()));
        assert!(update(&mut app, Msg::SubmitLogin).is_none());
        assert!(update(&mut app, Msg::SubmitRegister).is_none());
        assert!(app.status.is_some(), "user gets feedback for empty input");
    }

    #[test]
    fn channel_selected_sends_read_and_clears_badge() {
        let mut app = logged_in_app(
            user(1, "a"),
            guild_with_text(&[(7, "general"), (8, "random")]),
        );
        if let Screen::Main(m) = &mut app.screen {
            m.unread.insert(8, 3);
        }
        match update(&mut app, Msg::ChannelSelected(8)) {
            Some(Effect::WsSend(ClientMessage::Read {
                channel_id,
                last_read_message_id,
            })) => {
                assert_eq!(channel_id, 8);
                assert_eq!(last_read_message_id, 0, "no local history yet");
            }
            other => panic!("expected Read effect, got {other:?}"),
        }
        assert!(!app.main().unwrap().unread.contains_key(&8));
        assert_eq!(app.main().unwrap().active_channel, Some(8));
    }

    #[test]
    fn read_effect_carries_the_latest_known_message_id() {
        let mut app = logged_in_app(user(1, "a"), guild_with_text(&[(7, "general")]));
        // A message in the *non-active* channel first (channel 8), then select it.
        update(
            &mut app,
            Msg::Incoming(message(42, 8, user(2, "b"), "hi", None)),
        );
        match update(&mut app, Msg::ChannelSelected(8)) {
            Some(Effect::WsSend(ClientMessage::Read {
                last_read_message_id,
                ..
            })) => {
                assert_eq!(last_read_message_id, 42);
            }
            other => panic!("expected Read effect, got {other:?}"),
        }
    }

    #[test]
    fn unread_counts_from_server_replace_local_map_but_keep_active_clean() {
        let mut app = logged_in_app(user(1, "a"), guild_with_text(&[(7, "general")]));
        let mut map = HashMap::new();
        map.insert(7i64, 5u32); // server thinks the viewed channel has unread
        map.insert(9i64, 2);
        update(&mut app, Msg::UnreadCounts(map));
        let m = app.main().unwrap();
        assert!(!m.unread.contains_key(&7), "active channel shows no badge");
        assert_eq!(m.unread[&9], 2);
    }

    #[test]
    fn composer_submit_sends_with_fresh_client_msg_id_and_clears_input() {
        let mut app = logged_in_app(user(1, "a"), guild_with_text(&[(7, "general")]));
        update(&mut app, Msg::ComposerChanged("hello".into()));
        match update(&mut app, Msg::ComposerSubmitted("  hello world  ".into())) {
            Some(Effect::WsSend(ClientMessage::SendMessage {
                channel_id,
                content,
                client_msg_id,
            })) => {
                assert_eq!(channel_id, 7);
                assert_eq!(content, "hello world", "trimmed");
                assert_eq!(client_msg_id.len(), 36, "uuid v4 string");
            }
            other => panic!("expected SendMessage, got {other:?}"),
        }
        assert_eq!(
            app.main().unwrap().composer,
            "",
            "composer cleared after submit"
        );
    }

    #[test]
    fn composer_without_channel_does_not_send() {
        let mut app = App::default();
        update(
            &mut app,
            Msg::LoggedIn {
                token: "t".into(),
                user: user(1, "a"),
            },
        );
        // No Ready yet → no active channel.
        assert!(update(&mut app, Msg::ComposerSubmitted("hi".into())).is_none());
    }

    #[test]
    fn should_notify_rules() {
        let msg = message(1, 7, user(2, "b"), "hey", None);
        let typing = ServerMessage::Typing {
            user_id: 2,
            channel_id: 7,
        };
        // Focused + active channel → quiet.
        assert!(!should_notify(&msg, Some(7), true));
        // Focused + other channel → notify.
        assert!(should_notify(&msg, Some(8), true));
        // Unfocused → always notify, even in the active channel.
        assert!(should_notify(&msg, Some(7), false));
        // Non-message variants never notify.
        assert!(!should_notify(&typing, Some(8), false));
        assert!(!should_notify(&ServerMessage::Pong, None, false));
        assert!(!should_notify(
            &ServerMessage::Error {
                code: "X".into(),
                message: "y".into()
            },
            None,
            false,
        ));
    }

    #[test]
    fn ws_gone_sets_status_without_losing_session() {
        let mut app = logged_in_app(user(1, "a"), guild_with_text(&[(7, "general")]));
        update(
            &mut app,
            Msg::WsGone("connection lost — reconnecting".into()),
        );
        assert_eq!(
            app.status.as_deref(),
            Some("connection lost — reconnecting")
        );
        assert!(app.main().is_some());
    }

    #[test]
    fn update_available_sets_banner_dismiss_clears_it() {
        let mut app = App::default();
        assert!(update(
            &mut app,
            Msg::UpdateAvailable {
                version: "0.2.0".into(),
                download_url: Some("https://example.com/dl".into()),
            }
        )
        .is_none());
        assert_eq!(
            app.update.as_ref().map(|u| u.version.as_str()),
            Some("0.2.0")
        );
        update(&mut app, Msg::DismissUpdate);
        assert!(app.update.is_none(), "dismiss hides the banner");
    }

    fn guild(id: i64, name: &str, text_channels: &[(i64, &str)]) -> GuildInfo {
        GuildInfo {
            id,
            name: (*name).into(),
            channels: text_channels
                .iter()
                .map(|(cid, cname)| ChannelInfo {
                    id: *cid,
                    name: (*cname).into(),
                    kind: "text".into(),
                })
                .collect(),
        }
    }

    #[test]
    fn guild_selected_switches_to_that_guilds_first_text_channel() {
        let mut app = logged_in_app(
            user(1, "a"),
            vec![
                guild(1, "Welcome", &[(11, "general"), (12, "random")]),
                guild(2, "Other", &[(21, "announcements")]),
            ],
        );
        // Badge the channel GuildSelected will land on: selecting must clear it.
        if let Screen::Main(m) = &mut app.screen {
            m.unread.insert(21, 3);
        }
        match update(&mut app, Msg::GuildSelected(2)) {
            Some(Effect::WsSend(ClientMessage::Read {
                channel_id,
                last_read_message_id,
            })) => {
                assert_eq!(channel_id, 21, "guild 2's first text channel");
                assert_eq!(last_read_message_id, 0, "no local history yet");
            }
            other => panic!("expected Read effect, got {other:?}"),
        }
        let m = app.main().unwrap();
        assert_eq!(m.active_channel, Some(21));
        assert_eq!(m.active_guild, Some(2));
        assert!(!m.unread.contains_key(&21), "badge cleared on select");
    }

    #[test]
    fn guild_selected_without_text_channels_is_inert() {
        let mut app = App::default();
        update(
            &mut app,
            Msg::LoggedIn {
                token: "t".into(),
                user: user(1, "a"),
            },
        );
        let voice_only = vec![GuildInfo {
            id: 5,
            name: "Lounge".into(),
            channels: vec![ChannelInfo {
                id: 51,
                name: "general".into(),
                kind: "voice".into(),
            }],
        }];
        update(&mut app, Msg::Ready(user(1, "a"), voice_only));
        assert!(update(&mut app, Msg::GuildSelected(5)).is_none());
        assert_eq!(app.main().unwrap().active_channel, None);
    }

    #[test]
    fn ws_live_tracks_session_state() {
        let mut app = App::default();
        assert!(!app.ws_live, "not live before sign-in");
        update(
            &mut app,
            Msg::LoggedIn {
                token: "t".into(),
                user: user(1, "a"),
            },
        );
        assert!(app.ws_live, "live once signed in");
        update(&mut app, Msg::WsGone("connection lost".into()));
        assert!(!app.ws_live, "amber on transport loss");
        update(
            &mut app,
            Msg::Ready(user(1, "a"), guild_with_text(&[(7, "general")])),
        );
        assert!(app.ws_live, "green again after Ready");
    }

    #[test]
    fn open_update_url_effect_carries_the_download_url() {
        let mut app = App::default();
        update(
            &mut app,
            Msg::UpdateAvailable {
                version: "0.2.0".into(),
                download_url: Some("https://example.com/dl".into()),
            },
        );
        match update(&mut app, Msg::OpenUpdateUrl) {
            Some(Effect::OpenUrl(url)) => assert_eq!(url, "https://example.com/dl"),
            other => panic!("expected OpenUrl effect, got {other:?}"),
        }
        // Dismissing first means there is nothing left to open.
        update(&mut app, Msg::DismissUpdate);
        assert!(update(&mut app, Msg::OpenUpdateUrl).is_none());
    }
}
