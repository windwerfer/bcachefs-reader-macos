// SPDX-License-Identifier: GPL-2.0
//! `bcm mount`: an image as a folder of this Mac. macOS mounts it with its own NFS
//! client; nfs.rs answers that on this Mac alone, so no network is involved and
//! nothing has to be installed.
//!
//! Only the thread that opened the image touches it. The others carry messages: one
//! takes connections, one for each connection reads calls and writes answers, one
//! waits for Ctrl-C, one runs mount_nfs and umount and looks whether the mount is there.
//!
//! Who gets in: door.rs decides who may connect, and what the kernel says of the user
//! behind a call is checked by nfs.rs.

use crate::door::{Door, Guard, Held};
use crate::nfs::{Owner, Root, Server};
use crate::report::Report;
use crate::walk::{Tree, host_shown};
use crate::{host, write_out};
use bcm_core::cli::Way;
use bcm_core::error::{Class, Error, Result};
use nix::sys::signal::{SigSet, Signal, raise};
use rustix::process::{getgid, getpgrp, getuid};
use rustix::termios::{LocalModes, OptionalActions, Termios, tcgetattr, tcgetpgrp, tcsetattr};
use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender, channel};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

/// How long an unmount may take after the client said so.
const UNMOUNTING: Duration = Duration::from_secs(10);

/// How long there may still be calls after the client said that it unmounted.
const AFTER_UNMOUNT: Duration = Duration::from_secs(2);

/// What the thread with the image waits for.
pub enum Event {
    /// A call, and where its answer goes.
    Call(Vec<u8>, SyncSender<Option<Vec<u8>>>),
    /// The mount failed, or is over.
    End(Result<()>),
    /// The mount is not there any more: this error, if the client did not say so.
    Gone(Error),
}

/// What the thread that mounts waits for.
enum Wake {
    Stop(Signal),
    /// A client says that it unmounted. On a port that can be anybody's word.
    Look,
}

/// The signals that end the mount. A thread that does not wait for them must have them
/// blocked, or the first one ends the process and leaves the mount without a server.
pub fn signals() -> SigSet {
    let mut set = SigSet::empty();
    for s in [Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP] {
        set.add(s);
    }
    set
}

/// Takes signals() for the whole process on a thread of its own, as all others have them
/// blocked.
struct Stops {
    /// Who gets them. As long as nobody does, one ends the process.
    to: Arc<Mutex<Option<Sender<Wake>>>>,
}

impl Stops {
    /// Blocks signals(), also for the threads that the engine starts later. That one still
    /// ends the process at once is for the open: it can take long, or ask for a passphrase.
    fn new() -> Result<Self> {
        let blocked = signals().thread_block();
        blocked.map_err(|e| host("signals", &e.into()))?;
        let to = Arc::new(Mutex::new(None::<Sender<Wake>>));
        let (shared, terminal) = (to.clone(), Terminal::now());
        start("signals", move || {
            while let Ok(signal) = signals().wait() {
                // held until the process has ended: no mount begins in between
                match &*shared.lock().unwrap_or_else(PoisonError::into_inner) {
                    Some(to) => {
                        // an error: the mount is over, and so is the process soon
                        let _ = to.send(Wake::Stop(signal));
                    }
                    None => end_process(signal, &terminal),
                }
            }
        })?;
        Ok(Stops { to })
    }

    /// From here on they come here.
    fn take(&self) -> (Sender<Wake>, Receiver<Wake>) {
        let (to, wakes) = channel();
        *self.to.lock().unwrap_or_else(PoisonError::into_inner) = Some(to.clone());
        (to, wakes)
    }
}

/// Ends the process as @signal does where it is not blocked. Comes back if it is ignored,
/// as SIGHUP is after `nohup`.
fn end_process(signal: Signal, terminal: &Terminal) {
    terminal.restore();
    let mut only = SigSet::empty();
    only.add(signal);
    if only.thread_unblock().is_ok() {
        let _ = raise(signal);
        let _ = only.thread_block();
    }
}

/// The settings of the terminal on stdin, if it is one.
struct Terminal(Option<Termios>);

impl Terminal {
    fn now() -> Self {
        Terminal(tcgetattr(io::stdin()).ok())
    }

    /// Sets them again if a prompt for a passphrase turned the echo off. Not from the
    /// background, where they are another program's.
    fn restore(&self) {
        let Some(old) = &self.0 else {
            return;
        };
        let echo = |t: &Termios| t.local_modes.contains(LocalModes::ECHO);
        let quiet = Self::now().0.is_some_and(|now| echo(old) && !echo(&now));
        if quiet && tcgetpgrp(io::stdin()).is_ok_and(|group| group == getpgrp()) {
            let _ = tcsetattr(io::stdin(), OptionalActions::Flush, old);
        }
    }
}

/// What `bcm mount` can do before it opens the image.
pub struct Mount {
    /// Where the image is to appear; None if someone else mounts it.
    folder: Option<PathBuf>,
    way: Way,
    stops: Stops,
}

impl Mount {
    /// To be made before the engine starts a thread: see Stops.
    pub fn new(folder: Option<PathBuf>, way: Way) -> Result<Self> {
        let folder = match folder {
            Some(_) if !cfg!(target_os = "macos") => {
                let why = "bcm mounts on macOS only; without a folder it serves the image";
                return Err(Error::new(Class::Usage, why));
            }
            Some(f) => Some(f.canonicalize().map_err(|e| host(host_shown(&f), &e))?),
            None => None,
        };
        let stops = Stops::new()?;
        Ok(Mount { folder, way, stops })
    }

    /// Serves @img as the volume @name until it is unmounted or a signal comes.
    pub fn serve(
        self,
        img: &dyn Tree,
        name: &str,
        out: &mut dyn Write,
        report: &mut Report<'_>,
    ) -> Result<()> {
        // before there is anything to remove
        let (wake, wakes) = self.stops.take();
        let mac = ThisMac::default();
        let (secret, door) = (random()?, Door::new(self.way, name, || mac.mounts())?);
        let (to, events, open) = door.listen()?;
        if self.folder.is_none() {
            let args = door.mount_args(Path::new("FOLDER"));
            let args: Vec<_> = args.iter().map(|a| quoted(a)).collect();
            write_out(out, format!("{MOUNT_NFS} {}\n", args.join(" ")).as_bytes())?;
            out.flush().map_err(|e| host("standard output", &e))?;
        }
        let mounting = match self.folder {
            Some(folder) => Some(Mounting {
                args: door.mount_args(&folder),
                source: door.source(),
                held: door.held()?,
                folder,
            }),
            None => None,
        };
        start("mount", move || {
            let over = keep(&mac, mounting, &wakes, &open);
            let _ = to.send(over.unwrap_or_else(|e| Event::End(Err(e))));
        })?;
        let owner = Owner {
            uid: getuid().as_raw(),
            gid: getgid().as_raw(),
        };
        let (root, look) = match door.is_public() {
            true => (Root::Attributes, Some(wake)),
            false => (Root::All, None),
        };
        let mut server = Server::new(img, owner, root, door.path(), secret, report);
        answer_all(&mut server, &events, look.as_ref())
    }
}

/// Answers calls until the mount is over. That a client says so is enough, unless there is
/// a @look to tell: then the mount has to be gone.
fn answer_all(
    server: &mut Server<'_, '_>,
    events: &Receiver<Event>,
    look: Option<&Sender<Wake>>,
) -> Result<()> {
    let mut end: Option<Instant> = None;
    let mut unmounts = 0;
    loop {
        let event = match end.map(|t| t.saturating_duration_since(Instant::now())) {
            None => events.recv().ok(),
            Some(left) if left.is_zero() => None,
            Some(left) => events.recv_timeout(left).ok(),
        };
        match event {
            Some(Event::Call(call, answer)) => {
                // it is not waited for if its connection has ended
                let _ = answer.send(server.answer(&call));
                if server.unmounts() == unmounts {
                    continue;
                }
                unmounts = server.unmounts();
                match look {
                    // an error: that thread has ended, and says why
                    Some(look) => drop(look.send(Wake::Look)),
                    None => end = end.or(Some(Instant::now() + AFTER_UNMOUNT)),
                }
            }
            Some(Event::End(end)) => return end,
            Some(Event::Gone(_)) if unmounts > 0 => return Ok(()),
            Some(Event::Gone(why)) => return Err(why),
            None => return Ok(()),
        }
    }
}

/// Random bytes from the kernel.
pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    let read = File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
    read.map_err(|e| host("/dev/urandom", &e))?;
    Ok(bytes)
}

pub fn start(name: &str, run: impl FnOnce() + Send + 'static) -> Result<()> {
    let thread = thread::Builder::new().name(name.into()).spawn(run);
    thread.map(|_| ()).map_err(|e| host("a new thread", &e))
}

/// @arg as a shell takes it.
fn quoted(arg: &OsStr) -> String {
    format!("'{}'", arg.to_string_lossy().replace('\'', r"'\''"))
}

const MOUNT_NFS: &str = "/sbin/mount_nfs";
const UMOUNT: &str = "/sbin/umount";
const MOUNT: &str = "/sbin/mount";

/// What keep() needs of macOS. A test has another.
trait Mac {
    /// How long until it is looked again whether the mount is still there: without a
    /// connection, of which the kernel holds one as long as it is mounted, and with one.
    const OFTEN: Duration;
    const SELDOM: Duration;
    /// The same after a client said that it unmounted, which it does just before.
    const SOON: Duration;

    /// Runs @program to its end.
    fn run(&self, program: &str, args: &[OsString]) -> Result<ExitStatus>;

    /// What /sbin/mount prints; None if it does not say.
    fn mounts(&self) -> Option<Vec<u8>>;
}

/// This one, with the answer of /sbin/mount that is still to come.
#[derive(Default)]
struct ThisMac {
    asked: RefCell<Option<Receiver<io::Result<Output>>>>,
}

/// How long /sbin/mount may take. It asks each mount something, and one can hang.
const TABLE: Duration = Duration::from_secs(5);

impl Mac for ThisMac {
    const OFTEN: Duration = Duration::from_secs(5);
    const SELDOM: Duration = Duration::from_secs(60);
    const SOON: Duration = Duration::from_millis(200);

    /// The program has signals() blocked too: Ctrl-C does not end it half way.
    fn run(&self, program: &str, args: &[OsString]) -> Result<ExitStatus> {
        let status = Command::new(program).args(args).status();
        status.map_err(|e| host(program, &e))
    }

    fn mounts(&self) -> Option<Vec<u8>> {
        let mut asked = self.asked.borrow_mut();
        if asked.is_none() {
            let (to, answer) = channel();
            let started = start("mount table", move || {
                let _ = to.send(Command::new(MOUNT).output());
            });
            started.ok()?;
            *asked = Some(answer);
        }
        let answer = asked.as_ref()?.recv_timeout(TABLE);
        if !matches!(answer, Err(RecvTimeoutError::Timeout)) {
            *asked = None;
        }
        let table = answer.ok()?.ok()?;
        table.status.success().then_some(table.stdout)
    }
}

/// What is known of our mount.
#[derive(Debug, PartialEq, Eq)]
enum Place {
    There,
    /// Something else is mounted over it, and umount would take that.
    Covered,
    Gone,
}

/// Our mount in what /sbin/mount prints: a line `SOURCE on FOLDER (KIND, ...)` for each
/// mount, a later one over an earlier one.
struct Ours {
    source: String,
    /// As it stands there; None if it was not seen there yet. Another user can mount
    /// something of the same source elsewhere.
    folder: Option<Vec<u8>>,
}

impl Ours {
    /// That of @source at @folder, or, should macOS write that folder in another way, the
    /// last of that source.
    fn new(source: String, folder: &Path, table: Option<&[u8]>) -> Self {
        let lines = table.unwrap_or_default().split(|&b| b == b'\n');
        let found: Vec<_> = lines.filter_map(|l| folder_of(l, &source)).collect();
        let given = folder.as_os_str().as_bytes();
        let ours = found.iter().find(|&&f| f == given).or(found.last());
        let folder = ours.map(|f| f.to_vec());
        Ours { source, folder }
    }

    fn is(&self, line: &[u8]) -> bool {
        let folder = folder_of(line, &self.source);
        folder.is_some_and(|f| self.folder.as_deref().is_none_or(|ours| ours == f))
    }

    fn place(&self, table: &[u8]) -> Place {
        let mut lines = table.split(|&b| b == b'\n');
        let Some(ours) = lines.find(|l| self.is(l)) else {
            return Place::Gone;
        };
        let folder = folder_of(ours, &self.source).unwrap_or_default();
        let at = [b" on ", folder, b" ("].concat();
        match lines.any(|l| l.windows(at.len()).any(|w| w == at)) {
            true => Place::Covered,
            false => Place::There,
        }
    }

    /// What umount is to be given. Not the folder if the source will do: if the mount has
    /// just gone, that could be another's. umount looks for this name first, in the list of
    /// all mounts, and takes the last (umountfs() in umount.c).
    fn to_unmount(&self, table: Option<&[u8]>) -> OsString {
        let lines = table.unwrap_or_default().split(|&b| b == b'\n');
        let same = lines.filter(|l| folder_of(l, &self.source).is_some());
        match &self.folder {
            Some(folder) if same.count() > 1 => OsString::from_vec(folder.clone()),
            _ => OsString::from(&self.source),
        }
    }
}

/// Where @source is mounted, if @line is of it.
fn folder_of<'l>(line: &'l [u8], source: &str) -> Option<&'l [u8]> {
    let at = line
        .strip_prefix(source.as_bytes())?
        .strip_prefix(b" on ")?;
    let end = at.windows(2).rposition(|w| w == b" (");
    Some(end.map_or(at, |n| &at[..n]))
}

/// What is to be mounted.
struct Mounting {
    /// For mount_nfs.
    args: Vec<OsString>,
    /// What the kernel calls it.
    source: String,
    folder: PathBuf,
    held: Option<Held>,
}

/// Mounts, and unmounts when a signal comes; without a mount it only waits for one.
/// Gives what the server is to be told. @open counts the connections, and one more.
fn keep<M: Mac>(
    mac: &M,
    mounting: Option<Mounting>,
    wakes: &Receiver<Wake>,
    open: &Weak<()>,
) -> Result<Event> {
    let over = Event::End(Ok(()));
    let Some(mounting) = mounting else {
        // an error: none can come any more
        while let Ok(Wake::Look) = wakes.recv() {}
        return Ok(over);
    };
    // nobody can have unmounted it yet
    if wakes.try_recv().is_ok_and(|w| matches!(w, Wake::Stop(_))) {
        return Ok(over);
    }
    let folder = host_shown(&mounting.folder);
    let error = |why: String| Error::new(Class::HostIo, format!("{folder}: {why}"));
    let status = mac.run(MOUNT_NFS, &mounting.args)?;
    if !status.success() {
        return Err(error(format!("{MOUNT_NFS}: {status}")));
    }
    let table = mac.mounts();
    let ours = Ours::new(mounting.source, &mounting.folder, table.as_deref());
    let guard = mounting.held.map(|held| {
        let at = ours.folder.as_deref().map(OsStr::from_bytes);
        let at = at.unwrap_or(mounting.folder.as_os_str());
        held.by_guard(ours.source.as_ref(), at, [MOUNT, UMOUNT])
    });
    let guard = match guard.transpose() {
        Ok(guard) => guard,
        Err(e) => {
            let args = ["-f".into(), ours.to_unmount(table.as_deref())];
            mac.run(UMOUNT, &args)?;
            return Err(e);
        }
    };
    say(&format!(
        "mounted at {folder}, read-only; Ctrl-C or ejecting it in Finder ends it"
    ));
    let ended = attend(mac, &ours, wakes, open, &error);
    // after an error it may still be mounted: then the guard goes on without bcm
    if ended.is_ok() {
        guard.into_iter().for_each(Guard::dismiss);
    }
    ended
}

/// Looks after our mount until it is gone.
fn attend<M: Mac>(
    mac: &M,
    ours: &Ours,
    wakes: &Receiver<Wake>,
    open: &Weak<()>,
    error: &dyn Fn(String) -> Error,
) -> Result<Event> {
    let mut asked = false;
    let mut looked = Instant::now();
    // until when it may go at any moment
    let mut going: Option<Instant> = None;
    loop {
        going = going.filter(|&t| t > Instant::now());
        let wait = if going.is_some() { M::SOON } else { M::OFTEN };
        let stop = match wakes.recv_timeout(wait) {
            Ok(Wake::Stop(signal)) => Some(signal),
            Ok(Wake::Look) => {
                going = Some(Instant::now() + UNMOUNTING);
                None
            }
            Err(RecvTimeoutError::Timeout) => {
                let recent = open.strong_count() > 1 && looked.elapsed() < M::SELDOM;
                if going.is_none() && recent {
                    continue;
                }
                None
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(error("no signal can end it any more".into()));
            }
        };
        let table = mac.mounts();
        let place = table.as_deref().map(|table| ours.place(table));
        looked = Instant::now();
        if place == Some(Place::Gone) {
            return Ok(Event::Gone(error(
                "no longer mounted: it was unmounted by force, or macOS gave it up".into(),
            )));
        }
        let Some(stop) = stop else {
            continue;
        };
        let force = asked || stop != Signal::SIGINT;
        asked = true;
        if place == Some(Place::Covered) {
            let why = "something else is mounted over it: unmount that first";
            if force {
                let left = "it stays there, without what is in it, until you unmount it too";
                return Err(error(format!("{why}; {left}")));
            }
            say(&error(format!("{why}, then press Ctrl-C again")).msg);
            continue;
        }
        let mut args = vec![ours.to_unmount(table.as_deref())];
        if force {
            args.insert(0, "-f".into());
        }
        let status = mac.run(UMOUNT, &args)?;
        if status.success() {
            return Ok(Event::End(Ok(())));
        }
        if force {
            return Err(error(format!("{UMOUNT}: {status}")));
        }
        say("still in use: close what uses it and press Ctrl-C again; that ends it in any case");
    }
}

/// A line on stderr. Nothing depends on whether it could be written.
fn say(what: &str) {
    let _ = writeln!(io::stderr(), "bcm: {what}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::door::MAX_CONNECTIONS;
    use crate::ended;
    use crate::nfs::MAX_CALL;
    use crate::test_tree::TestTree;
    use bcm_core::rpc::{Reader, Writer, read_message, write_message};
    use std::os::unix::net::UnixStream;
    use std::os::unix::process::ExitStatusExt;

    /// Ends the server if its client fails: the test would wait for ever.
    struct Panicking(SyncSender<Event>);

    impl Drop for Panicking {
        fn drop(&mut self) {
            if thread::panicking() {
                let _ = self.0.send(Event::End(Ok(())));
            }
        }
    }

    /// A server of a small tree, what @client does with it on another thread, and how the
    /// server ended.
    fn served(client: impl FnOnce(&str, &SyncSender<Event>) + Send + 'static) -> (i32, String) {
        looked_after(None, client)
    }

    /// served(), with somebody to tell that a client says that it unmounted.
    fn looked_after(
        look: Option<Sender<Wake>>,
        client: impl FnOnce(&str, &SyncSender<Event>) + Send + 'static,
    ) -> (i32, String) {
        let img = TestTree::new().file("f", b"hello");
        let door = Door::new(Way::Private, "a", || None).unwrap();
        let (to, events, _) = door.listen().unwrap();
        let source = door.source();
        let path = source.strip_prefix('<').unwrap().strip_suffix(">:/a");
        let path = path.unwrap().to_owned();
        let client = thread::spawn(move || {
            let to = Panicking(to);
            client(&path, &to.0);
        });
        let ended = ended(|report| {
            let owner = Owner { uid: 501, gid: 20 };
            let mut server = Server::new(&img, owner, Root::All, "/a".into(), [7; 16], report);
            answer_all(&mut server, &events, look.as_ref())
        });
        client.join().unwrap();
        ended
    }

    /// A call of the user 501 without arguments, or with those in @args.
    fn call(program: u32, version: u32, procedure: u32, args: &[u8]) -> Vec<u8> {
        let mut user = Writer::default();
        [0, 0, 501, 20, 0].into_iter().for_each(|v| user.u32(v));
        let mut w = Writer::default();
        let head = [5, 0, 2, program, version, procedure, 1];
        head.into_iter().for_each(|v| w.u32(v));
        w.opaque(&user.into_bytes());
        [0, 0].into_iter().for_each(|v| w.u32(v));
        [&w.into_bytes()[..], args].concat()
    }

    /// The answer to @call on @stream after its head, if there is one.
    fn ask(mut stream: &UnixStream, call: &[u8]) -> Option<Vec<u8>> {
        write_message(&mut stream, call).ok()?;
        let answer = read_message(&mut stream, usize::MAX).ok()??;
        assert_eq!(Reader::new(&answer).u32(), Some(5));
        Some(answer[24..].to_vec())
    }

    #[test]
    fn it_serves_several_connections_until_it_is_unmounted() {
        let (code, said) = served(|path, _| {
            let of = || UnixStream::connect(path).unwrap();
            let (one, two) = (of(), of());
            let mut root = Writer::default();
            root.opaque(b"/a");
            let mounted = ask(&one, &call(100_005, 3, 1, &root.into_bytes())).unwrap();
            let handle = &mounted[4..36];
            for stream in [&two, &one, &two] {
                let attributes = ask(stream, &call(100_003, 3, 1, handle)).unwrap();
                assert_eq!(attributes[..8], [0, 0, 0, 0, 0, 0, 0, 2]);
            }
            ask(&one, &call(100_005, 1, 3, b"")).unwrap();
            // a last call is still answered
            ask(&two, &call(100_003, 3, 0, b"")).unwrap();
        });
        assert_eq!((code, said.as_str()), (0, ""));
    }

    #[test]
    fn a_bad_connection_ends_and_the_others_go_on() {
        let (code, _) = served(|path, to| {
            let good = UnixStream::connect(path).unwrap();
            let null = call(100_003, 3, 0, b"");
            ask(&good, &null).unwrap();
            for bad in [vec![0; MAX_CALL + 1], b"no call".to_vec()] {
                let stream = UnixStream::connect(path).unwrap();
                assert_eq!(ask(&stream, &bad), None);
            }
            // cut in the middle
            let cut = UnixStream::connect(path).unwrap();
            (&cut).write_all(&[0x80, 0, 1, 0, 1, 2]).unwrap();
            drop(cut);
            // more than there may be: some are closed at once, and none does harm
            let many: Vec<_> = (0..MAX_CONNECTIONS * 2)
                .map(|_| UnixStream::connect(path).unwrap())
                .collect();
            let answered = many.iter().filter(|s| ask(s, &null).is_some()).count();
            assert!(answered < MAX_CONNECTIONS, "{answered}");
            drop(many);
            ask(&good, &null).unwrap();
            to.send(Event::End(Ok(()))).unwrap();
        });
        assert_eq!(code, 0);
    }

    #[test]
    fn a_mount_that_fails_ends_the_server() {
        let (code, said) = served(|_, to| {
            let failed = Error::new(Class::HostIo, "mount_nfs: exit status: 1");
            to.send(Event::End(Err(failed))).unwrap();
        });
        assert_eq!(
            (code, said.as_str()),
            (3, "bcm: mount_nfs: exit status: 1\n")
        );
    }

    #[test]
    fn a_mount_that_is_gone_is_an_error_unless_the_client_said_so() {
        let gone = || Event::Gone(Error::new(Class::HostIo, "/m: no longer mounted"));
        let (code, said) = served(move |_, to| to.send(gone()).unwrap());
        assert_eq!((code, said.as_str()), (3, "bcm: /m: no longer mounted\n"));
        let (code, said) = served(move |path, to| {
            let stream = UnixStream::connect(path).unwrap();
            ask(&stream, &call(100_005, 3, 3, b"")).unwrap();
            to.send(gone()).unwrap();
        });
        assert_eq!((code, said.as_str()), (0, ""));
    }

    const SOURCE: &str = "</tmp/bcm-1/nfs>:/My disk";
    const ROOT: &str = "/dev/disk1s1 on / (apfs, sealed, local, read-only, journaled)\n";
    const OURS: &str =
        "</tmp/bcm-1/nfs>:/My disk on /Volumes/a (b) (nfs, nodev, nosuid, read-only)\n";
    const OTHER: &str =
        "</tmp/bcm-2/nfs>:/My disk on /Volumes/a (b) (nfs, nodev, nosuid, read-only)\n";

    #[test]
    fn the_word_of_a_client_ends_nothing_where_it_can_be_anybodys() {
        let (look, looks) = channel();
        let (code, said) = looked_after(Some(look), move |path, to| {
            let stream = UnixStream::connect(path).unwrap();
            for _ in 0..3 {
                ask(&stream, &call(100_005, 3, 3, b"")).unwrap();
                assert!(matches!(looks.recv(), Ok(Wake::Look)));
            }
            thread::sleep(AFTER_UNMOUNT + Duration::from_millis(500));
            ask(&stream, &call(100_003, 3, 0, b"")).unwrap();
            // the look at the mounts ends it
            let gone = Error::new(Class::HostIo, "/m: no longer mounted");
            to.send(Event::Gone(gone)).unwrap();
        });
        assert_eq!((code, said.as_str()), (0, ""));
    }

    #[test]
    fn our_mount_is_found_by_its_source() {
        let place = |table: &[u8], source: &str| {
            Ours::new(source.into(), Path::new("/Volumes/a (b)"), Some(table)).place(table)
        };
        for (table, want) in [
            (vec![ROOT, OURS], Place::There),
            (vec![ROOT], Place::Gone),
            (vec![], Place::Gone),
            // another one at the same folder, instead of ours and over it
            (vec![ROOT, OTHER], Place::Gone),
            (vec![ROOT, OURS, OTHER], Place::Covered),
            (vec![ROOT, OTHER, OURS], Place::There),
            (vec![OURS, "/dev/disk4 on /Volumes/a (hfs)\n"], Place::There),
        ] {
            assert_eq!(place(table.concat().as_bytes(), SOURCE), want, "{table:?}");
        }
        assert_eq!(place(OURS.as_bytes(), "</tmp/bcm-1/nfs>:/My"), Place::Gone);
    }

    #[test]
    fn a_mount_of_the_same_name_is_not_ours() {
        let line = |folder: &str| format!("bcachefs:/a on {folder} (nfs, read-only)\n");
        let (ours, theirs) = (line("/m"), line("/n"));
        let new = |table: &str| {
            Ours::new(
                "bcachefs:/a".into(),
                Path::new("/m"),
                Some(table.as_bytes()),
            )
        };
        for both in [[&ours[..], &theirs].concat(), [&theirs[..], &ours].concat()] {
            let it = new(&both);
            assert_eq!(it.place(both.as_bytes()), Place::There);
            assert_eq!(it.place(theirs.as_bytes()), Place::Gone);
            // umount would take the last of that name
            assert_eq!(it.to_unmount(Some(both.as_bytes())), "/m");
            assert_eq!(it.to_unmount(Some(ours.as_bytes())), "bcachefs:/a");
            assert_eq!(it.to_unmount(None), "bcachefs:/a");
        }
        // macOS writes the folder in another way: it is still found
        let other = line("/private/m");
        assert_eq!(new(&other).place(other.as_bytes()), Place::There);
        // not seen when it was mounted: any of the name will do
        let unseen = Ours::new("bcachefs:/a".into(), Path::new("/m"), None);
        assert_eq!(unseen.place(other.as_bytes()), Place::There);
    }

    /// A Mac with these mounts, on which the first umounts @fail. The @signals come while
    /// it mounts. Its first look is the one after the mount.
    struct Fake {
        mounts: Option<String>,
        fail: usize,
        signals: Vec<Signal>,
        to: Sender<Wake>,
        ran: RefCell<Vec<String>>,
    }

    impl Mac for Fake {
        const OFTEN: Duration = Duration::from_millis(1);
        const SELDOM: Duration = Duration::from_secs(3600);
        const SOON: Duration = Duration::from_millis(1);

        fn run(&self, program: &str, args: &[OsString]) -> Result<ExitStatus> {
            if program == MOUNT_NFS {
                self.signals
                    .iter()
                    .for_each(|&s| self.to.send(Wake::Stop(s)).unwrap());
            }
            let args: Vec<_> = args.iter().map(|a| a.to_str().unwrap()).collect();
            let mut ran = self.ran.borrow_mut();
            let fails = program == UMOUNT && ran.len() <= self.fail;
            ran.push(format!("{program} {}", args.join(" ")));
            Ok(ExitStatus::from_raw(i32::from(fails) << 8))
        }

        fn mounts(&self) -> Option<Vec<u8>> {
            self.mounts.clone().map(String::into_bytes)
        }
    }

    /// What keep() comes to on a Mac with @mounts when @signals come, "" if all is well,
    /// and the umounts it ran.
    fn kept(mounts: Option<&[&str]>, fail: usize, signals: &[Signal]) -> (String, Vec<String>) {
        let (to, stops) = channel();
        let mac = Fake {
            mounts: mounts.map(|m| m.concat()),
            fail,
            signals: signals.to_vec(),
            to,
            ran: RefCell::default(),
        };
        let mounting = Mounting {
            args: vec!["mounted".into()],
            source: SOURCE.into(),
            folder: "/m".into(),
            held: None,
        };
        // without a signal there is no connection either
        let open = Arc::new(());
        let _connection = (!signals.is_empty()).then(|| open.clone());
        let over = keep(&mac, Some(mounting), &stops, &Arc::downgrade(&open));
        let said = match over {
            Ok(Event::End(Ok(()))) => String::new(),
            Ok(Event::Gone(e)) => format!("gone: {}", e.msg),
            Ok(_) => "another event".into(),
            Err(e) => e.msg,
        };
        let mut ran = mac.ran.into_inner();
        assert_eq!(ran.remove(0), "/sbin/mount_nfs mounted");
        (said, ran)
    }

    #[test]
    fn a_signal_unmounts_our_mount_and_no_other() {
        use Signal::{SIGHUP, SIGINT, SIGTERM};
        let plain = format!("/sbin/umount {SOURCE}");
        let force = format!("/sbin/umount -f {SOURCE}");
        let well = |ran: &[&String]| -> (String, Vec<String>) {
            (String::new(), ran.iter().copied().cloned().collect())
        };
        let ours = Some(&[ROOT, OURS][..]);
        assert_eq!(kept(ours, 0, &[SIGINT]), well(&[&plain]));
        assert_eq!(kept(ours, 1, &[SIGINT, SIGINT]), well(&[&plain, &force]));
        assert_eq!(kept(ours, 0, &[SIGTERM]), well(&[&force]));
        assert_eq!(kept(ours, 0, &[SIGHUP]), well(&[&force]));
        // not known what is mounted: by its name it is no other
        assert_eq!(kept(None, 0, &[SIGTERM]), well(&[&force]));
        let (said, ran) = kept(ours, 1, &[SIGTERM]);
        assert_eq!(said, "/m: /sbin/umount: exit status: 1");
        assert_eq!(ran, [force]);

        let (said, ran) = kept(Some(&[ROOT, OTHER]), 0, &[SIGTERM]);
        assert!(said.starts_with("gone: /m: no longer mounted"), "{said}");
        assert!(ran.is_empty(), "{ran:?}");
        let (said, ran) = kept(Some(&[ROOT, OURS, OTHER]), 0, &[SIGINT, SIGINT]);
        assert!(
            said.starts_with("/m: something else is mounted over it"),
            "{said}"
        );
        assert!(ran.is_empty(), "{ran:?}");
    }

    #[test]
    fn a_mount_that_someone_else_ended_is_noticed_without_a_signal() {
        let (said, ran) = kept(Some(&[ROOT]), 0, &[]);
        assert!(said.starts_with("gone: /m: no longer mounted"), "{said}");
        assert!(ran.is_empty(), "{ran:?}");
    }

    #[test]
    fn a_signal_before_the_mount_spares_it() {
        for folder in [Some("/m"), None] {
            let mounting = folder.map(|folder| Mounting {
                args: Vec::new(),
                source: SOURCE.into(),
                folder: folder.into(),
                held: None,
            });
            let (to, stops) = channel();
            to.send(Wake::Stop(Signal::SIGTERM)).unwrap();
            let mac = Fake {
                mounts: None,
                fail: 0,
                signals: Vec::new(),
                to,
                ran: RefCell::default(),
            };
            let over = keep(&mac, mounting, &stops, &Weak::new());
            assert!(matches!(over, Ok(Event::End(Ok(())))));
            assert!(mac.ran.into_inner().is_empty());
        }
    }

    #[test]
    fn an_argument_is_quoted_for_a_shell() {
        assert_eq!(quoted("a 'b'".as_ref()), r"'a '\''b'\'''");
    }
}
