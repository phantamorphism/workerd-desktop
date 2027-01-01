//! A bucket that speaks S3: on Amazon S3, Cloudflare R2, or a server of one's own.

use std::io::Read;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use ureq::http::{Request, Response};
use ureq::tls::{RootCerts, TlsConfig};
use ureq::{Agent, Body};

use crate::{Answer, Place};

/// How often something is tried that failed on the way or at the other end, and how long the first pause is.
const TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_millis(300);
/// The most that one answer can be. Pieces are far smaller, and what a copy holds can be long.
const LONGEST: u64 = 4 * 1024 * 1024 * 1024;
/// Any other character of a name or a value is written as its bytes.
const PLAIN: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";

/// Where a bucket is.
#[derive(Debug, Clone)]
pub struct At {
    /// Such as `https://<account>.r2.cloudflarestorage.com` or `https://s3.eu-west-1.amazonaws.com`.
    pub endpoint: String,
    /// `auto` for R2.
    pub region: String,
    pub bucket: String,
    /// What all names in the bucket start with, or nothing.
    pub prefix: String,
}

#[derive(Debug, Clone)]
pub struct Keys {
    pub id: String,
    pub secret: String,
}

pub struct Bucket {
    at: At,
    /// The part of the endpoint that every request names and signs, and the path after it.
    host: String,
    path: String,
    keys: Keys,
    agent: Agent,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn encode(text: &str, slash: bool) -> String {
    text.bytes().map(|b| if PLAIN.contains(&b) || (slash && b == b'/') { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn sign(key: &[u8], text: &str) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("any length will do");
    mac.update(text.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// A time as the signature wants it: `20261231T235959Z`.
fn stamp(seconds: u64) -> String {
    // Days to a date, after Howard Hinnant's civil_from_days.
    let (days, rest) = (seconds / 86_400 + 719_468, seconds % 86_400);
    let (era, doe) = (days / 146_097, days % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

/// What's between every `<name>` and `</name>`.
fn inside<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    xml.split(open.as_str()).skip(1).filter_map(|rest| rest.split_once(close.as_str()).map(|(text, _)| text)).collect()
}

fn plain(xml: &str) -> String {
    xml.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#39;", "'").replace("&#34;", "\"").replace("&amp;", "&")
}

impl Bucket {
    pub fn new(at: At, keys: Keys) -> Answer<Self> {
        let endpoint = at.endpoint.trim().trim_end_matches('/');
        let rest = endpoint.strip_prefix("https://").or_else(|| endpoint.strip_prefix("http://")).ok_or("the endpoint starts with https://")?;
        let (host, path) = rest.split_once('/').map_or((rest, String::new()), |(h, p)| (h, format!("/{p}")));
        let fits = |s: &str| !s.is_empty() && s.bytes().all(|b| PLAIN.contains(&b));
        if host.is_empty() || host.contains(['@', '?', '#', ' ']) || path.contains(['?', '#', ' ']) {
            return Err(format!("{endpoint} isn't an endpoint. It's only the address of the service, such as https://s3.eu-west-1.amazonaws.com"));
        }
        if !fits(&at.bucket) {
            return Err("give the name of the bucket alone".into());
        }
        if !fits(&at.region) {
            return Err("name the region, such as eu-west-1, or auto for R2".into());
        }
        let prefix = at.prefix.trim_matches('/');
        if !prefix.is_empty() && !prefix.split('/').all(|p| fits(p) && p != "." && p != "..") {
            return Err("the folder in the bucket can have letters, digits, and - . _ ~ with / between".into());
        }
        if keys.id.trim().is_empty() || keys.secret.trim().is_empty() {
            return Err("the bucket's access key isn't set".into());
        }
        let prefix = if prefix.is_empty() { String::new() } else { format!("{prefix}/") };
        // As the system trusts them, so that a company's own ones count too.
        let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
        let agent = Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_send_body(Some(Duration::from_secs(120)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_recv_body(Some(Duration::from_secs(600)))
            .build()
            .new_agent();
        let (host, endpoint) = (host.to_owned(), endpoint.to_owned());
        let keys = Keys { id: keys.id.trim().to_owned(), secret: keys.secret.trim().to_owned() };
        Ok(Self { at: At { endpoint, prefix, region: at.region, bucket: at.bucket }, host, path, keys, agent })
    }

    /// Makes sure that this bucket is there and that the keys may do all that copies need.
    pub fn try_out(&self) -> Answer<()> {
        let (name, text) = ("cell-backup-test", b"Cell made this to see whether it can. It can go.".as_slice());
        self.put(name, text, false)?;
        let back = self.get(name)?;
        let listed = self.list("")?.iter().any(|(n, _)| n == name);
        self.delete(name)?;
        if back.as_deref() != Some(text) || !listed {
            return Err("the bucket doesn't give back what was put in it".into());
        }
        Ok(())
    }

    fn request(&self, method: &str, key: &str, query: &[(&str, &str)], body: &[u8], now: u64) -> Request<Vec<u8>> {
        let path = format!("{}/{}{}", self.path, encode(&self.at.bucket, false), if key.is_empty() { String::new() } else { format!("/{}", encode(&format!("{}{key}", self.at.prefix), true)) });
        let mut query: Vec<_> = query.iter().map(|(name, value)| format!("{}={}", encode(name, false), encode(value, false))).collect();
        query.sort();
        let (query, time, hash) = (query.join("&"), stamp(now), hex(&Sha256::digest(body)));
        let (day, signed) = (&time[..8], "host;x-amz-content-sha256;x-amz-date");
        let asked = format!("{method}\n{path}\n{query}\nhost:{}\nx-amz-content-sha256:{hash}\nx-amz-date:{time}\n\n{signed}\n{hash}", self.host);
        let scope = format!("{day}/{}/s3/aws4_request", self.at.region);
        let text = format!("AWS4-HMAC-SHA256\n{time}\n{scope}\n{}", hex(&Sha256::digest(asked.as_bytes())));
        let key = [self.at.region.as_str(), "s3", "aws4_request"].iter().fold(sign(format!("AWS4{}", self.keys.secret).as_bytes(), day), |key, part| sign(&key, part));
        let signature = hex(&sign(&key, &text));
        let scheme = if self.at.endpoint.starts_with("https") { "https" } else { "http" };
        let url = format!("{scheme}://{}{path}{}{query}", self.host, if query.is_empty() { "" } else { "?" });
        Request::builder()
            .method(method)
            .uri(url)
            .header("x-amz-date", &time)
            .header("x-amz-content-sha256", &hash)
            .header("authorization", format!("AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={signature}", self.keys.id))
            .body(body.to_vec())
            .expect("every part was checked")
    }

    fn send(&self, method: &str, key: &str, query: &[(&str, &str)], body: &[u8]) -> Result<Response<Body>, ureq::Error> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let (parts, body) = self.request(method, key, query, body, now).into_parts();
        // A GET with an empty body is still one with a body to some servers.
        if method == "PUT" { self.agent.run(Request::from_parts(parts, body)) } else { self.agent.run(Request::from_parts(parts, ())) }
    }

    /// Asks, and again if that may help. Nothing means that it isn't there.
    fn ask(&self, method: &str, key: &str, query: &[(&str, &str)], body: &[u8]) -> Answer<Option<Vec<u8>>> {
        let mut last = String::new();
        for n in 0..TRIES {
            if n > 0 {
                thread::sleep(PAUSE * 3u32.pow(n - 1));
            }
            let mut said = match self.send(method, key, query, body) {
                Ok(said) => said,
                Err(e) => {
                    last = format!("{} can't be reached: {e}", self.host);
                    continue;
                }
            };
            let status = said.status().as_u16();
            let mut bytes = Vec::new();
            if let Err(e) = said.body_mut().with_config().limit(LONGEST).reader().read_to_end(&mut bytes) {
                last = format!("{} stopped in the middle of its answer: {e}", self.host);
                continue;
            }
            if (200..300).contains(&status) {
                return Ok(Some(bytes));
            }
            let text = String::from_utf8_lossy(&bytes);
            let code = inside(&text, "Code").first().map_or(String::new(), |c| plain(c));
            if status == 404 && code != "NoSuchBucket" && !key.is_empty() {
                return Ok(None);
            }
            last = self.why(status, &code, inside(&text, "Message").first().map_or(String::new(), |m| plain(m)));
            if !(status >= 500 || status == 429 || status == 408 || code == "RequestTimeout") {
                break;
            }
        }
        Err(last)
    }

    /// What a refusal comes down to, and what can be done about it.
    fn why(&self, status: u16, code: &str, message: String) -> String {
        let bucket = &self.at.bucket;
        match code {
            "NoSuchBucket" => format!("there is no bucket {bucket} at {}", self.host),
            "InvalidAccessKeyId" => format!("{} doesn't know this access key", self.host),
            "SignatureDoesNotMatch" => "the secret access key isn't the one of this access key".into(),
            "AccessDenied" => format!("this access key isn't allowed to read, write, list and delete in {bucket}"),
            "RequestTimeTooSkewed" => "this computer's clock is wrong, and the bucket refuses that".into(),
            "PermanentRedirect" | "AuthorizationHeaderMalformed" | "IllegalLocationConstraintException" => format!("{bucket} is in another region than {}. {message}", self.at.region),
            _ if status == 301 || status == 307 => format!("{bucket} is in another region than {}", self.at.region),
            _ => format!("{} says {status} {code} {message}", self.host).trim_end().to_owned(),
        }
    }

    /// Goes through a list, page by page.
    fn pages(&self, under: &str, delimiter: Option<&str>, mut each: impl FnMut(&str)) -> Answer<()> {
        let (prefix, mut next) = (format!("{}{under}", self.at.prefix), None::<String>);
        loop {
            let mut query = vec![("list-type", "2"), ("prefix", prefix.as_str())];
            query.extend(delimiter.map(|d| ("delimiter", d)));
            query.extend(next.as_deref().map(|n| ("continuation-token", n)));
            let bytes = self.ask("GET", "", &query, b"")?.unwrap_or_default();
            let text = String::from_utf8(bytes).map_err(|_| format!("{} gave a list that isn't text", self.host))?;
            if !text.contains("<ListBucketResult") {
                return Err(format!("{} doesn't answer as S3 does", self.host));
            }
            each(&text);
            let more = inside(&text, "IsTruncated").first().is_some_and(|t| *t == "true");
            let token = inside(&text, "NextContinuationToken").first().map(|t| plain(t));
            match (more, token) {
                (false, _) => return Ok(()),
                (true, Some(token)) if next.as_ref() != Some(&token) => next = Some(token),
                // Less than everything must not look like everything.
                (true, _) => return Err(format!("{} gave only a part of a list", self.host)),
            }
        }
    }
}

impl Place for Bucket {
    fn list(&self, under: &str) -> Answer<Vec<(String, u64)>> {
        let (mut all, mut odd) = (Vec::new(), false);
        let prefix = format!("{}{under}", self.at.prefix);
        self.pages(under, None, |page| {
            for it in inside(page, "Contents") {
                let (key, size) = (inside(it, "Key").first().map(|k| plain(k)), inside(it, "Size").first().and_then(|s| s.parse().ok()));
                match (key.as_deref().and_then(|k| k.strip_prefix(&prefix)), size) {
                    (Some(name), Some(size)) => all.push((name.to_owned(), size)),
                    _ => odd = true,
                }
            }
        })?;
        if odd { Err(format!("{} gave a list that can't be read", self.host)) } else { Ok(all) }
    }

    fn folders(&self, under: &str) -> Answer<Vec<String>> {
        let (mut all, prefix) = (Vec::new(), format!("{}{under}", self.at.prefix));
        self.pages(under, Some("/"), |page| {
            for it in inside(page, "CommonPrefixes") {
                all.extend(inside(it, "Prefix").first().and_then(|p| Some(plain(p).strip_prefix(&prefix)?.trim_end_matches('/').to_owned())));
            }
        })?;
        Ok(all)
    }

    fn get(&self, name: &str) -> Answer<Option<Vec<u8>>> {
        self.ask("GET", name, &[], b"")
    }

    fn put(&self, name: &str, bytes: &[u8], _: bool) -> Answer<()> {
        self.ask("PUT", name, &[], bytes)?.map(drop).ok_or_else(|| format!("{} didn't take {name}", self.host))
    }

    fn delete(&self, name: &str) -> Answer<()> {
        self.ask("DELETE", name, &[], b"").map(drop)
    }

    fn at_once(&self) -> usize {
        16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bucket(endpoint: &str, prefix: &str) -> Answer<Bucket> {
        let at = At { endpoint: endpoint.into(), region: "us-east-1".into(), bucket: "examplebucket".into(), prefix: prefix.into() };
        Bucket::new(at, Keys { id: "AKIAIOSFODNN7EXAMPLE".into(), secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into() })
    }

    #[test]
    fn times_are_as_they_should_be() {
        for (seconds, text) in [(0, "19700101T000000Z"), (951_782_400, "20000229T000000Z"), (1_369_353_600, "20130524T000000Z"), (1_798_761_599, "20261231T235959Z"), (1_798_761_600, "20270101T000000Z"), (4_107_542_399, "21000228T235959Z"), (4_107_542_400, "21000301T000000Z")] {
            assert_eq!(stamp(seconds), text);
        }
    }

    #[test]
    fn a_request_is_signed_as_amazon_s_example_says() {
        // "GET Bucket (List Objects)" in their documentation of Signature Version 4, with the bucket in the path and so
        // with a signature of its own. What goes into it is checked against openssl in test/backup-bucket.mjs, by a server.
        let b = bucket("https://s3.amazonaws.com/", "/a b/".trim_matches(' ')).err();
        assert!(b.unwrap().contains("letters, digits"));
        let r = bucket("https://s3.amazonaws.com", "").unwrap().request("GET", "", &[("prefix", "J/x"), ("max-keys", "2")], b"", 1_369_353_600);
        assert_eq!(r.uri().to_string(), "https://s3.amazonaws.com/examplebucket?max-keys=2&prefix=J%2Fx");
        let signed = r.headers()["authorization"].to_str().unwrap();
        assert!(signed.starts_with("AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature="), "{signed}");
    }

    #[test]
    fn an_endpoint_is_an_address_and_nothing_else() {
        for bad in ["s3.amazonaws.com", "https://", "https://me@host", "https://host/?x", "ftp://host"] {
            assert!(bucket(bad, "").is_err(), "{bad}");
        }
        assert!(bucket("http://127.0.0.1:9000/base/", "cell/mac").is_ok());
        assert!(bucket("https://host", "a/../b").is_err());
    }
}
