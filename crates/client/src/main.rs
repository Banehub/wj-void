mod app;
mod art;
mod grouping;
mod keystore;
mod net;
mod stamps;
#[allow(dead_code)]
mod theme;
mod ui_state;
mod update;

use std::sync::{Mutex, OnceLock};

use futures_util::StreamExt;
use iced::widget::operation;
use iced::widget::{
    button, column, container, mouse_area, row, scrollable, stack, text, text_input, Column, Id,
};
use iced::{
    event::listen, keyboard, window, Background, Border, Length, Shadow, Size, Subscription, Task,
};
use shared::ServerMessage;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio_stream::wrappers::UnboundedReceiverStream;

use app::{App, Effect, Msg, Screen};
use ui_state::{DrawerState, TourProgress};

/// The net bridge's inbound channel, installed once before the window opens
/// and taken exactly once by the subscription builder below.
static NET_RX: Mutex<Option<UnboundedReceiver<Msg>>> = Mutex::new(None);
/// Outbound effects: update() pushes here, net::run() consumes.
static EFFECT_TX: OnceLock<UnboundedSender<Effect>> = OnceLock::new();

const MESSAGES_ID: &str = "void-messages";

struct Void {
    app: App,
    focused: bool,
    /// Id of the message-group head currently hovered; drives timestamp
    /// visibility (hover reveals the group's UTC clock). `None` = nothing.
    hovered: Option<i64>,
    /// Left-edge guild drawer visibility (edge hover / Ctrl+B / Esc).
    drawer: DrawerState,
    /// First-launch tour progress; loaded once at startup, persisted on finish.
    tour: TourProgress,
}

impl Default for Void {
    fn default() -> Self {
        // Assume focused until told otherwise: iced may not emit an initial
        // Focused event, and a wrong `false` would spam notifications.
        // The tour file is read once here — never in `view()`, which must stay
        // free of I/O. A missing config dir degrades to "tour not done".
        let tour = keystore::config_dir()
            .map(|dir| TourProgress::load(&dir.join("ui-tour.json")))
            .unwrap_or_default();
        Void {
            app: App::default(),
            focused: true,
            hovered: None,
            drawer: DrawerState::default(),
            tour,
        }
    }
}

/// Number of first-launch tour cards.
const TOUR_STEPS: u8 = 3;
/// Tour card copy, in display order (design doc pins these strings).
const TOUR_COPY: [&str; 3] = [
    "Touch the left edge — or press Ctrl+B — to surface your servers.",
    "Channels float up top; badges count what you've missed.",
    "Type below. Enter sends.",
];

impl Void {
    /// True while the first-launch tour should be showing: main screen, not
    /// finished, and fewer cards seen than exist.
    fn tour_visible(&self) -> bool {
        matches!(self.app.screen, Screen::Main(_)) && !self.tour.done && self.tour.step < TOUR_STEPS
    }
}

/// Advance the tour one card; on the last card, finish and persist so a
/// returning user never sees it again. Best-effort save: a missing config
/// dir just means the tour shows again next launch.
fn advance_tour(tour: &mut TourProgress) {
    if tour.step + 1 >= TOUR_STEPS {
        tour.finish();
        if let Some(dir) = keystore::config_dir() {
            tour.save(&dir.join("ui-tour.json"));
        }
    } else {
        tour.next();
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
    /// Mouse entered/left the left-edge hot zone (true = enter).
    DrawerPeek(bool),
    /// Click inside the drawer strip: pins it open.
    DrawerClick,
    /// Ctrl+B pressed: toggles the drawer between pinned and hidden.
    Hotkey,
    /// Esc pressed: hides the drawer unconditionally.
    Escape,
    /// Tour overlay advanced by click; the final step finishes + saves.
    TourAdvance,
    /// Enter key pressed anywhere: advances the tour while it is showing,
    /// otherwise ignored (a focused text input submits itself independently).
    EnterPressed,
    /// Mouse entered/left a message group's header row.
    RowHovered(Option<i64>),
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
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                match key {
                    // Ctrl+B pins/unpins the drawer; the modifier check keeps
                    // plain "b" typing in the composer unaffected.
                    keyboard::Key::Character(c)
                        if modifiers.control() && c.eq_ignore_ascii_case("b") =>
                    {
                        Some(Message::Hotkey)
                    }
                    keyboard::Key::Named(keyboard::key::Named::Escape) => Some(Message::Escape),
                    // Enter is emitted unconditionally because iced's
                    // `filter_map` demands a non-capturing ('static) closure;
                    // `update()` decides whether it advances the tour or is
                    // ignored (a focused text input submits itself anyway).
                    keyboard::Key::Named(keyboard::key::Named::Enter) => {
                        Some(Message::EnterPressed)
                    }
                    _ => None,
                }
            }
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
        Message::RowHovered(id) => {
            state.hovered = id;
            Task::none()
        }
        Message::DrawerPeek(entering) => {
            state.drawer = if entering {
                state.drawer.edge_enter()
            } else {
                state.drawer.edge_leave()
            };
            Task::none()
        }
        Message::DrawerClick => {
            state.drawer = state.drawer.click();
            Task::none()
        }
        Message::Hotkey => {
            state.drawer = state.drawer.hotkey();
            Task::none()
        }
        Message::Escape => {
            state.drawer = state.drawer.escape();
            Task::none()
        }
        Message::TourAdvance => {
            advance_tour(&mut state.tour);
            Task::none()
        }
        Message::EnterPressed => {
            // Only the tour consumes Enter globally; everything else belongs
            // to whichever text input has focus.
            if state.tour_visible() {
                advance_tour(&mut state.tour);
            }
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
    let body: iced::Element<Message> = match &state.app.screen {
        Screen::Login(m) => login_view(m).into(),
        Screen::Main(m) => {
            // The tour only shows on the main screen and never once finished.
            let tour_step = if state.tour_visible() {
                Some(state.tour.step)
            } else {
                None
            };
            main_view(m, state.app.ws_live, state.hovered, state.drawer, tour_step).into()
        }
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

fn login_view(m: &app::LoginModel) -> iced::widget::Stack<'_, Message> {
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
        art::login_hero().width(220.0).height(220.0),
        wordmark,
        text("Sign in to continue").color(theme::MUTED).size(14),
        username,
        password,
        actions,
    ]
    .spacing(theme::GAP * 2.0)
    .width(Length::Fixed(380.0));

    // Three stack layers: starfield backdrop, centered form, then the
    // low-opacity tentacle curl anchored in the bottom-left corner.
    // `horizontal_space`/`vertical_space` don't exist in iced 0.14, so the
    // containers do the centering/corner anchoring instead.
    let backdrop = art::starfield().width(Length::Fill).height(Length::Fill);
    let corner = container(
        column![
            iced::widget::space::vertical().height(Length::Fill),
            art::tentacle_curl()
                .width(150.0)
                .height(150.0)
                .opacity(0.35f32),
        ]
        .padding(iced::Padding {
            top: 0.0,
            right: 0.0,
            bottom: theme::GAP * 2.0,
            left: theme::GAP * 2.0,
        }),
    )
    .width(Length::Fill)
    .height(Length::Fill);
    stack(vec![
        backdrop.into(),
        container(form)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into(),
        corner.into(),
    ])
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

/// Orb diameter for message-group heads; continuation lines indent by this
/// plus GAP so every body line aligns under the first one's content.
const ORB_SIZE: f32 = 28.0;

/// Width of the invisible left-edge hot zone while the drawer is hidden —
/// the design doc's 64 px hover strip.
const EDGE_ZONE: f32 = 64.0;
/// Width of the surfaced guild-drawer panel.
const DRAWER_W: f32 = 220.0;

fn main_view<'a>(
    m: &'a app::MainModel,
    ws_live: bool,
    hovered: Option<i64>,
    drawer: DrawerState,
    tour_step: Option<u8>,
) -> iced::widget::Stack<'a, Message> {
    // ── Floating chip row: guild orbs, channel pills, status orb ──
    let active_guild = m.active_guild.or_else(|| {
        m.active_channel.and_then(|id| {
            m.guilds
                .iter()
                .find(|g| g.channels.iter().any(|c| c.id == id))
                .map(|g| g.id)
        })
    });

    let mut chips = row![].spacing(theme::GAP).align_y(iced::Alignment::Center);
    for g in &m.guilds {
        chips = chips.push(
            button(orb_circle(
                &initials(&g.name),
                theme::orb_color(g.id),
                36.0,
                active_guild == Some(g.id),
            ))
            .on_press(Message::Net(Msg::GuildSelected(g.id)))
            .style(neutral_button_style),
        );
    }
    if let Some(gid) = active_guild {
        if let Some(g) = m.guilds.iter().find(|g| g.id == gid) {
            for c in &g.channels {
                if c.kind != "text" {
                    continue;
                }
                let badge = m.unread.get(&c.id).copied().unwrap_or(0);
                chips = chips.push(channel_pill(c, badge, m.active_channel == Some(c.id)));
            }
        }
    }
    chips = chips.push(status_orb(ws_live));

    // ── Centered message column: grouped runs, hover-revealed timestamps ──
    let messages: iced::Element<Message> = match m.active_channel {
        None => column![text("Select a channel").color(theme::DIM).size(14)].into(),
        Some(id) => match m.messages.get(&id) {
            Some(list) if !list.is_empty() => Column::with_children(
                grouping::MessageGroups::new(list).map(|g| message_group(g, hovered).into()),
            )
            .spacing(theme::GAP * 1.5)
            .padding(theme::GAP)
            .into(),
            // Empty channel: the eye watches from center, above the dim line.
            _ => container(
                column![
                    art::eye_open().width(200.0).height(113.0),
                    text("nothing here yet — the void waits")
                        .color(theme::DIM)
                        .size(14),
                ]
                .spacing(theme::GAP * 2.0)
                .align_x(iced::Alignment::Center),
            )
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into(),
        },
    };

    // ── Composer pill, bottom-center ──
    let composer = container(
        row![
            text_input("Message", &m.composer)
                .on_input(|v| Message::Net(Msg::ComposerChanged(v)))
                .on_submit(Message::SubmitComposer)
                .style(pill_input_style)
                .padding(theme::GAP),
            button(text("Send").color(theme::MUTED).size(15))
                .on_press(Message::Net(Msg::ComposerSubmitted(m.composer.clone())))
                .style(ghost_pill_style)
                .padding(theme::GAP),
        ]
        .spacing(theme::GAP / 2.0),
    )
    .width(Length::Fixed(680.0))
    .center_x(Length::Fill)
    .padding(theme::GAP);

    let base = column![
        // Floating glass island: translucent RAIL slab with a faint violet
        // hairline so the chip row reads as one object over the nebula.
        container(chips)
            .center_x(Length::Fill)
            .padding(theme::GAP * 1.5)
            .style(|_theme: &iced::Theme| container::Style {
                background: Some(Background::Color(iced::Color::from_rgba(
                    theme::RAIL.r,
                    theme::RAIL.g,
                    theme::RAIL.b,
                    0.72,
                ))),
                border: Border {
                    radius: 999.0.into(),
                    width: 1.0,
                    color: iced::Color::from_rgba(
                        theme::ACCENT_BRIGHT.r,
                        theme::ACCENT_BRIGHT.g,
                        theme::ACCENT_BRIGHT.b,
                        0.28,
                    ),
                },
                ..Default::default()
            }),
        container(
            scrollable(messages)
                .id(Id::from(MESSAGES_ID))
                .height(Length::Fill)
        )
        .width(Length::Fixed(680.0))
        .center_x(Length::Fill)
        .height(Length::Fill),
        composer,
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    // The drawer strip rides in normal flow at the left edge; the corner
    // curl and the tour (when showing) ride as stacked layers above it.
    let body = row![drawer_strip(drawer, m), base].height(Length::Fill);
    let corner = container(
        row![
            iced::widget::space::horizontal().width(Length::Fill),
            art::tentacle_curl()
                .width(170.0)
                .height(170.0)
                .opacity(0.30f32),
        ]
        .align_y(iced::Alignment::End)
        .padding(iced::Padding {
            top: 0.0,
            right: theme::GAP * 2.0,
            bottom: theme::GAP * 2.0,
            left: 0.0,
        }),
    )
    .width(Length::Fill)
    .height(Length::Fill);
    // Layer order: nebula veils behind everything (the body widgets are
    // transparent, so the abyss reads through), then flow, corner curl.
    let nebula = art::nebula().width(Length::Fill).height(Length::Fill);
    let mut layers: Vec<iced::Element<'a, Message>> =
        vec![nebula.into(), body.into(), corner.into()];
    if let Some(step) = tour_step {
        layers.push(tour_overlay(step).into());
    }
    stack(layers).width(Length::Fill).height(Length::Fill)
}

/// The left-edge strip. Hidden: an invisible [`EDGE_ZONE`]-wide hover hot
/// zone carrying the 3 px ACCENT hairline affordance at the window edge.
/// Surfaced (peeking or pinned): the guild drawer panel — RAIL background,
/// rounded corners (the left pair sits off-window, so only the right reads),
/// guild orbs with names. Any press inside pins it open.
///
/// The surfaced panel carries the tentacle-curl sprite at its bottom (see
/// [`drawer_panel`]).
fn drawer_strip<'a>(
    drawer: DrawerState,
    m: &'a app::MainModel,
) -> iced::widget::MouseArea<'a, Message> {
    let open = drawer != DrawerState::Hidden;
    let zone = if open { DRAWER_W } else { EDGE_ZONE };
    // MouseArea has no size setters of its own — the wrapped container does.
    let content = if open {
        container(drawer_panel(m))
            .width(Length::Fixed(DRAWER_W))
            .height(Length::Fill)
            .style(move |_theme: &iced::Theme| container::Style {
                background: Some(Background::Color(theme::RAIL)),
                border: Border {
                    radius: 12.0.into(),
                    width: 0.0,
                    color: iced::Color::TRANSPARENT,
                },
                ..Default::default()
            })
    } else {
        // Row packs children from the left edge deterministically, so the
        // hairline hugs x=0 while the rest of the zone stays an invisible
        // hover target. Wrapped in a container so both branches share one
        // type for `mouse_area`.
        container(row![container(column![])
            .width(Length::Fixed(3.0))
            .height(Length::Fill)
            .style(panel_style(theme::ACCENT))])
        .width(Length::Fixed(zone))
        .height(Length::Fill)
    };
    mouse_area(content)
        .on_enter(Message::DrawerPeek(true))
        .on_exit(Message::DrawerPeek(false))
        .on_press(Message::DrawerClick)
}

/// The surfaced drawer's contents: one orb+name row per guild. Selecting a
/// guild does not change drawer state — Esc/Ctrl+B/close-on-leave own that.
fn drawer_panel<'a>(m: &'a app::MainModel) -> Column<'a, Message> {
    let mut col = column![]
        .spacing(theme::GAP / 2.0)
        .padding(theme::GAP)
        .width(Length::Fill)
        .height(Length::Fill);
    for g in &m.guilds {
        col = col.push(
            button(
                row![
                    orb_circle(
                        &initials(&g.name),
                        theme::orb_color(g.id),
                        32.0,
                        m.active_guild == Some(g.id),
                    ),
                    text(g.name.clone())
                        .font_maybe(theme::display_font())
                        .color(theme::TEXT)
                        .size(14),
                ]
                .spacing(theme::GAP)
                .align_y(iced::Alignment::Center),
            )
            .on_press(Message::Net(Msg::GuildSelected(g.id)))
            .style(neutral_button_style)
            .padding(theme::GAP / 2.0),
        );
    }
    // The curl curls up from the panel's bottom edge, tip toward the orbs.
    col = col.push(iced::widget::space::vertical().height(Length::Fill));
    col = col.push(
        art::tentacle_curl()
            .width(DRAWER_W - theme::GAP * 2.0)
            .height(DRAWER_W - theme::GAP * 2.0)
            .opacity(0.5f32),
    );
    col
}

/// One first-launch tour card: dimmed full-screen backdrop, centered copy,
/// click anywhere to advance. Rendered as the top stack layer while showing.
fn tour_overlay(step: u8) -> iced::widget::MouseArea<'static, Message> {
    let copy = TOUR_COPY[usize::from(step).min(TOUR_COPY.len() - 1)];
    let card = container(
        column![
            text(format!("{} of {}", step + 1, TOUR_COPY.len()))
                .color(theme::DIM)
                .size(12),
            text(copy).color(theme::TEXT).size(16),
            text("click or press Enter").color(theme::DIM).size(12),
        ]
        .spacing(theme::GAP)
        .padding(theme::GAP * 2.0)
        .width(Length::Fixed(420.0)),
    )
    .style(move |_theme: &iced::Theme| container::Style {
        background: Some(Background::Color(theme::SURFACE)),
        border: Border {
            radius: 12.0.into(),
            width: 1.0,
            color: theme::ACCENT,
        },
        ..Default::default()
    });
    // Same centering pattern as the login screen: a Fill-sized outer
    // container whose inner container centers the card both ways. Column has
    // no `align_y` in iced 0.14, so vertical centering rides on the
    // container's `center_y`.
    mouse_area(
        container(
            column![container(card)
                .center_x(Length::Fill)
                .center_y(Length::Fill)]
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_theme: &iced::Theme| container::Style {
            background: Some(Background::Color(iced::Color::from_rgba(
                theme::BACKGROUND.r,
                theme::BACKGROUND.g,
                theme::BACKGROUND.b,
                0.75,
            ))),
            ..Default::default()
        }),
    )
    .on_press(Message::TourAdvance)
}

/// Flat panel backdrop: `Container` has no `.color()` in iced 0.14 — the
/// background goes through its style closure instead.
fn panel_style(color: iced::Color) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme: &iced::Theme| container::Style {
        background: Some(Background::Color(color)),
        ..Default::default()
    }
}

/// Like [`panel_style`] but with a fully rounded border — the orb/pill shape.
fn rounded_style(color: iced::Color) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme: &iced::Theme| container::Style {
        background: Some(Background::Color(color)),
        border: Border {
            radius: 999.0.into(),
            width: 0.0,
            color: iced::Color::TRANSPARENT,
        },
        ..Default::default()
    }
}

/// Two uppercase characters from a name for the orb glyph (GuildInfo and
/// UserPublic carry no icon field, so orbs show initials per the design doc).
fn initials(name: &str) -> String {
    let mut out: String = name
        .chars()
        .filter(|c| !c.is_whitespace())
        .take(2)
        .collect();
    if out.is_empty() {
        out.push('?');
    }
    out.to_uppercase()
}

/// A round code-drawn orb: two stacked alpha layers per the design doc's glow
/// recipe — darker rim outside, lighter face inside reads as a soft gradient
/// at orb scale. `ring` marks the active guild with an ACCENT_BRIGHT border.
/// The `'a` output lifetime is unconstrained on purpose: all content is
/// owned, so any lifetime satisfies it, and the call site pins `'a` to
/// whatever the surrounding view tree uses (`Container` is invariant, so a
/// hardcoded `'static` would clash with borrowed siblings).
fn orb_circle<'a>(
    label: &str,
    color: iced::Color,
    size: f32,
    ring: bool,
) -> iced::widget::Container<'a, Message> {
    let inner = size * 0.66;
    let pad = (size - inner) / 2.0;
    let rim = iced::Color::from_rgb(color.r * 0.7, color.g * 0.7, color.b * 0.7);
    container(
        container(
            column![text(label.to_string()).color(theme::TEXT).size(size * 0.32)]
                .width(Length::Fill)
                .align_x(iced::Alignment::Center)
                .padding(iced::Padding {
                    top: size * 0.15,
                    ..Default::default()
                }),
        )
        .width(Length::Fixed(inner))
        .height(Length::Fixed(inner))
        .style(rounded_style(color)),
    )
    .width(Length::Fixed(size))
    .height(Length::Fixed(size))
    .style(move |_theme: &iced::Theme| container::Style {
        background: Some(Background::Color(rim)),
        border: Border {
            radius: 999.0.into(),
            width: if ring { 2.0 } else { 0.0 },
            color: if ring {
                theme::ACCENT_BRIGHT
            } else {
                iced::Color::TRANSPARENT
            },
        },
        ..Default::default()
    })
    .padding(pad)
}

/// Buttons wrapping orbs stay visually neutral — no fill, no border, no
/// shadow; the orb itself carries all the styling.
fn neutral_button_style(_theme: &iced::Theme, _status: button::Status) -> button::Style {
    button::Style {
        background: None,
        text_color: theme::TEXT,
        border: Border {
            radius: 999.0.into(),
            width: 0.0,
            color: iced::Color::TRANSPARENT,
        },
        shadow: Shadow::default(),
        snap: false,
    }
}

/// A channel pill in the floating chip row: `# name`, unread badge appended
/// when > 0. The active pill gets a SURFACE fill and an ACCENT ring.
fn channel_pill(
    c: &shared::ChannelInfo,
    badge: u32,
    active: bool,
) -> iced::widget::Button<'_, Message> {
    let label = if badge > 0 {
        format!("# {} · {}", c.name, badge)
    } else {
        format!("# {}", c.name)
    };
    button(
        text(label)
            .color(if active { theme::TEXT } else { theme::MUTED })
            .size(14),
    )
    .on_press(Message::Net(Msg::ChannelSelected(c.id)))
    .style(
        move |_theme: &iced::Theme, status: button::Status| button::Style {
            background: Some(Background::Color(match status {
                button::Status::Hovered | button::Status::Pressed => {
                    iced::Color::from_rgba(theme::ACCENT.r, theme::ACCENT.g, theme::ACCENT.b, 0.15)
                }
                _ => {
                    if active {
                        theme::SURFACE
                    } else {
                        iced::Color::TRANSPARENT
                    }
                }
            })),
            text_color: theme::TEXT,
            border: Border {
                radius: 999.0.into(),
                width: if active { 1.0 } else { 0.0 },
                color: if active {
                    theme::ACCENT
                } else {
                    iced::Color::TRANSPARENT
                },
            },
            shadow: Shadow::default(),
            snap: false,
        },
    )
    .padding(theme::GAP / 2.0)
}

/// The connection status orb: green when live, amber while reconnecting. Two
/// stacked alpha layers (soft halo outside, solid core inside) per the design
/// doc's glow recipe — static, no pulse (motion flourishes are deferred).
fn status_orb<'a>(live: bool) -> iced::widget::Container<'a, Message> {
    let color = if live { theme::POSITIVE } else { theme::AMBER };
    container(
        container(text(" ").size(1))
            .width(Length::Fixed(8.0))
            .height(Length::Fixed(8.0))
            .style(rounded_style(color)),
    )
    .width(Length::Fixed(14.0))
    .height(Length::Fixed(14.0))
    .style(rounded_style(iced::Color::from_rgba(
        color.r, color.g, color.b, 0.3,
    )))
    .padding(3.0)
}

/// One author run: orb + name header (hover reveals the UTC clock in a
/// fixed-width slot so revealing never shifts layout) with every message body
/// indented beneath, aligned past the orb.
/// Takes the group **by value**: every widget below clones what it needs, so
/// nothing borrowed from the (frame-temporary) group escapes into the view
/// tree — that is what lets the lazy [`grouping::MessageGroups`] iterator feed
/// `Column::with_children` directly.
fn message_group<'a>(g: grouping::MessageGroup<'_>, hovered: Option<i64>) -> Column<'a, Message> {
    let head_id = g.items.first().map(|m| m.id).unwrap_or(0);
    let ts_text = match g.head_ts {
        Some(ts) if hovered == Some(head_id) => stamps::format_clock(ts),
        _ => String::new(),
    };

    let head = row![
        orb_circle(
            &initials(&g.author_name),
            theme::orb_color(g.author_id),
            ORB_SIZE,
            false
        ),
        column![text(g.author_name.clone())
            .font_maybe(theme::display_font())
            .color(theme::TEXT)
            .size(14)]
        .spacing(2),
        container(text(ts_text).color(theme::MUTED).size(12)).width(Length::Fixed(44.0)),
    ]
    .spacing(theme::GAP)
    .align_y(iced::Alignment::Center);

    let head = mouse_area(head)
        .on_enter(Message::RowHovered(Some(head_id)))
        .on_exit(Message::RowHovered(None));

    let mut col = column![head].spacing(2);
    for m in &g.items {
        // iced 0.14's Text has no `.padding()`; the indent goes on a wrapping
        // container instead.
        col = col.push(
            container(text(m.content.clone()).color(theme::TEXT)).padding(iced::Padding {
                left: ORB_SIZE + theme::GAP,
                ..Default::default()
            }),
        );
    }
    col
}
