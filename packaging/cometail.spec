%global appid   io.github.mbolli.Cometail
%global binname cosmic-applet-tailscale

Name:           cometail
Version:        0.1.0
Release:        1%{?dist}
Summary:        Tailscale applet for the COSMIC desktop

License:        GPL-3.0-only
URL:            https://github.com/mbolli/cometail

Source0:        %{name}-%{version}.tar.gz
# Built by `just vendor`. libcosmic and its dependencies are git sources rather
# than published crates, so Fedora's usual rust2rpm path has nothing to work
# with, and the build environment has no network.
Source1:        %{name}-%{version}-vendor.tar.zst

# Wayland only, and COSMIC does not target other architectures.
ExclusiveArch:  %{rust_arches}

BuildRequires:  cargo
BuildRequires:  rust >= 1.93
BuildRequires:  gcc
BuildRequires:  desktop-file-utils
BuildRequires:  libappstream-glib
BuildRequires:  pkgconfig(expat)
BuildRequires:  pkgconfig(fontconfig)
BuildRequires:  pkgconfig(freetype2)
BuildRequires:  pkgconfig(gbm)
BuildRequires:  pkgconfig(libudev)
BuildRequires:  pkgconfig(wayland-client)
BuildRequires:  pkgconfig(xkbcommon)

Requires:       cosmic-panel
Requires:       hicolor-icon-theme
# The applet is a frontend; without the daemon there is nothing to talk to.
Requires:       tailscale

%description
A native libcosmic panel applet for Tailscale, with no GTK runtime and no tray
shim. Shows connection state on the panel icon, lists the devices on your
tailnet, connects and disconnects, selects an exit node, and toggles whether
the tailnet's DNS configuration is applied.

Connecting and disconnecting requires that tailscaled accepts commands from
your user account. If it does not, the applet says so and shows the command
that fixes it.

%prep
%autosetup -n %{name}-%{version}
# Brings both vendor/ and the .cargo/config.toml that redirects every source to
# it, generated together so they cannot drift apart.
tar -xf %{SOURCE1}

%build
cargo build --release --offline --locked

%install
install -Dpm0755 target/release/%{binname} %{buildroot}%{_bindir}/%{binname}
install -Dpm0644 data/%{appid}.desktop %{buildroot}%{_datadir}/applications/%{appid}.desktop
install -Dpm0644 data/%{appid}.metainfo.xml %{buildroot}%{_metainfodir}/%{appid}.metainfo.xml

for icon in data/icons/*.svg; do
    install -Dpm0644 "$icon" \
        "%{buildroot}%{_datadir}/icons/hicolor/scalable/apps/$(basename "$icon")"
done

%check
# "COSMIC" is not a registered freedesktop category, but it is what every stock
# COSMIC applet uses and the entry is NoDisplay in any case. Tolerate that one
# line, fail on anything else.
out=$(desktop-file-validate %{buildroot}%{_datadir}/applications/%{appid}.desktop || true)
echo "$out"
if echo "$out" | grep -v 'unregistered value "COSMIC"' | grep -q 'error:'; then
    exit 1
fi

appstream-util validate-relax --nonet %{buildroot}%{_metainfodir}/%{appid}.metainfo.xml

%files
%license LICENSE
%doc README.md CHANGELOG.md
%{_bindir}/%{binname}
%{_datadir}/applications/%{appid}.desktop
%{_metainfodir}/%{appid}.metainfo.xml
%{_datadir}/icons/hicolor/scalable/apps/%{appid}*.svg

%changelog
* Wed Aug 05 2026 Michael Bolli <michael@bolli.us> - 0.1.0-1
- First release
