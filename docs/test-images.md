# Test images: the reader on real filesystems

`bcm` is checked on real bcachefs images against what the image is known to hold. The images come from
`bcachefs-test-images`, at the commit in [`TEST_IMAGES`](../TEST_IMAGES); its `docs/format.md` describes manifests
and bundles. Image files only: no device, mount, loop device or root.

## Running it

| Where | Command | What it does |
|---|---|---|
| Linux | `scripts/images/bundle.sh small` | builds the engine's `bcachefs`, `bcm` and the generator's fixture; makes the images, packs them, checks `bcm`, records its answers. The bundle is `/var/tmp/macbcachefs/images-small/bundle` |
| Linux, and for each push to `main` | `scripts/images/bundle.sh full` | also old versions, lz4, gzip, large folders, many snapshots |
| Linux | `scripts/images/bundle.sh mount` | a few rows, and an image with one large file, for `scripts/mount-trial.sh` on a Mac |
| Linux | `scripts/images/bundle.sh kit --export` | three rows, and from them the samples of [the kit](#the-kit-for-a-mac) |
| a Mac, or Linux | `scripts/images/check.sh BUNDLE` | builds `bcm` and compares it with the bundle; runs no other bcachefs program. `--row ROW` takes one row |
| a Mac, or Linux | `scripts/images/check.sh BUNDLE --hostile` | the same `bcm` on damaged copies of the images: [below](#damaged-copies) |
| Linux | `scripts/images/test-check.sh` | the tests of the check itself, with a stand-in for `bcm` |

Ubuntu needs the packages of `scripts/apt-packages.txt` and `scripts/images/apt-packages.txt`; `scripts/cloud-setup.sh` installs
them. A bundle holds answers only if every check passed when it was made; without them `check.sh` refuses it.

## What is compared

1. The generator's manifest is the truth. It is made from a seed, without bcachefs, and must be the one committed
   in `bcachefs-test-images`.
2. `show-super` on Linux is compared with upstream's own program.
3. What no manifest can know (the superblock's text, times that `format` set, what a killed `format` left) is
   recorded on Linux and must be the same elsewhere, byte for byte.

| Command | Check |
|---|---|
| `list -R` | each entry's kind, mode, size, time and link target; the whole text as on Linux |
| `cat` | the hash of up to 40 files a row (5 if encrypted, 10 of `trust`); a path that is not there: exit code 5; in the row `casefold`, other cases |
| `subvolumes` | the text that follows from the generator's operations |
| `show-super` | upstream's text, but for the part about the host's disk |
| `export`, only with `--export` | everything it wrote, compared with the manifest: next section. Then once more into the same folder: nothing changes, all of it is counted as there already, none of it is called different, and what could not be checked is said again with the same exit code |
| `export --rescue`, only with `--export` | the rows below: what it saved, under which name, with whose data |
| refusals | exit code, message, and no output |
| every row but `unclean` | no answer says that changes were cut off or left out, or that data was lost earlier: nothing of the journal is lost, in `cut-off` neither |
| every row with a sound index | not a word on the index, and in an export's list no file that was not checked. The others (`INDEXED` in `check.py`) must say it once, with the right number, and "files may be missing" only in `damaged-inodes` |
| damaged rows | exit code 6, the damaged entry named, everything healthy still right |
| encrypted | nothing without the right passphrase, which no message prints |

After **every run** of `bcm` each image file must have the SHA-256 it had before. A run has a time limit
(`--limit`, 120 seconds), a pipe as its stdin, and may not write a file over 256 MiB: a write past that fails. An exit code that `bcm` does not define
is a crash. How often `bcm` was run for each command is recorded too: if a check is left out elsewhere, that
fails. The number depends on the images, as the killed `format` leaves another number of files each time. Images are unpacked one row at a time and read in blocks.

## Folders full of subvolumes

For `small` and `full`, `bundle.sh` also makes an image of its own, no row and not in the bundle, with 3300 snapshots in one folder and 3300
subvolumes in another. `check.py crowded` compares `bcm list` of both with the ops file: each name once, in order, exit code 0
([pitfall](pitfalls.md)). `subvolumes` is not asked there: too slow ([G73](gaps.md)).

## Entries, inodes and data that do not agree

The generator's profile `trust` proves the checks of `crates/bcm/src/trust.rs` and of a damaged btree node of the inodes
on images. Its row `trust` is healthy: hard links, one with the name its inode remembered removed and one renamed, a pipe, a
socket, device nodes, nested, renamed and deleted subvolumes, snapshots. Nothing of it may be refused, saved or called unchecked. The other rows
are that image with one kind of damage:

| Row | What is damaged |
|---|---|
| `wrong-entries` | entries that lead to another file, folder or subvolume; entries of another type than their inode; a lost name of a hard link; a symlink without its data, and one shorter than its inode says |
| `cut-off`, `cut-off-clean` | files of which a truncate, an insert or a collapse was begun; without and with a clean shutdown. The first is given with its new, shorter size and is right; the other two are refused. A fourth file, whose insert was finished, is right |
| `damaged-inodes` | one bit in a btree node of the inodes: the mode of one folder. Everything with its inode in that node is given, but cannot be checked |

There **every** difference from `trust` is a line of `scripts/images/expected.tsv`, by hand from the generator's ops: what
`list -R` names and leaves out, what `cat` refuses or cannot check, what `export` leaves out and `--rescue` saves. All else must be right,
with exit code 6 for the whole image. Only what lies in the damaged node is taken from the bundle's `damaged.tsv`.

In these rows and in `trust` an export, with and without `--rescue`, must name exactly what is expected: "not read" on stderr and
in its list, "not supported", "not checked" and "folder not checked" only in the list. Its last words must give the
right numbers; that of the files not checked is the number of their lines in the list. What is not compared:
[G26](gaps.md).

## Export

`--export` switches it on, for `bundle.sh` and `check.sh`; a run without it says so ([G18](gaps.md)). Make the bundle with it
too: the row `unclean` needs the content recorded.

Differences that are right are in `scripts/images/expected.tsv`, by hand and by row: pipes, which are left out and counted; on
a Mac a link target that is too long, and the new names of names that are not UTF-8 and of the second of two names that differ
in case. A file with another name must have the content of the old one, and the list and the last words of both exports must say so. Any
other entry left out must be named on stderr or in the list. Any other difference fails, and so does an expected
one that does not occur.

The file also says how a Mac's volume treats such names. The check tries that itself, without `bcm`, prints what it found
("the volume exported to: ..."; on GitHub a notice of the run) and fails where the file is wrong. A volume that heeds case
fails for that reason: use the default kind. It was found as written on macOS 15 and 26
([works](works.md)). Mode bits above 0777 and a link's own mode are not compared.

## Damaged copies

`scripts/images/check.sh BUNDLE --hostile` runs `bcm` on damaged copies of the images (`scripts/images/hostile.py`).
`bcachefs-test-images` makes 32 of each image file from a seed: 8 cut short, 24 with 1 to 32 bits changed in a block in use.
Without more options that is the row `unclean`, whose journal has to be replayed; `--wide` takes every row that is not refused or damaged as it is, `--row ROW` one,
`--seeds N` N times 32 variants, `--jobs N` N at a time. `--limit` and `--memory` bound each run: 60 seconds, 2 GiB held in memory.
The bundle has to be made with `--export`.

Each copy is asked with `show-super`, `list -R`, `subvolumes`, `export`, `export --rescue`, and `cat` of up to two files that
the export did not give and two that it gave. **A failure is:**

- a crash, a signal, an exit code that `bcm` does not define, a hang, too much memory, or a change of the damaged image, looked
  for after every run; exit code 2, 3, 5 (not found) or 8, which do not say that the image is damaged, but for the last line of the table; an error without a message; an export with exit code 6 and without its last words;
- **with exit code 0:** any answer that is not the undamaged image's, named on stderr or not, or a file that is missing;
- **with any exit code:** a file or folder under its real name that is not right, or not in the image, unless the list names it as not
  checked, the sentence on the damaged index gives the number of such lines, and the exit code is 6; a file under its real name that is
  called damaged; a file saved by `--rescue` that is not named; that sentence twice, in other words or with another exit code;
- a file that is missing, unless it or its folder is named as not read, or the sentence says that files may be missing. It may say so only if
  the list names the btree of the names, inodes, subvolumes or snapshots; an entry of a listing that is not right without that sentence.

**What nobody can decide is counted,** printed as "not decided", and no failure:

| Counted | Why |
|---|---|
| an older state, said with exit code 6 | Only in the row `unclean`, and only if the damage is in the journal. A file may be missing or shorter there, and have the time at which `format` made it; one that never was in the row, is larger, has data that are not the beginning of the right ones, or another mode, link target or time, is a failure. The journal of a filesystem that was shut down cleanly is not read, so in all other rows any other state is a failure. If `bcm` says only that the image is damaged, it has to name each file and folder that is not right: the btrees can also hold a newer state |
| the state of the flush before the newest, exit code 0, or 5 from `cat` | By the same rules, and only with the sentence that the last changes were cut off. `hostile.py` reads the numbers of the flushes in the journal of the undamaged image, and the number up to which `fs/` says that it replayed must be the last but one. A file may be missing only if the journal names it first after that flush. Any other older state needs exit code 6 ([choices](agents/choices.md)) |
| another line of `show-super`, exit code 0 | Only in the row `v1.37-empty`, whose superblock has no checksum, and only for a bit changed in one of its copies: nothing is said of a missing checksum ([decision](agents/decisions.md), 2026-12-30) |
| something missing, or another line in a listing, with only the sentence on the index to say so | it says so for the whole image: which files are missing nobody can know |
| what is wrong in a file that the list names as not checked | by [decision](agents/decisions.md) of 2026-12-29 it is copied |
| a size of more than 256 MiB, exit code 3 | the size may be right. Only if each file that is not written is "too large"; `cat` must have given the right data and then zeroes |

A file whose recorded amount of data does not fit is given without a word, as on Linux ([G22](gaps.md)). No copy tried so far showed one, so
there is no exception for it: if one comes up it fails, and gets its row and variant named in `hostile.py`.

A failure, an older state, and what only the sentence on the index tells are printed with a **recipe**: row, number of the image file, seed, variant, and the size or the
bits. `--row ROW --seed SEED --variant NAME` makes it again, **on the same bundle only**: `format` gives each new bundle other
images, so keep the bundle of a failure. The size and bits alone are enough to change a copy of the image by hand.

## The kit for a Mac

For somebody without developer tools: one folder with `bcm` for both processors, `scripts/mac-kit/check.sh`, its `GUIDE.txt`
and three samples. `.github/workflows/mac-kit.yml` makes it for a push to a branch `kit/NAME`, or by hand, and tries it on an Intel
and an Apple Silicon Mac. The artifact `bcm-mac-kit` is the kit, `kit-result-...` what `check.sh` found there; both are kept for 14 days.

`scripts/mac-kit/samples.py` takes the samples from a bundle: `sound` is the row `smoke-mixed`, `names` is `names`, `damaged` is
`damaged-dirent`. Their trees come from the manifests, the names a Mac does not take from `scripts/images/expected.tsv`, the texts
of `list -R` and `show-super` from the bundle's answers. `check.sh` compares all of them, the hash of every file exported and mounted
and of eight a sample with `cat`, exit codes, that changes of a mounted sample are refused, that it can be unmounted,
and the image's hash. It does not compare the modes and times of what was exported or mounted: `check.sh BUNDLE --export` and
`mount-trial.sh` do. It needs only what every Mac has: `python3` and `git` would offer to install developer tools there.

## Adding a row

A row comes from `bcachefs-test-images`, never from here; the one image made here is no row. If it must be refused, or is damaged, it needs a line in
`REFUSED` or `DAMAGED` in `scripts/images/check.py`; then its lies in `scripts/images/test_check.py`.
Damage of which every effect is known is better a row of `PLANNED`, with its lines in `scripts/images/expected.tsv`.
