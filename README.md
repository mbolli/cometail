# Cometail

[![License](https://img.shields.io/badge/license-GPL--3.0--only-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.93%2B-orange.svg)](https://www.rust-lang.org)
[![COSMIC](https://img.shields.io/badge/COSMIC-1.5-8839ef.svg)](https://system76.com/cosmic)
[![Status](https://img.shields.io/badge/status-beta-yellow.svg)](#alternatives)
[![COPR](https://img.shields.io/badge/COPR-mbolli%2Fcometail-51a2da.svg)](https://copr.fedorainfracloud.org/coprs/mbolli/cometail/)

A [Tailscale](https://tailscale.com) applet for the
[COSMIC](https://system76.com/cosmic) desktop.

A comet is a thing defined by its tail. So is this.

Native libcosmic: no GTK runtime, no tray shim. The daemon already does the
work, this is only a frontend for it.

<img src="docs/panel.png" alt="Cometail in the COSMIC panel, a comet with a green status dot" width="430">

<img src="docs/popup.png" alt="The Cometail popup: tailnet header with a connect toggle, exit node picker, Tailscale DNS switch and the device list" width="360">

## Features

- **Connection state at a glance.** The panel icon carries a coloured dot,
  green connected, amber when the daemon needs attention, muted when
  disconnected. The comet changes shape too, so state is readable without
  relying on colour.
- **Connect and disconnect** from the popup.
- **Your tailnet at a glance.** Devices listed with name, address, OS and
  online status, online first.
- **Copy addresses.** Click a device for its Tailscale address, or the `DNS`
  button for its MagicDNS name.
- **Exit node selection**, when a device on your tailnet advertises one.
- **Tailscale DNS** on and off, which matters if you run a second VPN alongside.
- **Event driven.** Changes made anywhere, including `tailscale down` in a
  terminal, show up immediately rather than on a timer.
- **Says what is wrong.** Missing permissions are named, with the command to
  fix them, rather than failing silently.

For the exit node picker to have anything in it, a device on your tailnet has to
advertise itself and be approved in the admin console:

```sh
tailscale set --advertise-exit-node    # on the device that will be the exit node
```

Until then the popup says so rather than showing an empty dropdown.

## Alternatives

[gui-scale-applet](https://github.com/cosmic-utils/gui-scale-applet) is a more
complete Tailscale applet for COSMIC, actively maintained under the
`cosmic-utils` organisation, with Taildrop support, a tabbed interface and a
Flatpak release. If you want the fullest option, use that one.

Cometail is smaller and differs in two deliberate ways. It runs without
`--operator` set, showing status read-only and naming the exact command when a
write is denied. And it keeps device data on the curated shape from
`tailscale status --json` rather than deriving it from the daemon's internal
netmap, which is the part most likely to break on a Tailscale upgrade.

Measured side by side, idle in the panel, the two are within about 4 MB of each
other and neither uses measurable CPU.

## Requirements

- COSMIC 1.5 or newer
- `tailscale` on your `PATH`
- Rust 1.93 or newer, and `just`, to build

### The operator permission

Cometail runs as you, not as root, so `tailscaled` has to accept commands from
your user account. Reading status works without this, but connecting and
disconnecting does not. Run once:

```sh
sudo tailscale set --operator=$USER
```

Without it the popup says so explicitly and shows you that command. Note that a
world-writable socket is not sufficient on its own: `tailscaled` checks the
caller's credentials separately for writes, so `status` can succeed while `up`
and `down` are denied.

## Install

### From COPR (Fedora)

```sh
sudo dnf copr enable mbolli/cometail
sudo dnf install cometail
```

Built for `fedora-44-x86_64`. For anything else, build from source.

### From source

```sh
just build
just prefix=$HOME/.local install   # or: sudo just install
```

Then add **Tailscale** to a panel or dock in *Settings → Desktop → Panel →
Configure panel applets*. You may need to log out once for the desktop entry to
be picked up.

To remove it again:

```sh
just prefix=$HOME/.local uninstall
```

### Build dependencies (Fedora)

```sh
sudo dnf install wayland-devel libxkbcommon-devel systemd-devel expat-devel \
    fontconfig-devel freetype-devel mesa-libgbm-devel clippy rustfmt just
```

## Development

```sh
just test      # unit tests
just check     # everything CI enforces: fmt, clippy pedantic, AppStream, desktop entry
just run       # run standalone, outside the panel
just dev       # build, install to ~/.local, restart it in the panel
```

Release notes live in [CHANGELOG.md](CHANGELOG.md).

`libcosmic` is pinned to the revision COSMIC 1.5.0 was built against, in
`Cargo.lock` rather than in `Cargo.toml`. Pinning a `rev` in the manifest looks
tidier but leaves transitive dependencies resolving a second copy of libcosmic
at HEAD, which compiles five crates twice and makes `cargo vendor` refuse. To
target a newer COSMIC epoch:

```sh
cargo update -p libcosmic --precise <commit>
```

### Packaging

```sh
sudo dnf install rpm-build rpmdevtools copr-cli cargo-vendor-filterer

just vendor    # tarball of all dependencies, for a network-free RPM build
just srpm      # source RPM, then: copr-cli build <project> <srpm>
```

The spec lives in [packaging/cometail.spec](packaging/cometail.spec).

Vendoring is filtered to Linux targets. Plain `cargo vendor` takes everything in
the lockfile whatever the platform, and two thirds of that is Windows bindings
and prebuilt `winapi` import libraries, which a Wayland applet never compiles.
Filtering takes the archive from 118 MB to 49 MB.

## How it talks to the daemon

Reads come from the event bus, writes go through the CLI.

Cometail subscribes to `/localapi/v0/watch-ipn-bus` on
`/run/tailscale/tailscaled.sock` and uses it as a change signal, so the panel
reacts the moment something happens. Reading is permitted unconditionally over
that socket, so this works whether or not the operator is set. If the socket is
unreachable the applet falls back to polling every 5 s and says so in the log.

Devices still come from `tailscale status --json`. The bus can deliver them, but
only as a `NetMap` of `tailcfg.Node`, the daemon's internal representation, from
which `Online` and `ExitNodeOption` would have to be re-derived the way
`ipnlocal` does internally. Upstream describes the LocalAPI as "not necessarily
stable and subject to changes between releases", and that derivation is the part
most likely to drift, so the netmap is deliberately not requested and the
curated `PeerStatus` shape is used instead.

Writes go through the CLI for the same reason: `tailscale up`, `down` and `set`
are the documented interface, and `set` only touches the preferences named on
the command line.

## Non-goals

- No login flow. Cometail hands the URL to your browser and lets the daemon do
  the rest.
- No ACL or admin console features.
- No support for anything other than COSMIC.

## License

GPL-3.0-only
