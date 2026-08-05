// SPDX-License-Identifier: GPL-3.0-only

//! Thin wrapper around the `tailscale` CLI.
//!
//! We shell out rather than talking to `/var/run/tailscale/tailscaled.sock`
//! directly: the CLI gives a documented, stable JSON shape and handles the
//! socket permission dance for us. Moving to the `LocalAPI` is a later milestone.

use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;

/// Go marshals nil maps and slices as `null`, so every collection field has to
/// tolerate an explicit null in addition to being absent.
fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

/// The model mirrors the whole documented `status --json` shape, not just the
/// parts v0.1 renders, so later milestones do not have to revisit the contract.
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

#[derive(Clone, Debug)]
pub enum Error {
    /// No `tailscale` binary on `PATH`.
    NotInstalled,
    /// The command ran but we could not make sense of the outcome.
    Command(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInstalled => f.write_str("tailscale not found on PATH"),
            Self::Command(message) => f.write_str(message),
        }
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

            Err(Error::Command(if stderr.is_empty() {
                format!("could not parse tailscale status: {parse_error}")
            } else {
                stderr
            }))
        }
    }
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
    fn falls_back_to_hostname_without_magicdns() {
        let peer = Peer {
            host_name: "no-magic-dns".into(),
            ..Peer::default()
        };

        assert_eq!(peer.display_name(), "no-magic-dns");
    }
}
