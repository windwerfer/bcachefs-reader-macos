// SPDX-License-Identifier: GPL-2.0
//! How macOS's NFS client gets to the server of `bcm mount`: the one place that knows
//! the two ways, and who is let in on each.
//!
//! A private socket is in a new folder that only its owner may enter. macOS shows it in
//! Finder as "<". A port of this Mac can have any name there, but every user of the Mac
//! can connect to it, and the handle of the root is no secret: macOS tells it to all of
//! them (NFS_MOUNTINFO in nfs_vfsops.c, `nfsstat -m -v`). So a connection to it counts only
//! if the kernel itself made it, whose word for who is calling can be trusted, and
//! nfs.rs refuses all but the owner.

use crate::mount::Event;
use crate::nfs::MAX_CALL;
use crate::walk::host_shown;
use crate::{host, mount::random, mount::start};
use bcm_core::cli::Way;
use bcm_core::error::{Class, Error, Result};
use bcm_core::rpc::{read_message, write_message};
use bcm_core::sockets::{Maker, Us, maker};
use rustix::process::getuid;
use std::ffi::{OsStr, OsString};
use std::fs::DirBuilder;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::os::fd::OwnedFd;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

/// How the kernel mounts it. Not `soft`: a call then fails after 30 s at most, and after
/// ever less, down to 3 s, the more calls had to wait (`maxtime` in nfs_request_timer(),
/// nfs_socket.c, NFS-327.140.2), so a disk that has to start would make good files
/// fail. `deadtimeout` is what ends the waiting when bcm is gone: 5 s without an answer
/// and then this many without any more, and macOS gives the mount up. `intr`: a program that
/// waits can be ended. `locallocks`: the server has no locks. `actimeo`: the image does
/// not change, so what was once asked stays right.
const OPTIONS: &str = "vers=3,ro,intr,locallocks,nosuid,nodev,\
                       retrycnt=0,deadtimeout=120,actimeo=3600,rsize=262144";

/// The kernel uses one connection, and mount_nfs and umount short ones.
pub const MAX_CONNECTIONS: usize = 8;

/// How long a new connection may be silent before its first call: it keeps others out.
/// One of the kernel's begins with a call, and may be silent for hours after it.
const FIRST_CALL: Duration = Duration::from_secs(10);

/// The longest path of a socket on macOS, without the zero at its end.
const MAX_SOCKET_PATH: usize = 103;

/// What Finder calls the entry with the volume in it. Never a name from the image: this
/// stands where the name of a server does, which may be looked up in the network.
const HOST: &str = "bcachefs";

/// How often macOS's list of connections is asked for: it can miss one while it changes.
const LOOKS: usize = 3;

/// The way to the server, for one mount.
pub struct Door {
    at: At,
    /// What the volume is called.
    name: String,
}

enum At {
    /// In a folder of its own; both are removed at the end.
    Socket {
        folder: PathBuf,
        /// As text: mount_nfs takes it as a part of its arguments.
        path: String,
    },
    Port {
        listener: TcpListener,
        address: SocketAddrV4,
        host: String,
    },
}

/// What comes in through a door: the events, a way to add others, and what counts the
/// open connections, and one more.
pub type Inbox = (SyncSender<Event>, Receiver<Event>, Weak<()>);

impl Door {
    /// For the volume @name. @mounts gives what /sbin/mount prints.
    pub fn new(way: Way, name: &str, mounts: impl FnOnce() -> Option<Vec<u8>>) -> Result<Self> {
        let at = match way {
            Way::Private => Self::socket(&std::env::temp_dir())?,
            Way::Named => {
                let why = "/sbin/mount does not say what is mounted: try it without --finder-name";
                let mounts = mounts().ok_or_else(|| Error::new(Class::HostIo, why))?;
                Self::port(free_host(&mounts))?
            }
        };
        let name = name.to_owned();
        Ok(Door { at, name })
    }

    fn socket(parent: &Path) -> Result<At> {
        let name = format!("bcm-{:016x}", u64::from_ne_bytes(random()?));
        let folder = parent.join(name);
        let path = folder.join("nfs");
        // `,` and `:` end a path in mount_nfs's arguments
        let usable = |p: &&str| p.len() <= MAX_SOCKET_PATH && !p.contains([',', ':', '<', '>']);
        let path = path.to_str().filter(usable).ok_or_else(|| {
            let why = "too long for a socket, or has a character that mount_nfs does not take: \
                       set TMPDIR to another folder";
            Error::new(Class::HostIo, format!("{}: {why}", host_shown(&path)))
        })?;
        let path = path.to_owned();
        // an error if it is there
        let made = DirBuilder::new().mode(0o700).create(&folder);
        made.map_err(|e| host(host_shown(&folder), &e))?;
        Ok(At::Socket { folder, path })
    }

    fn port(name: String) -> Result<At> {
        let port = || {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
            match listener.local_addr()? {
                SocketAddr::V4(address) => Ok((listener, address)),
                SocketAddr::V6(_) => Err(io::ErrorKind::AddrNotAvailable.into()),
            }
        };
        let (listener, address) = port().map_err(|e| host("a port of this Mac", &e))?;
        Ok(At::Port {
            listener,
            address,
            host: name,
        })
    }

    pub fn listen(&self) -> Result<Inbox> {
        let (to, events) = sync_channel(MAX_CONNECTIONS);
        let (calls, open) = (to.clone(), Arc::new(()));
        let count = Arc::downgrade(&open);
        match &self.at {
            At::Socket { path, .. } => {
                let listener = UnixListener::bind(path);
                let listener = listener.map_err(|e| host(host_shown(Path::new(path)), &e))?;
                start("connections", move || {
                    accept(listener.incoming(), |_| true, &calls, &open);
                })?;
            }
            At::Port { listener, .. } => {
                let listener = listener.try_clone();
                let listener = listener.map_err(|e| host("a port of this Mac", &e))?;
                start("connections", move || {
                    accept(listener.incoming(), from_the_kernel, &calls, &open);
                })?;
            }
        }
        Ok((to, events, count))
    }

    /// What the kernel is to ask for.
    pub fn path(&self) -> String {
        match &self.at {
            At::Socket { .. } => format!("/{}", self.name),
            // the port only so that no two mounts are called the same: if ours was forced
            // away, a new one at its folder would else be taken for it
            At::Port { address, .. } => format!("/{}/{}", address.port(), self.name),
        }
    }

    /// What the kernel calls the mount. macOS names the volume after its last part, and
    /// every user can read all of it.
    pub fn source(&self) -> String {
        match &self.at {
            At::Socket { path, .. } => format!("<{path}>:{}", self.path()),
            At::Port { host, .. } => format!("{host}:{}", self.path()),
        }
    }

    /// What mount_nfs is to be given to mount it at @folder.
    pub fn mount_args(&self, folder: &Path) -> Vec<OsString> {
        let to = match &self.at {
            At::Socket { path, .. } => format!("proto=ticotsord,port={path},mountport={path}"),
            // `localhost`: whatever the source says. tcp4: that name can also be ::1, where
            // another user could listen at the same port
            At::Port { address, .. } => {
                let port = address.port();
                format!("proto=tcp4,localhost,port={port},mountport={port}")
            }
        };
        vec![
            "-o".into(),
            format!("{OPTIONS},{to}").into(),
            self.source().into(),
            folder.into(),
        ]
    }

    /// Whether anybody can connect, and also be behind a call that says it is unmounted.
    pub fn is_public(&self) -> bool {
        matches!(self.at, At::Port { .. })
    }

    /// What is to hold the door shut for others once bcm is gone; None if nobody else can
    /// take its place.
    pub fn held(&self) -> Result<Option<Held>> {
        let At::Port { listener, .. } = &self.at else {
            return Ok(None);
        };
        let listener = listener.try_clone();
        let listener = listener.map_err(|e| host("a port of this Mac", &e))?;
        Ok(Some(Held(listener.into())))
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        if let At::Socket { folder, path } = &self.at {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_dir(folder);
        }
    }
}

/// HOST, with a number if @mounts, what /sbin/mount prints, has it already: Finder puts
/// all that has the same name into one entry.
fn free_host(mounts: &[u8]) -> String {
    let taken = |name: &String| {
        let start = format!("{name}:");
        let mut lines = mounts.split(|&b| b == b'\n');
        lines.any(|l| l.starts_with(start.as_bytes()))
    };
    let mut name = HOST.to_owned();
    let mut n = 1_u64;
    while taken(&name) {
        n += 1;
        name = format!("{HOST} {n}");
    }
    name
}

/// A connection, of either kind.
trait Stream: Send + Sized + 'static {
    fn silent_for(&self, limit: Option<Duration>) -> io::Result<()>;
    fn both(&self) -> (impl Read, impl Write);
}

impl Stream for UnixStream {
    fn silent_for(&self, limit: Option<Duration>) -> io::Result<()> {
        self.set_read_timeout(limit)
    }
    fn both(&self) -> (impl Read, impl Write) {
        (self, self)
    }
}

impl Stream for TcpStream {
    fn silent_for(&self, limit: Option<Duration>) -> io::Result<()> {
        self.set_read_timeout(limit)
    }
    fn both(&self) -> (impl Read, impl Write) {
        (self, self)
    }
}

/// Whether the kernel's own NFS client is at the other end of @stream, and not a program.
fn from_the_kernel(stream: &TcpStream) -> bool {
    // else a small answer waits for the acknowledgement of the one before
    let _ = stream.set_nodelay(true);
    made_by(stream) == Some(Maker::Kernel)
}

/// Who made the other end of @stream; None if macOS does not say.
fn made_by(stream: &TcpStream) -> Option<Maker> {
    let ends = (stream.peer_addr(), stream.local_addr());
    let (Ok(SocketAddr::V4(peer)), Ok(SocketAddr::V4(at))) = ends else {
        return None;
    };
    let us = Us {
        at,
        uid: getuid().as_raw(),
        pid: std::process::id(),
    };
    (0..LOOKS).find_map(|_| {
        let list = Command::new("/usr/sbin/sysctl")
            .args(["-b", "net.inet.tcp.pcblist_n"])
            .stderr(Stdio::null())
            .output();
        maker(&list.ok()?.stdout, peer, us)
    })
}

/// Takes connections, for as long as the process lives, that @may come in. Each has a
/// part in @open.
fn accept<S: Stream>(
    incoming: impl Iterator<Item = io::Result<S>>,
    may: impl Fn(&S) -> bool,
    events: &SyncSender<Event>,
    open: &Arc<()>,
) {
    for stream in incoming {
        let Ok(stream) = stream else {
            // too many open files, say: that can pass
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        // first who it is: a stranger takes nobody's place
        if !may(&stream) || Arc::strong_count(open) > MAX_CONNECTIONS {
            continue;
        }
        let (counted, events) = (open.clone(), events.clone());
        // without a thread it is closed, and the client tries again
        let _ = start("connection", move || {
            // whatever ended it, there is nobody to tell
            let _ = connection(&stream, &events, FIRST_CALL);
            drop(counted);
        });
    }
}

/// Carries the calls of @stream to @events and the answers back, one after the other. An
/// error if the first does not come within @first.
fn connection(stream: &impl Stream, events: &SyncSender<Event>, first: Duration) -> io::Result<()> {
    // macOS refuses to set it if the other end has closed: then there is nothing to wait for
    let _ = stream.silent_for(Some(first));
    let mut called = false;
    let (from, to) = stream.both();
    let (mut from, mut to) = (BufReader::new(from), BufWriter::new(to));
    while let Some(call) = read_message(&mut from, MAX_CALL)? {
        let gone = || io::Error::from(io::ErrorKind::BrokenPipe);
        let (answer_to, answer) = sync_channel(1);
        let sent = events.send(Event::Call(call, answer_to));
        sent.map_err(|_| gone())?;
        // no answer: it was no call
        let answer = answer.recv().ok().flatten().ok_or_else(gone)?;
        write_message(&mut to, &answer)?;
        to.flush()?;
        if !called {
            let _ = stream.silent_for(None);
            called = true;
        }
    }
    Ok(())
}

/// The port, to be held by another process.
pub struct Held(OwnedFd);

/// Waits until the other end of its stdin is closed, then unmounts $1 at $2 with $4, as
/// long as $3 lists it there with nothing mounted over it. If $3 fails it may still be
/// there. Its stdout is the port, and so is that of what it starts.
const HOLD: &str = r#"
read -r _
while :; do
  table=$("$3") || { sleep 1; continue; }
  lines=$(printf '%s\n' "$table" | grep -F -- " on $2 (")
  case "$lines" in
    *"$1 on $2 ("*) ;;
    *) exit ;;
  esac
  case "$(printf '%s\n' "$lines" | tail -n 1)" in
    "$1 on $2 ("*) "$4" -f "$2" && exit ;;
  esac
  sleep 1
done
"#;

/// A process that outlives bcm if that crashes or is killed, for as long as the mount is
/// there. Without it another user could listen at the port then, and the kernel, which
/// connects again, would take that one's answers for ours.
pub struct Guard {
    child: Child,
    /// Closed when bcm is gone, however it ended.
    _alive: Option<ChildStdin>,
}

impl Held {
    /// @mount and @umount are the programs.
    pub fn by_guard(
        self,
        source: &OsStr,
        folder: &OsStr,
        [mount, umount]: [&str; 2],
    ) -> Result<Guard> {
        let mut child = Command::new("/bin/sh")
            .args(["-c", HOLD, "sh"])
            .args([source, folder])
            .args([mount, umount])
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(self.0)
            .stderr(Stdio::null())
            // Ctrl-C is for bcm
            .process_group(0)
            .spawn()
            .map_err(|e| host("/bin/sh", &e))?;
        let _alive = child.stdin.take();
        Ok(Guard { child, _alive })
    }
}

impl Guard {
    /// The mount is gone: a later one may have its name.
    pub fn dismiss(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Shutdown;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    #[test]
    fn a_connection_may_be_silent_only_after_its_first_call() {
        const LIMIT: Duration = Duration::from_millis(50);
        let (to, events) = sync_channel(1);
        let (_client, stream) = UnixStream::pair().unwrap();
        let e = connection(&stream, &to, LIMIT).unwrap_err();
        // which of them depends on the system
        let timeouts = [io::ErrorKind::WouldBlock, io::ErrorKind::TimedOut];
        assert!(timeouts.contains(&e.kind()), "{e}");

        let (client, stream) = UnixStream::pair().unwrap();
        let served = thread::spawn(move || connection(&stream, &to, LIMIT));
        for _ in 0..2 {
            write_message(&mut &client, b"call").unwrap();
            let Ok(Event::Call(_, answer)) = events.recv() else {
                panic!("no call");
            };
            answer.send(Some(b"answer".to_vec())).unwrap();
            let answer = read_message(&mut &client, 9).unwrap();
            assert_eq!(answer.as_deref(), Some(&b"answer"[..]));
            thread::sleep(LIMIT * 3);
        }
        drop(client);
        served.join().unwrap().unwrap();
    }

    #[test]
    fn only_its_owner_gets_to_the_socket_and_nothing_is_left_of_it() {
        let socket = Door::new(Way::Private, "My disk", || None).unwrap();
        assert!(socket.source().ends_with("/nfs>:/My disk"));
        let _events = socket.listen().unwrap();
        let At::Socket { folder, .. } = &socket.at else {
            panic!("no socket");
        };
        let folder = folder.clone();
        let mode = folder.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        assert!(folder.join("nfs").exists());
        drop(socket);
        assert!(!folder.exists());
    }

    #[test]
    fn a_path_that_mount_nfs_cannot_take_is_refused() {
        for parent in [
            "/tmp/a,b".to_owned(),
            "/tmp/a:b".to_owned(),
            "/x".repeat(60),
        ] {
            let e = Door::socket(Path::new(&parent)).err().unwrap();
            assert!(e.msg.contains("set TMPDIR"), "{}", e.msg);
        }
    }
    #[test]
    fn a_port_gives_the_mount_a_name_and_is_only_of_this_mac() {
        let door = Door::new(Way::Named, "My disk", || Some(Vec::new())).unwrap();
        let At::Port { address, .. } = &door.at else {
            panic!("no port");
        };
        assert_eq!(*address.ip(), Ipv4Addr::LOCALHOST);
        let args = door.mount_args(Path::new("/m"));
        let options = args[1].to_str().unwrap();
        let port = address.port();
        let to = format!(",proto=tcp4,localhost,port={port},mountport={port}");
        assert!(options.ends_with(&to), "{options}");
        let source = format!("bcachefs:/{port}/My disk");
        assert_eq!(args[2..], [source.as_str(), "/m"]);
        assert_eq!(source, format!("bcachefs:{}", door.path()));
        // not known what is mounted
        let e = Door::new(Way::Named, "a", || None).err().unwrap();
        assert!(e.msg.contains("without --finder-name"), "{}", e.msg);
    }

    #[test]
    fn each_mount_at_a_time_has_a_host_of_its_own() {
        let on = |host: &str| format!("{host}:/a on /m (nfs)\n");
        for (hosts, want) in [
            (&[][..], "bcachefs"),
            (&["bcachefs"], "bcachefs 2"),
            (&["bcachefs", "bcachefs 2", "bcachefs 4"], "bcachefs 3"),
            (&["bcachefs 2"], "bcachefs"),
            (&["bcachefsx", "x bcachefs", "<bcachefs>"], "bcachefs"),
        ] {
            let mounts: String = hosts.iter().map(|h| on(h)).collect();
            assert_eq!(free_host(mounts.as_bytes()), want, "{hosts:?}");
        }
    }

    /// This process is no kernel. On Linux macOS's list is missing as well, which refuses
    /// everybody.
    #[test]
    fn a_program_at_the_port_gets_no_answer_and_takes_no_place() {
        let door = Door::new(Way::Named, "a", || Some(Vec::new())).unwrap();
        let (_to, events, open) = door.listen().unwrap();
        let At::Port { address, .. } = &door.at else {
            panic!("no port");
        };
        for _ in 0..MAX_CONNECTIONS + 1 {
            let mut stream = TcpStream::connect(address).unwrap();
            let _ = write_message(&mut stream, b"call");
            let _ = stream.shutdown(Shutdown::Write);
            // closed, or reset as the call was not read
            assert!(!matches!(stream.read(&mut [0; 9]), Ok(1..)));
            assert_eq!(open.strong_count(), 1);
        }
        assert!(events.try_recv().is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_says_that_a_program_made_a_connection() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let _client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        assert_eq!(made_by(&stream), Some(Maker::Program));
    }

    #[test]
    fn strangers_do_not_keep_the_owner_out() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let (to, events) = sync_channel(1);
        let strangers: Vec<_> = (0..MAX_CONNECTIONS * 3)
            .map(|_| TcpStream::connect(address).unwrap())
            .collect();
        let known: Vec<_> = strangers.iter().map(|s| s.local_addr().unwrap()).collect();
        let may = move |s: &TcpStream| !known.contains(&s.peer_addr().unwrap());
        thread::spawn(move || accept(listener.incoming(), may, &to, &Arc::new(())));
        let mut owner = TcpStream::connect(address).unwrap();
        write_message(&mut owner, b"call").unwrap();
        let Ok(Event::Call(call, answer)) = events.recv() else {
            panic!("no call");
        };
        assert_eq!(call, b"call");
        answer.send(Some(b"answer".to_vec())).unwrap();
        let answer = read_message(&mut owner, 9).unwrap();
        assert_eq!(answer.as_deref(), Some(&b"answer"[..]));
        drop(strangers);
    }

    /// Stand-ins for mount and umount: a table in a file, which umount empties.
    struct FakeMac(PathBuf);

    impl FakeMac {
        fn new(table: &str) -> Self {
            let name = format!("bcm-test-{:016x}", u64::from_ne_bytes(random().unwrap()));
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir(&folder).unwrap();
            let mac = FakeMac(folder);
            mac.now(table);
            let (table, log) = (mac.0.join("table"), mac.0.join("log"));
            let (table, log) = (table.display(), log.display());
            for (name, what) in [
                ("mount", format!("cat '{table}'")),
                ("umount", format!("echo \"$*\" >> '{log}'; : > '{table}'")),
            ] {
                let program = mac.0.join(name);
                std::fs::write(&program, format!("#!/bin/sh\n{what}\n")).unwrap();
                let mode = std::fs::Permissions::from_mode(0o700);
                std::fs::set_permissions(&program, mode).unwrap();
            }
            mac
        }

        fn now(&self, table: &str) {
            std::fs::write(self.0.join("table"), table).unwrap();
        }

        fn unmounted(&self) -> String {
            std::fs::read_to_string(self.0.join("log")).unwrap_or_default()
        }

        /// The guard of a mount of "S:/a" at "/m x", and its port.
        fn guard(&self) -> (Guard, SocketAddrV4) {
            let door = Door::new(Way::Named, "a", || Some(Vec::new())).unwrap();
            let At::Port { address, .. } = &door.at else {
                panic!("no port");
            };
            let (mount, umount) = (self.0.join("mount"), self.0.join("umount"));
            let programs = [mount.to_str().unwrap(), umount.to_str().unwrap()];
            let held = door.held().unwrap().unwrap();
            let guard = held.by_guard("S:/a".as_ref(), "/m x".as_ref(), programs);
            (guard.unwrap(), *address)
        }
    }

    impl Drop for FakeMac {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn within_seconds(what: &str, is: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !is() {
            assert!(Instant::now() < end, "{what}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    const ROOT: &str = "/dev/disk1 on / (apfs)\n";
    const OURS: &str = "S:/a on /m x (nfs, read-only)\n";

    #[test]
    fn the_port_stays_taken_until_the_mount_of_a_dead_bcm_is_gone() {
        let over = "/dev/disk9 on /m x (hfs)\n";
        let mac = FakeMac::new(&[ROOT, OURS, over].concat());
        let (mut guard, port) = mac.guard();
        let taken = || TcpListener::bind(port).is_err();
        thread::sleep(Duration::from_millis(300));
        assert!(taken());
        // as if bcm had died: only this closes the pipe
        guard._alive = None;
        thread::sleep(Duration::from_millis(1500));
        assert!(taken());
        // umount would take what is mounted over it
        assert_eq!(mac.unmounted(), "");
        // nor is it gone because mount fails
        std::fs::remove_file(mac.0.join("table")).unwrap();
        thread::sleep(Duration::from_millis(1500));
        assert!(taken());
        assert_eq!(mac.unmounted(), "");
        mac.now(&[ROOT, OURS].concat());
        within_seconds("the port is still taken", || !taken());
        assert_eq!(mac.unmounted(), "-f /m x\n");
        assert!(guard.child.wait().unwrap().success());
    }

    #[test]
    fn a_guard_leaves_other_mounts_alone() {
        // of the same name, of another user, elsewhere; and another at the folder
        let others = "S:/a on /m xy (nfs)\nS:/b on /m x (nfs)\n";
        let mac = FakeMac::new(&[ROOT, others].concat());
        let (mut guard, _) = mac.guard();
        guard._alive = None;
        guard.child.wait().unwrap();
        assert_eq!(mac.unmounted(), "");
        // nor does it act once its mount was seen to be gone
        let mac = FakeMac::new(&[ROOT, OURS].concat());
        let (guard, port) = mac.guard();
        guard.dismiss();
        assert_eq!(mac.unmounted(), "");
        // a program that another test is just starting has a copy of the port until it runs
        let free = || TcpListener::bind(port).is_ok();
        within_seconds("the port is still taken", free);
    }
}
