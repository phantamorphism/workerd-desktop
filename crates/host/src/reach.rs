//! What an app may reach: the sites in a list, a key that is for one of them, and single addresses in the house.

use std::borrow::Cow;
use std::fmt;
use std::net::IpAddr;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::de::{self, IntoDeserializer, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::sites::{Site, covered, is_host, parts};

/// What a worker's `fetch()` may reach.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Network {
    #[default]
    Public,
    /// The public internet, this computer and the local network.
    All,
    None,
    /// Only these sites of the public internet.
    Sites(Vec<String>),
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum Wide {
    Public,
    /// The public internet, this computer and the local network.
    All,
    None,
}

#[derive(Serialize, JsonSchema)]
#[serde(untagged)]
enum Written<'a> {
    Wide(Wide),
    /// Only these sites, like `api.example.com`, or `*.example.com` for all below it. Each is for https on its usual
    /// port, unless it starts with `http://` or ends with a port.
    Sites(Cow<'a, [String]>),
}

impl Serialize for Network {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Public => Written::Wide(Wide::Public),
            Self::All => Written::Wide(Wide::All),
            Self::None => Written::Wide(Wide::None),
            Self::Sites(all) => Written::Sites(Cow::Borrowed(all)),
        }
        .serialize(to)
    }
}

// By hand, so that a mistake is told in words about the one that someone meant.
impl<'de> Deserialize<'de> for Network {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Either;
        impl<'de> Visitor<'de> for Either {
            type Value = Network;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("\"public\", \"all\", \"none\" or a list of sites")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Network, E> {
                Ok(match Wide::deserialize(s.into_deserializer())? {
                    Wide::Public => Network::Public,
                    Wide::All => Network::All,
                    Wide::None => Network::None,
                })
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<Network, A::Error> {
                let mut sites = Vec::new();
                while let Some(site) = all.next_element()? {
                    sites.push(site);
                }
                Ok(Network::Sites(sites))
            }
        }
        from.deserialize_any(Either)
    }
}

impl JsonSchema for Network {
    fn schema_name() -> Cow<'static, str> {
        "Network".into()
    }
    fn json_schema(make: &mut SchemaGenerator) -> Schema {
        Written::json_schema(make)
    }
}

impl Network {
    pub fn is_public(&self) -> bool {
        *self == Self::Public
    }

    /// The widest of these, and for lists all that's in them.
    pub fn widest<'a>(all: impl IntoIterator<Item = &'a Network>) -> Network {
        all.into_iter().fold(Network::None, |so_far, next| match (so_far, next) {
            (Self::All, _) | (_, Self::All) => Self::All,
            (Self::Public, _) | (_, Self::Public) => Self::Public,
            (Self::Sites(mut a), Self::Sites(b)) => {
                a.extend(b.iter().cloned());
                a.sort_unstable();
                a.dedup();
                Self::Sites(a)
            }
            (Self::None, other) => other.clone(),
            (a, Self::None) => a,
        })
    }

    /// What this reaches that `old` doesn't, in words. Nothing if it isn't more.
    pub fn beyond(&self, old: &Network) -> Option<String> {
        match (self, old) {
            (Self::None, _) | (_, Self::All) | (Self::Public | Self::Sites(_), Self::Public) => None,
            (Self::All, _) => Some("the internet and your local network".into()),
            (Self::Public, _) => Some("the public internet".into()),
            (Self::Sites(new), old) => {
                let had: &[String] = if let Self::Sites(had) = old { had } else { &[] };
                let more: Vec<_> = new.iter().filter(|s| !covered(s, had)).map(String::as_str).collect();
                (!more.is_empty()).then(|| more.join(", "))
            }
        }
    }
}

/// A secret, and who gets it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, expecting = "expected a secret's name, or an object with name and for")]
pub enum Secret {
    /// The name it's stored under. The worker gets it, and can do anything with it.
    Plain(String),
    /// One that only some sites get.
    Kept(Kept),
}

/// A secret for some sites. The worker gets something that stands in for it, and Cell puts the secret itself in
/// its place on the way there: in a header, or in the address.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Kept {
    /// The name it's stored under.
    pub name: String,
    /// The sites that get it, written as in `network`.
    #[serde(rename = "for")]
    pub sites: Vec<String>,
    /// Gives the worker the secret itself, for a service that wants each request signed with it. The worker can then
    /// reach no other site than these.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seen: bool,
}

impl Secret {
    pub fn name(&self) -> &str {
        match self {
            Self::Plain(name) | Self::Kept(Kept { name, .. }) => name,
        }
    }

    /// The sites that get it while the worker doesn't.
    pub fn hidden(&self) -> Option<&Kept> {
        match self {
            Self::Kept(k) if !k.seen => Some(k),
            _ => None,
        }
    }
}

impl Kept {
    /// What's wrong with it, for a worker that reaches this much.
    pub(crate) fn check(&self, network: &Network) -> Result<(), String> {
        if self.sites.is_empty() {
            return Err("say in \"for\" which sites get it".into());
        }
        for text in &self.sites {
            if is_open(&Site::parse(text)?) {
                return Err(format!("anyone on the way can read what goes to {text}. Use https for a secret"));
            }
        }
        match network {
            Network::None => Err("this worker reaches no site, so nobody gets it. Change its \"network\"".into()),
            Network::Sites(all) if self.seen => match all.iter().find(|s| !covered(s, &self.sites)) {
                Some(other) => Err(format!("the worker sees it and can reach {other}, which isn't in \"for\"")),
                None => Ok(()),
            },
            _ if self.seen => Err("a worker that sees a secret can only reach the sites that it's for. Give them as its \"network\"".into()),
            Network::Sites(all) => match self.sites.iter().find(|s| !covered(s, all)) {
                Some(other) => Err(format!("this worker's \"network\" doesn't list {other}")),
                None => Ok(()),
            },
            Network::Public | Network::All => Ok(()),
        }
    }
}

/// One address in the house: this computer, or a device on its network.
#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    pub https: bool,
    pub host: String,
    pub port: u16,
}

/// Whether a name or a number is of this computer or its network. Those for cloud machines' own secrets aren't.
fn is_inside(host: &str) -> bool {
    match host.trim_matches(['[', ']']).parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || (ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.segments()[0] & 0xfe00 == 0xfc00,
        Err(_) => !host.contains('.') || ["localhost", "local", "lan", "home", "internal", "home.arpa"].iter().any(|end| host.strip_suffix(end).is_some_and(|h| h.ends_with('.'))),
    }
}

/// Whether what goes to a site can be read on the way, outside of the house.
fn is_open(site: &Site) -> bool {
    site.scheme == "http:" && !is_inside(site.host.trim_start_matches('.'))
}

impl Address {
    pub fn parse(text: &str) -> Result<Self, String> {
        let like = "give an address like http://localhost:8080, with nothing after it";
        if text.split_once("://").is_none_or(|(_, rest)| rest.contains('/')) {
            return Err(like.into());
        }
        let (scheme, host, port) = parts(text)?;
        if !is_host(host) && !host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).is_some_and(|h| h.parse::<std::net::Ipv6Addr>().is_ok()) {
            return Err(like.into());
        }
        if !is_inside(host) {
            return Err(format!("{host} isn't on this computer or its network. For a site, use \"network\""));
        }
        let https = scheme == "https:";
        let port = if port.is_empty() { if https { 443 } else { 80 } } else { port.parse().expect("checked") };
        Ok(Self { https, host: host.to_owned(), port })
    }

    pub fn is_this_computer(&self) -> bool {
        self.host == "localhost" || self.host.ends_with(".localhost") || self.host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    }
}

impl fmt::Display for Address {
    /// What a program there knows itself by.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let usual = if self.https { 443 } else { 80 };
        if self.port == usual { f.write_str(&self.host) } else { write!(f, "{}:{}", self.host, self.port) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_reach_is_told() {
        let sites = |s: &[&str]| Network::Sites(s.iter().map(|s| (*s).to_owned()).collect());
        assert_eq!(Network::Public.beyond(&sites(&["a.test"])), Some("the public internet".into()));
        assert_eq!(sites(&["a.test"]).beyond(&Network::Public), None);
        assert_eq!(sites(&["a.test", "b.test"]).beyond(&sites(&["a.test"])), Some("b.test".into()));
        assert_eq!(sites(&["x.a.test"]).beyond(&sites(&["*.a.test"])), None);
        assert_eq!(Network::widest([&Network::None, &sites(&["b"]), &sites(&["a", "b"])]), sites(&["a", "b"]));
        assert_eq!(Network::widest([&sites(&["b"]), &Network::Public]), Network::Public);
    }

    #[test]
    fn an_address_is_in_the_house() {
        for (text, own) in [("http://localhost:8080", true), ("http://127.0.0.1", true), ("http://[::1]:81", true), ("https://nas.local", false), ("http://192.168.1.20:8123", false), ("http://host.docker.internal:80", false), ("http://nas", false), ("http://[fd00::1]", false)] {
            assert_eq!(Address::parse(text).map(|a| a.is_this_computer()), Ok(own), "{text}");
        }
        for wrong in ["localhost:8080", "http://example.com", "http://169.254.169.254", "http://localhost:8080/x", "http://8.8.8.8", "http://0.0.0.0", "ftp://localhost", "http://[::]", "http://localhost@evil.test", "http://2130706433.example"] {
            assert!(Address::parse(wrong).is_err(), "{wrong}");
        }
    }
}
