// SPDX-License-Identifier: GPL-3.0-only

//! Thin wrapper around the `tailscale` CLI.
//!
//! We shell out rather than talking to `/var/run/tailscale/tailscaled.sock`
//! directly: the CLI gives a documented, stable JSON shape and handles the
//! socket permission dance for us. Change notifications come from the event bus
//! in [`crate::localapi`]; this module stays the read and write path.

use serde::{Deserialize, Deserializer};
use std::{collections::BTreeMap, time::Duration};

/// `up` has to reach the control plane, so it gets more room than a local
/// query would need, but never enough to wedge the popup.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);

/// Go marshals nil maps and slices as `null`, so every collection field has to
/// tolerate an explicit null in addition to being absent.
fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// Mirrors the whole documented `status --json` shape, not just the parts the
/// popup renders, so the contract does not need revisiting to add a field.
#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Status {
    #[serde(rename = "BackendState", default)]
    pub backend_state: BackendState,
    #[serde(rename = "AuthURL", default, deserialize_with = "null_default")]
    pub auth_url: String,
    #[serde(rename = "TailscaleIPs", default, deserialize_with = "null_default")]
    pub tailscale_ips: Vec<String>,
    #[serde(rename = "MagicDNSSuffix", default, deserialize_with = "null_default")]
    pub magic_dns_suffix: String,
    #[serde(rename = "Health", default, deserialize_with = "null_default")]
    pub health: Vec<String>,
    #[serde(rename = "Self")]
    pub self_node: Option<Peer>,
    #[serde(rename = "Peer", default, deserialize_with = "null_default")]
    pub peers: BTreeMap<String, Peer>,
    #[serde(rename = "CurrentTailnet")]
    pub tailnet: Option<Tailnet>,
}

impl Status {
    /// Peers sorted the way the popup lists them: online first, then by name.
    pub fn sorted_peers(&self) -> Vec<&Peer> {
        let mut peers: Vec<&Peer> = self.peers.values().collect();
        peers.sort_by(|a, b| {
            b.online
                .cmp(&a.online)
                .then_with(|| a.display_name().cmp(b.display_name()))
        });
        peers
    }

    pub fn tailnet_name(&self) -> Option<&str> {
        self.tailnet.as_ref().map(|t| t.name.as_str())
    }

    /// Peers offering themselves as exit nodes, in the order the popup lists
    /// them. Offline peers stay in the list: picking one is legal and the
    /// daemon will use it once it comes back.
    pub fn exit_node_options(&self) -> Vec<&Peer> {
        let mut nodes: Vec<&Peer> = self
            .peers
            .values()
            .filter(|peer| peer.exit_node_option)
            .collect();

        nodes.sort_by(|a, b| a.display_name().cmp(b.display_name()));
        nodes
    }

    /// The peer currently carrying our internet traffic, if any.
    pub fn active_exit_node(&self) -> Option<&Peer> {
        self.peers.values().find(|peer| peer.exit_node)
    }

    /// First IPv4 address of this machine, which is the one people actually use.
    pub fn self_ipv4(&self) -> Option<&str> {
        self.tailscale_ips
            .iter()
            .find(|ip| ip.contains('.'))
            .map(String::as_str)
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Tailnet {
    #[serde(rename = "Name", default, deserialize_with = "null_default")]
    pub name: String,
    #[serde(rename = "MagicDNSSuffix", default, deserialize_with = "null_default")]
    pub magic_dns_suffix: String,
    #[serde(rename = "MagicDNSEnabled", default)]
    pub magic_dns_enabled: bool,
}

// The flags are not ours to group into an enum; they are what the daemon reports.
#[allow(dead_code, clippy::struct_excessive_bools)]
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Peer {
    #[serde(rename = "ID", default, deserialize_with = "null_default")]
    pub id: String,
    #[serde(rename = "HostName", default, deserialize_with = "null_default")]
    pub host_name: String,
    #[serde(rename = "DNSName", default, deserialize_with = "null_default")]
    pub dns_name: String,
    #[serde(rename = "OS", default, deserialize_with = "null_default")]
    pub os: String,
    #[serde(rename = "TailscaleIPs", default, deserialize_with = "null_default")]
    pub tailscale_ips: Vec<String>,
    #[serde(rename = "Online", default)]
    pub online: bool,
    #[serde(rename = "ExitNode", default)]
    pub exit_node: bool,
    #[serde(rename = "ExitNodeOption", default)]
    pub exit_node_option: bool,
    #[serde(rename = "Active", default)]
    pub active: bool,
    #[serde(rename = "Relay", default, deserialize_with = "null_default")]
    pub relay: String,
    #[serde(rename = "CurAddr", default, deserialize_with = "null_default")]
    pub cur_addr: String,
}

#[allow(dead_code)]
impl Peer {
    /// The bare `MagicDNS` label, e.g. `fedora` for `fedora.tailnet.ts.net.`.
    pub fn display_name(&self) -> &str {
        let label = self
            .dns_name
            .split('.')
            .next()
            .filter(|label| !label.is_empty());

        label.unwrap_or(self.host_name.as_str())
    }

    /// Fully qualified `MagicDNS` name without the trailing dot.
    pub fn fqdn(&self) -> &str {
        self.dns_name.trim_end_matches('.')
    }

    pub fn ipv4(&self) -> Option<&str> {
        self.tailscale_ips
            .iter()
            .find(|ip| ip.contains('.'))
            .map(String::as_str)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "String")]
pub enum BackendState {
    #[default]
    NoState,
    NeedsLogin,
    NeedsMachineAuth,
    Stopped,
    Starting,
    Running,
    Unknown(String),
}

impl From<String> for BackendState {
    fn from(value: String) -> Self {
        match value.as_str() {
            "NoState" => Self::NoState,
            "NeedsLogin" => Self::NeedsLogin,
            "NeedsMachineAuth" => Self::NeedsMachineAuth,
            "Stopped" => Self::Stopped,
            "Starting" => Self::Starting,
            "Running" => Self::Running,
            _ => Self::Unknown(value),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// No `tailscale` binary on `PATH`.
    NotInstalled,
    /// `tailscaled` will not take orders from this user account. Fixed once
    /// with `sudo tailscale set --operator=$USER`.
    PermissionDenied,
    /// The daemon did not settle within [`COMMAND_TIMEOUT`].
    TimedOut,
    /// The command ran but we could not make sense of the outcome.
    Command(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInstalled => f.write_str("tailscale not found on PATH"),
            Self::PermissionDenied => f.write_str("no permission to manage tailscale"),
            Self::TimedOut => f.write_str("tailscale did not respond in time"),
            Self::Command(message) => f.write_str(message),
        }
    }
}

impl Error {
    /// Sort a failed command's stderr into something the popup can act on.
    ///
    /// The operator wording is taken verbatim from the strings the CLI ships,
    /// so this matches on what `tailscale` actually prints rather than on a
    /// guess at the phrasing.
    fn from_stderr(stderr: &str) -> Self {
        if stderr.contains("No permission to manage Tailscale")
            || stderr.contains("Access denied")
            || stderr.contains("--operator")
        {
            return Self::PermissionDenied;
        }

        Self::Command(if stderr.is_empty() {
            "tailscale command failed".to_string()
        } else {
            stderr.to_string()
        })
    }
}

/// Run `tailscale status --json` and parse the result.
///
/// The CLI exits non-zero in perfectly ordinary states (stopped, logged out)
/// while still writing valid JSON, so stdout wins whenever it parses and the
/// exit status is only consulted to build an error message.
pub async fn status() -> Result<Status, Error> {
    let output = tokio::process::Command::new("tailscale")
        .args(["status", "--json"])
        .output()
        .await
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => Error::NotInstalled,
            _ => Error::Command(err.to_string()),
        })?;

    match serde_json::from_slice::<Status>(&output.stdout) {
        Ok(status) => Ok(status),
        Err(parse_error) => {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

            Err(if stderr.is_empty() {
                Error::Command(format!("could not parse tailscale status: {parse_error}"))
            } else {
                Error::from_stderr(&stderr)
            })
        }
    }
}

/// Connect to the tailnet.
///
/// Deliberately passes no flags at all. A bare `tailscale up` is a documented
/// special case in the CLI that brings the network up without touching
/// preferences; the moment any flag is present, including `--timeout`, the
/// settings-revert check kicks in and refuses unless every non-default flag is
/// re-stated. That is why the timeout below is enforced on our side.
///
/// Only valid once logged in. While the backend is in `NeedsLogin` the CLI
/// would block on an interactive login, so the popup opens the auth URL in a
/// browser instead.
pub async fn up() -> Result<(), Error> {
    run(&["up"]).await
}

/// Disconnect from the tailnet, leaving the login intact.
pub async fn down() -> Result<(), Error> {
    run(&["down"]).await
}

/// Route internet traffic through `node`, or stop doing so when `None`.
///
/// `node` is a `MagicDNS` base name or a Tailscale IP; the CLI documents the
/// empty string as "not use an exit node", which is how clearing works.
///
/// Unlike `up`, `set` only touches the preferences named on the command line,
/// so a single flag here carries no risk of reverting anything else.
pub async fn set_exit_node(node: Option<&str>) -> Result<(), Error> {
    let flag = format!("--exit-node={}", node.unwrap_or_default());
    run(&["set", &flag]).await
}

/// Accept or ignore the DNS configuration pushed by the tailnet.
pub async fn set_accept_dns(accept: bool) -> Result<(), Error> {
    let flag = format!("--accept-dns={accept}");
    run(&["set", &flag]).await
}

/// Whether this device is currently applying the tailnet's DNS configuration.
///
/// `status --json` does not carry this, and the obvious alternative,
/// `tailscale debug prefs`, sits under `debug` where upstream reserves the
/// right to change things. `dns status --json` is a diagnostic rather than a
/// debug command and reports the same bit as `TailscaleDNS`.
pub async fn accept_dns() -> Result<bool, Error> {
    let output = tokio::process::Command::new("tailscale")
        .args(["dns", "status", "--json"])
        .output()
        .await
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => Error::NotInstalled,
            _ => Error::Command(err.to_string()),
        })?;

    match serde_json::from_slice::<DnsStatus>(&output.stdout) {
        Ok(dns) => Ok(dns.enabled),
        Err(parse_error) => {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

            Err(if stderr.is_empty() {
                Error::Command(format!(
                    "could not parse tailscale dns status: {parse_error}"
                ))
            } else {
                Error::from_stderr(&stderr)
            })
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct DnsStatus {
    #[serde(rename = "TailscaleDNS", default)]
    enabled: bool,
}

async fn run(args: &[&str]) -> Result<(), Error> {
    let mut child = tokio::process::Command::new("tailscale")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => Error::NotInstalled,
            _ => Error::Command(err.to_string()),
        })?;

    // Taken before waiting so the pipe can still be drained afterwards. These
    // commands emit a line or two at most, so filling the pipe is not a concern.
    let mut stderr = child.stderr.take();

    let status = match tokio::time::timeout(COMMAND_TIMEOUT, child.wait()).await {
        Ok(result) => result.map_err(|err| Error::Command(err.to_string()))?,
        Err(_elapsed) => {
            let _ = child.kill().await;
            return Err(Error::TimedOut);
        }
    };

    if status.success() {
        return Ok(());
    }

    let mut message = String::new();
    if let Some(stderr) = stderr.as_mut() {
        use tokio::io::AsyncReadExt;
        let _ = stderr.read_to_string(&mut message).await;
    }

    Err(Error::from_stderr(message.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_running_tailnet() {
        let status: Status = serde_json::from_str(
            r#"{
                "BackendState": "Running",
                "TailscaleIPs": ["100.88.81.77", "fd7a:115c:a1e0::d934:514e"],
                "Health": [],
                "MagicDNSSuffix": "betta-garibaldi.ts.net",
                "CurrentTailnet": {
                    "Name": "mbolli.github",
                    "MagicDNSSuffix": "betta-garibaldi.ts.net",
                    "MagicDNSEnabled": true
                },
                "Self": {
                    "HostName": "fedora",
                    "DNSName": "fedora.betta-garibaldi.ts.net.",
                    "OS": "linux",
                    "TailscaleIPs": ["100.88.81.77"],
                    "Online": true
                },
                "Peer": {
                    "nodekey:aa": {
                        "HostName": "phone",
                        "DNSName": "phone.betta-garibaldi.ts.net.",
                        "OS": "iOS",
                        "TailscaleIPs": ["100.101.102.103"],
                        "Online": false
                    },
                    "nodekey:bb": {
                        "HostName": "nas",
                        "DNSName": "nas.betta-garibaldi.ts.net.",
                        "OS": "linux",
                        "TailscaleIPs": ["100.1.2.3"],
                        "Online": true,
                        "ExitNodeOption": true
                    }
                }
            }"#,
        )
        .expect("status should parse");

        assert_eq!(status.backend_state, BackendState::Running);
        assert_eq!(status.self_ipv4(), Some("100.88.81.77"));
        assert_eq!(status.tailnet_name(), Some("mbolli.github"));

        let peers = status.sorted_peers();
        assert_eq!(peers.len(), 2);
        // Online peers come first, so the offline phone sorts below the NAS.
        assert_eq!(peers[0].display_name(), "nas");
        assert!(peers[0].exit_node_option);
        assert_eq!(peers[1].display_name(), "phone");
        assert_eq!(peers[1].fqdn(), "phone.betta-garibaldi.ts.net");
    }

    #[test]
    fn tolerates_a_logged_out_daemon() {
        // Go marshals the empty peer map and IP slice as null.
        let status: Status = serde_json::from_str(
            r#"{
                "BackendState": "NeedsLogin",
                "AuthURL": "https://login.tailscale.com/a/abc123",
                "TailscaleIPs": null,
                "Health": null,
                "Self": null,
                "Peer": null
            }"#,
        )
        .expect("status should parse");

        assert_eq!(status.backend_state, BackendState::NeedsLogin);
        assert!(status.peers.is_empty());
        assert!(status.self_ipv4().is_none());
        assert_eq!(status.auth_url, "https://login.tailscale.com/a/abc123");
    }

    #[test]
    fn keeps_unknown_backend_states() {
        let state: BackendState = serde_json::from_str(r#""SomethingNew""#).unwrap();
        assert_eq!(state, BackendState::Unknown("SomethingNew".into()));
    }

    #[test]
    fn separates_exit_node_candidates_from_the_active_one() {
        let status: Status = serde_json::from_str(
            r#"{
                "BackendState": "Running",
                "Peer": {
                    "nodekey:aa": {
                        "HostName": "laptop",
                        "DNSName": "laptop.example.ts.net.",
                        "Online": true
                    },
                    "nodekey:bb": {
                        "HostName": "vps-berlin",
                        "DNSName": "vps-berlin.example.ts.net.",
                        "Online": true,
                        "ExitNodeOption": true,
                        "ExitNode": true
                    },
                    "nodekey:cc": {
                        "HostName": "vps-oslo",
                        "DNSName": "vps-oslo.example.ts.net.",
                        "Online": false,
                        "ExitNodeOption": true
                    }
                }
            }"#,
        )
        .expect("status should parse");

        // Offline candidates are still selectable, so vps-oslo stays listed.
        let names: Vec<&str> = status
            .exit_node_options()
            .iter()
            .map(|peer| peer.display_name())
            .collect();
        assert_eq!(names, ["vps-berlin", "vps-oslo"]);

        assert_eq!(
            status.active_exit_node().map(Peer::display_name),
            Some("vps-berlin")
        );
    }

    #[test]
    fn reports_no_exit_node_when_none_is_active() {
        let status: Status = serde_json::from_str(
            r#"{"BackendState": "Running", "Peer": {
                "nodekey:aa": {"HostName": "vps", "ExitNodeOption": true}
            }}"#,
        )
        .unwrap();

        assert_eq!(status.exit_node_options().len(), 1);
        assert!(status.active_exit_node().is_none());
    }

    #[test]
    fn parses_the_dns_status_payload() {
        let dns: DnsStatus =
            serde_json::from_str(r#"{"TailscaleDNS": true, "SearchDomains": ["example.ts.net"]}"#)
                .unwrap();
        assert!(dns.enabled);

        // Absent means off rather than a parse failure.
        let dns: DnsStatus = serde_json::from_str(r#"{"SearchDomains": null}"#).unwrap();
        assert!(!dns.enabled);
    }

    #[test]
    fn recognises_the_operator_error() {
        // Verbatim from the strings the tailscale 1.98 binary ships.
        let stderr = "No permission to manage Tailscale. Set operator by running:\n\
                      sudo tailscale set --operator=$USER\n\
                      See https://tailscale.com/s/cli-operator for more information.";

        assert_eq!(Error::from_stderr(stderr), Error::PermissionDenied);

        // What `tailscale up` actually prints on 1.98 when the caller is
        // neither root nor the operator. Note it is a different wording from
        // the one above, which is why the check is not a single exact match.
        let observed = "Access denied: prefs write access denied\n\n\
                        Use 'sudo tailscale up'.\n\
                        To not require root, use 'sudo tailscale set --operator=$USER' once.";

        assert_eq!(Error::from_stderr(observed), Error::PermissionDenied);
    }

    #[test]
    fn keeps_unrecognised_stderr_verbatim() {
        assert_eq!(
            Error::from_stderr("something else went wrong"),
            Error::Command("something else went wrong".into())
        );
        assert_eq!(
            Error::from_stderr(""),
            Error::Command("tailscale command failed".into())
        );
    }

    #[test]
    fn falls_back_to_hostname_without_magicdns() {
        let peer = Peer {
            host_name: "no-magic-dns".into(),
            ..Peer::default()
        };

        assert_eq!(peer.display_name(), "no-magic-dns");
    }
}
