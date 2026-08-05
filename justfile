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

metainfo-src := 'data' / appid + '.metainfo.xml'
metainfo-dst := base-dir / 'share' / 'metainfo' / appid + '.metainfo.xml'

icons-src := 'data' / 'icons'
icons-dst := base-dir / 'share' / 'icons' / 'hicolor' / 'scalable' / 'apps'

# Build the release binary
build *args:
    cargo build --release {{args}}

# Run the applet outside the panel (renders as a small standalone window)
run *args:
    cargo run {{args}}

# Everything CI enforces, so a green run here means a green run there
check *args:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo fmt --all --check
    cargo clippy --all-targets {{args}} -- -W clippy::pedantic
    appstreamcli validate --no-net {{metainfo-src}}
    # "COSMIC" is not in the freedesktop category registry, and Ubuntu's
    # desktop-file-validate calls that an error while Fedora's calls it a hint.
    # All 13 stock COSMIC applets use it, cosmic-panel discovers applets by
    # X-CosmicApplet rather than by category, and this entry is NoDisplay
    # anyway, so it is kept. Every other error still fails.
    out=$(desktop-file-validate {{desktop-src}} || true)
    echo "$out"
    if echo "$out" | grep -v 'unregistered value "COSMIC"' | grep -q 'error:'; then
        exit 1
    fi


test *args:
    cargo test {{args}}

# Install into `prefix` (override with `just prefix=~/.local install`)
install:
    install -Dm0755 {{bin-src}} {{bin-dst}}
    install -Dm0644 {{desktop-src}} {{desktop-dst}}
    install -Dm0644 {{metainfo-src}} {{metainfo-dst}}
    for icon in {{icons-src}}/*.svg; do \
        install -Dm0644 "$icon" "{{icons-dst}}/$(basename "$icon")"; \
    done

uninstall:
    rm -f {{bin-dst}} {{desktop-dst}} {{metainfo-dst}}
    rm -f {{icons-dst}}/{{appid}}*.svg

panel-config := env('HOME') / '.config/cosmic/com.system76.CosmicPanel.Panel/v1/plugins_wings'

# Restart the applet in the running panel so it picks up a new binary.
#
# Killing the process is not enough: cosmic-panel launches applets when its
# config loads, not when a child exits, so a killed applet simply stays gone.
# Rewriting the config with identical bytes is also ignored, the watcher
# compares content. Only a real change triggers a reload, hence remove the
# entry, let the panel notice, then put it back.
reload:
    #!/usr/bin/env bash
    set -euo pipefail
    config="{{panel-config}}"
    if ! grep -q '{{appid}}' "$config"; then
        echo "{{appid}} is not in $config; add the applet to the panel first" >&2
        exit 1
    fi
    backup="$(mktemp)"
    trap 'cp "$backup" "$config"; rm -f "$backup"' EXIT
    cp "$config" "$backup"
    grep -v '{{appid}}' "$backup" > "$config"
    sleep 2
    cp "$backup" "$config"
    sleep 2
    # Match argv[0] exactly. `pgrep -f` would also match this recipe's own
    # shell, whose command line contains the binary name, and so would report
    # success even when the applet never came back.
    running=$(ps -eo args --no-headers | awk -v n='{{bin}}' '$1 == n' | wc -l)
    if [ "$running" -eq 0 ]; then
        echo "{{bin}} did not come back" >&2
        exit 1
    fi
    # cosmic-panel runs one instance per panel surface, so more than one is
    # expected rather than a sign of a leak.
    echo "{{bin}}: $running instance(s) running"

# Build, install to ~/.local, and restart it in the panel
dev: build
    just prefix=$HOME/.local install
    just reload

clean:
    cargo clean
