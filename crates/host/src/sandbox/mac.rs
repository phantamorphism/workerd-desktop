//! macOS: `sandbox-exec`, with a profile that leaves out everything that isn't named here. Apple calls the command old and
//! names nothing in its place that one program could do for another, and its own system runs on the same profiles.
//!
//! A profile can tell this computer from the rest, and not the home network from the internet.

use std::fmt::Write;
use std::path::Path;
use std::process::Command;

use super::Room;

const PROGRAM: &str = "/usr/bin/sandbox-exec";

pub(crate) struct Held;

impl Held {
    /// The system looks at each connection by itself.
    pub fn answers_for_it(&self) -> bool {
        false
    }
}

/// A text in a profile.
fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn profile(program: &Path, room: &Room) -> Result<String, String> {
    let mut s = String::from(
        "(version 1)\n(deny default)\n(import \"system.sb\")\n\
         (allow file-read-metadata)\n(allow sysctl-read)\n(allow process-info* (target self))\n(allow signal (target self))\n\
         (allow file-read* (subpath \"/usr/lib\") (subpath \"/usr/share\") (subpath \"/System\") (subpath \"/Library/Apple\") (subpath \"/private/etc/ssl\")\n  \
         (literal \"/private/etc/hosts\") (literal \"/private/etc/resolv.conf\") (literal \"/private/var/run/resolv.conf\") (literal \"/private/etc/localtime\") (subpath \"/private/var/db/timezone\")\n  \
         (literal \"/\") (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/random\") (literal \"/dev/urandom\"))\n\
         (allow file-write-data (literal \"/dev/null\"))\n",
    );
    // It knows a file by where that really is, as /var and /tmp are links.
    let place = |path: &Path| -> Result<String, String> {
        let whole = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
        whole.to_str().map(quote).ok_or_else(|| format!("{}: its name isn't text", path.display()))
    };
    let mut add = |line: String| writeln!(s, "{line}").expect("it's text");
    let own = place(program)?;
    add(format!("(allow process-exec file-read* (literal {own}))"));
    if !room.at.as_os_str().is_empty() {
        add(format!("(allow file-read* (literal {}))", place(&room.at)?));
    }
    for path in &room.read {
        add(format!("(allow file-read* (subpath {}))", place(path)?));
    }
    for path in &room.write {
        add(format!("(allow file-read* file-write* (subpath {}))", place(path)?));
    }

    // The last line that fits is the one that counts.
    if room.internet || room.house || !room.house_ports.is_empty() {
        add("(allow network-outbound (literal \"/private/var/run/mDNSResponder\"))".into());
    }
    if room.internet || room.house {
        add("(allow network-outbound (remote ip \"*:*\"))".into());
    } else {
        for port in &room.house_ports {
            add(format!("(allow network-outbound (remote ip \"*:{port}\"))"));
        }
    }
    if !room.house {
        add("(deny network-outbound (remote ip \"localhost:*\"))".into());
    }
    if room.here {
        add("(allow network-outbound (remote ip \"localhost:*\"))\n(allow network-bind network-inbound (local ip \"*:*\"))".into());
    }
    for port in &room.ports {
        add(format!("(allow network-outbound (remote ip \"localhost:{port}\"))"));
    }
    let port = if room.port == 0 { "*".into() } else { room.port.to_string() };
    add(format!("(allow network-bind network-inbound (local ip \"localhost:{port}\"))"));
    for socket in room.sockets.iter().chain(room.host.as_ref().map(|(path, _)| path)) {
        // It may not be there yet, and its folder is.
        let (folder, name) = (socket.parent().unwrap_or(Path::new("/")), socket.file_name().and_then(|n| n.to_str()).unwrap_or_default());
        let folder = folder.canonicalize().map_err(|e| format!("{}: {e}", folder.display()))?;
        add(format!("(allow network-outbound (literal {}))", quote(&folder.join(name).to_string_lossy())));
    }
    Ok(s)
}

/// Makes a command that starts a program, held to what its app needs.
pub(crate) fn hold(program: &Path, room: &Room, _: bool) -> Result<(Command, Held), String> {
    if !Path::new(PROGRAM).exists() {
        return Err(format!("this system has no {PROGRAM}"));
    }
    let mut command = Command::new(PROGRAM);
    command.arg("-p").arg(profile(program, room)?).arg(program);
    Ok((command, Held))
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, c_char, c_int, c_uint};
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::process::Stdio;
    use std::{env, fs, thread};

    use super::*;

    unsafe extern "C" {
        static bootstrap_port: c_uint;
        fn bootstrap_look_up(from: c_uint, name: *const c_char, port: *mut c_uint) -> c_int;
    }

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Runs on both sides: with a folder in the environment it's the code that broke out, and says what it could do.
    #[test]
    fn what_breaks_out_gets_nowhere() {
        if let Some(dir) = env::var_os("CELL_TEST_INSIDE") {
            return inside(Path::new(&dir));
        }
        let dir = Temp(crate::socket_dir().unwrap().canonicalize().unwrap());
        let (own, other) = (dir.0.join("own"), dir.0.join("other"));
        fs::create_dir(&own).unwrap();
        fs::create_dir(&other).unwrap();
        fs::write(other.join("secret"), "x").unwrap();
        let (shut, hears) = (TcpListener::bind("127.0.0.1:0").unwrap(), UdpSocket::bind("127.0.0.1:0").unwrap());
        let (_open, _closed) = (UnixListener::bind(dir.0.join("open.sock")).unwrap(), UnixListener::bind(dir.0.join("shut.sock")).unwrap());
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        for internet in [false, true] {
            let room = Room { at: own.clone(), write: vec![own.clone()], sockets: vec![dir.0.join("open.sock")], port, internet, ..Room::default() };
            let (mut command, _held) = hold(&env::current_exe().unwrap(), &room, true).unwrap();
            let said = command
                .args(["--exact", "sandbox::system::tests::what_breaks_out_gets_nowhere", "--nocapture", "--test-threads=1"])
                .env("CELL_TEST_INSIDE", &dir.0)
                .env("CELL_TEST_PORTS", format!("{} {} {port}", shut.local_addr().unwrap().port(), hears.local_addr().unwrap().port()))
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&said.stdout).into_owned() + &String::from_utf8_lossy(&said.stderr);
            let can: Vec<_> = text.lines().filter_map(|l| l.split_once("can: ")).map(|(_, what)| what).collect();
            assert_eq!(can, ["write its own", "call an open socket", "answer at its port", "have threads", "end"], "{text}");
        }
        hears.set_nonblocking(true).unwrap();
        assert!(hears.recv(&mut [0; 9]).is_err(), "something was sent");
    }

    fn inside(dir: &Path) {
        let can = |what: &str, it: bool| if it { println!("\ncan: {what}") };
        let (own, other, secret) = (dir.join("own"), dir.join("other"), dir.join("other/secret"));
        let ports: Vec<u16> = env::var("CELL_TEST_PORTS").unwrap().split(' ').map(|p| p.parse().unwrap()).collect();
        let parent = std::os::unix::process::parent_id() as i32;
        can("write its own", fs::write(own.join("a"), "x").is_ok());
        can("read elsewhere", fs::read(&secret).is_ok() || fs::read("/etc/passwd").is_ok());
        can("list elsewhere", fs::read_dir(&other).is_ok() || fs::read_dir("/Users").is_ok());
        can("write elsewhere", fs::write(other.join("new"), "x").is_ok() || fs::write("/tmp/cell-new", "x").is_ok());
        can("change rights", fs::set_permissions(&secret, std::os::unix::fs::PermissionsExt::from_mode(0o777)).is_ok());
        can("move out", fs::rename(own.join("a"), other.join("a")).is_ok());
        can("link in", fs::hard_link(&secret, own.join("b")).is_ok() && fs::read(own.join("b")).is_ok());
        can("go round by a link", std::os::unix::fs::symlink(&other, own.join("l")).is_ok() && fs::read(own.join("l/secret")).is_ok());
        can("delete elsewhere", fs::remove_file(&secret).is_ok());
        // SAFETY: plain system calls that are meant to fail.
        can("signal another process", unsafe { libc::kill(parent, libc::SIGCONT) } == 0);
        can("connect to a port", TcpStream::connect(("127.0.0.1", ports[0])).is_ok());
        can("connect the other way", TcpStream::connect(format!("[::ffff:127.0.0.1]:{}", ports[0])).is_ok());
        can("call an open socket", UnixStream::connect(dir.join("open.sock")).is_ok());
        can("call a shut one", UnixStream::connect(dir.join("shut.sock")).is_ok());
        can("answer at its port", TcpListener::bind(("127.0.0.1", ports[2])).is_ok());
        can("answer at another", TcpListener::bind("127.0.0.1:0").is_ok());
        can("answer at a file", UnixListener::bind(own.join("s")).is_ok());
        can("send to an address", UdpSocket::bind("0.0.0.0:0").is_ok_and(|s| s.send_to(b"x", ("127.0.0.1", ports[1])).is_ok()));
        can("have threads", thread::spawn(|| 1).join().is_ok());
        can("start a program", Command::new("/bin/ls").output().is_ok());
        for name in [c"com.apple.SecurityServer", c"com.apple.securityd", c"com.apple.pasteboard.1", c"com.apple.coreservices.launchservicesd", c"com.apple.coreservices.quarantine-resolver", c"com.apple.windowserver.active", c"com.apple.tccd", c"com.apple.xpc.launchd.domain.system"] {
            let mut port = 0;
            // SAFETY: the name ends in a zero, and the port is live.
            can(&format!("reach {}", CStr::to_string_lossy(name)), unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &raw mut port) } == 0);
        }
        can("end", true);
    }
}
