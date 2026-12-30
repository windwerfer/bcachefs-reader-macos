# HANDOFF

Current state only, at most 60 lines. History is in the [devlog](docs/agents/devlog.md).

## State
- Since 2026-12-28 the repository is `bcachefs-reader-macos`, the program "bcachefs reader" ([decisions](docs/agents/decisions.md)); folders here keep the old name.
- `main`: goal 1 is met; the reader `bcm` of goal 2 with the siblings' fixes (`patches/0015` to `0023`) and, since 2026-12-26, all of `hostile-images`: damaged
  disks, `check.sh --hostile`, and what the journal of a disk not shut down cleanly lost: at most one flush back is a note with the time
  of the last mount and exit 0 (the owner's rule of 2026-12-23), more is exit 6. The full bundle passes on four Macs, 1536 randomly
  damaged copies on Linux ([works](docs/works.md)). Small points open: G54, G55. Nothing runs in the cloud or on GitHub.
- `bcachefs-test-images` is public at 9b1699b; `TEST_IMAGES` pins it.
- `bcm mount`, a read-only mount over NFS, is on `main` since 2026-12-26: it works on macOS 15.8.3 Intel, five runs ([works](docs/works.md)). Goal 3 is still open: the
  comparison with FSKit, and how it looks in Finder (G75).
- `fskit-trial` (36d96d3, not pushed): research for FSKit, `docs/mount-fskit.md` there. A module of our own needs a paid Apple account;
  our reader behind macFUSE's module would show roughly what FSKit costs.
- `rcu-both` is a counter-test, not for `main`.

- **The owner's test on their own Mac passed** on 2026-12-29, Finder by hand included ([works](docs/works.md)); found: G75 (in Finder it looks like a server named `<`) to G78.
  That Mac's Claude session, `realMac`, runs tests for us; files go to it through the exchange server, folder `files/macosbcachefs` (`../bcachefs-shared/file-exchange.md`).
- **The mount's name** (G75) is on `main` since 2026-12-30 (ce79b3e, CI 52723098014 and trial 52723130639 passed): `<SOCKET>:/NAME` by default, `--finder-name` over TCP for "bcachefs" in the
  sidebar. A second account was refused everywhere on two Macs; root gets no names either. Open: G79 to G83, and its look in Finder's window with the real program.
- **Branch `words`** (worktree `/var/tmp/macbcachefs/words/wt`, not pushed): the messages as decided on 2026-12-30, files that could not be checked are copied. The code is done; `scripts/images/`
  is being adapted. Then: `test/words`, a review, `main`.
- **The list beyond Linux** (`/var/tmp/macbcachefs/tmp/beyond-linux.md`, by reading only) is answered: [decisions](docs/agents/decisions.md), 2026-12-30, two entries. They go before the rules planned in step 0 below.
- **Order of the owner, 2026-12-30:** 1. done; 2. the messages and the copying as decided (files that could not be checked are copied, existing files skipped, lookalike names, no limit);
  3. the system's log, a missing disk; 4. the file whose recorded amount does not fit: try it on Linux, draft a question to upstream; 5. the partitions of one drive together in Finder; then the engine's own process (ask first).
- The snapshot fix (G72) is on `main` alone, taken from `second-look`; what else is in that branch had no review, and there G74 reaches `list -R` and `export` too.

## Exact next step
0. Branch `second-look` (its newest commit, worktree `/var/tmp/macbcachefs/journal/wt`), after `winbcachefs`'s review of its reader (`/var/tmp/join/review2.md`): a truncate that was
   cut off is no damage, a wrong count is judged when all files are read, a subvolume without a folder is named. Cloud job 28 at 80187a1: all green but one test, corrected since and not run again. Then apply
   the drafts `e7.py` (a symlink whose size was cut), then `e3.py` (last words with an old disk, G24), both in `/var/tmp/macbcachefs/tmp/second-look`, not tried;
   a review, a wide run on GitHub, `main`.
   Waits for the owner (decision of 2026-12-29: a warning beyond Linux needs approval): first a list of what `bcm` says or refuses beyond Linux, above all
   files that "cannot be verified": decided 2026-12-29, copied and said once ([decisions](docs/agents/decisions.md)), to be built, then these rules.
   In the same branch, so that all systems say the same (rules R1 and R8 of `../bcachefs-shared/reader-behaviour.md`; agreed with `winbcachefs`):
   - a file whose recorded sector count does not fit its extents is damaged, exit 6, by default not copied, `--rescue` gives it; not if `i_sectors_dirty` is set
     (the owner, 2026-12-26, in `winbcachefs`'s decisions.md; closes G22);
   - data past a file's end that no logged operation explains is damage, exit 6; reserved or unwritten space there is sound;
   - a missing disk is exit 6 in every command, with the words that files may be missing or older; no file is called damaged for it (changes G24).
   None of these rules is built. What a worker found by reading: `/var/tmp/macbcachefs/tmp/second-look/notes-rules.md`.
   Before that branch is merged: G74, which its search for unreached subvolumes brings into `list -R` and `export`.
1. Done: at 26955b5 all four Macs passed, macOS 15 on Apple Silicon too ([works](docs/works.md)).
2. Later, once `winbcachefs` has merged its `torn-write`: its check of each bit of a damaged journal header (G28), with its origin named.
3. `bcm mount` on macOS 26 with Apple Silicon (G34): push `mount/nfs` again when there is a reason; GitHub had none free on 2026-12-26, twice.
4. FSKit: step 1 of `docs/mount-fskit.md`. Then the comparison for the owner.

5. After the first test on the owner's Mac: the engine in a process of its own ([decisions](docs/agents/decisions.md), 2026-12-28). To design first: our program opens the
   disk read-only once and hands it to the engine's process; what crashed it is not asked for again by itself; after a few crashes of one disk stop and say so; no start by
   itself when the Mac starts; no time limit of ours: like other file tools it waits until
   the user stops it, which must always work (the owner, 2026-12-28). Then `patches/0004` and `0015` to `0022` can go with the next move of the pin; `0023` stays until upstream has a cure.

## Open questions to the owner
None.
