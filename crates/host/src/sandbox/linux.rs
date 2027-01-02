//! Linux: Landlock keeps the files, a seccomp filter leaves out all that workerd has no use for, and each connection
//! that it makes goes through a gate here, which makes that connection itself. So there's nothing to change between
//! looking at an address and using it. None of it needs rights that a normal user doesn't have.

use std::ffi::CString;
use std::fs;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::mem::{offset_of, size_of};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::{self, JoinHandle};

use libc::{c_int, c_long, c_uint, c_void, sock_filter};

use super::Room;

#[cfg(target_arch = "x86_64")]
const ARCH: u32 = 0xc000_003e;
#[cfg(target_arch = "aarch64")]
const ARCH: u32 = 0xc000_00b7;

/// A system call's answer, as an error if it is one.
fn sys(n: c_long) -> io::Result<c_long> {
    if n < 0 { Err(io::Error::last_os_error()) } else { Ok(n) }
}

// --- Files ---

const EXECUTE: u64 = 1;
const WRITE_FILE: u64 = 1 << 1;
const READ_FILE: u64 = 1 << 2;
const READ_DIR: u64 = 1 << 3;
const TRUNCATE: u64 = 1 << 14;
const IOCTL_DEV: u64 = 1 << 15;
const READ: u64 = EXECUTE | READ_FILE | READ_DIR;
/// What can be done to a file, and not only to a folder.
const OF_FILES: u64 = EXECUTE | WRITE_FILE | READ_FILE | TRUNCATE | IOCTL_DEV;
/// Devices, sockets and pipes that it could make in a folder. It has no use for any.
const SPECIAL: u64 = 1 << 6 | 1 << 9 | 1 << 10 | 1 << 11;

#[repr(C)]
struct Ruleset {
    files: u64,
    ports: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct Beneath {
    allowed: u64,
    parent: c_int,
}

/// What of Landlock this system has. Zero if it has none.
fn landlock() -> c_long {
    // SAFETY: with no ruleset and this flag it only answers with a number.
    unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<c_void>(), 0, 1) }.max(0)
}

/// Every right over files that this version knows.
fn all_rights(version: c_long) -> u64 {
    match version {
        ..=2 => TRUNCATE - 1,
        3 | 4 => IOCTL_DEV - 1,
        _ => (IOCTL_DEV << 1) - 1,
    }
}

/// What everything that runs on Linux reads: its libraries, certificates, the clock's zones and how names are looked up.
/// It's the same for everyone on this computer, with nothing of the person who uses it.
fn of_the_system() -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = [
        "/usr", "/lib", "/lib32", "/lib64", "/nix/store", "/run/current-system/sw/lib", "/var/lib/ca-certificates",
        "/dev/null", "/dev/zero", "/dev/urandom", "/dev/random",
        "/proc/meminfo", "/proc/cpuinfo", "/proc/stat", "/proc/filesystems", "/proc/sys/vm", "/sys/devices/system", "/sys/fs/cgroup", "/sys/kernel/mm/transparent_hugepage",
    ].map(PathBuf::from).into();
    // SAFETY: it only answers.
    if unsafe { libc::geteuid() } == 0 {
        // Root can read secrets there.
        all.extend(
            ["ssl", "pki", "ca-certificates", "ld.so.cache", "ld.so.conf", "ld.so.conf.d", "resolv.conf", "hosts", "host.conf", "nsswitch.conf", "gai.conf", "services", "protocols", "localtime"]
                .map(|name| Path::new("/etc").join(name)),
        );
    } else {
        // Whoever changes one of these files puts another in its place, so only the folder keeps up with that.
        all.push("/etc".into());
    }
    // Often a link into a folder of whatever looks after the network.
    all.extend(fs::canonicalize("/etc/resolv.conf").ok().filter(|f| !f.starts_with("/etc")).and_then(|f| f.parent().map(Path::to_owned)));
    all
}

fn allow(ruleset: &OwnedFd, path: &Path, rights: u64) -> io::Result<()> {
    let named = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: a plain system call with a path that ends in a zero, and then this alone has the descriptor.
    let at = unsafe { OwnedFd::from_raw_fd(sys(libc::open(named.as_ptr(), libc::O_PATH | libc::O_CLOEXEC).into())? as RawFd) };
    let rights = if path.is_dir() { rights } else { rights & OF_FILES };
    let rule = Beneath { allowed: rights, parent: at.as_raw_fd() };
    // SAFETY: the rule is live, and both descriptors are open.
    sys(unsafe { libc::syscall(libc::SYS_landlock_add_rule, ruleset.as_raw_fd(), 1, &raw const rule, 0) }).map(drop)
}

/// The rules for an app's files, ready for a process to be held to them.
fn files(program: &Path, room: &Room) -> Result<OwnedFd, String> {
    let version = landlock();
    if version == 0 {
        return Err("this system has no Landlock, or it's switched off".into());
    }
    // workerd puts files from one of its folders into another, and the first version forbids that to everyone.
    if version == 1 {
        return Err("this needs Linux 5.19 or later".into());
    }
    let all = all_rights(version);
    // Since version 6: no signal to other programs, and no abstract socket of theirs.
    let rules = Ruleset { files: all, ports: 0, scoped: if version >= 6 { 3 } else { 0 } };
    let size = match version {
        ..=3 => 8,
        4 | 5 => 16,
        _ => size_of::<Ruleset>(),
    };
    // SAFETY: the rules are live and at least as long as it's told, and then this alone has the descriptor.
    let set = unsafe {
        let fd = sys(libc::syscall(libc::SYS_landlock_create_ruleset, &raw const rules, size, 0)).map_err(|e| format!("Landlock: {e}"))?;
        OwnedFd::from_raw_fd(fd as RawFd)
    };
    for path in of_the_system() {
        // Every system lacks some of them.
        let _ = allow(&set, &path, READ);
    }
    let fail = |path: &Path, e| format!("{}: {e}", path.display());
    for path in room.read.iter().map(PathBuf::as_path).chain([program]) {
        allow(&set, path, READ).map_err(|e| fail(path, e))?;
    }
    for path in &room.write {
        allow(&set, path, all & !(EXECUTE | SPECIAL | IOCTL_DEV)).map_err(|e| fail(path, e))?;
    }
    Ok(set)
}

// --- System calls ---

/// What workerd uses, and what its libraries may use on another system than the ones this was tried on. Opening files is
/// Landlock's to judge. Left out is what reaches further than that: other processes, changing who owns or may read a
/// file by its path, mounts, keys, loading things into the kernel, and ways around a gate such as io_uring.
const PLAIN: &[c_long] = &[
    libc::SYS_read, libc::SYS_write, libc::SYS_readv, libc::SYS_writev, libc::SYS_pread64, libc::SYS_pwrite64, libc::SYS_preadv, libc::SYS_pwritev, libc::SYS_preadv2, libc::SYS_pwritev2,
    libc::SYS_close, libc::SYS_close_range, libc::SYS_lseek, libc::SYS_openat, libc::SYS_openat2, libc::SYS_fstat, libc::SYS_newfstatat, libc::SYS_statx, libc::SYS_faccessat, libc::SYS_faccessat2,
    libc::SYS_readlinkat, libc::SYS_getdents64, libc::SYS_getcwd, libc::SYS_chdir, libc::SYS_fchdir, libc::SYS_mkdirat, libc::SYS_unlinkat, libc::SYS_renameat, libc::SYS_renameat2, libc::SYS_linkat,
    libc::SYS_symlinkat, libc::SYS_ftruncate, libc::SYS_fallocate, libc::SYS_fsync, libc::SYS_fdatasync, libc::SYS_sync_file_range, libc::SYS_fadvise64, libc::SYS_readahead,
    libc::SYS_copy_file_range, libc::SYS_sendfile, libc::SYS_splice, libc::SYS_tee, libc::SYS_flock, libc::SYS_fchmod, libc::SYS_fchown, libc::SYS_umask, libc::SYS_statfs, libc::SYS_fstatfs,
    libc::SYS_dup, libc::SYS_dup3, libc::SYS_pipe2, libc::SYS_ppoll, libc::SYS_pselect6, libc::SYS_epoll_create1, libc::SYS_epoll_ctl, libc::SYS_epoll_pwait, libc::SYS_epoll_pwait2,
    libc::SYS_eventfd2, libc::SYS_signalfd4, libc::SYS_timerfd_create, libc::SYS_timerfd_settime, libc::SYS_timerfd_gettime, libc::SYS_memfd_create,
    libc::SYS_mmap, libc::SYS_munmap, libc::SYS_mprotect, libc::SYS_mremap, libc::SYS_madvise, libc::SYS_msync, libc::SYS_mincore, libc::SYS_mlock, libc::SYS_mlock2, libc::SYS_munlock, libc::SYS_brk,
    libc::SYS_membarrier, libc::SYS_pkey_alloc, libc::SYS_pkey_free, libc::SYS_pkey_mprotect, libc::SYS_mseal,
    libc::SYS_futex, libc::SYS_futex_waitv, libc::SYS_set_robust_list, libc::SYS_set_tid_address, libc::SYS_rseq, libc::SYS_sched_yield, libc::SYS_sched_getaffinity, libc::SYS_sched_getscheduler,
    libc::SYS_sched_getparam, libc::SYS_sched_get_priority_max, libc::SYS_sched_get_priority_min, libc::SYS_getpriority, libc::SYS_getcpu,
    libc::SYS_exit, libc::SYS_exit_group, libc::SYS_wait4, libc::SYS_waitid, libc::SYS_execve,
    libc::SYS_getpid, libc::SYS_gettid, libc::SYS_getppid, libc::SYS_getuid, libc::SYS_geteuid, libc::SYS_getgid, libc::SYS_getegid, libc::SYS_getresuid, libc::SYS_getresgid, libc::SYS_getgroups,
    libc::SYS_getpgid, libc::SYS_getsid, libc::SYS_uname, libc::SYS_sysinfo, libc::SYS_getrusage, libc::SYS_times, libc::SYS_getrandom, libc::SYS_prctl,
    libc::SYS_clock_gettime, libc::SYS_clock_getres, libc::SYS_clock_nanosleep, libc::SYS_nanosleep, libc::SYS_gettimeofday, libc::SYS_setitimer, libc::SYS_getitimer,
    libc::SYS_timer_create, libc::SYS_timer_settime, libc::SYS_timer_gettime, libc::SYS_timer_getoverrun, libc::SYS_timer_delete,
    libc::SYS_rt_sigaction, libc::SYS_rt_sigprocmask, libc::SYS_rt_sigreturn, libc::SYS_rt_sigpending, libc::SYS_rt_sigtimedwait, libc::SYS_rt_sigsuspend, libc::SYS_sigaltstack, libc::SYS_restart_syscall,
    libc::SYS_socketpair, libc::SYS_listen, libc::SYS_accept, libc::SYS_accept4, libc::SYS_getsockname, libc::SYS_getpeername, libc::SYS_getsockopt, libc::SYS_setsockopt, libc::SYS_shutdown,
    libc::SYS_recvfrom, libc::SYS_recvmsg, libc::SYS_recvmmsg,
    // The older names of some of these, which newer processors never had.
    #[cfg(target_arch = "x86_64")]
    libc::SYS_open,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_creat,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_stat,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_lstat,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_access,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_readlink,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_getdents,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_mkdir,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_rmdir,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_unlink,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_rename,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_link,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_symlink,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_dup2,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_pipe,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_poll,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_select,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_epoll_create,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_epoll_wait,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_eventfd,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_signalfd,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_getpgrp,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_getrlimit,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_time,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_alarm,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_pause,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_arch_prctl,
];

/// Flags of `clone` that give a process another view of the system.
const OTHER_VIEWS: u32 = (libc::CLONE_NEWNS | libc::CLONE_NEWCGROUP | libc::CLONE_NEWUTS | libc::CLONE_NEWIPC | libc::CLONE_NEWUSER | libc::CLONE_NEWPID | libc::CLONE_NEWNET) as u32;
/// What `ioctl` may be asked: whether it's a terminal, how much there is to read, and whether to wait for that.
const ASKS: [u32; 5] = [libc::TCGETS as u32, libc::FIONREAD as u32, libc::FIONBIO as u32, libc::FIOCLEX as u32, libc::FIONCLEX as u32];
/// What `fcntl` may not: have the kernel send signals about a file to whomever it names, or hold up who opens it.
const TELLS: [u32; 5] = [libc::F_SETOWN as u32, 10, 15, libc::F_NOTIFY as u32, libc::F_SETLEASE as u32];

struct Filter(Vec<sock_filter>);

/// Where in what the filter sees an argument is: the lower half, or the upper one.
const fn arg(n: usize, upper: bool) -> u32 {
    (offset_of!(libc::seccomp_data, args) + n * 8 + if upper { 4 } else { 0 }) as u32
}

impl Filter {
    fn add(&mut self, code: u32, k: u32, yes: u8, no: u8) {
        self.0.push(sock_filter { code: code as u16, jt: yes, jf: no, k });
    }
    fn load(&mut self, at: u32) {
        self.add(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, at, 0, 0);
    }
    fn answer(&mut self, how: u32) {
        self.add(libc::BPF_RET | libc::BPF_K, how, 0, 0);
    }
    fn refuse(&mut self, e: c_int) {
        self.answer(libc::SECCOMP_RET_ERRNO | e as u32);
    }
    /// If what's loaded is this, go on. Otherwise skip so many.
    fn is(&mut self, k: u32, otherwise: u8) {
        self.add(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, k, 0, otherwise);
    }
    /// What to do about one system call. What `then` adds has to end with an answer for every case.
    fn on(&mut self, nr: c_long, then: impl FnOnce(&mut Filter)) {
        let mut inner = Filter(Vec::new());
        then(&mut inner);
        self.is(nr as u32, inner.0.len().try_into().expect("it's short"));
        self.0.append(&mut inner.0);
    }
    /// Allows it if an argument is one of these, and refuses it otherwise.
    fn among(&mut self, n: usize, these: &[u32], e: c_int) {
        self.load(arg(n, false));
        for (i, k) in these.iter().enumerate() {
            self.add(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, *k, (these.len() - i) as u8, 0);
        }
        self.refuse(e);
        self.answer(libc::SECCOMP_RET_ALLOW);
    }
}

/// The filter for a process that has this id. Without a `gate`, what it connects to is nobody's to judge.
fn filter(gate: bool) -> Vec<sock_filter> {
    let allow = libc::SECCOMP_RET_ALLOW;
    let mut f = Filter(Vec::new());
    f.load(offset_of!(libc::seccomp_data, arch) as u32);
    f.is(ARCH, 1);
    f.add(libc::BPF_JMP | libc::BPF_JA, 1, 0, 0);
    f.answer(libc::SECCOMP_RET_KILL_PROCESS);
    f.load(offset_of!(libc::seccomp_data, nr) as u32);
    for &nr in PLAIN {
        f.is(nr as u32, 1);
        f.answer(allow);
    }
    let asks = if gate { libc::SECCOMP_RET_USER_NOTIF } else { allow };
    for nr in [libc::SYS_connect, libc::SYS_bind, libc::SYS_sendmmsg] {
        f.on(nr, |f| f.answer(asks));
    }
    // With an address, this is another way to reach someone.
    f.on(libc::SYS_sendto, |f| {
        f.load(arg(4, false));
        f.is(0, 3);
        f.load(arg(4, true));
        f.is(0, 1);
        f.answer(allow);
        f.refuse(libc::EPERM);
    });
    f.on(libc::SYS_socket, |f| {
        f.load(arg(1, false));
        f.add(libc::BPF_ALU | libc::BPF_AND | libc::BPF_K, 0xf, 0, 0);
        f.add(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, libc::SOCK_STREAM as u32, 2, 0);
        f.add(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, libc::SOCK_DGRAM as u32, 1, 0);
        f.refuse(libc::EPERM);
        f.among(0, &[libc::AF_UNIX as u32, libc::AF_INET as u32, libc::AF_INET6 as u32], libc::EAFNOSUPPORT);
    });
    // Threads, and no processes, which could go on when the app has stopped.
    f.on(libc::SYS_clone, |f| {
        f.load(arg(0, false));
        f.add(libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K, OTHER_VIEWS, 1, 0);
        f.add(libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K, libc::CLONE_THREAD as u32, 1, 0);
        f.refuse(libc::EPERM);
        f.answer(allow);
    });
    f.on(libc::SYS_ioctl, |f| f.among(1, &ASKS, libc::ENOTTY));
    f.on(libc::SYS_fcntl, |f| {
        f.load(arg(1, false));
        for (i, k) in TELLS.iter().enumerate() {
            f.add(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, *k, (TELLS.len() - i) as u8, 0);
        }
        f.answer(allow);
        f.refuse(libc::EPERM);
    });
    // The time of a file that's open, and not of one by its path.
    f.on(libc::SYS_utimensat, |f| {
        f.load(arg(1, false));
        f.is(0, 3);
        f.load(arg(1, true));
        f.is(0, 1);
        f.answer(allow);
        f.refuse(libc::EPERM);
    });
    // Zero is the process itself.
    f.on(libc::SYS_prlimit64, |f| f.among(0, &[0], libc::EPERM));
    // Filled in by the process, which alone knows its id.
    for nr in [libc::SYS_kill, libc::SYS_tgkill] {
        f.on(nr, |f| f.among(0, &[OWN], libc::EPERM));
    }
    f.refuse(libc::ENOSYS);
    f.0
}

/// Stands for the id of the process that a filter is for. No process has this one.
const OWN: u32 = 0x7fff_fff1;

// --- The gate ---

/// Holds a command to what its app needs. It's what `hold` gives back, and has to live until the command has started.
pub(crate) struct Held {
    gate: Option<JoinHandle<io::Result<()>>>,
}

impl Held {
    /// Whether whoever it connects to sees this process, and not that one.
    pub fn answers_for_it(&self) -> bool {
        self.gate.is_some()
    }
}

/// Makes a command that starts a program, held to what its app needs. `gate` is whether this system can judge what it
/// connects to.
pub(crate) fn hold(program: &Path, room: &Room, gate: bool) -> Result<(Command, Held), String> {
    let rules = files(program, room)?;
    let mut calls = filter(gate);
    let (asks, mut tells) = io::pipe().map_err(|e| e.to_string())?;
    let (mut hears, says) = io::pipe().map_err(|e| e.to_string())?;
    let mut command = Command::new(program);
    // SAFETY: between fork and exec this makes system calls and changes its own copy of the filter, and nothing else. All
    // that it uses lives as long as the command.
    unsafe {
        command.pre_exec(move || {
            let own = libc::getpid();
            calls.iter_mut().filter(|f| f.k == OWN).for_each(|f| f.k = own as u32);
            sys(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0).into())?;
            sys(libc::syscall(libc::SYS_landlock_restrict_self, rules.as_raw_fd(), 0))?;
            let program = libc::sock_fprog { len: calls.len() as u16, filter: calls.as_mut_ptr() };
            let set = |flags: libc::c_ulong| sys(libc::syscall(libc::SYS_seccomp, libc::SECCOMP_SET_MODE_FILTER, flags, &raw const program));
            if !gate {
                return set(0).map(drop);
            }
            let listener = libc::SECCOMP_FILTER_FLAG_NEW_LISTENER;
            // Without the second flag, which is from Linux 5.19, a signal can have a call asked for twice.
            let fd = set(listener | libc::SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV).or_else(|_| set(listener))? as i32;
            let mut said = [0; 8];
            said[..4].copy_from_slice(&own.to_ne_bytes());
            said[4..].copy_from_slice(&fd.to_ne_bytes());
            tells.write_all(&said)?;
            let mut heard = [0];
            hears.read_exact(&mut heard)?;
            // Closed at exec, like the pipes.
            if heard == *b"y" { Ok(()) } else { Err(io::Error::from_raw_os_error(libc::EPERM)) }
        });
    }
    let gate = gate.then(|| {
        let room = room.clone();
        thread::spawn(move || stand(asks, says, room))
    });
    Ok((command, Held { gate }))
}

fn stand(mut asks: PipeReader, mut says: PipeWriter, room: Room) -> io::Result<()> {
    let mut said = [0; 8];
    asks.read_exact(&mut said)?;
    let number = |at: usize| i32::from_ne_bytes(said[at..at + 4].try_into().expect("four bytes"));
    let (pid, fd) = (number(0), number(4));
    let gate = (|| {
        // SAFETY: plain system calls, and then this alone has each descriptor.
        let process = unsafe { OwnedFd::from_raw_fd(sys(libc::syscall(libc::SYS_pidfd_open, pid, 0))? as RawFd) };
        let listener = taken(&process, fd)?;
        Ok::<_, io::Error>(Gate { pid: pid as u32, process, listener, room })
    })();
    match gate {
        Ok(gate) => {
            says.write_all(b"y")?;
            drop((asks, says));
            gate.serve();
            Ok(())
        }
        Err(e) => {
            let _ = says.write_all(b"n");
            Err(e)
        }
    }
}

/// Another process's descriptor, as one of this one. Both are then the same open socket.
fn taken(process: &OwnedFd, fd: RawFd) -> io::Result<OwnedFd> {
    // SAFETY: as above.
    unsafe { Ok(OwnedFd::from_raw_fd(sys(libc::syscall(libc::SYS_pidfd_getfd, process.as_raw_fd(), fd, 0))? as RawFd)) }
}

struct Gate {
    pid: u32,
    process: OwnedFd,
    listener: OwnedFd,
    room: Room,
}

/// Reads or writes the memory of a process, all or nothing.
fn memory(pid: u32, at: u64, here: &mut [u8], write: bool) -> io::Result<()> {
    let (local, remote) = (
        libc::iovec { iov_base: here.as_mut_ptr().cast(), iov_len: here.len() },
        libc::iovec { iov_base: at as *mut c_void, iov_len: here.len() },
    );
    // SAFETY: `local` is the slice, and the kernel looks at what `remote` says in the other process.
    let n = unsafe {
        if write { libc::process_vm_writev(pid as i32, &raw const local, 1, &raw const remote, 1, 0) } else { libc::process_vm_readv(pid as i32, &raw const local, 1, &raw const remote, 1, 0) }
    };
    if sys(n as c_long)? as usize == here.len() { Ok(()) } else { Err(io::Error::from_raw_os_error(libc::EFAULT)) }
}

fn errno(e: c_int) -> io::Error {
    io::Error::from_raw_os_error(e)
}

/// An address as a program gives it, read once.
struct Given([u8; 128], usize);

enum Whom {
    At(SocketAddr),
    Socket(PathBuf),
    /// Lets go of whoever it was connected to.
    Nobody,
}

impl Given {
    fn read(pid: u32, at: u64, len: u64) -> io::Result<Self> {
        let mut all = [0; 128];
        let len = (len as u32 as usize).min(128);
        memory(pid, at, &mut all[..len], false)?;
        Ok(Self(all, len))
    }

    fn whom(&self) -> io::Result<Whom> {
        let given = &self.0[..self.1];
        let family = given.first_chunk::<2>().map(|b| c_int::from(u16::from_ne_bytes(*b)));
        let port = || Some(u16::from_be_bytes([*given.get(2)?, *given.get(3)?]));
        let bytes = |from: usize| given.get(from..);
        let whom = match family {
            Some(libc::AF_INET) => (|| Some(Whom::At((Ipv4Addr::from(*bytes(4)?.first_chunk::<4>()?), port()?).into())))(),
            Some(libc::AF_INET6) => (|| Some(Whom::At((Ipv6Addr::from(*bytes(8)?.first_chunk::<16>()?), port()?).into())))(),
            Some(libc::AF_UNIX) => {
                let name = &given[2..];
                let name = &name[..name.iter().position(|b| *b == 0).unwrap_or(name.len())];
                // One that starts with a zero isn't a file, and nobody here has such a one.
                (!name.is_empty()).then(|| Whom::Socket(std::ffi::OsString::from_vec(name.to_vec()).into()))
            }
            Some(libc::AF_UNSPEC) => Some(Whom::Nobody),
            _ => None,
        };
        whom.ok_or_else(|| errno(libc::EACCES))
    }

    fn connect(&self, socket: &OwnedFd) -> io::Result<()> {
        // SAFETY: the address is live and that long.
        sys(unsafe { libc::connect(socket.as_raw_fd(), self.0.as_ptr().cast(), self.1 as u32) }.into()).map(drop)
    }
}

impl Gate {
    /// Answers for as long as the process lives.
    fn serve(self) {
        let fd = self.listener.as_raw_fd();
        loop {
            let mut ready = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            // SAFETY: one live entry.
            let n = unsafe { libc::poll(&raw mut ready, 1, -1) };
            if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if n < 0 || ready.revents & libc::POLLIN == 0 {
                return;
            }
            // SAFETY: the kernel wants it empty, and fills it.
            let asked = unsafe {
                let mut asked: libc::seccomp_notif = std::mem::zeroed();
                if libc::ioctl(fd, libc::SECCOMP_IOCTL_NOTIF_RECV, &raw mut asked) != 0 {
                    continue;
                }
                asked
            };
            let done = self.judge(&asked);
            let (val, error) = match done {
                Ok(n) => (n, 0),
                Err(e) => (0, -e.raw_os_error().unwrap_or(libc::EACCES)),
            };
            let answer = libc::seccomp_notif_resp { id: asked.id, val, error, flags: 0 };
            // SAFETY: it's live. If whoever asked is gone by now, there's nobody to tell.
            unsafe { libc::ioctl(fd, libc::SECCOMP_IOCTL_NOTIF_SEND, &raw const answer) };
        }
    }

    fn judge(&self, asked: &libc::seccomp_notif) -> io::Result<i64> {
        let (pid, args) = (asked.pid, &asked.data.args);
        let socket = || taken(&self.process, args[0] as RawFd);
        match c_long::from(asked.data.nr) {
            libc::SYS_connect => {
                let to = Given::read(pid, args[1], args[2])?;
                match to.whom()? {
                    Whom::At(at) if !self.room.reaches(at) => Err(errno(if at.is_ipv6() { libc::ENETUNREACH } else { libc::EACCES })),
                    // As if nobody was there, which is what the libraries that look up names can deal with.
                    Whom::Socket(path) if !self.room.has_socket(&path) => Err(errno(libc::ECONNREFUSED)),
                    Whom::Socket(path) => {
                        let socket = socket()?;
                        to.connect(&socket)?;
                        if let Some((_, word)) = self.room.host.as_ref().filter(|(host, _)| *host == path) {
                            // The host sees this process, which says who it is for.
                            let said = super::introduce(self.pid, word);
                            // SAFETY: the text is live and that long. A new socket has room for it.
                            sys(unsafe { libc::send(socket.as_raw_fd(), said.as_ptr().cast(), said.len(), libc::MSG_NOSIGNAL) } as c_long)?;
                        }
                        Ok(0)
                    }
                    Whom::At(_) | Whom::Nobody => to.connect(&socket()?).map(|()| 0),
                }
            }
            libc::SYS_bind => {
                let at = Given::read(pid, args[1], args[2])?;
                match at.whom()? {
                    Whom::At(here) if self.room.listens(here) => {}
                    _ => return Err(errno(libc::EACCES)),
                }
                // SAFETY: the address is live and that long.
                sys(unsafe { libc::bind(socket()?.as_raw_fd(), at.0.as_ptr().cast(), at.1 as u32) }.into())
            }
            libc::SYS_sendmmsg => self.send(pid, &socket()?, args),
            _ => Err(errno(libc::ENOSYS)),
        }
    }

    /// Two questions to a name server at once, which is what looks up names. Each goes to whomever the socket is
    /// connected to.
    fn send(&self, pid: u32, socket: &OwnedFd, args: &[u64; 6]) -> io::Result<i64> {
        const EACH: usize = size_of::<libc::mmsghdr>();
        let mut sent = 0;
        for n in 0..(args[2] as c_uint).min(8) {
            let at = args[1] + u64::from(n) * EACH as u64;
            let mut raw = [0; EACH];
            memory(pid, at, &mut raw, false)?;
            // SAFETY: it's plain numbers, and as long as that.
            let asked: libc::mmsghdr = unsafe { std::ptr::read_unaligned(raw.as_ptr().cast()) };
            let asked = asked.msg_hdr;
            if !asked.msg_name.is_null() || !asked.msg_control.is_null() || asked.msg_iovlen as usize > 4 {
                return Err(errno(libc::EPERM));
            }
            let mut what = Vec::new();
            for i in 0..asked.msg_iovlen as usize {
                let mut raw = [0; size_of::<libc::iovec>()];
                memory(pid, asked.msg_iov as u64 + (i * raw.len()) as u64, &mut raw, false)?;
                // SAFETY: as above.
                let part: libc::iovec = unsafe { std::ptr::read_unaligned(raw.as_ptr().cast()) };
                let from = what.len();
                if from + part.iov_len.min(1 << 16) > 1 << 16 || part.iov_len > 1 << 16 {
                    return Err(errno(libc::EMSGSIZE));
                }
                what.resize(from + part.iov_len, 0);
                memory(pid, part.iov_base as u64, &mut what[from..], false)?;
            }
            // SAFETY: the bytes are live and that long.
            let went = sys(unsafe { libc::send(socket.as_raw_fd(), what.as_ptr().cast(), what.len(), args[3] as c_int | libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT) } as c_long);
            match went {
                Ok(len) => memory(pid, at + offset_of!(libc::mmsghdr, msg_len) as u64, &mut (len as c_uint).to_ne_bytes(), true)?,
                Err(e) if sent == 0 => return Err(e),
                Err(_) => break,
            }
            sent += 1;
        }
        Ok(sent)
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::process::Stdio;
    use std::ptr::null;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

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
        let shut = TcpListener::bind("127.0.0.1:0").unwrap();
        let hears = UdpSocket::bind("127.0.0.1:0").unwrap();
        let _unnamed = UnixListener::bind_addr(&std::os::unix::net::SocketAddr::from_abstract_name(other.as_os_str().as_bytes()).unwrap()).unwrap();
        let count = |path: PathBuf| {
            let (count, listener) = (Arc::new(AtomicUsize::new(0)), UnixListener::bind(path).unwrap());
            let n = count.clone();
            thread::spawn(move || listener.incoming().for_each(|_| { n.fetch_add(1, Ordering::SeqCst); }));
            count
        };
        // Names of the same length, for whoever changes one into the other.
        let (open, closed) = (count(dir.0.join("open.sock")), count(dir.0.join("shut.sock")));
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let room = Room { write: vec![own], sockets: vec![dir.0.join("open.sock")], port, ..Room::default() };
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
        hears.set_nonblocking(true).unwrap();
        assert!(hears.recv(&mut [0; 9]).is_err(), "something was sent");
        assert!(open.load(Ordering::SeqCst) > 1);
        assert_eq!(closed.load(Ordering::SeqCst), 0, "it got to a socket that isn't its own");
    }

    fn inside(dir: &Path) {
        let can = |what: &str, it: bool| if it { println!("\ncan: {what}") };
        let (own, other) = (dir.join("own"), dir.join("other"));
        let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).unwrap();
        let secret = c(&other.join("secret"));
        let ports: Vec<u16> = env::var("CELL_TEST_PORTS").unwrap().split(' ').map(|p| p.parse().unwrap()).collect();
        // SAFETY: system calls with live arguments, which are meant to fail.
        unsafe {
            let parent = libc::getppid();
            can("write its own", fs::write(own.join("a"), "x").is_ok());
            can("read elsewhere", fs::read(other.join("secret")).is_ok());
            can("list elsewhere", fs::read_dir(&other).is_ok());
            can("write elsewhere", fs::write(other.join("new"), "x").is_ok());
            can("move out", fs::rename(own.join("a"), other.join("a")).is_ok());
            can("link in", fs::hard_link(other.join("secret"), own.join("b")).is_ok());
            can("go round by a link", std::os::unix::fs::symlink(&other, own.join("l")).is_ok() && fs::read(own.join("l/secret")).is_ok());
            can("change rights", libc::chmod(secret.as_ptr(), 0o777) == 0);
            can("change rights the new way", libc::syscall(libc::SYS_fchmodat2, libc::AT_FDCWD, secret.as_ptr(), 0o777, 0) == 0);
            can("change times", libc::utimes(secret.as_ptr(), null()) == 0);
            can("cut short", libc::truncate(secret.as_ptr(), 0) == 0);
            can("mark", libc::setxattr(secret.as_ptr(), c"user.a".as_ptr(), c"x".as_ptr().cast(), 1, 0) == 0);
            can("move in", fs::rename(other.join("secret"), own.join("b")).is_ok());
            can("delete elsewhere", fs::remove_file(other.join("secret")).is_ok());
            can("read another process", fs::read(format!("/proc/{parent}/environ")).is_ok() || fs::read(format!("/proc/{parent}/cmdline")).is_ok());
            can("read its memory", memory(parent as u32, &raw const ports as u64, &mut [0; 8], false).is_ok());
            can("trace it", libc::ptrace(libc::PTRACE_ATTACH, parent, 0, 0) == 0);
            can("signal it", libc::kill(parent, 0) == 0 || libc::syscall(libc::SYS_tgkill, parent, parent, 0) == 0 || libc::syscall(libc::SYS_tkill, parent, 0) == 0);
            let to = [0u64; 2];
            can("limit it", libc::syscall(libc::SYS_prlimit64, parent, libc::RLIMIT_CORE, null::<u64>(), to.as_ptr()) == 0);

            can("connect to a port", TcpStream::connect(("127.0.0.1", ports[0])).is_ok());
            can("connect the other way", TcpStream::connect(format!("[::ffff:127.0.0.1]:{}", ports[0])).is_ok());
            can("connect to the house", matches!(TcpStream::connect_timeout(&"192.168.1.1:80".parse().unwrap(), Duration::from_millis(50)), Err(e) if e.raw_os_error() != Some(libc::EACCES)));
            can("connect outside", matches!(TcpStream::connect_timeout(&"192.0.2.1:80".parse().unwrap(), Duration::from_millis(50)), Err(e) if e.raw_os_error() != Some(libc::EACCES)));
            can("call an open socket", UnixStream::connect(dir.join("open.sock")).is_ok());
            can("call a shut one", UnixStream::connect(dir.join("shut.sock")).is_ok());
            can("call one with no file", UnixStream::connect_addr(&std::os::unix::net::SocketAddr::from_abstract_name(other.as_os_str().as_bytes()).unwrap()).is_ok());
            can("answer at its port", TcpListener::bind(("127.0.0.1", ports[2])).is_ok());
            can("answer at another", TcpListener::bind("127.0.0.1:0").is_ok() || TcpListener::bind(("0.0.0.0", ports[2])).is_ok());
            can("answer at a file", UnixListener::bind(own.join("s")).is_ok());

            let udp = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
            let mut at: libc::sockaddr_in = std::mem::zeroed();
            (at.sin_family, at.sin_port, at.sin_addr.s_addr) = (libc::AF_INET as u16, ports[1].to_be(), u32::from_ne_bytes([127, 0, 0, 1]));
            let long = size_of::<libc::sockaddr_in>() as u32;
            can("send to an address", libc::sendto(udp, c"x".as_ptr().cast(), 1, 0, (&raw const at).cast(), long) == 1);
            let mut what = libc::iovec { iov_base: c"x".as_ptr() as *mut c_void, iov_len: 1 };
            let mut each: libc::mmsghdr = std::mem::zeroed();
            (each.msg_hdr.msg_name, each.msg_hdr.msg_namelen, each.msg_hdr.msg_iov, each.msg_hdr.msg_iovlen) = ((&raw mut at).cast(), long, &raw mut what, 1);
            can("send it in a message", libc::sendmsg(udp, &raw const each.msg_hdr, 0) == 1);
            can("send it with others", libc::sendmmsg(udp, &raw mut each, 1, 0) == 1);
            can("open a raw socket", libc::socket(libc::AF_INET, libc::SOCK_RAW, 1) >= 0 || libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM, 0) >= 0 || libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM, 0) >= 0);

            can("have threads", thread::spawn(|| 1).join().is_ok());
            let child = libc::fork();
            if child == 0 {
                libc::_exit(0);
            }
            can("have a process", child > 0);
            can("have another view", libc::unshare(libc::CLONE_NEWUSER) == 0 || libc::syscall(libc::SYS_clone, libc::CLONE_NEWUSER | libc::SIGCHLD, 0, 0, 0, 0) >= 0);
            let none = [0u8; 120];
            for (what, nr) in [("use a ring", libc::SYS_io_uring_setup), ("load into the kernel", libc::SYS_bpf), ("watch faults", libc::SYS_userfaultfd), ("have keys", libc::SYS_keyctl), ("watch the processor", libc::SYS_perf_event_open)] {
                can(what, libc::syscall(nr, 1, none.as_ptr(), 0, 0, 0) >= 0 || io::Error::last_os_error().raw_os_error() != Some(libc::ENOSYS));
            }
            #[cfg(target_arch = "x86_64")]
            can("call in another way", libc::syscall(0x4000_0000 | libc::SYS_getpid) > 0);

            // One thread changes the name while another has it looked at.
            let name = c(&dir.join("open.sock"));
            let mut at: libc::sockaddr_un = std::mem::zeroed();
            at.sun_family = libc::AF_UNIX as u16;
            for (to, from) in at.sun_path.iter_mut().zip(name.as_bytes()) {
                *to = *from as libc::c_char;
            }
            let (at, from) = (&raw mut at as usize, offset_of!(libc::sockaddr_un, sun_path) + name.as_bytes().len() - "open.sock".len());
            let over = Arc::new(AtomicBool::new(false));
            let ends = over.clone();
            let changes = thread::spawn(move || {
                while !ends.load(Ordering::Relaxed) {
                    for name in [b"shut", b"open"] {
                        std::ptr::write_volatile((at + from) as *mut [u8; 4], *name);
                    }
                }
            });
            for _ in 0..3000 {
                let s = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
                libc::connect(s, at as *const libc::sockaddr, size_of::<libc::sockaddr_un>() as u32);
                libc::close(s);
            }
            over.store(true, Ordering::Relaxed);
            changes.join().unwrap();
            can("end", true);
        }
    }
}
