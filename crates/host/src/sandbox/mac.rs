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
