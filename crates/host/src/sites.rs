//! Names of sites, as app.json lists them: `api.example.com`, or `*.example.com` for all below it. Each is for https on
//! its usual port, unless it starts with `http://` or ends with a port.

use std::fmt;
use std::net::IpAddr;

use serde::Serialize;

/// One entry of a list of sites.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Site {
    /// `http:` or `https:`.
    #[serde(rename = "s")]
    pub(crate) scheme: &'static str,
    /// With a dot in front for everything below it.
    #[serde(rename = "h")]
    pub(crate) host: String,
    /// Empty for the usual one, which is how a browser gives it.
    #[serde(rename = "p")]
    port: String,
}

pub(crate) fn is_host(s: &str) -> bool {
    let label = |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    s.len() <= 253 && s.split('.').all(label)
}

const SITE: &str = "Write its name in lower case with nothing after it, like api.example.com, or *.example.com for all below it";

/// A scheme, a host and a port, as in an address with nothing after it.
pub(crate) fn parts(text: &str) -> Result<(&'static str, &str, String), String> {
    let (scheme, rest) = match text.split_once("://") {
        None => ("https:", text),
        Some(("https", rest)) => ("https:", rest),
        Some(("http", rest)) => ("http:", rest),
        Some((other, _)) => return Err(format!("{other}:// isn't http:// or https://")),
    };
    if rest.contains('/') {
        return Err(format!("\"{text}\" isn't a site. {SITE}"));
    }
    // An IPv6 address is in brackets, and has colons of its own.
    let after = rest.rfind(']').map_or(0, |i| i + 1);
    let (host, port) = rest[after..].rfind(':').map_or((rest, None), |i| (&rest[..after + i], Some(&rest[after + i + 1..])));
    let usual = if scheme == "https:" { 443 } else { 80 };
    let port = match port.map(str::parse::<u16>) {
        None => String::new(),
        Some(Ok(p)) if p > 0 => if p == usual { String::new() } else { p.to_string() },
        Some(_) => return Err(format!("{text} has a port that isn't a number up to 65535")),
    };
    Ok((scheme, host, port))
}

impl fmt::Display for Site {
    /// As a browser's own lists of sites have it.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (star, colon) = (if self.host.starts_with('.') { "*" } else { "" }, if self.port.is_empty() { "" } else { ":" });
        write!(f, "{}//{star}{}{colon}{}", self.scheme, self.host, self.port)
    }
}

impl Site {
    pub fn parse(text: &str) -> Result<Self, String> {
        let (scheme, host, port) = parts(text)?;
        let (below, name) = host.strip_prefix("*.").map_or((false, host), |h| (true, h));
        if !is_host(name) {
            return Err(format!("\"{text}\" isn't a site. {SITE}"));
        }
        if below && (!name.contains('.') || name.parse::<IpAddr>().is_ok()) {
            return Err(format!("{text} is too wide. Name the site, like *.example.com"));
        }
        Ok(Self { scheme, host: if below { format!(".{name}") } else { name.to_owned() }, port })
    }

    /// Whether an address, in these parts, is at this site. The port is only there when it isn't the usual one.
    pub fn fits(&self, scheme: &str, host: &str, port: Option<u16>) -> bool {
        let there = if self.host.starts_with('.') { host.ends_with(&self.host) } else { host == self.host };
        there && self.scheme.strip_suffix(':') == Some(scheme) && self.port == port.map(|p| p.to_string()).unwrap_or_default()
    }

    /// Whether all that fits `other` fits this one.
    fn covers(&self, other: &Self) -> bool {
        let host = self.host == other.host || (self.host.starts_with('.') && other.host.ends_with(&self.host));
        host && self.scheme == other.scheme && self.port == other.port
    }
}

/// Whether a site is in a list, or below one that's there.
pub fn covered(site: &str, list: &[String]) -> bool {
    let Ok(site) = Site::parse(site) else { return false };
    list.iter().filter_map(|s| Site::parse(s).ok()).any(|s| s.covers(&site))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_a_name_and_what_goes_there() {
        let site = |s| Site::parse(s).map(|s| (s.scheme, s.host, s.port));
        assert_eq!(site("api.example.com"), Ok(("https:", "api.example.com".into(), "".into())));
        assert_eq!(site("*.example.com:8443"), Ok(("https:", ".example.com".into(), "8443".into())));
        assert_eq!(site("http://a.example:80"), Ok(("http:", "a.example".into(), "".into())));
        for wrong in ["", "*", "*.com", "*.1.2.3.4", "a.example/x", "A.example", "a..example", "user@a.example", "ftp://a.example", "a.example:0", "a.example:x", "a.example.", "a.*.example", "https://"] {
            assert!(site(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn an_address_is_at_its_site() {
        let fits = |site, scheme, host, port| Site::parse(site).unwrap().fits(scheme, host, port);
        assert!(fits("a.example", "https", "a.example", None) && fits("*.example.com", "https", "x.y.example.com", None) && fits("http://127.0.0.1:81", "http", "127.0.0.1", Some(81)));
        assert!(!fits("a.example", "http", "a.example", None) && !fits("a.example", "https", "a.example", Some(81)) && !fits("*.example.com", "https", "example.com", None) && !fits("*.example.com", "https", "badexample.com", None));
        assert_eq!(Site::parse("*.example.com:81").unwrap().to_string(), "https://*.example.com:81");
    }

    #[test]
    fn a_list_covers_what_is_below() {
        let list = ["*.example.com".to_owned(), "a.test".into(), "http://b.test:81".into()];
        for (site, is) in [("a.example.com", true), ("*.x.example.com", true), ("example.com", false), ("badexample.com", false), ("a.test", true), ("*.a.test", false), ("http://a.test", false), ("b.test", false), ("http://b.test:81", true)] {
            assert_eq!(covered(site, &list), is, "{site}");
        }
    }
}
