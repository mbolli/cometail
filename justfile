name := 'cometail'
appid := 'io.github.mbolli.Cometail'
bin := 'cosmic-applet-tailscale'

rootdir := ''
prefix := '/usr'
base-dir := absolute_path(clean(rootdir / prefix))

bin-src := 'target' / 'release' / bin
bin-dst := base-dir / 'bin' / bin

desktop-src := 'data' / appid + '.desktop'
desktop-dst := base-dir / 'share' / 'applications' / appid + '.desktop'

icons-src := 'data' / 'icons'
icons-dst := base-dir / 'share' / 'icons' / 'hicolor' / 'scalable' / 'apps'

# Build the release binary
build *args:
    cargo build --release {{args}}

# Run the applet outside the panel (renders as a small standalone window)
run *args:
    cargo run {{args}}

check *args:
    cargo clippy --all-features {{args}} -- -W clippy::pedantic

test *args:
    cargo test {{args}}

# Install into `prefix` (override with `just prefix=~/.local install`)
install:
    install -Dm0755 {{bin-src}} {{bin-dst}}
    install -Dm0644 {{desktop-src}} {{desktop-dst}}
    for icon in {{icons-src}}/*.svg; do \
        install -Dm0644 "$icon" "{{icons-dst}}/$(basename "$icon")"; \
    done

uninstall:
    rm -f {{bin-dst}} {{desktop-dst}}
    rm -f {{icons-dst}}/{{appid}}*.svg

# Build and install to ~/.local for local testing
dev: build
    just prefix=$HOME/.local install

clean:
    cargo clean
