//! Which version of something in a Git repository is the newest. This is the one place that knows how versions
//! are named: a tag `v1.2.0` or `1.2.0`. Releases on GitHub and elsewhere are made from such a tag.

use std::cmp::Ordering;
use std::fmt;

/// Three numbers, and for a version before its release, what comes after the dash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    numbers: [u64; 3],
    early: Option<String>,
}

impl Version {
    pub fn parse(tag: &str) -> Option<Self> {
        let text = tag.strip_prefix('v').unwrap_or(tag);
        // What's after a plus says how it was built, and doesn't count.
        let text = text.split_once('+').map_or(text, |(text, _)| text);
        let (numbers, early) = text.split_once('-').map_or((text, None), |(n, e)| (n, Some(e.to_owned())));
        let mut parts = numbers.split('.').map(|n| n.parse().ok().filter(|_| n.bytes().all(|b| b.is_ascii_digit())));
        let numbers = [parts.next()??, parts.next()??, parts.next()??];
        (parts.next().is_none() && early.as_ref().is_none_or(|e| !e.is_empty())).then_some(Self { numbers, early })
    }

    /// Whether it's for people who try things out, such as 2.0.0-beta.1. Nobody is offered those.
    pub fn is_early(&self) -> bool {
        self.early.is_some()
    }

    /// Whether going from `before` to this may ask something of whoever does it. Whoever makes a version says so by
    /// raising its middle number, and from 1.0.0 on its first.
    pub fn is_large(&self, before: &Self) -> bool {
        self.numbers[0] != before.numbers[0] || self.numbers[0] == 0 && self.numbers[1] != before.numbers[1]
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [a, b, c] = self.numbers;
        write!(f, "{a}.{b}.{c}")?;
        self.early.as_ref().map_or(Ok(()), |e| write!(f, "-{e}"))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        // As semver.org says: one before its release is older than that release, and numbers between dots count as such.
        let part = |p: &str| p.parse::<u64>().map_or((1, 0, p.to_owned()), |n| (0, n, String::new()));
        self.numbers.cmp(&other.numbers).then_with(|| match (&self.early, &other.early) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => a.split('.').map(part).cmp(b.split('.').map(part)),
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The newest released version among these tags, and the tag that names it.
pub fn newest<'a>(tags: impl IntoIterator<Item = &'a str>) -> Option<(Version, &'a str)> {
    tags.into_iter().filter_map(|tag| Some((Version::parse(tag)?, tag))).filter(|(v, _)| !v.is_early()).max_by(|a, b| a.0.cmp(&b.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_names_a_version_or_it_does_not() {
        let said = |tag| Version::parse(tag).map(|v| v.to_string());
        assert_eq!(said("v1.2.0").as_deref(), Some("1.2.0"));
        assert_eq!(said("1.2.0+mac").as_deref(), Some("1.2.0"));
        assert_eq!(said("v2.0.0-beta.1").as_deref(), Some("2.0.0-beta.1"));
        for other in ["v1.2", "1.2.0.1", "version-1.2.0", "nightly", "v1.2.x", "v1.+2.0", "v1.2.0-", ""] {
            assert_eq!(said(other), None, "{other}");
        }
    }

    #[test]
    fn a_large_step_raises_the_number_that_says_so() {
        let large = |from, to| Version::parse(to).unwrap().is_large(&Version::parse(from).unwrap());
        assert!(large("0.1.2", "0.2.0") && large("0.9.0", "1.0.0") && large("1.4.0", "2.0.0"));
        assert!(!large("0.1.2", "0.1.9") && !large("1.0.0", "1.4.0"));
    }

    #[test]
    fn the_newest_is_the_highest_that_was_released() {
        assert_eq!(newest(["v1.9.0", "v1.10.0", "v1.2.0", "v2.0.0-rc.1", "latest"]).unwrap().1, "v1.10.0");
        assert_eq!(newest(["nightly", "v0.1.0-alpha"]), None);
        let order = ["1.0.0-alpha", "1.0.0-alpha.1", "1.0.0-alpha.beta", "1.0.0-beta.2", "1.0.0-beta.11", "1.0.0", "1.0.1"].map(|v| Version::parse(v).unwrap());
        assert!(order.is_sorted() && order[0] < order[1]);
    }
}
