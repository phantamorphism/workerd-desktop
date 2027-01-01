//! Who gets in from a browser. Everything that Cell can do needs one token, and each app has an address of
//! its own, so that no app's page can read the token or call Cell.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Answer;

/// Browsers take every name under `localhost` for this computer. Each app is a name under this one, which
/// makes it another origin than Cell's own page, but not another site: its cookies work in a frame there.
const HOME: &str = "cell.localhost";
const FIRST_PORT: u16 = 4400;

#[derive(Serialize, Deserialize)]
struct Kept {
    token: String,
    /// Tells the apps of two cores apart, since browsers send a cookie to every port of a name.
    label: String,
}

pub struct Access {
    token: String,
    label: String,
    port: PathBuf,
}

/// Where a request goes, by the name that it came to.
#[derive(Debug, PartialEq)]
pub enum Site {
    /// Cell's own page.
    Home,
    /// This computer by another name. The page has to be at its own.
    Here,
    App(String),
    /// A name that isn't this computer's, or another core's.
    Unknown,
}

/// A name as part of an address: lower-case letters, digits and single dashes.
fn slug(name: &str) -> String {
    let dashed: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let mut slug = dashed.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    slug.truncate(40);
    slug.trim_end_matches('-').to_owned()
}

impl Access {
    /// The same ones each time for one folder of data, so that an open page still works after a restart.
    pub fn load(data: &Path, name: Option<&str>) -> Answer<Self> {
        let file = data.join("access.json");
        let at = |e: std::io::Error| format!("{}: {e}", file.display());
        let kept = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display()))?,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let kept = Kept { token: cell_host::random_hex()?, label: cell_host::random_hex()?[..6].to_owned() };
                fs::create_dir_all(data).map_err(at)?;
                let mut to = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).map_err(at)?;
                to.write_all(serde_json::to_string(&kept).map_err(|e| e.to_string())?.as_bytes()).map_err(at)?;
                kept
            }
            Err(e) => return Err(at(e)),
        };
        let token = match std::env::var("CELL_TOKEN") {
            Ok(t) if t.len() < 32 || !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') => {
                return Err("CELL_TOKEN: use 32 letters and digits or more, since whoever has it can do anything that you can".into());
            }
            Ok(token) => token,
            Err(_) => kept.token,
        };
        let label = name.map(slug).filter(|s| !s.is_empty()).unwrap_or(kept.label);
        Ok(Self { token, label, port: data.join("web-port") })
    }

    /// Takes the same time however much of it is right.
    pub fn allows(&self, token: &str) -> bool {
        token.len() == self.token.len() && token.bytes().zip(self.token.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0
    }

    /// Cell's own page. What comes after the # never leaves the browser.
    pub fn address(&self, port: u16) -> String {
        format!("http://{HOME}:{port}/#{}", self.token)
    }

    pub fn home(port: &str) -> String {
        format!("http://{HOME}{port}/")
    }

    /// The name that an app has in a browser.
    pub fn name(&self, id: &str) -> String {
        format!("{id}.{}.{HOME}", self.label)
    }

    pub fn site(&self, host: &str) -> Site {
        let name = host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(name, _)| name).to_ascii_lowercase();
        if name == HOME {
            return Site::Home;
        }
        if ["localhost", "127.0.0.1", "[::1]"].contains(&name.as_str()) {
            return Site::Here;
        }
        match name.strip_suffix(&format!(".{}.{HOME}", self.label)) {
            Some(id) if cell_host::config::is_id(id) => Site::App(id.to_owned()),
            _ => Site::Unknown,
        }
    }

    /// Opens this port, or the last one that was free, or the next.
    pub fn bind(&self, to: IpAddr, port: Option<u16>) -> Answer<TcpListener> {
        let open = |port| TcpListener::bind(SocketAddr::new(to, port));
        if let Some(port) = port {
            return open(port).map_err(|e| format!("port {port}: {e}"));
        }
        let last = fs::read_to_string(&self.port).ok().and_then(|p| p.trim().parse().ok());
        let listener = last.into_iter().chain(FIRST_PORT..FIRST_PORT + 200).find_map(|port| open(port).ok()).ok_or("there is no free port")?;
        if let Ok(at) = listener.local_addr() {
            let _ = fs::write(&self.port, at.port().to_string());
        }
        Ok(listener)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_name_leads_to_one_place() {
        let dir = std::env::temp_dir().join(format!("wdt-access-{}", std::process::id()));
        let access = Access::load(&dir, Some("Feature: A!")).unwrap();
        assert_eq!(access.name("dev.example.chat"), "dev.example.chat.feature-a.cell.localhost");
        for (host, site) in [
            ("cell.localhost:4400", Site::Home), ("CELL.localhost", Site::Home), ("localhost:4400", Site::Here), ("[::1]:4400", Site::Here), ("[::1]", Site::Here),
            ("dev.example.chat.feature-a.cell.localhost:1", Site::App("dev.example.chat".into())),
            ("dev.example.chat.other.cell.localhost:1", Site::Unknown), ("feature-a.cell.localhost", Site::Unknown), (".feature-a.cell.localhost", Site::Unknown),
            ("cell.localhost.evil.example", Site::Unknown), ("evil.example", Site::Unknown), ("192.168.1.2:4400", Site::Unknown), ("", Site::Unknown),
        ] {
            assert_eq!(access.site(host), site, "{host}");
        }
        let token = access.token.clone();
        assert!(token.len() == 64 && access.allows(&token) && !access.allows("") && !access.allows(&token[1..]) && !access.allows(&"0".repeat(64)));
        assert!(Access::load(&dir, None).unwrap().allows(&token), "the next core takes the same one");
        fs::remove_dir_all(dir).unwrap();
    }
}
