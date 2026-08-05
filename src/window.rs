// SPDX-License-Identifier: GPL-3.0-only

use crate::{
    fl, localapi,
    tailscale::{self, BackendState, Peer, Status},
};
use cosmic::{
    Element, Task,
    app::{self, Core},
    applet::{menu_button, padded_control},
    cosmic_theme::Spacing,
    iced::{
        Alignment, Background, Border, Length, Subscription,
        alignment::{Horizontal, Vertical},
        platform_specific::shell::wayland::commands::popup::{destroy_popup, get_popup},
        widget::{Stack, column, row},
        window::Id,
    },
    theme,
    widget::{container, divider, dropdown, icon, scrollable, text, toggler},
};
use std::{rc::Rc, time::Duration};

const ID: &str = "io.github.mbolli.Cometail";

const ICON_CONNECTED: &str = "io.github.mbolli.Cometail.Connected";
const ICON_DISCONNECTED: &str = "io.github.mbolli.Cometail.Disconnected";
const ICON_ATTENTION: &str = "io.github.mbolli.Cometail.Attention";

/// Fallback cadence, used only while the `LocalAPI` event bus is unreachable.
/// With the bus live we are told about changes instead of asking.
const POLL_INTERVAL: Duration = Duration::from_secs(5);

/// Keeps the popup from growing past the panel when a tailnet has many peers.
const PEER_LIST_MAX_HEIGHT: f32 = 320.0;

/// Status dot size as a fraction of the icon, so it scales with panel size.
const DOT_DIAMETER_RATIO: f32 = 0.4;

/// How far the disconnected dot is faded against the comet's own colour.
const IDLE_DOT_OPACITY: f32 = 0.45;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DotKind {
    Connected,
    Attention,
    Idle,
}

pub struct Window {
    core: Core,
    popup: Option<Id>,
    /// Last status we managed to read. Kept across failures so a transient
    /// error does not blank out the peer list.
    status: Option<Status>,
    /// Failure from the last poll. Cleared as soon as a poll succeeds.
    poll_error: Option<tailscale::Error>,
    /// Failure from the last `up`/`down`. Deliberately outlives the poll that
    /// follows it: that poll succeeds (reading status needs no privileges even
    /// when writing prefs does), so clearing on poll success would wipe the
    /// message within a frame of it appearing. Cleared when the user tries
    /// again or reopens the popup.
    action_error: Option<tailscale::Error>,
    /// Target state while `up`/`down` is in flight. Drives the toggle
    /// optimistically and stops it being fired twice.
    pending: Option<bool>,
    /// Transient "Copied …" confirmation, cleared on the next poll.
    flash: Option<String>,
    /// Whether the tailnet's DNS config is being applied. Read from a separate
    /// command, so it is fetched when the popup opens rather than every tick.
    accept_dns: Option<bool>,
    /// Target value while `set --accept-dns` is in flight.
    pending_dns: Option<bool>,
    /// Set while `set --exit-node` is in flight, to hold the dropdown steady.
    exit_node_busy: bool,
    /// Whether the event bus is delivering. While it is, the poll timer is not
    /// subscribed at all.
    bus_connected: bool,
}

#[derive(Clone, Debug)]
pub enum Message {
    TogglePopup,
    PopupClosed(Id),
    Poll,
    StatusFetched(Result<Box<Status>, tailscale::Error>),
    SetConnected(bool),
    ConnectionChanged(Result<(), tailscale::Error>),
    Copy(String),
    SignIn(String),
    AcceptDnsFetched(Result<bool, tailscale::Error>),
    SetAcceptDns(bool),
    SelectExitNode(usize),
    SettingChanged(Result<(), tailscale::Error>),
    Bus(localapi::Event),
}

impl cosmic::Application for Window {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = ID;

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _flags: Self::Flags) -> (Self, app::Task<Self::Message>) {
        let window = Self {
            core,
            popup: None,
            status: None,
            poll_error: None,
            action_error: None,
            pending: None,
            flash: None,
            accept_dns: None,
            pending_dns: None,
            exit_node_busy: false,
            bus_connected: false,
        };

        (window, fetch_status())
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        let bus = Subscription::run(localapi::events).map(Message::Bus);

        if self.bus_connected {
            return bus;
        }

        Subscription::batch([
            bus,
            cosmic::iced::time::every(POLL_INTERVAL).map(|_| Message::Poll),
        ])
    }

    fn update(&mut self, message: Self::Message) -> app::Task<Self::Message> {
        match message {
            Message::TogglePopup => {
                if let Some(id) = self.popup.take() {
                    return destroy_popup(id);
                }

                let new_id = Id::unique();
                self.popup = Some(new_id);
                self.flash = None;
                self.action_error = None;

                let popup_settings = self.core.applet.get_popup_settings(
                    self.core.main_window_id().unwrap(),
                    new_id,
                    None,
                    None,
                    None,
                );

                // Opening the popup is also the moment the user cares most about
                // the state being current, so refresh instead of waiting for the tick.
                return Task::batch([get_popup(popup_settings), fetch_status(), fetch_dns()]);
            }
            Message::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                }
            }
            Message::Poll => {
                self.flash = None;
                return fetch_status();
            }
            Message::StatusFetched(Ok(status)) => {
                self.status = Some(*status);
                self.poll_error = None;
            }
            Message::StatusFetched(Err(error)) => {
                tracing::warn!("tailscale status failed: {error}");
                self.poll_error = Some(error);
            }
            Message::SetConnected(connect) => {
                self.pending = Some(connect);
                self.action_error = None;

                return cosmic::task::future(async move {
                    let result = if connect {
                        tailscale::up().await
                    } else {
                        tailscale::down().await
                    };

                    Message::ConnectionChanged(result)
                });
            }
            Message::ConnectionChanged(result) => {
                self.pending = None;

                if let Err(error) = result {
                    tracing::warn!("tailscale command failed: {error}");
                    self.action_error = Some(error);
                }

                // Either way the daemon's idea of the world just changed.
                return fetch_status();
            }
            Message::Copy(value) => {
                self.flash = Some(fl!("copied", value = value.clone()));
                return cosmic::iced::clipboard::write(value);
            }
            Message::SignIn(url) => {
                let mut browser = std::process::Command::new("xdg-open");
                browser.arg(url);
                tokio::spawn(cosmic::process::spawn(browser));
            }
            Message::Bus(event) => return self.bus_event(event),
            Message::AcceptDnsFetched(Ok(enabled)) => {
                self.accept_dns = Some(enabled);
                self.pending_dns = None;
            }
            Message::AcceptDnsFetched(Err(error)) => {
                tracing::warn!("tailscale dns status failed: {error}");
                self.pending_dns = None;
            }
            Message::SetAcceptDns(accept) => {
                self.pending_dns = Some(accept);
                self.action_error = None;

                return cosmic::task::future(async move {
                    Message::SettingChanged(tailscale::set_accept_dns(accept).await)
                });
            }
            Message::SelectExitNode(index) => return self.select_exit_node(index),
            Message::SettingChanged(result) => {
                self.exit_node_busy = false;

                if let Err(error) = result {
                    tracing::warn!("tailscale set failed: {error}");
                    self.action_error = Some(error);
                    self.pending_dns = None;
                }

                return Task::batch([fetch_status(), fetch_dns()]);
            }
        }

        Task::none()
    }

    fn view(&self) -> Element<'_, Self::Message> {
        // Built by hand rather than with `applet::icon_button`, which styles
        // symbolic handles with a single flood colour taken from the theme.
        // That is what keeps the comet legible on both light and dark panels,
        // but it also discards any colour in the file, so the status dot has to
        // be a separate, non-symbolic layer stacked on top.
        let (width, height) = self.core.applet.suggested_size(true);

        let comet = icon::icon(icon::from_name(self.icon_name()).symbolic(true).size(width).into())
            .class(theme::Svg::Custom(Rc::new(|theme| {
                cosmic::iced::widget::svg::Style {
                    color: Some(theme.cosmic().background(theme.transparent).on.into()),
                }
            })))
            .width(Length::Fixed(f32::from(width)))
            .height(Length::Fixed(f32::from(height)));

        let content = match self.status_dot() {
            Some(dot) => Stack::new().push(comet).push(dot).into(),
            None => Element::from(comet),
        };

        self.core
            .applet
            .button_from_element(content, true)
            .on_press_down(Message::TogglePopup)
            .into()
    }

    fn view_window(&self, _id: Id) -> Element<'_, Self::Message> {
        let Spacing {
            space_xxxs,
            space_xxs,
            ..
        } = theme::active().cosmic().spacing;

        let mut content = column![];

        if let Some(status) = &self.status {
            content = content.push(self.header(status, space_xxxs));

            if let Some(element) = sign_in(status) {
                content = content.push(element);
            }
        } else if self.poll_error.is_none() {
            content = content.push(padded_control(text::body(fl!("loading"))));
        }

        // The action error wins: it is the one the user just caused.
        if let Some(error) = self.action_error.as_ref().or(self.poll_error.as_ref()) {
            content = content.push(error_banner(error, space_xxxs));
        }

        for warning in self.status.iter().flat_map(|status| &status.health) {
            content = content.push(padded_control(text::caption(warning.clone())));
        }

        if let Some(status) = &self.status {
            content = content.push(self.settings(status, space_xxxs));
            content = content.push(self.peer_list(status, space_xxxs));
        }

        self.core
            .applet
            .popup_container(container(content).padding([space_xxs, 0]))
            .into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }
}

impl Window {
    fn icon_name(&self) -> &'static str {
        // A denied command is a standing condition, not a transient blip, so
        // the panel icon reflects it too.
        let denied = |error: &Option<tailscale::Error>| {
            error.as_ref() == Some(&tailscale::Error::PermissionDenied)
        };

        if denied(&self.poll_error) || denied(&self.action_error) {
            return ICON_ATTENTION;
        }

        match self.status.as_ref().map(|status| &status.backend_state) {
            Some(BackendState::Running) => ICON_CONNECTED,
            Some(BackendState::NeedsLogin | BackendState::NeedsMachineAuth) => ICON_ATTENTION,
            _ => ICON_DISCONNECTED,
        }
    }

    /// Colour of the state dot, or `None` while we have nothing to report.
    ///
    /// Shape still varies with state as well, so the icon stays readable
    /// without relying on colour alone.
    fn status_dot(&self) -> Option<Element<'_, Message>> {
        let denied = |error: &Option<tailscale::Error>| {
            error.as_ref() == Some(&tailscale::Error::PermissionDenied)
        };

        let kind = if denied(&self.poll_error) || denied(&self.action_error) {
            DotKind::Attention
        } else {
            match self.status.as_ref().map(|status| &status.backend_state)? {
                BackendState::Running => DotKind::Connected,
                BackendState::NeedsLogin | BackendState::NeedsMachineAuth => DotKind::Attention,
                BackendState::Starting => return None,
                _ => DotKind::Idle,
            }
        };

        let (width, _) = self.core.applet.suggested_size(true);
        let diameter = (f32::from(width) * DOT_DIAMETER_RATIO).max(4.0);

        let dot = container(cosmic::widget::Space::new().width(diameter).height(diameter)).class(
            cosmic::theme::Container::custom(move |theme| {
                let cosmic = theme.cosmic();
                let colour = match kind {
                    DotKind::Connected => cosmic.success_color(),
                    DotKind::Attention => cosmic.warning_color(),
                    // Muted rather than the plain foreground colour, which is
                    // exactly the comet's own colour and would read as part of
                    // the glyph instead of as an "off" indicator.
                    DotKind::Idle => {
                        let mut colour = cosmic.background(theme.transparent).on;
                        colour.alpha *= IDLE_DOT_OPACITY;
                        colour
                    }
                };

                cosmic::iced::widget::container::Style {
                    background: Some(Background::Color(colour.into())),
                    border: Border {
                        radius: (diameter / 2.0).into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }
            }),
        );

        Some(
            container(dot)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Horizontal::Right)
                .align_y(Vertical::Bottom)
                .into(),
        )
    }

    /// Whether the connect toggle should read as on. While a command is in
    /// flight this is the target rather than the daemon's current answer, so
    /// the switch does not spring back before the next poll lands.
    fn is_connected(&self, status: &Status) -> bool {
        self.pending
            .unwrap_or(status.backend_state == BackendState::Running)
    }

    fn header<'a>(&'a self, status: &'a Status, spacing: u16) -> Element<'a, Message> {
        let heading = status
            .tailnet_name()
            .map_or_else(|| fl!("tailnet"), str::to_string);

        let labels = column![
            text::body(heading),
            text::caption(state_label(&status.backend_state)),
        ]
        .spacing(spacing)
        .width(Length::Fill);

        // No point offering a switch before the daemon has credentials; that
        // path is the sign-in button instead.
        let signed_out = matches!(
            status.backend_state,
            BackendState::NeedsLogin | BackendState::NoState
        );

        let mut switch = toggler(self.is_connected(status)).width(Length::Shrink);

        if !signed_out && self.pending.is_none() {
            switch = switch.on_toggle(Message::SetConnected);
        }

        let mut rows = column![padded_control(
            row![labels, switch].align_y(Alignment::Center)
        )];

        if let Some(ip) = status.self_ipv4() {
            let name = status
                .self_node
                .as_ref()
                .map_or_else(String::new, |node| node.display_name().to_string());

            rows = rows.push(
                menu_button(
                    row![
                        text::body(if name.is_empty() {
                            fl!("this-device")
                        } else {
                            name
                        })
                        .width(Length::Fill),
                        text::caption(ip.to_string()),
                    ]
                    .align_y(Alignment::Center),
                )
                .on_press(Message::Copy(ip.to_string())),
            );
        }

        rows.into()
    }

    fn bus_event(&mut self, event: localapi::Event) -> app::Task<Message> {
        match event {
            localapi::Event::Connected => {
                tracing::info!("localapi event bus connected, polling suspended");
                self.bus_connected = true;
                fetch_status()
            }
            localapi::Event::Unavailable => {
                if self.bus_connected {
                    tracing::info!("localapi event bus lost, falling back to polling");
                }
                self.bus_connected = false;
                Task::none()
            }
            localapi::Event::Notified(prefs) => {
                tracing::debug!("localapi notification, prefs = {}", prefs.is_some());

                // Prefs come straight off the bus, so no separate `dns status`
                // spawn is needed while it is live.
                if let Some(prefs) = prefs
                    && self.pending_dns.is_none()
                {
                    self.accept_dns = Some(prefs.accept_dns);
                }

                fetch_status()
            }
        }
    }

    /// Dropdown index 0 is the "none" entry, so the candidate list is offset
    /// by one and index 0 clears the exit node.
    fn select_exit_node(&mut self, index: usize) -> app::Task<Message> {
        let Some(status) = self.status.as_ref() else {
            return Task::none();
        };

        let node = index
            .checked_sub(1)
            .and_then(|index| status.exit_node_options().get(index).copied())
            .map(|peer| peer.display_name().to_string());

        self.exit_node_busy = true;
        self.action_error = None;

        cosmic::task::future(async move {
            Message::SettingChanged(tailscale::set_exit_node(node.as_deref()).await)
        })
    }

    /// Exit node picker and the DNS switch, both of which write preferences
    /// rather than connection state.
    fn settings<'a>(&'a self, status: &'a Status, spacing: u16) -> Element<'a, Message> {
        let candidates = status.exit_node_options();

        let exit_node: Element<'a, Message> = if candidates.is_empty() {
            // Shown rather than hidden so the capability is discoverable on a
            // tailnet where nobody has run `tailscale set --advertise-exit-node`.
            padded_control(
                column![
                    text::body(fl!("exit-node")),
                    text::caption(fl!("no-exit-nodes")),
                ]
                .spacing(spacing),
            )
            .into()
        } else {
            let mut labels = Vec::with_capacity(candidates.len() + 1);
            labels.push(fl!("exit-node-none"));
            labels.extend(
                candidates
                    .iter()
                    .map(|peer| peer.display_name().to_string()),
            );

            let selected = status.active_exit_node().and_then(|active| {
                candidates
                    .iter()
                    .position(|peer| peer.id == active.id)
                    .map(|index| index + 1)
            });

            let picker = dropdown(labels, Some(selected.unwrap_or(0)), Message::SelectExitNode);

            padded_control(
                column![text::body(fl!("exit-node")), picker].spacing(spacing),
            )
            .into()
        };

        let mut dns = toggler(self.pending_dns.or(self.accept_dns).unwrap_or(false))
            .label(fl!("accept-dns"))
            .text_size(14)
            .width(Length::Fill);

        // Withheld until the first read lands, so the switch never shows a
        // guess the daemon has not confirmed.
        if self.accept_dns.is_some() && self.pending_dns.is_none() && !self.exit_node_busy {
            dns = dns.on_toggle(Message::SetAcceptDns);
        }

        column![separator(), exit_node, padded_control(dns)].into()
    }

    fn peer_list<'a>(&'a self, status: &'a Status, spacing: u16) -> Element<'a, Message> {
        let peers = status.sorted_peers();

        if peers.is_empty() {
            return column![separator(), padded_control(text::caption(fl!("no-peers")))].into();
        }

        let caption = self
            .flash
            .clone()
            .unwrap_or_else(|| fl!("peers", count = peers.len().to_string()));

        let magic_dns = status
            .tailnet
            .as_ref()
            .is_some_and(|tailnet| tailnet.magic_dns_enabled);

        let mut list = column![];
        for peer in peers {
            list = list.push(peer_row(peer, spacing, magic_dns));
        }

        column![
            separator(),
            padded_control(text::caption(caption)),
            container(scrollable(list))
                .max_height(PEER_LIST_MAX_HEIGHT)
                .width(Length::Fill),
        ]
        .into()
    }
}

fn sign_in(status: &Status) -> Option<Element<'_, Message>> {
    if status.backend_state != BackendState::NeedsLogin || status.auth_url.is_empty() {
        return None;
    }

    Some(
        menu_button(text::body(fl!("sign-in")))
            .on_press(Message::SignIn(status.auth_url.clone()))
            .into(),
    )
}

fn separator<'a>() -> Element<'a, Message> {
    let Spacing {
        space_xxs, space_s, ..
    } = theme::active().cosmic().spacing;

    padded_control(divider::horizontal::default())
        .padding([space_xxs, space_s])
        .into()
}

fn error_banner<'a>(error: &tailscale::Error, spacing: u16) -> Element<'a, Message> {
    let detail = match error {
        tailscale::Error::NotInstalled => fl!("not-installed"),
        tailscale::Error::PermissionDenied => fl!("operator-required", user = current_user()),
        tailscale::Error::TimedOut => fl!("timed-out"),
        tailscale::Error::Command(message) => message.clone(),
    };

    let heading = if *error == tailscale::Error::PermissionDenied {
        fl!("no-permission")
    } else {
        fl!("unavailable")
    };

    padded_control(column![text::body(heading), text::caption(detail)].spacing(spacing)).into()
}

/// Used only to spell out the operator command, so a wrong guess costs a
/// slightly less copy-pasteable hint rather than anything functional.
fn current_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "$USER".to_string())
}

fn peer_row(peer: &Peer, spacing: u16, magic_dns: bool) -> Element<'_, Message> {
    let mut subtitle = String::new();

    if let Some(ip) = peer.ipv4() {
        subtitle.push_str(ip);
    }
    if !peer.os.is_empty() {
        if !subtitle.is_empty() {
            subtitle.push_str(" · ");
        }
        subtitle.push_str(&peer.os);
    }
    if peer.exit_node_option {
        if !subtitle.is_empty() {
            subtitle.push_str(" · ");
        }
        subtitle.push_str(&fl!("exit-node"));
    }

    let mut details = menu_button(
        row![
            column![
                text::body(peer.display_name().to_string()),
                text::caption(subtitle),
            ]
            .spacing(spacing)
            .width(Length::Fill),
            text::caption(if peer.online {
                fl!("online")
            } else {
                fl!("offline")
            }),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill);

    // The row copies the address shown in its own subtitle. The trailing button
    // is the only way to reach the MagicDNS name, so it carries a label rather
    // than an icon that would just read as a second, ambiguous copy button.
    if let Some(ip) = peer.ipv4() {
        details = details.on_press(Message::Copy(ip.to_string()));
    }

    if !magic_dns || peer.fqdn().is_empty() {
        return details.into();
    }

    row![
        details,
        menu_button(text::caption(fl!("copy-dns")))
            .width(Length::Shrink)
            .on_press(Message::Copy(peer.fqdn().to_string())),
    ]
    .align_y(Alignment::Center)
    .into()
}

fn state_label(state: &BackendState) -> String {
    match state {
        BackendState::Running => fl!("state-running"),
        BackendState::Starting => fl!("state-starting"),
        BackendState::Stopped => fl!("state-stopped"),
        BackendState::NeedsLogin => fl!("state-needs-login"),
        BackendState::NeedsMachineAuth => fl!("state-needs-machine-auth"),
        BackendState::NoState => fl!("state-unknown"),
        BackendState::Unknown(raw) => raw.clone(),
    }
}

fn fetch_dns() -> app::Task<Message> {
    cosmic::task::future(async { Message::AcceptDnsFetched(tailscale::accept_dns().await) })
}

fn fetch_status() -> app::Task<Message> {
    cosmic::task::future(async { Message::StatusFetched(tailscale::status().await.map(Box::new)) })
}
