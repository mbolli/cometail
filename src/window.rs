// SPDX-License-Identifier: GPL-3.0-only

use crate::{
    fl,
    tailscale::{self, BackendState, Peer, Status},
};
use cosmic::{
    Element, Task,
    app::{self, Core},
    applet::padded_control,
    cosmic_theme::Spacing,
    iced::{
        Alignment, Length, Subscription,
        platform_specific::shell::wayland::commands::popup::{destroy_popup, get_popup},
        widget::{column, row},
        window::Id,
    },
    theme,
    widget::{container, divider, scrollable, text},
};
use std::time::Duration;

const ID: &str = "io.github.mbolli.Cometail";

const ICON_CONNECTED: &str = "io.github.mbolli.Cometail.Connected";
const ICON_DISCONNECTED: &str = "io.github.mbolli.Cometail.Disconnected";
const ICON_ATTENTION: &str = "io.github.mbolli.Cometail.Attention";

/// The daemon does the work; we only need to notice when it changes its mind.
const POLL_INTERVAL: Duration = Duration::from_secs(5);

/// Keeps the popup from growing past the panel when a tailnet has many peers.
const PEER_LIST_MAX_HEIGHT: f32 = 320.0;

pub struct Window {
    core: Core,
    popup: Option<Id>,
    state: State,
}

enum State {
    /// Before the first poll has come back.
    Loading,
    Ready(Box<Status>),
    Failed(tailscale::Error),
}

#[derive(Clone, Debug)]
pub enum Message {
    TogglePopup,
    PopupClosed(Id),
    Poll,
    StatusFetched(Result<Box<Status>, tailscale::Error>),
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
            state: State::Loading,
        };

        (window, fetch_status())
    }

    fn on_close_requested(&self, id: Id) -> Option<Message> {
        Some(Message::PopupClosed(id))
    }

    fn subscription(&self) -> Subscription<Self::Message> {
        cosmic::iced::time::every(POLL_INTERVAL).map(|_| Message::Poll)
    }

    fn update(&mut self, message: Self::Message) -> app::Task<Self::Message> {
        match message {
            Message::TogglePopup => {
                if let Some(id) = self.popup.take() {
                    return destroy_popup(id);
                }

                let new_id = Id::unique();
                self.popup = Some(new_id);

                let popup_settings = self.core.applet.get_popup_settings(
                    self.core.main_window_id().unwrap(),
                    new_id,
                    None,
                    None,
                    None,
                );

                // Opening the popup is also the moment the user cares most about
                // the state being current, so refresh instead of waiting for the tick.
                return Task::batch([get_popup(popup_settings), fetch_status()]);
            }
            Message::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                }
            }
            Message::Poll => return fetch_status(),
            Message::StatusFetched(Ok(status)) => self.state = State::Ready(status),
            Message::StatusFetched(Err(error)) => {
                tracing::warn!("tailscale status failed: {error}");
                self.state = State::Failed(error);
            }
        }

        Task::none()
    }

    fn view(&self) -> Element<'_, Self::Message> {
        self.core
            .applet
            .icon_button(self.icon_name())
            .on_press_down(Message::TogglePopup)
            .into()
    }


    fn view_window(&self, _id: Id) -> Element<'_, Self::Message> {
        let Spacing {
            space_xxxs,
            space_xxs,
            ..
        } = theme::active().cosmic().spacing;

        let content: Element<'_, Message> = match &self.state {
            State::Loading => padded_control(text::body(fl!("loading"))).into(),
            State::Failed(error) => padded_control(
                column![
                    text::body(fl!("unavailable")),
                    text::caption(match error {
                        tailscale::Error::NotInstalled => fl!("not-installed"),
                        tailscale::Error::Command(message) => message.clone(),
                    }),
                ]
                .spacing(space_xxxs),
            )
            .into(),
            State::Ready(status) => ready_view(status, space_xxxs),
        };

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
        match &self.state {
            State::Loading => ICON_DISCONNECTED,
            State::Failed(_) => ICON_ATTENTION,
            State::Ready(status) => match status.backend_state {
                BackendState::Running => ICON_CONNECTED,
                BackendState::NeedsLogin | BackendState::NeedsMachineAuth => ICON_ATTENTION,
                _ => ICON_DISCONNECTED,
            },
        }
    }
}

fn ready_view(status: &Status, spacing: u16) -> Element<'_, Message> {
    let heading = status
        .tailnet_name()
        .map_or_else(|| fl!("tailnet"), str::to_string);

    let mut content = column![padded_control(
        column![
            text::body(heading),
            text::caption(state_label(&status.backend_state)),
        ]
        .spacing(spacing)
    )];

    if let Some(ip) = status.self_ipv4() {
        let name = status
            .self_node
            .as_ref()
            .map_or_else(String::new, |node| node.display_name().to_string());

        content = content.push(padded_control(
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
        ));
    }

    if status.backend_state == BackendState::NeedsLogin {
        content = content.push(padded_control(text::caption(fl!("needs-login"))));
    }

    for warning in &status.health {
        content = content.push(padded_control(text::caption(warning.clone())));
    }

    let peers = status.sorted_peers();

    if peers.is_empty() {
        return content
            .push(separator())
            .push(padded_control(text::caption(fl!("no-peers"))))
            .into();
    }

    content = content
        .push(separator())
        .push(padded_control(text::caption(fl!(
            "peers",
            count = peers.len().to_string()
        ))));

    let mut list = column![].spacing(spacing);
    for peer in peers {
        list = list.push(peer_row(peer, spacing));
    }

    content
        .push(
            container(scrollable(list))
                .max_height(PEER_LIST_MAX_HEIGHT)
                .width(Length::Fill),
        )
        .into()
}

fn separator<'a>() -> Element<'a, Message> {
    let Spacing {
        space_xxs, space_s, ..
    } = theme::active().cosmic().spacing;

    padded_control(divider::horizontal::default())
        .padding([space_xxs, space_s])
        .into()
}

fn peer_row(peer: &Peer, spacing: u16) -> Element<'_, Message> {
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

    padded_control(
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

fn fetch_status() -> app::Task<Message> {
    cosmic::task::future(
        async { Message::StatusFetched(tailscale::status().await.map(Box::new)) },
    )
}
