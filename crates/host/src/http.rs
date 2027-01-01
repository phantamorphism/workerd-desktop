//! The little of HTTP/1.1 that Cell speaks itself. Each connection carries one request, and what's
//! passed on to an app goes byte for byte.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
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
}

impl Head {
    pub fn read(from: &mut impl BufRead) -> io::Result<Self> {
        let mut from = from.take(LONGEST);
        let mut line = String::new();
        from.read_line(&mut line)?;
        let mut words = line.split(' ');
        let (method, target) = (words.next().unwrap_or("").to_owned(), words.next().unwrap_or("").to_owned());
        let mut headers = Vec::new();
        loop {
            let mut header = String::new();
            if from.read_line(&mut header)? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            if header == "\r\n" {
                return Ok(Self { method, target, headers });
            }
            if let Some((name, value)) = header.split_once(':') {
                headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
            }
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// Every header, with its name in lower case.
    pub fn all(&self) -> impl Iterator<Item = (&str, &str)> {
        self.headers.iter().map(|(name, value)| (name.as_str(), value.as_str()))
    }

    /// The body as it comes in, however long it is.
    pub fn stream<R: BufRead>(&self, from: R) -> Body<R> {
        let chunked = self.get("transfer-encoding").is_some_and(|t| t.eq_ignore_ascii_case("chunked"));
        Body { from, left: self.get("content-length").and_then(|l| l.parse().ok()).unwrap_or(0), chunked, first: true }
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
}

/// Passes one request on, and whatever comes back. Bodies stream both ways.
pub fn forward(head: &Head, mut from: BufReader<&Stream>, to: &Forward) -> io::Result<()> {
    let client = *from.get_ref();
    let Ok(server) = TcpStream::connect(("127.0.0.1", to.port)) else {
        return answer(client, 503, &[], b"it isn't running any more");
    };
    let upgrade = head.get("upgrade").filter(|_| to.upgrades);
    let mut out = format!("{} {} HTTP/1.1\r\n", head.method, to.path);
    for (name, value) in to.says {
        out += &format!("{name}: {value}\r\n");
    }
    for (name, value) in &head.headers {
        // The rest is about this hop.
        let ours = ["connection", "keep-alive", "upgrade"].contains(&name.as_str()) || to.says.iter().any(|(n, _)| n == name);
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
        scope.spawn(|| {
            let mut piece = vec![0; 1 << 16];
            while let Ok(n @ 1..) = from.read(&mut piece) {
                // The app wants no more of it, but may still have an answer.
                if (&server).write_all(&piece[..n]).is_err() {
                    return;
                }
            }
            // Whoever asked has gone, for example with its tab or because it gave up, so the app needn't go on.
            hang_up(&server);
        });
        let sent = io::copy(&mut &server, &mut &*client);
        if matches!(sent, Ok(0)) {
            let _ = answer(client, 502, &[], b"it stopped before it answered");
        }
        // Ends the copy the other way as well.
        client.end();
        let _ = server.shutdown(Shutdown::Both);
    });
    Ok(())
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
}
