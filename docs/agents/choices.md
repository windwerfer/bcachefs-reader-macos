# Choices

Engineering choices agents made on their own, dated, newest first, one or two lines with the reason.

- 2026-12-30: A name is changed only after the target refused it, in steps: `_` for bytes that are no character, then lookalikes for `<>:"/\|?*`, control
  characters and a dot or space at the end (as `winbcachefs`); what is too long is cut to 255 UTF-16 units, then 255 bytes, then 143 (encrypted folders of
  some network disks), before its ending. A number is written as Finder does it, `Readme 2.txt`,
  and of a folder always last, `d.x 2`: what follows a dot there is no ending. Changed names alone: exit 0.
- 2026-12-30: A later export tries the same names in the same order. What it finds is its own if it is spelled so and has the size and date of the image (a link:
  its target); else the next number is tried. What is spelled like another entry of the image is that one's: so `Readme`, copied while `README` was damaged,
  is not taken for `README` later. This replaces what 2026-12-25 and an entry below say of names left out, and "the same name".
- 2026-12-30: The list has `other name: /OLD PATH -> NEW PATH` for each file, link and folder that is there under another name, in every export; what is in
  a renamed folder has no line of its own. `--rescue` alone names only the folders in which it saved something; a part is named by its own line.
- 2026-12-30: A part of a file whose name is not UTF-8 is called as the file is, with `.incomplete`, no longer escaped: so a target that refuses such names says it
  before the file is read.
- 2026-12-30: `crates/bcm/src/extents.rs` alone decides what a copy steps over, one look-up for each extent, whatever its key type. What follows the last
  extent before a node that cannot be read is "not read", also in the node before it, as `fs/` cannot read it either. Where only a read tells whether
  `fs/` takes nothing for zeroes or for damage (a shared extent that is not there, copies that are gone), one block is read to find out.
- 2026-12-30: Without an output limit `export` steps over whatever has no data or cannot be read, by extent, as `winbcachefs` does (`blind_to()`,
  `data_from()`): one extent can claim 2 TiB. What a rescue cannot read is a hole. `cat` writes the zeroes of a hole, as on Linux, however many.
- 2026-12-30: A full target ends an export only if a file without holes finds it full. One with holes is "not written" alone, exit 3, and the rest is
  tried: its size may be all that has no room, on a disk that cannot hold holes. So is one of a size that the target never takes.
- 2026-12-30: A file that is there already has a different date only if it is more than 2 seconds away from the image's (FAT keeps every other second),
  and not one hour, give or take those 2 seconds (FAT keeps local time, which some systems read an hour off after summer time). Of an image's date before
  1980-01-02 or after 2038-01-19 nothing is said, as not every target can hold it, and nothing of a file whose size and date may be damaged.
- 2026-12-30: A file or link that is there already is said to be "not checked" in every later export too, by what the image says of it (its extents are
  looked up, no data is read), exit 6: "312 files that were there already could not be checked." It counts as there already. One known to be damaged by
  its metadata is "not read", with what has its name left alone, and not counted as there already. One damaged only in its data is not found so.
- 2026-12-30: A folder that was there keeps its date if an export added nothing to it: a part that is removed again puts the date back that the folder
  had before the part was made. What somebody else changes there in that time is not noticed, and a folder of another user's does not let us set a date.
- 2026-12-30: What an export finds in the target under the name of an entry is that entry's from then on, so README and Readme are "the same name" in a second
  export too, and not both "there already". They are two files if the folder there spells both, whatever inode numbers it gives (FAT on a Mac gives
  all empty files one). Of a file with several names there, names that end alike in ASCII are taken for one if one has an accent as a mark of its own:
  we have no tables of characters, and a copy too many is better than a file that is missing in silence.
- 2026-12-30: Something of another kind under the name of an entry (a link for a folder, a folder for a file) is "left out", exit 7, with all in it
  counted, and has a line of its own at the end: the entry is not there in any form, and `cp -rn` ends with an error there too (tried on Linux). With `--rescue` alone a damaged file below it is "not written", exit 3: a rescue leaves out no damaged file in silence.
- 2026-12-30: A list is also written if files were there already and nothing else is to be said. A `.DS_Store` that is there is one of them, exit 0
  (before: "left out", exit 7). A second `--rescue` saves each part again as `NAME.incomplete-2`: nobody can tell a part from what a killed export left.
- 2026-12-30: `export --rescue` alone names in its list each file that it leaves out because nobody can check it, and says their number, exit 6; they are
  not counted as good. `list -R` counts the files as an export does, those below a folder with a wrong entry or damaged names included, but not special files.
- 2026-12-30: "This disk was not removed safely. The last changes were cut off and are lost." is said if a flush of the journal is torn, or a number is missing
  before a newer one; exit 0. A disk that was only not shut down gets no word, nor one that was used while it was still marked clean ([G53](../gaps.md)).
- 2026-12-30: "The newest changes on this disk are damaged and were left out.", exit 6, needs two torn flushes, or a whole one that was not read. A bucket of the
  journal that cannot be read says nothing alone; the search goes on behind it, up to four of them, as a newer flush there proves the older state.
  With a disk missing neither is said, as the others may have the changes. These two entries replace what 2026-12-25 and 2026-12-26 say of notes and times.
- 2026-12-30: A file whose truncate was cut off has the size that the truncate was to give it, as the next mount would, exit code 0 and no word. Not taken: the
  old size, as the last block that stays may already be written with zeroes past the new end, so the old file need not be whole.
- 2026-12-30: A failed read of a disk counts only by what it cost: a file that is not read, a node that is lost, or a newer flush behind an unread bucket of
  the journal. Copies of a superblock are not compared any more ([G37](../gaps.md)).
- 2026-12-30: "This disk is marked as having lost data earlier.", exit 0, stands for the marks alone: they are no evidence against what is read now, and what is
  lost now is found without them. All commands say it, `show-super` too.
- 2026-12-30: The mount gives a file whose entry contradicts it, but still no folder (a stand-in, exit 6): the entry can lead to a folder above,
  and a program that goes through the drive would not come to an end. `export` and `list -R` enter each folder once, so they give it.
- 2026-12-30: "and files may be missing" is said only if the index of the names (dirents), inodes, subvolumes or snapshots is damaged, a lost root of one
  included ([decision](decisions.md), 2026-12-30). A path that is not found is exit 5 on any image (this replaces 2026-12-25).
- 2026-12-30: A special file is still "not read" if its entry contradicts it: it may be a file, and nothing of it is copied. A file that nobody can
  check and for which the target has no room is skipped as damaged: its size may be wrong.
- 2026-12-29: `bcm mount --finder-name` lets in only connections that the kernel made, not whoever knows a secret: macOS tells every user the root's
  handle ([pitfall](../pitfalls.md)). For that reason MNT may be asked more than once, nothing is held back until the mount is done, and
  the handle is not compared in constant time: none of it would keep anybody out who got that far. The private socket stays the default.
- 2026-12-29: Who made a connection is read from `sysctl -b net.inet.tcp.pcblist_n`, a program as `/sbin/mount` is, as our crates allow no `unsafe`. The
  list counts only if it is right about our own end of the connection, so a changed form refuses everybody, never lets anybody in.
- 2026-12-29: On a port root gets no names and contents: another user's mount can be moved to our port by the kernel, and what a service of root
  read there would stay in that mount's cache. An UMNT there is only a reason to look at the mounts, every 0.2 s for 10 s.
- 2026-12-29: The guard of the port is a shell script in `/bin/sh` that has the port as its stdout and waits for the end of a pipe: no second
  program and no `unsafe`. It unmounts only what is ours at our folder, and nothing while something else is mounted over it.
- 2026-12-29: In `scripts/mount-trial.sh` an attack counts only if the same user succeeds with it where no door is: the calls at a port of the
  trial's own that leads to the private socket, a mount up to "connection refused". Without another user the trial fails. On GitHub's computers that
  user is an ordinary one in the owner's group, made by the workflow, which refuses to do so on any other computer.
- 2026-12-29: The source with a port is `bcachefs:/PORT/NAME`, not `bcachefs:/NAME`, so that it is unique; the port is no secret. HOST never has the
  label. In NAME `/`, `,`, `:` and what cannot be seen become `_`, at most 128 bytes.
- 2026-12-28: `bcm` reads a folder in pieces of 128 entries, as `androidbcachefs` does: far below the 1020 subvolumes that one transaction can look
  up. All entries count, not only subvolumes, as a listing does not tell them apart (`fs/` gives both as folders). A piece that does not get
  on is an error, so that a damaged folder cannot hold `bcm` for ever.
- 2026-12-28: The image with 3300 snapshots and 3300 subvolumes is made by `bundle.sh` and checked by `check.py crowded`, not by a row of
  `bcachefs-test-images`, and not handed to the Macs: the cause is the same code on every system. 3300, as with 1100 the old reader was right in some runs.
- 2026-12-28: The kit for a Mac compares with files made on Linux, using `shasum`, `find`, `readlink` and `awk`: a Mac without developer
  tools has no `python3`, only a program that offers to install them. So `check.py` stays for the computers that build.
- 2026-12-28: Its archive is a `.tar.gz` with a fixed name: it keeps the executable bits through GitHub's zip, every Mac has `tar`,
  and the guide can name the folder. One Mac builds both processors, as Apple's SDK has both; the Apple Silicon one, the faster.
- 2026-12-28: `check.sh` of the kit lets `bcm mount` put its socket into the kit's folder (`TMPDIR`), so that nothing is written elsewhere, unless
  the path is too long for a socket. The usual folder is used when the guide has the user mount by hand, and in `mount-trial.sh`.
- 2026-12-28: It refuses to start while the program has the mark of a download, and prints the command that takes the mark off this one folder,
  instead of letting macOS end `bcm` with a message about malware in every step.
- 2026-12-28: After a step that hangs the rest of that sample is left out, so that a `bcm` that always hangs costs minutes, not an hour.
- 2026-12-28: The guide's optional part on a real disk uses `sudo`, as macOS gives raw disks to root only. No script of ours does it.
- 2026-12-26: The look at the journal's buckets starts behind the newest entry that the open found whole and ends after 32 in a row
  that begin with an older one, no longer after all. Buckets are filled in ring order, so a single older one proves that nothing newer is behind
  it; 32, as many as `fs/` reads without a search, allow for damaged numbers and lost writes. Without such an entry on a disk, all are
  read. At least 32 reads (fewer in a smaller ring), at most one for each bucket, one at a time. Not taken: samples of a run of blank buckets, as a newer one
  between two samples would be missed ([G55](../gaps.md)); reads in parallel, as `os/macos_user` ends each read before it returns,
  so they need threads of the engine, and `fs/` too has only one reader for each disk.
- 2026-12-26: A whole flush left unread does not count if its time is before the disk's last mount, as for a disk marked clean. It
  counts if it gives no time or has no right checksum, or if the newest entry that was replayed is older than that mount too: then the last mount wrote
  nothing, and what is there is from the use that counts.
- 2026-12-26: The search for what the open missed begins at the bucket of the newest entry that the open found whole, not at the
  highest old number, which can be damaged. Behind the last bucket that begins with a newer number up to four are read whole as long as
  their beginnings are not known: more would cost every healthy disk that discards its journal, for a rarer damage ([G28](../gaps.md)).
- 2026-12-26: `bcm mount` says when it starts that a disk was not removed safely, or what damage is known already, and again when it ends:
  a mount can last for hours.
- 2026-12-25: `bcm mount` mounts without `soft` and with `deadtimeout=120` (older: `soft`, 60). With `soft` macOS ends a call after 4 to 30 s,
  whatever the other options say ([pitfall](../pitfalls.md)). Without it macOS waits: 5 s until it calls the server silent, then 120 s
  without any answer until it gives the mount up. That is enough for a disk to start or to try a bad place again, and a killed server
  does not hang the Mac for ever. `intr` stays, so that Ctrl-C ends a program that waits.
- 2026-12-25: If its mount is gone and macOS did not say so, `bcm mount` ends with an error, exit code 3: what was being read then is not
  whole. It looks every 5 s while no connection is open, else every minute, by running `/sbin/mount`: asking the folder itself could hang.
- 2026-12-25: Until the image is open a signal ends `bcm mount` as it ends any program, by one thread that takes all of them; from then on
  that thread hands them to the one that mounts. The engine's threads are started with the signals blocked, as before.
- 2026-12-25: A connection to `bcm mount` without a call within 10 s is closed: eight silent ones kept macOS out. After the first call it
  may be silent, as macOS's own is.
- 2026-12-25: The verifier of a listing in `bcm mount` is a hash of its names. If a client goes on with another one the answer is an I/O error,
  not "bad cookie", which macOS takes for the end of the folder ([pitfall](../pitfalls.md)).
- 2026-12-25: Before `bcm mount` says that a name is not there it looks into the folder's listing: an entry in the wrong place is only
  there, and macOS keeps a "not found". The other way, `nonegnamecache`, would leave the first answer wrong and make macOS ask again for
  each `._` name. The price is reading a folder's names once for its first name that is not there; the last four are kept.
- 2026-12-25: Once `bcm mount` has refused 65,536 files and folders it opens only files it knows to be good, and says so: it cannot keep
  more of them, and a file that was found damaged must not count as good again.
- 2026-12-25: In a folder that ignores case a name that `fs/` cannot fold, one that is not UTF-8 say, is "not found", for `cat` and `list` too:
  no entry can be looked up by it. If the listing has such a name it is damaged, and is shown as such.
- 2026-12-25: `bcm mount` shows an entry that leads to nothing, or may lead to the wrong file, as a file without rights, of size 1 and of 1970,
  instead of refusing its look-up: `ls`, `find` and `cp -R` leave a refused one out without a word, and damage must not look
  like success. Every call but GETATTR is an I/O error for it, which says more than the "Permission denied" of a mode. Size 1, not 0, as `tar`
  does not open an empty file ([pitfall](../pitfalls.md)). The price is made-up attributes; a name that is not in the image stays "not found" ([G46](../gaps.md)).
- 2026-12-25: The number of such a stand-in is a hash of its folder, its name and this run's secret, and its handle has another length than a file's:
  nothing has to be kept for it, however many a hostile image has, and it stays the same for the whole mount.
- 2026-12-25: A folder whose end may be missing keeps its I/O error ([G31](../gaps.md)) and gets no stand-in: that would need a name that the image does not have.
- 2026-12-25: `bcm mount` asks for `rsize` 256 KiB instead of 1 MiB: small files were read faster, a large one about as fast ([works](../works.md)).
- 2026-12-25: A symlink that macOS's NFS client would cut is refused with `NFS3ERR_NAMETOOLONG`, not with an I/O error, as nothing is damaged;
  APFS says the same of such a target. RFC 1813 does not list it for READLINK, but the client hands the number on. `bcm` ends
  with exit code 7, as an export that leaves such a link out.
- 2026-12-25: The server of `bcm mount` keeps up to 8192 inodes: almost every call needs that of its file. What there is against a file
  is still asked for each time. Entries of folders are not kept: whether macOS asks for one twice is to be counted first.
- 2026-12-25: `scripts/mount-trial.sh` checks what is right with a debug build, whose arithmetic is checked, and measures with an optimized
  one. That costs a second build on the Mac.
- 2026-12-25: The first mount experiment is NFS version 3, not 4: its calls stand alone and are few, while 4 needs a state of open files
  and locks. For its locks macOS can be told to keep them itself (`locallocks`).
- 2026-12-25: It listens on a local socket only, never on TCP ([why](../architecture.md)). Apple's man page does not name that way, so
  `scripts/mount-trial.sh` has to prove it on each macOS.
- 2026-12-25: The server is our own code over std: a few procedures, answered one after the other, as the engine has one thread. The
  crate looked at, `nfsserve` (BSD-3-Clause), brings tokio and other crates. Others were not compared closely.
- 2026-12-25: It is a command of `bcm`, not a crate of its own: the rules for damage, the tree and its tests are private to that
  crate. The part that needs no filesystem is in `bcm-core`, as for the other commands.
- 2026-12-25: A mount trusts no more than `cat` does: a damaged file fails when it is opened and at each read, and the end of a folder that
  cannot be read whole is an I/O error. A name that may lead to the wrong file is listed and leads nowhere (newer: a stand-in, above).
- 2026-12-25: Files in the mount belong to its user, with the image's mode bits but no setuid, setgid or sticky; reading is allowed
  whatever the bits say, as this user can read the image anyway.
- 2026-12-25: Mount options: `soft` and `deadtimeout=60`, so that a server that is gone gives an error and not a hang (newer: above); `actimeo=3600`, as
  the image does not change; `rsize=1048576`, to be measured against the default. Not `nobrowse`: the image is to be seen in Finder.
- 2026-12-25: `bcm mount` blocks SIGINT, SIGTERM and SIGHUP in all threads and waits for them in one, also for `bcm`'s stderr
  thread: a thread that does not block them would let the first Ctrl-C end the process and leave a mount without a server.
- 2026-12-25: After an open that replayed a journal, `bcm` reads the first block of every bucket of the journal, one after another,
  and whole only those that can hold something newer than what was replayed: a search by halves, as `fs/` has it, is what a
  damaged bucket misleads. More than 1,048,576 buckets on one disk are not looked at, and the answer is exit code 6.
- 2026-12-25: An entry whose checksum is right once its magic is put back counts as a flush, and so does one with a wrong checksum
  where the next one should be, whatever its number: alone it is the note, with another lost flush exit code 6. Other bits are
  not tried ([G28](../gaps.md)).
- 2026-12-25: A journal that was not shut down cleanly is exit code 0 if `fs/` went back by one flush at most: the owner wants a disk that was only not
  removed safely to be no error. Missing numbers alone, however many, are no error either, as in the Windows project: most were never flushed.
  A whole flush that was not read is damage, as it was written only after all before it.
- 2026-12-25: The checksums of one bucket are calculated over twice its size at most: each block of a hostile one can begin an entry
  that claims all the rest. A flush left over then counts as one that is not whole; entries that were never flushed do not.
- 2026-12-25: "Not a directory" and "not a regular file" are exit code 6, not 2, if nobody can verify the very inode that says so,
  as `list` asks. Damage elsewhere in the image leaves them 2: `cat` of a folder is a mistake, whatever data is lost.
- 2026-12-25: The superblocks are read again once for an open, and what is needed of them is kept: a layout can claim 61 copies of
  32 MiB, and what is lost is asked for each file of an export.
- 2026-12-25: `bcm list` names each entry whose inode nobody can verify, by what `export` asks too: the nodes that lead to the
  inode, and damage that is tied to no file. It prints the line all the same. That is one more look at those nodes for each entry,
  on a sound image too: a cheaper test first could miss a node whose damage is seen only when it is read.
- 2026-12-25: `hostile.py` is a program of its own beside `check.py`, whose reader and bundle it uses, and an option of `check.sh`:
  it judges by other rules, and needs nothing built or recorded that is not there. A copy is compared with the image and its
  changed bits after every run of `bcm`, not hashed: that is quicker, and says the same.
- 2026-12-25: What a damaged image leaves undecided is counted by its cause and printed, not taken for right in silence. An older
  state is allowed only where a journal is read and the damage lies in it, by the superblock's own list of its buckets.
- 2026-12-25: The memory of `bcm` in the image checks is what it holds (`ru_maxrss`, and `ps` while it runs), 2 GiB at most. No
  `RLIMIT_AS`: the engine reserves gigabytes of address space.
- 2026-12-25: The lies in the tests of `check.py` are named steps, not Python code that the stand-in runs: SonarCloud was right
  that code out of a data file is bad style. Three of its rules are off for `check.py` alone (`sonar-project.properties`): it is a
  developer's tool that opens the paths given to it, and rule 2.4 fixes its folder below `/var/tmp`.
- 2026-12-25: The damage for `trust.rs` is in four copies of one healthy image, many cases in one: each more image costs every
  Mac a listing, two exports and some reads. The row's differences are lines of `expected.tsv`, not code.
- 2026-12-25: A file whose length was being changed counts as damaged after a clean shutdown too: the key says that the change
  is not finished, whatever the superblock says.
- 2026-12-25: The profile of goal 2 is all of `windi-full` with two more rows, `bundle.sh full`: `main` runs it on four Macs, a test
  branch `small`. It costs half as much again as `small` ([works](../works.md)) and adds lz4, gzip, large folders and many snapshots.
- 2026-12-25: A `.DS_Store` that is in the target does not end an export, as any other file does: Finder makes one as soon as the
  folder is opened. It stays, as it can hold the user's own comments, and the image's is named as left out, exit code 7.
- 2026-12-25: `bcm export --rescue` alone looks for each good file in the target: one whose name the target does not take, or holds
  for another's, is named again with exit code 7, and those that are not there are counted, exit code 0, as a rescue into a
  folder of its own is no error. "There is nothing to rescue" is said only if all good files are there.
- 2026-12-25: `bcm export` holds each entry with its own name and the number of its directory, not with its path, and at most 4 GiB
  of them: a deep or invented tree must not take all memory of a Mac, and a real one of some millions of files still goes
  through ([G23](../gaps.md)). The names beside a file are read from the image again when they are needed.
- 2026-12-25: All of `bcm`'s stderr goes through a pipe and a thread of its own that escapes control characters: the engine writes
  its log straight to stderr, with names as the image has them, and has no place to step in without a patch. A panic is let out
  first; what is still in the pipe when a signal kills `bcm` is lost.
- 2026-12-25: `bcm export` closes every file with a checked `close()` before it gets its name: a share on a network tells
  there that it is full. For files over 1 MiB it also waits with a plain `fsync()`, not `sync_all()`, which on macOS empties
  the disk's own cache too (`F_FULLFSYNC`). Small files are not waited for: that costs a trip to the disk for each
  ([G21](../gaps.md)). `close()` comes from `nix` (MIT), which the engine's lockfile has: `rustix` has it only as `unsafe`.
- 2026-12-25: Every exported file, however small, is written as `NAME.incomplete` and renamed when it is whole, at the price of
  a rename each: a killed export must not leave a short `photo.jpg`. Where the target takes no such name the part is
  `bcm-1.tmp`, which never stays; so nothing is written under its own name any more, and nothing is read twice.
- 2026-12-25: The test images are made in CI's Linux engine job, which has the engine built already, and the Macs check them
  with the `bcm` that `test-macos.sh` built. All rows run on every Mac until a run shows that the time matters.
- 2026-12-25: What a Mac's volume does is written down by hand and tried, not found out and accepted: a wrong guess fails.
- 2026-12-25: `bcm version` gets its commit from the build scripts (`name_commit` in `scripts/lib.sh`). There is no
  `build.rs` that asks git: a build by hand says "commit unknown", which is true enough.
- 2026-12-25: At the passphrase prompt Ctrl-C and Ctrl-\ end the line instead of sending their signal; `prompt.rs` turns
  the echo back on and then sends it itself. A signal handler would have been the whole process's.
- 2026-12-25: `O_NONBLOCK` stays set on an open disk: its driver ignores the flag, and clearing it returns an error.
- 2026-12-25: A folder whose own inode lies in a damaged node gets its mode and time all the same, and is named as not
  verified: leaving them out would also lose those of many sound folders.
- 2026-12-25: An entry and its inode that disagree on the kind are damage like a wrong entry, by the rule of the engine's
  `__check_dirent_target()`; an entry for a subvolume also has to lead to a folder.
- 2026-12-24: `bcm export` keeps at most 32 directories open and opens the others again from the top; macOS allows 256 files.
- 2026-12-24: Whether two names of an image are one in the target is not computed: when a create says "exists", device and
  inode tell whether this export made what is there. So the rules of each file system are its own business.
- 2026-12-24: A link's target is one more thing a target can refuse; it counts as a refused name, exit code 7.
- 2026-12-24: An image argument that is the path of something is taken whole, also with a `:` in it; only else is it a list.
- 2026-12-24: An entry of a directory is right only if its inode names it back (`trust.rs`), by the rules of the engine's
  own fsck in `fs/posix/`: `check_inode_dirent_inode()`, `check_dirent_inode_dirent()`, `__check_dirent_target()`. A file
  with several names remembers one: another is right if the remembered one leads to the same inode. `list` and `cat`
  refuse what a wrong entry leads to; `export` takes a folder's contents by its right entry, and by a wrong one only as
  not verified.
- 2026-12-24: A file with an unfinished insert or collapse in the `logged_ops` btree counts as damaged; an
  operation that only has to be forgotten does not. That btree matters for all files if the filesystem was not shut
  down cleanly. At most 65536 such files are kept; past that no other is verified.
- 2026-12-24: A symlink's target is an error if it is empty, shorter than its inode says, or holds a NUL. A single NUL
  that ends it is accepted and left out: a lost extent reads as zeroes throughout, so none hides behind that one.
- 2026-12-24: A folder with something against its entry is exported without its mode and time, as the user's alone: its
  inode may be another folder's. A special file with a wrong entry is an error, not only one of a kind left out.
- 2026-12-25: For the test images Ubuntu's libblkid is replaced by a pinned one built from source, as `androidbcachefs`
  does. `format --force` would skip the version check too, but it is an option for wiping, and the generator does not pass it.
- 2026-12-25: The image check hashes every image after every single run of `bcm`, so a write is pinned to its command.
- 2026-12-24: The reader is called `bcm` for now, after `winbcachefs`'s `bcw`; `scripts/import-reader.sh --name` changes it.
- 2026-12-24: `crates/` is one workspace with one lockfile, at the engine's versions. clippy is in `lint.sh`, so the quick
  checks need the engine clone.
- 2026-12-25: `heavy.sh` kills a process that uses more than 6 GiB of memory of its own, so that the computer stays usable.
  Not `ulimit -d`: it counts what is reserved, and the engine reserves 256 MiB for each thread, so `bcachefs format` died.
- 2026-12-24: The Mac tests run one at a time under a time limit, so that a hang or a crash has a name; Linux runs them
  in parallel.
- 2026-12-24: `heavy.sh` goes on without `ionice`: some containers have no disk priorities.
- 2026-12-24: actionlint is part of `lint.sh`; Ubuntu packages are listed once, in `scripts/apt-packages.txt`.
- 2026-12-24: The errno table is built into the errno crate, where the raw conversions are, by `#[path]` as the futex
  crate does it. Its numbers are written out, so Linux tests it; the Mac test build compares each with `libc`'s at
  compile time, so a wrong number stops `scripts/build-macos.sh` without a Mac.
- 2026-12-24: macOS errors without a namesake on Linux: `ENOTSUP` is `EOPNOTSUPP`, `ENOATTR` `ENODATA`, `EPROCLIM`
  `EAGAIN`, `EFTYPE` `EINVAL`, `EAUTH` and `ENEEDAUTH` `EACCES`, the four for programs that cannot run `ENOEXEC`,
  `EQFULL` `ENOBUFS`, `ENOTCAPABLE` `EPERM`. RPC's five, `ENOPOLICY`, `EPWROFF`, `EDEVERR` and unknown numbers are
  `EIO`: `ENOPOLICY` is not `ENOENT`, which the engine takes for a normal "not there".
- 2026-12-22: New dependencies, macOS only (and in Linux's test build): `miniz_oxide` 0.8 (MIT OR Zlib OR Apache-2.0)
  for zlib, `ruzstd` 0.9 (MIT) for zstd. The same as `winbcachefs`; no C library to build for a Mac.
- 2026-12-22: `io-uring`, `linux-keyutils`, `owo-colors` and `log` are dependencies of every system but macOS now:
  the macOS layer uses none of them.
- 2026-12-22: `scripts/build-macos.sh` builds for macOS 14.4, the first with the futex calls, and compiles the tests
  with `true` as the linker, so that they cannot rot before there is a Mac.
- 2026-12-22: Time that stops during sleep is `CLOCK_UPTIME_RAW` through `clock_gettime`: the `libc` crate lacks
  `clock_gettime_nsec_np`. It is the clock the futex timeouts count by too.
- 2026-12-22: An image file has 512-byte sectors; a raw disk's come from its driver.
- 2026-12-22: `sysinfo` counts macOS's file cache as free memory and shows no swap: macOS leaves little unused and
  swaps early, and the engine's shrinkers would take either for a shortage.
- 2026-12-22: Modules of the macOS layer that name nothing of macOS are also built into Linux's tests
  (`portable.rs`, three lines in `fs/mod.rs`): without a Mac nothing else would run them.
- 2026-12-22: `winbcachefs`'s patch 0003 (percpu slots given back without the lock) is not taken. It answers
  Windows killing the other threads before the last one's destructors run; `exit()` on macOS, as on Linux, runs
  them with the other threads alive, so the lock's holder still releases it. Take it if a Mac hangs at exit.
- 2026-12-22: Patch 0002 is taken whole, though macOS needs only its `reserve()`; `commit()` does nothing there
  or on Linux. Splitting it would only make the siblings' copies differ.
- 2026-12-22: `scripts/lint.sh` fails once there is a Rust file, so that rustfmt and clippy cannot be forgotten.
- 2026-12-22: Engine work happens only on the clone's branch `macos`, and the scripts refuse anything else. In
  the sibling's scripts a detached HEAD at the pin would reset the branch and lose its commits.
- 2026-12-22: The patch scripts ignore the user's git settings, except for the download and the identity, so
  that patches come out the same on every machine.
- 2026-12-22: Export does not empty `patches/` by itself: a clone without commits more likely means the series
  was never applied. To drop the whole series, `git rm` it.
- 2026-12-22: The upstream pin starts at 66f0d49, the siblings' pin, because the spike ran on it.
- 2026-12-22: The documents follow `androidbcachefs`'s leaner set, not `winbcachefs`'s generated scorecard:
  less upkeep per session.
- 2026-12-22: Briefs are not kept as files; results go to the documents and the devlog, so no old brief can
  mislead a later session.
