// SPDX-License-Identifier: GPL-3.0-only

mod localapi;
mod localize;
mod tailscale;
mod window;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> cosmic::iced::Result {
    tracing_subscriber::fmt::init();
    let _ = tracing_log::LogTracer::init();

    tracing::info!("starting cometail {VERSION}");

    localize::localize();

    cosmic::applet::run::<window::Window>(())
}
