# Cometail

A [Tailscale](https://tailscale.com) applet for the [COSMIC](https://system76.com/cosmic) desktop.

A comet is a thing defined by its tail. So is this.

Native libcosmic: no GTK runtime, no tray shim. The daemon already does the
work, this is only a frontend for it.

> **Beta.** See [Status](#status) for what is and is not implemented.

## Screenshots

<img src="docs/panel.png" alt="Cometail in the COSMIC panel, a comet with a green status dot" width="430">

<img src="docs/popup.png" alt="The Cometail popup: tailnet header with a connect toggle, exit node picker, Tailscale DNS switch and the device list" width="360">

The panel icon carries a coloured dot: green connected, amber when the daemon
needs attention, muted when disconnected. The comet itself changes shape too, so
the state is readable without relying on colour. Tailnet name and Tailscale
addresses are blurred in the popup shot.

## Status

| | |
|---|---|
| ✅ **v0.1, read-only** | Panel icon reflects connection state, popup lists tailnet peers with name, IP, OS and online status. |
| ✅ **v0.2, control** | Toggle connect/disconnect, copy a peer's IP or MagicDNS name, explicit operator-permission diagnostics. |
| ✅ **v0.3, polish** | Exit node selection, a `--accept-dns` toggle, and LocalAPI event bus instead of polling. |

To see the exit node picker with something in it, a device on your tailnet has
to advertise itself and be approved in the admin console:

```sh
tailscale set --advertise-exit-node    # on the device that will be the exit node
```

Until then the popup says so rather than showing an empty dropdown.

### Non-goals

- No login flow. Cometail hands the URL to your browser and lets the daemon do the rest.
- No ACL or admin console features.
- No support for anything other than COSMIC.

## Requirements

- COSMIC 1.5 or newer
- `tailscale` on your `PATH`
- Rust 1.93 or newer, and `just`

### The operator permission

Cometail runs as you, not as root, so `tailscaled` has to accept commands from
your user account. Reading status usually works without this, but connecting
and disconnecting does not. Run once:

```sh
sudo tailscale set --operator=$USER
```

Without it, the popup says so explicitly and shows you that command rather than
failing silently. Note that the socket being world-writable is not sufficient
on its own: `tailscaled` checks the caller's credentials separately for writes,
so `status` can succeed while `up` and `down` are denied.

## Build and install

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
    fontconfig-devel freetype-devel mesa-libgbm-devel clippy just
```

## Development

```sh
just test    # unit tests, including the status JSON fixtures
just check   # clippy, including pedantic lints
just run     # run standalone, outside the panel
```

`libcosmic` is pinned to the revision COSMIC 1.5.0 was built against. Bump the
`rev` in `Cargo.toml` when targeting a newer COSMIC epoch.

## How it talks to the daemon

Reads come from the event bus, writes go through the CLI.

Cometail subscribes to `/localapi/v0/watch-ipn-bus` on
`/run/tailscale/tailscaled.sock` and uses it as a change signal, so the panel
reacts the moment something happens rather than up to 5 s later. Reading is
permitted unconditionally over that socket, so this works whether or not the
operator is set. If the socket is unreachable the applet falls back to polling
every 5 s and says so in the log.

Peers still come from `tailscale status --json`. The bus can deliver them, but
only as a `NetMap` of `tailcfg.Node`, the daemon's internal representation, from
which `Online` and `ExitNodeOption` would have to be re-derived the way
`ipnlocal` does internally. Upstream describes the LocalAPI as "not necessarily
stable and subject to changes between releases", and that derivation is the part
most likely to drift, so the netmap is deliberately not requested and the
curated `PeerStatus` shape is used instead.

Writes go through the CLI for the same reason: `tailscale up`, `down` and `set`
are the documented interface, and `set` only touches the preferences named on
the command line.

## License

GPL-3.0-only
