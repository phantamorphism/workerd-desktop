//! The little of HTTP/1.1 that Cell speaks itself. Each connection carries one request, and what's
//! passed on to an app goes byte for byte.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// The most that a request's head can be.
pub const LONGEST: u64 = 64 * 1024;

/// A connection, from this computer or over the network.
pub enum Stream {
    Unix(UnixStream),
    Tcp(TcpStream),
}

impl Read for &Stream {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Unix(s) => (&mut &*s).read(into),
            Stream::Tcp(s) => (&mut &*s).read(into),
        }
    }
}

impl Write for &Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Unix(s) => (&mut &*s).write(bytes),
            Stream::Tcp(s) => (&mut &*s).write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Stream {
    pub fn patience(&self, limit: Option<Duration>) -> io::Result<()> {
        match self {
            Self::Unix(s) => s.set_read_timeout(limit),
            Self::Tcp(s) => s.set_read_timeout(limit),
        }
    }

    pub fn end(&self) {
        let _ = match self {
            Self::Unix(s) => s.shutdown(Shutdown::Both),
            Self::Tcp(s) => s.shutdown(Shutdown::Both),
        };
    }
}

/// A request up to its body.
pub struct Head {
    pub method: String,
    pub target: String,
    headers: Vec<(String, String)>,
    /// Whether a line of it was anything but what the standard says. Two programs can read such a line in two
    /// ways, so whoever lets strangers in refuses it.
    odd: bool,
}

/// What a header's name can be made of.
fn is_token(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

impl Head {
    pub fn read(from: &mut impl BufRead) -> io::Result<Self> {
        let mut from = from.take(LONGEST);
        let mut line = String::new();
        from.read_line(&mut line)?;
        let mut words = line.split(' ');
        let (method, target) = (words.next().unwrap_or("").to_owned(), words.next().unwrap_or("").to_owned());
        let mut odd = !is_token(&method) || words.next() != Some("HTTP/1.1\r\n") || words.next().is_some();
        let mut headers = Vec::new();
        loop {
            let mut header = String::new();
            if from.read_line(&mut header)? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            if header == "\r\n" {
                return Ok(Self { method, target, headers, odd });
            }
            odd |= !header.strip_suffix("\r\n").and_then(|h| h.split_once(':')).is_some_and(|(name, value)| is_token(name) && !value.chars().any(|c| c.is_control() && c != '\t'));
            if let Some((name, value)) = header.split_once(':') {
                headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// Whether there is one way to read it, and one only.
    pub fn is_plain(&self) -> bool {
        let all = |name: &str| self.headers.iter().filter(|(n, _)| n == name).map(|(_, v)| v.as_str()).collect::<Vec<_>>();
        let (length, coding) = (all("content-length"), all("transfer-encoding"));
        let body = match (&length[..], &coding[..]) {
            ([], []) => true,
            ([n], []) => !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u64>().is_ok(),
            ([], [c]) => c.eq_ignore_ascii_case("chunked"),
            _ => false,
        };
        !self.odd && body
    }

    /// Keeps only the headers that `f` says yes to.
    pub fn keep(&mut self, f: impl Fn(&str) -> bool) {
        self.headers.retain(|(name, _)| f(name));
    }

    /// Puts one header in the place of all that have this name. With nothing to say, they're only gone.
    pub fn put(&mut self, name: &str, value: Option<String>) {
        self.keep(|n| n != name);
        self.headers.extend(value.map(|v| (name.to_owned(), v)));
    }

    fn is_chunked(&self) -> bool {
        self.get("transfer-encoding").is_some_and(|t| t.eq_ignore_ascii_case("chunked"))
    }

    /// Every header, with its name in lower case.
    pub fn all(&self) -> impl Iterator<Item = (&str, &str)> {
        self.headers.iter().map(|(name, value)| (name.as_str(), value.as_str()))
    }

    /// The body as it comes in, however long it is.
    pub fn stream<R: BufRead>(&self, from: R) -> Body<R> {
        Body { from, left: self.get("content-length").and_then(|l| l.parse().ok()).unwrap_or(0), chunked: self.is_chunked(), first: true }
    }

    /// The body of a caller that says how it ends, in `cell-end`. See [`Whole`].
    pub fn whole<R: Read>(&self, body: R) -> Result<Whole<R>, String> {
        let end = self.get("cell-end").filter(|e| !e.is_empty()).ok_or("no such call")?;
        Ok(Whole { from: body, end: end.into(), held: Vec::new(), over: false })
    }

    /// The body, which has to be this long at most.
    pub fn body(&self, from: impl Read, most: u64) -> io::Result<Vec<u8>> {
        let length = self.get("content-length").and_then(|l| l.parse().ok()).unwrap_or(0);
        if length > most {
            return Err(io::Error::other("that's too long"));
        }
        let mut body = Vec::new();
        from.take(length).read_to_end(&mut body)?;
        Ok(body)
    }
}

/// A body that's read as it comes in. One that stops before its end is an error.
pub struct Body<R> {
    from: R,
    /// Of the whole body, or of this chunk.
    left: u64,
    chunked: bool,
    first: bool,
}

impl<R: BufRead> Read for Body<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 && self.chunked {
            let mut line = String::new();
            if !self.first {
                self.from.read_line(&mut line)?;
                line.clear();
            }
            self.first = false;
            self.from.by_ref().take(64).read_line(&mut line)?;
            let size = line.trim().split(';').next().unwrap_or("");
            self.left = u64::from_str_radix(size, 16).map_err(|_| io::Error::from(io::ErrorKind::UnexpectedEof))?;
            self.chunked = self.left > 0;
        }
        if self.left == 0 || into.is_empty() {
            return Ok(0);
        }
        let most = into.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let n = self.from.read(&mut into[..most])?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// A body that ends with a certain word. workerd ends the body of a stream that broke off like any other, so without that
/// word it was cut off, and that's an error.
pub struct Whole<R> {
    from: R,
    end: Vec<u8>,
    /// What came, with what may be the start of the end.
    held: Vec<u8>,
    over: bool,
}

impl<R: Read> Read for Whole<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        while !self.over && self.held.len() <= self.end.len() {
            let mut piece = vec![0; 1 << 18];
            match self.from.read(&mut piece)? {
                0 if self.held == self.end => self.over = true,
                0 => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "what was to be written broke off")),
                n => self.held.extend_from_slice(&piece[..n]),
            }
        }
        if self.over {
            return Ok(0);
        }
        let n = into.len().min(self.held.len() - self.end.len());
        into[..n].copy_from_slice(&self.held[..n]);
        self.held.drain(..n);
        Ok(n)
    }
}

/// Sends a file.
pub fn send_file(mut to: &Stream, mut file: File) -> io::Result<()> {
    let length = file.metadata()?.len();
    to.write_all(format!("HTTP/1.1 200 \r\nContent-Length: {length}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n").as_bytes())?;
    io::copy(&mut (&mut file).take(length), &mut to).map(drop)
}

pub fn answer(mut to: &Stream, status: u16, headers: &[(&str, &str)], body: &[u8]) -> io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} \r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
    for (name, value) in headers {
        head += &format!("{name}: {value}\r\n");
    }
    head += "\r\n";
    to.write_all(head.as_bytes())?;
    to.write_all(body)
}

/// A request on its way to the app on a port of this computer.
pub struct Forward<'a> {
    pub port: u16,
    pub path: &'a str,
    /// What the host says, in place of whatever the caller says under the same names.
    pub says: &'a [(&'a str, &'a str)],
    /// What the caller says that the app shouldn't hear.
    pub drops: &'a [&'a str],
    /// Whether it may become a WebSocket.
    pub upgrades: bool,
    /// How the cookies begin that are the host's own, so that the app can't set one.
    pub guards: Option<&'a str>,
    /// A header of the host's own with each answer. It comes last, so that it holds over the app's.
    pub adds: Option<(&'a str, &'a str)>,
}

/// Passes one request on, and whatever comes back. Bodies stream both ways. What comes after the request goes
/// nowhere, unless the app agreed to talk something else from then on.
pub fn forward(head: &Head, mut from: BufReader<&Stream>, to: &Forward) -> io::Result<()> {
    let client = *from.get_ref();
    let Ok(server) = TcpStream::connect(("127.0.0.1", to.port)) else {
        return answer(client, 503, &[], b"it isn't running any more");
    };
    let upgrade = head.get("upgrade").filter(|_| to.upgrades);
    let chunked = head.is_chunked();
    let mut out = format!("{} {} HTTP/1.1\r\n", head.method, to.path);
    for (name, value) in to.says {
        out += &format!("{name}: {value}\r\n");
    }
    for (name, value) in &head.headers {
        // The rest is about this hop.
        let ours = ["connection", "keep-alive", "upgrade"].contains(&name.as_str()) || (chunked && name == "content-length") || to.says.iter().any(|(n, _)| n == name);
        if !ours && !to.drops.contains(&name.as_str()) {
            out += &format!("{name}: {value}\r\n");
        }
    }
    match upgrade {
        Some(what) => out += &format!("upgrade: {what}\r\nconnection: upgrade\r\n\r\n"),
        None => out += "connection: close\r\n\r\n",
    }
    (&server).write_all(out.as_bytes())?;
    client.patience(None)?;
    thread::scope(|scope| {
        let (agreed, agrees) = mpsc::channel();
        let server = &server;
        scope.spawn(move || {
            let mut piece = vec![0; 1 << 16];
            let mut body = head.stream(&mut from);
            loop {
                let sent = match body.read(&mut piece) {
                    Ok(0) => break,
                    Ok(n) if chunked => write!(&*server, "{n:x}\r\n").and_then(|()| (&*server).write_all(&piece[..n])).and_then(|()| (&*server).write_all(b"\r\n")),
                    Ok(n) => (&*server).write_all(&piece[..n]),
                    Err(_) => return hang_up(server),
                };
                // The app wants no more of it, but may still have an answer.
                if sent.is_err() {
                    return;
                }
            }
            if chunked && (&*server).write_all(b"0\r\n\r\n").is_err() {
                return;
            }
            // Someone who goes before the app has agreed is noticed here, and not only afterwards.
            if !from.fill_buf().is_ok_and(|more| !more.is_empty()) {
                return hang_up(server);
            }
            let agreed = upgrade.is_some() && agrees.recv().unwrap_or(false);
            while let Ok(n @ 1..) = from.read(&mut piece) {
                if agreed && (&*server).write_all(&piece[..n]).is_err() {
                    return;
                }
            }
            // Whoever asked has gone, for example with its tab or because it gave up, so the app needn't go on.
            hang_up(server);
        });
        let (mut back, mut first, mut line) = (BufReader::new(server), Vec::new(), Vec::new());
        while matches!(back.read_until(b'\n', &mut line), Ok(1..)) {
            if line == b"\r\n" && let Some((name, value)) = to.adds {
                first.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
            }
            if !to.guards.is_some_and(|ours| sets(&line, ours)) {
                first.extend_from_slice(&line);
            }
            if line == b"\r\n" {
                break;
            }
            line.clear();
        }
        let _ = agreed.send(first.starts_with(b"HTTP/1.1 101"));
        if first.is_empty() {
            let _ = answer(client, 502, &[], b"it stopped before it answered");
        } else if (&*client).write_all(&first).is_ok() {
            let _ = io::copy(&mut back, &mut &*client);
        }
        // Ends the copy the other way as well.
        client.end();
        let _ = server.shutdown(Shutdown::Both);
    });
    Ok(())
}

/// Whether a line of an answer sets a cookie that begins like this.
fn sets(line: &[u8], cookie: &str) -> bool {
    let line = String::from_utf8_lossy(line).to_ascii_lowercase();
    line.split_once(':').is_some_and(|(name, value)| name.trim() == "set-cookie" && value.trim_start().starts_with(&cookie.to_ascii_lowercase()))
}

/// Has a connection end with a reset. workerd takes the usual end for no more than the end of the request, and
/// would go on with its answer.
fn hang_up(s: &TcpStream) {
    let now = libc::linger { l_onoff: 1, l_linger: 0 };
    // SAFETY: now is live, and its size is what's passed.
    unsafe { libc::setsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_LINGER, (&raw const now).cast(), size_of_val(&now) as libc::socklen_t) };
    // Only wakes who still reads. The reset goes out when the last of this connection is dropped.
    let _ = s.shutdown(Shutdown::Read);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_that_says_how_it_ends_is_cut_off_without_that() {
        /// Gives a few bytes at a time.
        struct Slow<'a>(&'a [u8], usize);
        impl Read for Slow<'_> {
            fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
                let n = self.1.min(into.len()).min(self.0.len());
                into[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        for step in [1, 2, 3, 5, 100] {
            let read = |text: &str| {
                let mut all = String::new();
                Whole { from: Slow(text.as_bytes(), step), end: b"END".into(), held: Vec::new(), over: false }.read_to_string(&mut all).map(|_| all).map_err(|e| e.kind())
            };
            assert_eq!((read("helloEND").unwrap(), read("END").unwrap(), read("ENDENENDEND").unwrap()), ("hello".into(), String::new(), "ENDENEND".into()));
            for cut in ["", "hello", "helloEN", "helloENDx"] {
                assert_eq!(read(cut).unwrap_err(), io::ErrorKind::UnexpectedEof, "{cut} by {step}");
            }
        }
        let head = |lines: &str| Head::read(&mut format!("PUT / HTTP/1.1\r\n{lines}\r\n").as_bytes()).unwrap();
        assert!(head("").whole(io::empty()).is_err() && head("Cell-End: \r\n").whole(io::empty()).is_err() && head("Cell-End: x\r\n").whole(io::empty()).is_ok());
    }

    #[test]
    fn a_body_comes_in_whole_or_not_at_all() {
        let read = |text: &str| {
            let mut from = text.as_bytes();
            let head = Head::read(&mut from).unwrap();
            let mut body = String::new();
            head.stream(from).read_to_string(&mut body).map(|_| body).map_err(|e| e.kind())
        };
        assert_eq!(read("PUT / HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello, more").unwrap(), "hello");
        assert_eq!(read("PUT / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n1;x=y\r\n!\r\n0\r\n\r\n").unwrap(), "hello!");
        assert_eq!(read("PUT / HTTP/1.1\r\n\r\n").unwrap(), "");
        for cut in ["Content-Length: 5\r\n\r\nhel", "Transfer-Encoding: chunked\r\n\r\n5\r\nhel", "Transfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n"] {
            assert_eq!(read(&format!("PUT / HTTP/1.1\r\n{cut}")), Err(io::ErrorKind::UnexpectedEof), "{cut}");
        }
    }

    #[test]
    fn a_request_that_can_be_read_in_two_ways_isn_t_plain() {
        let plain = |text: &str| Head::read(&mut format!("{text}\r\n\r\n").as_bytes()).unwrap().is_plain();
        for good in ["GET / HTTP/1.1", "POST / HTTP/1.1\r\nContent-Length: 5", "POST / HTTP/1.1\r\nTransfer-Encoding: Chunked\r\nX: a\tb"] {
            assert!(plain(good), "{good}");
        }
        for bad in [
            "GET / HTTP/1.0", "GET /a b HTTP/1.1", "GET  / HTTP/1.1", "G(T / HTTP/1.1", "GET / HTTP/1.1\nHost: a", "GET / HTTP/1.1\r\nHost : a", "GET / HTTP/1.1\r\nX: a\r\n more: b", "GET / HTTP/1.1\r\nnothing",
            "GET / HTTP/1.1\r\nX: a\rb", "POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 5", "POST / HTTP/1.1\r\nContent-Length: 5\r\nTransfer-Encoding: chunked", "POST / HTTP/1.1\r\nContent-Length: +5",
            "POST / HTTP/1.1\r\nTransfer-Encoding: gzip, chunked", "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding: chunked",
        ] {
            assert!(!plain(bad), "{bad}");
        }
    }

    #[test]
    fn what_comes_after_a_request_isn_t_passed_on_with_it() {
        let app = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = app.local_addr().unwrap().port();
        let hears = thread::spawn(move || {
            let mut all = Vec::new();
            for answer in ["HTTP/1.1 200 \r\n\r\nyes", "HTTP/1.1 200 \r\n\r\nyes", "HTTP/1.1 101 \r\n\r\n"] {
                let (mut s, _) = app.accept().unwrap();
                s.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
                let (mut text, mut piece) = (String::new(), [0; 4096]);
                while let Ok(n @ 1..) = s.read(&mut piece) {
                    text += std::str::from_utf8(&piece[..n]).unwrap();
                }
                s.write_all(answer.as_bytes()).unwrap();
                while let Ok(n @ 1..) = s.read(&mut piece) {
                    text += std::str::from_utf8(&piece[..n]).unwrap();
                }
                all.push(text);
            }
            all
        });
        let more = "GET /other HTTP/1.1\r\n\r\n";
        for request in ["POST / HTTP/1.1\r\nContent-Length: 2\r\n\r\nhi", "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n0\r\n\r\n", "GET / HTTP/1.1\r\nUpgrade: websocket\r\n\r\n"] {
            let (mut client, ours) = UnixStream::pair().unwrap();
            client.write_all(format!("{request}{more}").as_bytes()).unwrap();
            let answers = thread::spawn(move || {
                let mut said = [0; 12];
                client.read_exact(&mut said).unwrap();
                thread::sleep(Duration::from_millis(100));
                drop(client);
                String::from_utf8(said.to_vec()).unwrap()
            });
            let s = Stream::Unix(ours);
            let mut from = BufReader::new(&s);
            let head = Head::read(&mut from).unwrap();
            forward(&head, from, &Forward { port, path: "/", says: &[], drops: &[], upgrades: true, guards: None, adds: None }).unwrap();
            assert!(answers.join().unwrap().starts_with("HTTP/1.1 "));
        }
        let heard = hears.join().unwrap();
        assert!(heard[0].ends_with("\r\n\r\nhi"), "{}", heard[0]);
        assert!(heard[1].ends_with("2\r\nhi\r\n0\r\n\r\n"), "{}", heard[1]);
        assert!(heard[2].ends_with(more), "after both agreed, the rest goes on: {}", heard[2]);
    }
}
