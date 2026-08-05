# Cometail

A [Tailscale](https://tailscale.com) applet for the [COSMIC](https://system76.com/cosmic) desktop.

A comet is a thing defined by its tail. So is this.

Native libcosmic: no GTK runtime, no tray shim. The daemon already does the
work, this is only a frontend for it.

> **Beta.** See [Status](#status) for what is and is not implemented.

## Status

| | |
|---|---|
| ✅ **v0.1, read-only** | Panel icon reflects connection state, popup lists tailnet peers with name, IP, OS and online status. Polls every 5 s. |
| ✅ **v0.2, control** | Toggle connect/disconnect, copy a peer's IP or MagicDNS name, explicit operator-permission diagnostics. |
| ✅ **v0.3, polish** | Exit node selection and a `--accept-dns` toggle. |
| ⬜ **next** | Replace the 5 s poll with the LocalAPI event bus, once the endpoint has been checked against the tailscale source. |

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

## Why shell out to the CLI?

`tailscale status --json` is a documented, stable shape and needs no auth
handling. Talking to `/var/run/tailscale/tailscaled.sock` directly is the better
long-term target — the socket is also the mechanism behind `--operator` — but it
is not the thing to fight on day one. That move is milestone 3.

## License

GPL-3.0-only
