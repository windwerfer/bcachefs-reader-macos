# Decisions

The owner's decisions, dated, newest first. An entry is never edited; a new one supersedes it.

## 2026-12-30: the number of a renamed file, as Finder writes it
- If two names are one at the target, the second becomes `Readme 2.txt`, as in Finder, not `Readme (2).txt` as in the Windows reader: each reader does what is
  usual on its system.

## 2026-12-30: a copy into a folder that holds files already
- Files that are there are skipped by default, and that alone is a success (exit code 0), as with `cp -n` and `rsync --ignore-existing`. The end says how
  many, their names are in the list.
- The size and the date of a skipped file are compared with those on the disk, without reading or replacing it. If some differ, the end adds it: "12 files were
  there already and were left as they are. 2 of them have a different size or date."

## 2026-12-30: "files may be missing" also for damaged snapshots
- "..., and files may be missing." is also said if the index of the snapshots or of the subvolumes is damaged: one bit there can hide nearly all
  folders. Before, only for a folder's list and the list of files (2026-12-29). For all three readers.

## 2026-12-30: tests on GitHub, and what a status report holds
- Finished work goes to a branch `test/TOPIC` on GitHub first, and to `main` only after it passed there; long tests too, in jobs below 6 hours. This
  computer runs the short checks. The cloud computer only after asking the owner. This replaces "sparingly" and the cloud part of 2026-12-24.
- What of a fault in bcachefs may be public, and what the owner wants to know at "status": rules 13 to 15 of `../bcachefs-shared/README.md`.

## 2026-12-30: the open points of the list beyond Linux
These replace what the next entry leaves open.
- "Rescue your files first ..." is no longer said, on all three systems; the guide may explain it. A small reader is not stricter than bcachefs itself.
- Pipes are left out like sockets and devices: their number on the screen, their names in the list. A flag only if somebody asks for it.
- The log is the system's log: bcachefs's messages unchanged, ours marked as ours. No extra message says that something is in the log.
- A file that exists at the target: skipped by default, and the end says how many. Later as choices: ask (this one or all), only newer, overwrite.
  An old file is replaced only after the new one is there completely, and never by a damaged one.
- A file whose recorded amount of data does not fit: tried on Linux, then asked at upstream as a question ("is this intentional?"), which the owner sends.
- A file in whose middle a change was cut off (a piece put in or cut out) gives an error, the reason stands in the log: Linux finishes the change by
  writing, which we never do, and there is no older state of it. A file that was being shortened is simply the shorter one. No fault of bcachefs.
- A missing disk of a set whose files are needed: the command line says which one to plug in and ends; the user can choose to go on without it.

## 2026-12-30: what the reader says and does beyond Linux, item by item
The owner went through the list made from the code. In general: no message that a user could not find explained at bcachefs; ours only for what is
special to the Mac.
- Not removed safely: said only if something was really lost. Newest changes damaged: one sentence, only when we know it.
- Marked as having lost data earlier: a note, no error.
- Nothing about missing checksums; no error if a second good copy was read; no limit on how much is copied.
- Damaged index: "Rescue your files first ..." is doubted by the owner, as people trust the tools on Linux more. The manager proposed to drop it,
  on Windows too; not confirmed yet. The sentence of 2026-12-29 on files that could not be checked stays.
- Names that the Mac cannot hold: lookalike characters, or a number.
- Special files: the closest that is possible (the manager's proposal: recreate pipes; sockets and devices as a number on the screen, their names in the list).
- A file that exists at the target is left alone, the copy goes on, and the end says what was skipped.
- The mounted drive opens files that could not be checked, as Linux does.
- A log for experts: bcachefs's messages unchanged, ours marked as ours; the system's log, or whatever other file system tools use.
- A file whose recorded amount of data does not fit: as on Linux, copied. First tried on Linux; a report to upstream is the owner's wish, and the owner sends it.
  For macOS this goes against what `winbcachefs` decided on 2026-12-26; to be settled for all three.
- A folder entry and its file contradict each other: the file is copied and counts as "could not be checked".
- A disk of a set is missing: if files need it, the user is asked to plug it in; if every file has a copy on what is there (a mirror), the disk opens.

## 2026-12-29: how a mount looks in Finder, and as light as possible
- We change the Mac as little as we can. A limit that comes from that is accepted, if it only concerns the looks.
- One entry in Finder's sidebar for each drive, so that each can be ejected by itself: "bcachefs", then "bcachefs 2". In it one folder for each
  partition, with the partition's name. That one more click is needed is fine.
- Other accounts of the Mac must not be able to read the files through a mount. (The administrator can read a disk anyway.)
- The safe way is the default, and the files come before a nice name. If a connection that allows the name cannot be shown to keep other accounts
  out, the private socket stays, with its "<", and the name becomes a setting, off by default. Its words: "Shows the drive with a proper name in
  Finder. Other user accounts on this computer may then be able to read its files while it is plugged in."
- The experiment for FSKit may install macFUSE on GitHub's throwaway Macs, not on the owner's.

## 2026-12-29: files that cannot be checked are copied, and it is said once
- A file that reads well, but whose part of the index is damaged, is copied under its own name. At the end stands once: "Part of the disk's
  index is damaged. 312 files were copied that could not be checked."
- The list beside the copy names them, apart from the damaged files. The exit code says that damage was found (6).
- A file that is known to be damaged is left out and named, as before.
- Approved as a case where we say more than Linux: the damage is there and can be seen. This replaces the rule that such files are left
  out. Built after the first test on the owner's Mac.

## 2026-12-29: what the project is, and how it speaks
- A small, calm reader that behaves like bcachefs on Linux, never writes to the disk, and speaks up only when something is really wrong.
  The test for a new idea: does it help somebody read their files, and would Linux do the same?
- A message says what happened, not what we suspect: "3 files could not be read", not "your disk may be damaged".
- It says what the user can do: which files are affected, and that the rest were copied.
- It does not blame bcachefs. If the fault can be ours, it says so.
- Only after a crash of the engine a "may" is right, as nobody knows the cause.

## 2026-12-29: like Linux, and a warning of ours only with approval
- The reader behaves as bcachefs on Linux does. We are a small project, and people trust upstream's word more than ours: no alarm because
  something *might* be wrong.
- It may say more than Linux only if something is definitely wrong and data may be lost, in few and specific cases. The owner approves
  each one.
- What the reader says beyond Linux today is listed for the owner after the first test on their Mac; until then nothing new is added.

## 2026-12-28: the engine runs in a process of its own
- If the engine crashes or hangs, our program stays usable, starts it again and tells the user: something went wrong, we cannot know what,
  the disk may be damaged. The user can try again.
- It must never loop: not on one file, not on one disk, an internal one included.
- Not built yet. The manager's plan: after the first test on the owner's Mac, and before any of the engine fixes below go.

## 2026-12-28: we do not repair bcachefs
- We stay very close to upstream and change its files only where that is absolutely necessary for the engine to run on macOS. A fault
  that Linux has as well is upstream's to fix: reported if it is important, else left.
- If one hits our users really hard, first a way not to trigger it, or a fix upstream; a fix of our own is the last resort.
- Tests of damaged images stay: they show faults of our own code.
- This replaces the entry below on fixes of our own, as far as the engine is meant, and "The fixes for damaged images ... go into this
  repository too" of 2026-12-25 for new ones. Which of `patches/0004` and `0015` to `0023` go is not decided yet.

## 2026-12-28: our own fixes do not wait for a report
- A fix that our reader needs is published here when it is ready, also if the bcachefs project has no report of it yet. This replaces
  "Findings without a public fix stay out of it" of 2026-12-25.
- Reports go to the bcachefs project one at a time, the most important first. The owner sends them.

## 2026-12-28: the name "bcachefs reader"
- The program is called "bcachefs reader", without the system's name in it, on every system. The command stays `bcm`.
- The repository is `windwerfer/bcachefs-reader-macos` (before: `macosbcachefs`; the owner renamed it on GitHub the same day).
  The siblings are `bcachefs-reader-windows` and `bcachefs-reader-android`.
- The README says at its top that this is no official part of bcachefs and that problems are reported here.
- No new repository may take the old name, or GitHub stops forwarding it. SonarCloud's project key, the folders on our computers and
  older entries keep `macosbcachefs`.

## 2026-12-25: names, test images, fixes, the mount trial
- The program is called `bcm`.
- The five new rows of damaged images go into the public `bcachefs-test-images`.
- The fixes for damaged images that the sibling ports already published go into this repository too, as bug fixes. Findings
  without a public fix stay out of it.
- The mount trial may use `sudo` on GitHub's throwaway Mac.

## 2026-12-24: builds, GitHub, what the repository holds
- Builds and long tests run at the lowest priority, one at a time, through `scripts/heavy.sh`; output goes to `/var/tmp`,
  not to `/tmp`. This replaces "or `/tmp`" of 2026-12-21.
- The project is public on GitHub. The manager pushes `main` after the checks passed; workers never push.
- The tests also run on GitHub's macOS computers, sparingly: they are lent to us for free.
- The repository holds what helps anybody who wants to use or develop it. How our own agents and computers are set up stays
  outside.

## 2026-12-22: start coding; test Mac over SSH
- Coding starts now. The details of the test Macs are sorted out later.
- Tests on a Mac run over **SSH**. Not set up yet.
- The test Macs run a recent macOS through OpenCore Legacy Patcher, so the plan's need for macOS 14.4 stands.

## 2026-12-22: a manager runs the project, workers do the work
The owner talks only to a manager session. The manager uses subagents for the work, to keep contexts small and
stop old text from steering new work. Written down in [manager.md](manager.md) and [worker.md](worker.md). This is the standing request to
use subagents.

## 2026-12-22: goal, hardware, sharing, publishing
- **Goal:** first a command-line reader, with a mount in Finder as the target.
- **Test Macs:** Intel Macs with recent macOS through OpenCore Legacy Patcher. So we build for
  Intel and Apple Silicon.
- **Sharing:** the Mac and Windows ports stay separate projects, so each can sit on its own bcachefs
  version. Shared is only what all projects need: the test images, later perhaps a neutral folder for more
  common parts.
- **GitHub:** public later, not in the first days.

## 2026-12-21: scope and boundaries
- **Read-only.** Writing is far in the future and out of scope.
- **Priorities:** data safety, reliability, code quality, and a sound project structure from day one.
- **Where agents write:** this folder and `bcachefs-test-images`. Other projects may be read; changing them
  needs a question first.
- **Build output** goes to `/var/tmp` or `/tmp`. The toolchain is shared with the other projects, because
  disk space is short.
- **Otherwise** the rules of the sibling projects apply. Commit trailers and "the owner pushes" come from
  there.
