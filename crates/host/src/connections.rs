//! The services at which someone can link an account of theirs with Cell, for the apps that they let use it. An app gets
//! what stands in for the key, as with a secret for some sites, and which sites those are is for Cell to say.

use crate::sites::{Site, covered};
use crate::config::Network;

/// A service with accounts.
#[derive(Debug, Clone, PartialEq)]
pub struct Service {
    /// What app.json calls it.
    pub id: &'static str,
    pub name: &'static str,
    /// Where its pages are, and where its API is. Neither has a slash at its end.
    pub web: String,
    pub api: String,
    /// Who gets the key, written as in `network`.
    pub sites: Vec<String>,
}

pub const ALL: [&str; 2] = ["github", "cloudflare"];

pub fn service(id: &str) -> Option<Service> {
    let (id, name, web, api, sites): (_, _, _, _, &[&str]) = match id {
        // With github.com itself, since that's where Git goes.
        "github" => ("github", "GitHub", "https://github.com", "https://api.github.com", &["api.github.com", "uploads.github.com", "github.com", "raw.githubusercontent.com"]),
        "cloudflare" => ("cloudflare", "Cloudflare", "https://dash.cloudflare.com", "https://api.cloudflare.com", &["api.cloudflare.com"]),
        _ => return None,
    };
    let it = Service { id, name, web: web.into(), api: api.into(), sites: sites.iter().map(|s| (*s).to_owned()).collect() };
    Some(stand_in(it))
}

/// The tests have servers of their own in place of these. A build that someone uses knows nothing of that.
#[cfg(debug_assertions)]
fn stand_in(it: Service) -> Service {
    match std::env::var(format!("CELL_TEST_{}", it.id.to_uppercase())) {
        Ok(at) => Service { web: at.clone(), api: at.clone(), sites: vec![at], ..it },
        Err(_) => it,
    }
}
#[cfg(not(debug_assertions))]
fn stand_in(it: Service) -> Service {
    it
}

impl Service {
    /// What's wrong with a binding to it, for a worker that reaches this much.
    pub(crate) fn check(&self, network: &Network) -> Result<(), String> {
        match network {
            Network::None => Err(format!("this worker reaches no site, so it can't use {}. Change its \"network\"", self.name)),
            Network::Sites(all) if !self.sites.iter().any(|s| covered(s, all)) => Err(format!("this worker's \"network\" doesn't list {}", self.sites[0])),
            _ => Ok(()),
        }
    }

    pub(crate) fn parsed(&self) -> Vec<Site> {
        self.sites.iter().map(|s| Site::parse(s).expect("a site")).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_service_has_sites_that_can_be_listed() {
        for id in ALL {
            let it = service(id).unwrap();
            assert!(it.id == id && !it.parsed().is_empty() && !it.api.ends_with('/') && !it.web.ends_with('/'));
            assert!(it.check(&Network::Public).is_ok() && it.check(&Network::Sites(vec![it.sites[0].clone()])).is_ok());
            assert!(it.check(&Network::None).is_err() && it.check(&Network::Sites(vec!["a.test".into()])).is_err());
        }
        assert_eq!(service("example"), None);
    }
}
