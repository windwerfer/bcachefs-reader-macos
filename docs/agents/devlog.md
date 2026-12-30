# Devlog

One short entry per finished piece of work, append-only, oldest first.

- 2026-12-21/22, feasibility: read both sibling ports; a throwaway spike compiled the engine for both Mac
  architectures ([works](../works.md)). Not run on a Mac.
- 2026-12-22, foundation: rules, manager and worker roles, documents and `scripts/docs-check.sh`.
- 2026-12-22, foundation: a fresh agent played a new manager from the files alone; 13 of its 14 findings fixed
  (commit hook, start-up list, where code goes, when a session ends).
- 2026-12-22, foundation: scripts that rebuild the engine clone, export its patches, lint and run every check
  ([works](../works.md)).
- 2026-12-22, goal 1: the engine's patch series starts with four of `winbcachefs`'s first five patches; Linux build
  and tests as on plain upstream, both changes confirmed ([works](../works.md)); its 0003 left out
  ([choices](choices.md)).
- 2026-12-22, goal 1: `os/macos_user` written as patches 0005 to 0013; the engine library compiles for both Mac
  architectures and Linux is unchanged ([works](../works.md)). Not run on a Mac. Next: the errno table
  ([G2](../gaps.md)).
- 2026-12-24, foundation: `scripts/heavy.sh` and `scripts/env.sh`, after `winbcachefs`'s: heavy jobs share one lock with
  the sibling projects; all output and temporary files are below `/var/tmp/macbcachefs`.
- 2026-12-24, goal 1: every macOS error number has its Linux errno, in one table that Linux tests and the Mac test
  build checks against `libc` (`patches/0014`, [G2](../gaps.md)); what was built is in [works](../works.md).
- 2026-12-24, foundation: GitHub workflow, `scripts/test-macos.sh`, `scripts/cloud-setup.sh` ([cloud jobs](cloud-jobs.md)).
  The set-up was tried in an Ubuntu 24.04 folder; nothing has run on GitHub or a Mac yet.
- 2026-12-24, goal 2: `winbcachefs`'s reader imported as `bcm`, with a script that merges later changes, lints,
  `scripts/test-reader.sh` and CI jobs.
- 2026-12-24, goal 2: `bcm export` has a writer of its own that also works on macOS: below open directories, links, modes,
  times, and names the target refuses left out alone ([G10](../gaps.md), [G14](../gaps.md)). Not built or run yet.
- 2026-12-24, goal 2: the reader checks each entry against its inode, files with a change that was cut off, the targets
  of symlinks and failed reads of a disk ([choices](choices.md), [G15](../gaps.md)). Not compiled or run yet.
- 2026-12-25, goal 2: `scripts/images/`: bundles of real test images made on Linux, `bcm` checked on them there and on any
  other computer ([test images](../test-images.md)), and tests of the check itself. No bundle was made with our engine yet.
- 2026-12-25, goal 2: `ci.yml` makes the test images once on Linux and checks `bcm` on them on the Macs; `bcm version` names its
  commit; the image check notices a check that was left out. Written, not yet run on GitHub.
- 2026-12-25, goal 1: the points of a review of `os/macos_user` fixed: tests for the prompt, the stack traces and the
  start-up, an open that never waits, free memory in the kernel's pages, Ctrl-C at the prompt; two wrong look-ups of
  symbols found on the way ([G19, G20](../gaps.md)). Not compiled or run yet.
- 2026-12-25, goal 1: the futex test `turns_lose_no_wake` hung once on Linux: it read its word twice a round, and could wait on
  the last turn after it was taken. It reads once now; `build-linux.sh` and `test-reader.sh` limit each test program's time.
- 2026-12-25, goal 2: test images with entries, inodes and data that do not agree ([test images](../test-images.md)), written in the
  generator and in `scripts/images/`; checked with the stand-in for `bcm` only. They need a new pin in `TEST_IMAGES`.
- 2026-12-25, goal 2: the points of a review of the reader fixed: the newest state of an inode after a snapshot, names given only
  to whole files, errors of the close, notes for a wrong count and a missing disk, escaped text on stderr, a limit of memory,
  advice to rescue before a repair ([choices](choices.md), [G21 to G25](../gaps.md)). Not compiled or run yet.
- 2026-12-25, goal 2: the images with damage were made and `bcm` passed them; one of its checks could be switched off unnoticed, so
  the image check now compares what an export names and counts, on stderr and in its list ([works](../works.md)).
- 2026-12-25, goal 2: the reader after its review ran on Linux and on macOS 15 Intel and 26 Apple Silicon, tests and images
  ([works](../works.md)); goal 2 goes to `main`. Open in its gates: the profile, flipped bits, a release build.
- 2026-12-25, goal 3, first experiment: `bcm mount`, a read-only NFS server on a local socket for macOS's own client, with tests of the
  protocol, `scripts/mount-trial.sh` and its workflow ([choices](choices.md), [G30 to G36](../gaps.md)). Not compiled or run yet.
- 2026-12-25, goal 3: `bcm mount` ran on a Mac for the first time, macOS 15 on Intel, with two failures ([works](../works.md)). Changed since: a link
  target that macOS would cut is an error, inodes are kept, and the trial asks why another user is refused, counts calls and
  measures an optimized build ([G45 to G47](../gaps.md)). The changes are not compiled or run on a Mac yet.
- 2026-12-25, goal 3: the second run of `bcm mount` on a Mac passed ([works](../works.md)); macOS's `cp -R` drops a damaged entry in silence
  ([G46](../gaps.md)), which decides how such an entry is shown.
- 2026-12-25, goal 3: `bcm mount` shows a damaged entry of a folder as a file that nobody can open, and the trial now fails if `ls`, `find`,
  `cp -R`, `ditto` or `tar -v` do not name it ([G46](../gaps.md), [choices](choices.md)). `check.py`'s tests pass on Linux; the server is not compiled or run yet.
- 2026-12-25, goal 3: the points of a review of `bcm mount` settled: it touches no mount but its own and notices when that is gone, a slow disk
  no longer makes good files fail, Ctrl-C works while the image is opened, damage is not forgotten, folders have a limit of memory
  ([choices](choices.md), [G33, G60 to G62](../gaps.md)). The trial has a check for each that shows on a Mac. Not compiled or run yet.
- 2026-12-25, goal 3: the fourth run of `bcm mount` on a Mac: slow disk, forced unmount and Ctrl-C at the prompt work; one check of the trial
  itself was wrong and is corrected, not run again ([works](../works.md)).
- 2026-12-25, goal 2: `scripts/images/hostile.py` runs `bcm` on copies of the test images that are cut short or have changed bits
  ([test images](../test-images.md#damaged-copies)).
- 2026-12-25, goal 2: with a damaged journal `bcm export` names each folder whose mode and time may be wrong, as it did with a damaged
  node of the inodes. Found by the damaged copies. Not compiled yet.
- 2026-12-25, goal 1: the RCU stress test passed on Apple Silicon, and fails there without its fence ([works](../works.md)).
- 2026-12-25, goal 1: nine fixes for damaged images from the sibling ports, `patches/0015` to `0023`, and `0004` in its newer
  form; built and tested on Linux, not yet run on a Mac ([works](../works.md)).
- 2026-12-25, goal 2: what the damaged copies showed in `bcm`: a superblock without a checksum is said, a name that damage may hide
  is no "not found", an export that could read nothing has last words, `list` names what it cannot verify, and `export` a folder
  with a wrong entry below a doubted one ([choices](choices.md), [G37](../gaps.md)). `hostile.py` follows. Only the tests of the
  image check ran; the reader is not compiled yet.
- 2026-12-25, goals 1 and 2: the fixes for damaged images and the RCU's own tests passed on macOS 15 Intel and 26 Apple Silicon
  ([works](../works.md)); goal 1's gates are met.
- 2026-12-25, goal 2: the points of a review of the damaged copies fixed: `hostile.py` takes for an older state only what a killed
  `format` can leave, and `bcm` reads the superblocks again once for an open ([choices](choices.md)). Only the tests of the image
  check ran; the reader is not compiled yet.
- 2026-12-25, goal 2: `bcm` says when a disk was not removed safely and when it was last plugged in, and ends with 6 if
  that is more than one flush back ([choices](choices.md), [pitfalls](../pitfalls.md), [G28](../gaps.md)); `hostile.py` checks
  it against the journal of the undamaged image. Only the tests of the image check ran; this state of `bcm` is not compiled yet.
- 2026-12-25, goal 2: the points of a review of how `bcm` tells what a journal lost: it looks at every bucket, a failed read is no
  silence, entries lost before the last use do not count, and missing numbers alone are the note ([choices](choices.md),
  [pitfalls](../pitfalls.md), [G28, G52, G53](../gaps.md)). Only rustfmt ran on it; it is not compiled yet.
- 2026-12-25, goal 2: `check.py` fails if `bcm` calls a row that was shut down an older state or a disk not removed safely, and
  `hostile.py` compares a file that is cut short with the beginning of the right one, and takes a missing one for right only if
  the journal names it after the last flush but one ([test images](../test-images.md#damaged-copies)). The tests of the image
  check ran; the checks did not run with this state of `bcm` yet.
- 2026-12-25, goal 2: a second review of the journal's evidence, by reading, found nothing that keeps it from `main`; its smaller points are
  [G54 and G55](../gaps.md). At 4676a8d all 239 tests passed on Linux, and both Mac targets compiled (cloud job 23).
- 2026-12-26, goal 2: `hostile-images` with the journal's evidence merged into `main` after a run on both kinds of Mac and 1536 randomly damaged copies
  without a failure ([works](../works.md)).
- 2026-12-26, goal 2: the four rare cases of a lost journal end ([G54](../gaps.md)) fixed in `journal.rs`, each with a unit test
  ([choices](choices.md)). Only rustfmt ran on it; it is not compiled yet.
- 2026-12-26, goal 2: the look at the journal's buckets ends where only older ones follow ([G55](../gaps.md), [choices](choices.md)); a
  journal with much space never written or discarded is still read bucket by bucket. Only rustfmt ran on it; it is not compiled yet.
- 2026-12-26, goal 2: a clock set back during the last use no longer hides a lost flush, from a review of these two ([choices](choices.md)). `check.py` no longer calls a rescued link wrong because another one has the same target: that depended on which inodes a new bundle put into the damaged node.
- 2026-12-26, goal 3: `bcm mount` merged into `main` after its fifth run on macOS 15 Intel passed ([works](../works.md)). Not yet run on Apple Silicon.
- 2026-12-26, goal 2: its gates are met ([works](../works.md)); the reader `bcm` is on `main` for both kinds of Mac.
- 2026-12-28: renamed to `bcachefs-reader-macos`, the program is "bcachefs reader" ([decisions](decisions.md)): links, README, the line of `bcm version`, scripts. Found by
  reading: a folder with very many snapshots may hang `bcm` ([G72](../gaps.md)).
- 2026-12-28, goal 2 and 3: a kit with which the owner tries `bcm` on their own Mac without developer tools: `scripts/mac-kit/`,
  `.github/workflows/mac-kit.yml` ([test images](../test-images.md#the-kit-for-a-mac), [choices](choices.md)). Its check passed its tests on Linux,
  with stand-ins, also in bash 3.2; then the kit was built on GitHub and passed on two Macs ([works](../works.md)).
- 2026-12-29: `bcm` reads a folder in pieces, so one full of snapshots no longer hangs it ([G72](../gaps.md), [works](../works.md)), with unit tests and
  an image of 3300 in `bundle.sh`. Found on the way: [G73, G74](../gaps.md).
- 2026-12-29, goal 2 and 3: the owner tried the kit on their own Mac: all steps passed, and `bcm mount` works in Finder ([works](../works.md)). Found: [G75 to G78](../gaps.md).
- 2026-12-29, goal 3: a mount has the filesystem's name (`<SOCKET>:/NAME`), and `bcm mount --finder-name` shows it in Finder as "bcachefs" over a port
  of this Mac, off by default ([architecture](../architecture.md), [choices](choices.md), [G79 to G81](../gaps.md)). Unit tests on Linux; the attacks of another
  user are in `scripts/mount-trial.sh`, not run yet.
- 2026-12-30, goal 3: the names of a mount and `--finder-name` compile, also for both Macs, and pass their unit tests on Linux; the attacks ran there as far
  as Linux allows ([works](../works.md)). Found: a name of dots only was let through; the guard gave the port away if `/sbin/mount` failed once. In the trial an attack now has to succeed where no door is, and
  one that is left out is a failure. Not run on a Mac.
- 2026-12-30, goal 3: the same ran on two of GitHub's Macs with a second account, which was refused everywhere ([works](../works.md)).
- 2026-12-30, goal 3: files that nobody can check are copied under their own names, listed and counted in one sentence, exit 6; `cat`, `list` and the
  mount give them too. `--rescue` is for damaged files only. The long advice, "the damage may be why" and the names of btrees are off the screen; the
  btrees are in the list. Unit tests pass on Linux. `scripts/images/` still expects the old words and names, so its checks fail until they are changed.
- 2026-12-30, goal 3: `bcm` says less, as the owner decided: one sentence each, only if it is known, for changes that were cut off (exit 0), newest changes that are
  damaged (exit 6) and a mark of data lost earlier (exit 0); nothing about checksums that are missing, failed reads that a copy made good, or a file whose
  amount of data does not fit (G22, G37 closed). A file that was being cut is the shorter one. Unit tests and the made images of `crates/bcm/tests` pass on Linux;
  by hand `list`, `show-super` and `export` gave the wanted words on six images of the small bundle. `scripts/images/` still expects the old words.
- 2026-12-30, goal 3: `scripts/images/` expects the new words of `bcm`: the one sentence on a damaged index with its number, the list that names what was
  not checked, the shorter file. No exception for a recorded amount that does not fit. Bundles made before need their answers recorded again.
- 2026-12-30, goal 3: `bcm export` goes on in a folder that holds files: what is there stays, is counted at the end and named in the list, with a word on
  a different size or date. Unit tests on Linux; not yet run on a Mac.
- 2026-12-30, goal 3: no output limit any more, `--max-output` and `--no-limit` are gone. An absurd size costs `export` what the file's data cost; a target that
  has no room for it leaves out that file alone. Unit tests on Linux; the images with claimed sizes and the hostile runs are still to be run.
- 2026-12-30, goal 3: `check.py` exports each row a second time into the same folder and compares: nothing changed, all counted as there already. Tried with
  the stand-in only; bundles made before need their answers recorded again, as each row now takes one run more.
- 2026-12-30, goal 3: pipes, sockets and devices are a number on the screen and names in the list, as decided: before, up to 100 were named on the screen, and
  without another loss there was no list. `check.py` expects it. Unit tests on Linux, `test-check.sh` with the stand-in.
- 2026-12-30, goal 3: `bcm export` leaves no file out for its name: lookalikes, a number or a cut, listed as old and new, and found again by the next export
  and by `--rescue`. Unit tests with stand-ins on Linux; `check.py` and the kit expect it on a Mac, tried with their stand-ins only; no Mac, FAT or exFAT yet.
- 2026-12-30, goal 3: a second `bcm export` into a folder is as honest as the first: it says again what nobody can check (exit 6), names what something of another
  kind stands for (exit 7), and leaves the dates of folders alone to which it adds nothing. New folders have their rights for others at once ([G88](../gaps.md)).
  Numbers in names are written as Finder does. Unit tests on Linux, two images by hand, `check.py` with its stand-in only; no Mac yet.
- 2026-12-30, goal 3: an export ends also where a long hole or space without data comes before a damaged node of the extents, and where keys without
  pointers claim 2 TiB each: it steps over them by extent (`crates/bcm/src/extents.rs`), and what lies in the damaged node stays "not read". Before, it
  read them 1 MiB at a time. Unit tests with a stand-in whose look-ups fail; by hand on Linux three images of a file of 8 TiB ended in seconds.
