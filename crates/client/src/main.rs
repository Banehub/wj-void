mod app;
// Consumed by the Abyss message column in Task 6; unused until then.
#[allow(dead_code)]
mod grouping;
mod keystore;
mod net;
mod stamps;
#[allow(dead_code)]
mod theme;
#[allow(dead_code)]
mod ui_state;
mod update;

use std::sync::{Mutex, OnceLock};

use futures_util::StreamExt;
use iced::widget::operation;
use iced::widget::{button, column, container, row, scrollable, text, text_input, Column, Id};
use iced::{event::listen, window, Background, Border, Length, Shadow, Size, Subscription, Task};
use shared::ServerMessage;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio_stream::wrappers::UnboundedReceiverStream;

use app::{App, ChatMessage, Effect, Msg, Screen};

/// The net bridge's inbound channel, installed once before the window opens
/// and taken exactly once by the subscription builder below.
static NET_RX: Mutex<Option<UnboundedReceiver<Msg>>> = Mutex::new(None);
/// Outbound effects: update() pushes here, net::run() consumes.
static EFFECT_TX: OnceLock<UnboundedSender<Effect>> = OnceLock::new();

const MESSAGES_ID: &str = "void-messages";

struct Void {
    app: App,
    focused: bool,
}

impl Default for Void {
    fn default() -> Self {
        // Assume focused until told otherwise: iced may not emit an initial
        // Focused event, and a wrong `false` would spam notifications.
        Void {
            app: App::default(),
            focused: true,
        }
    }
}

#[derive(Debug, Clone)]
enum Message {
    Net(Msg),
    /// Enter pressed in the composer: carries no payload because iced 0.14's
    /// `text_input.on_submit` only emits a fixed message — the value is read
    /// from state here instead.
    SubmitComposer,
    Focused,
    Unfocused,
}

fn main() -> iced::Result {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();

    // Production by default so installed apps just work; developers point
    // elsewhere with VOID_SERVER_URL (e.g. http://localhost:8790).
    let base = std::env::var("VOID_SERVER_URL")
        .unwrap_or_else(|_| "https://void.devcrafthouse.com".to_string());
    let (effect_tx, effect_rx) = mpsc::unbounded_channel::<Effect>();
    let (msg_tx, msg_rx) = mpsc::unbounded_channel::<Msg>();
    *NET_RX.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg_rx);
    let _ = EFFECT_TX.set(effect_tx);

    // The net bridge lives on a tokio runtime kept alive for the process.
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    rt.spawn(net::run(effect_rx, msg_tx.clone(), base.clone()));
    rt.spawn(update::ticker(base, msg_tx));
    std::mem::forget(rt);

    // Register the bundled display font. iced loads it lazily and falls back
    // to system fonts on any failure, so this can never panic at startup.
    theme::mark_fonts_registered();

    iced::application(Void::default, update, view)
        .title("The Void")
        .font(theme::DISPLAY_FONT_BYTES)
        .window(window::Settings {
            size: Size::new(1024.0, 700.0),
            ..Default::default()
        })
        .subscription(subscriptions)
        .run()
}

fn subscriptions(_state: &Void) -> Subscription<Message> {
    Subscription::batch([
        listen().filter_map(|event| match event {
            iced::Event::Window(window::Event::Focused) => Some(Message::Focused),
            iced::Event::Window(window::Event::Unfocused) => Some(Message::Unfocused),
            _ => None,
        }),
        net_subscription(),
    ])
}

fn net_subscription() -> Subscription<Message> {
    // `Subscription::run`'s builder is an fn pointer with stable identity, so
    // iced spawns it exactly once; the receiver is therefore taken once here.
    Subscription::run(|| {
        let mut all = futures_util::stream::SelectAll::new();
        let rx = NET_RX
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .expect("net receiver installed before run");
        all.push(UnboundedReceiverStream::new(rx).map(Message::Net));
        all
    })
}

fn update(state: &mut Void, message: Message) -> Task<Message> {
    match message {
        Message::Focused => {
            state.focused = true;
            Task::none()
        }
        Message::Unfocused => {
            state.focused = false;
            Task::none()
        }
        Message::SubmitComposer => {
            let text = state
                .app
                .main()
                .map(|m| m.composer.clone())
                .unwrap_or_default();
            if let Some(effect) = app::update(&mut state.app, Msg::ComposerSubmitted(text)) {
                dispatch_effect(effect);
            }
            Task::none()
        }
        Message::Net(msg) => {
            let mut tasks: Vec<Task<Message>> = Vec::new();
            if let Msg::Incoming(
                sm @ ServerMessage::Message {
                    author,
                    channel_id,
                    content,
                    ..
                },
            ) = &msg
            {
                let mine = state.app.me().map(|me| me.id) == Some(author.id);
                let active = state.app.main().and_then(|m| m.active_channel);
                if !mine && app::should_notify(sm, active, state.focused) {
                    let body = content.clone();
                    std::thread::spawn(move || {
                        let _ = notify_rust::Notification::new()
                            .summary("The Void")
                            .body(&body)
                            .show();
                    });
                }
                // Keep the pane pinned to the newest message while viewing it.
                if active == Some(*channel_id) {
                    tasks.push(operation::snap_to_end(Id::from(MESSAGES_ID)));
                }
            }
            if let Some(effect) = app::update(&mut state.app, msg) {
                dispatch_effect(effect);
            }
            Task::batch(tasks)
        }
    }
}

fn dispatch_effect(effect: Effect) {
    match effect {
        Effect::OpenUrl(url) => {
            // `open` blocks on some platforms; keep it off the UI thread.
            std::thread::spawn(move || {
                if let Err(err) = open::that(&url) {
                    tracing::warn!("could not open {url}: {err}");
                }
            });
        }
        other => {
            if let Some(tx) = EFFECT_TX.get() {
                let _ = tx.send(other);
            }
        }
    }
}

fn view(state: &Void) -> iced::widget::Container<'_, Message> {
    let body: Column<Message> = match &state.app.screen {
        Screen::Login(m) => login_view(m),
        Screen::Main(m) => main_view(m),
    };
    let status = match &state.app.status {
        Some(s) => text(s.clone()).size(12).color(theme::MUTED),
        None => text("").size(12),
    };
    let banner = state.app.update.as_ref().map(update_banner);
    let mut col = column![].spacing(theme::GAP / 2.0);
    if let Some(banner) = banner {
        col = col.push(banner);
    }
    col = col.push(body).push(status);
    // The abyss field: every screen sits on the near-black background, so no
    // widget ever shows through to iced's default light window fill.
    container(col)
        .style(panel_style(theme::BACKGROUND))
        .width(Length::Fill)
        .height(Length::Fill)
}

/// "Update ready" strip shown whenever the server reports a newer client.
fn update_banner(info: &app::UpdateInfo) -> iced::widget::Container<'_, Message> {
    let mut row = row![text(format!("Update ready: v{} is available.", info.version)).size(13)];
    if info.download_url.is_some() {
        row = row.push(
            button("Download")
                .on_press(Message::Net(Msg::OpenUpdateUrl))
                .padding(theme::GAP / 2.0),
        );
    }
    row = row.push(
        button("Later")
            .on_press(Message::Net(Msg::DismissUpdate))
            .padding(theme::GAP / 2.0),
    );
    container(row.spacing(theme::GAP))
        .style(panel_style(theme::ACCENT))
        .padding(theme::GAP)
}

fn login_view(m: &app::LoginModel) -> Column<'_, Message> {
    let wordmark = text("THE VOID")
        .font_maybe(theme::display_font())
        .color(theme::ACCENT_BRIGHT)
        .size(42);

    let username = text_input("username", &m.username)
        .on_input(|v| Message::Net(Msg::UsernameChanged(v)))
        .style(pill_input_style)
        .padding(theme::GAP);

    let password = text_input("password", &m.password)
        .secure(true)
        .on_input(|v| Message::Net(Msg::PasswordChanged(v)))
        .on_submit(Message::Net(Msg::SubmitLogin))
        .style(pill_input_style)
        .padding(theme::GAP);

    let actions = row![
        button(text("Log in").color(theme::TEXT).size(15))
            .on_press(Message::Net(Msg::SubmitLogin))
            .style(primary_pill_style)
            .padding(theme::GAP),
        button(text("Create account").color(theme::MUTED).size(15))
            .on_press(Message::Net(Msg::SubmitRegister))
            .style(ghost_pill_style)
            .padding(theme::GAP),
    ]
    .spacing(theme::GAP);

    let form = column![
        wordmark,
        text("Sign in to continue").color(theme::MUTED).size(14),
        username,
        password,
        actions,
    ]
    .spacing(theme::GAP * 2.0)
    .width(Length::Fixed(380.0));

    // Centered both ways; `horizontal_space`/`vertical_space` don't exist in
    // iced 0.14, so the container does the centering instead. The login hero
    // sprite slots in above the wordmark once Task 1's PNGs land.
    column![container(form)
        .center_x(Length::Fill)
        .center_y(Length::Fill)]
    .height(Length::Fill)
}

/// Pill text input: SURFACE fill with a DIM border that brightens to
/// ACCENT_BRIGHT (and thickens) while focused — the focus-glow feedback.
fn pill_input_style(_theme: &iced::Theme, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: Background::Color(theme::SURFACE),
        border: Border {
            radius: 999.0.into(),
            width: if focused { 2.0 } else { 1.0 },
            color: if focused {
                theme::ACCENT_BRIGHT
            } else {
                theme::DIM
            },
        },
        icon: theme::MUTED,
        placeholder: theme::DIM,
        value: theme::TEXT,
        selection: theme::ACCENT,
    }
}

/// Primary pill button ("Log in"): SURFACE at rest, translucent violet on
/// hover/press, primary text color throughout.
fn primary_pill_style(_theme: &iced::Theme, status: button::Status) -> button::Style {
    pill_button_style(status, theme::TEXT, false)
}

/// Ghost pill button ("Create account"): same hover tint as the primary, but
/// muted text that brightens to ACCENT_BRIGHT on hover.
fn ghost_pill_style(_theme: &iced::Theme, status: button::Status) -> button::Style {
    pill_button_style(status, theme::MUTED, true)
}

fn pill_button_style(
    status: button::Status,
    idle_text: iced::Color,
    brighten_on_hover: bool,
) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(Background::Color(if hovered {
            iced::Color::from_rgba(theme::ACCENT.r, theme::ACCENT.g, theme::ACCENT.b, 0.15)
        } else {
            theme::SURFACE
        })),
        text_color: if hovered && brighten_on_hover {
            theme::ACCENT_BRIGHT
        } else {
            idle_text
        },
        border: Border {
            radius: 999.0.into(),
            width: 0.0,
            color: iced::Color::TRANSPARENT,
        },
        shadow: Shadow::default(),
        snap: false,
    }
}

fn main_view(m: &app::MainModel) -> Column<'_, Message> {
    let mut rail = column![]
        .spacing(theme::GAP)
        .padding(theme::GAP)
        .width(Length::Fixed(72.0));
    for g in &m.guilds {
        rail = rail.push(text(g.name.clone()).size(13));
    }

    let mut channels = column![]
        .spacing(2)
        .padding(theme::GAP)
        .width(Length::Fixed(200.0));
    for g in &m.guilds {
        channels = channels.push(text(g.name.clone()).size(13));
        for c in &g.channels {
            if c.kind == "text" {
                let badge = m.unread.get(&c.id).copied().unwrap_or(0);
                let label = if badge > 0 {
                    format!("# {}  ({badge})", c.name)
                } else {
                    format!("# {}", c.name)
                };
                channels = channels.push(
                    button(text(label))
                        .on_press(Message::Net(Msg::ChannelSelected(c.id)))
                        .padding(theme::GAP / 2.0),
                );
            } else {
                channels = channels.push(text(format!("🔊 {}", c.name)).size(13));
            }
        }
    }

    let header_name = m
        .active_channel
        .and_then(|id| {
            m.guilds
                .iter()
                .flat_map(|g| g.channels.iter())
                .find(|c| c.id == id)
        })
        .map(|c| format!("# {}", c.name))
        .unwrap_or_else(|| "The Void".to_string());

    let messages = match m.active_channel.and_then(|id| m.messages.get(&id)) {
        Some(list) => Column::with_children(list.iter().map(|msg| message_row(msg).into()))
            .spacing(theme::GAP)
            .padding(theme::GAP),
        None => column![text("Select a channel")].padding(theme::GAP),
    };

    let composer = row![
        text_input("Message", &m.composer)
            .on_input(|v| Message::Net(Msg::ComposerChanged(v)))
            .on_submit(Message::SubmitComposer)
            .padding(theme::GAP),
        button("Send")
            .on_press(Message::Net(Msg::ComposerSubmitted(m.composer.clone())))
            .padding(theme::GAP),
    ]
    .padding(theme::GAP);

    column![row![
        container(rail).style(panel_style(theme::RAIL)),
        container(channels).style(panel_style(theme::RAIL)),
        column![
            text(header_name).size(16),
            scrollable(messages)
                .id(Id::from(MESSAGES_ID))
                .height(Length::Fill),
            composer,
        ]
        .height(Length::Fill),
    ]
    .height(Length::Fill),]
}

/// Flat panel backdrop: `Container` has no `.color()` in iced 0.14 — the
/// background goes through its style closure instead.
fn panel_style(color: iced::Color) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme: &iced::Theme| container::Style {
        background: Some(Background::Color(color)),
        ..Default::default()
    }
}

fn message_row(msg: &ChatMessage) -> Column<'_, Message> {
    column![
        text(msg.author.username.clone()).size(13),
        text(msg.content.clone()),
    ]
    .spacing(2)
}
