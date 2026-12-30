# HANDOFF

Current state only, at most 60 lines. History is in the [devlog](docs/agents/devlog.md), results in [works](docs/works.md).

## State
- **On `main`:** the reader `bcm` (goal 2), which reads damaged disks too, and `bcm mount`, a read-only mount over NFS. A mount is called `<SOCKET>:/NAME`, or "bcachefs"
  in the sidebar with `--finder-name`; other accounts and root get nothing.
- **Since 2026-12-30 on `main`:** the calmer messages (d1ec531; CI 52742206425 and mount trial 52742233887 passed on macOS 15 Intel and macOS 26 Apple Silicon). Files that
  could not be checked are copied and said once; "files may be missing" also for damaged snapshots and subvolumes; "Rescue your files first ..." is gone.
- **Decided, but not built yet** ([decisions](docs/agents/decisions.md), 2026-12-30): see the next step.
- The owner's Mac passed the test on 2026-12-29. Its Claude session, `realMac`, runs tests for us; files go over the exchange server, folder
  `files/macosbcachefs` (`../bcachefs-shared/file-exchange.md`). Not seen yet: the new name in Finder's window with the finished program.
- `main`'s CI run 52747181388 (f124cd2) passed on three Macs; the job for macOS 15 on Apple Silicon never started, as GitHub had no Mac free. Look at it in the next run of `main`.
- Test bundles made before d1ec531 hold old answers and fail in two rows until they are made again; a new one: `/var/tmp/macbcachefs/words/work/bundle`.

## Exact next step
Finish the copying as decided on 2026-12-30: files that exist at the target are skipped and counted at the end; lookalike characters for names that the Mac cannot hold; no limit
on how much is copied (`--max-output` goes); special files as a number on the screen with their names in the list. A fresh worker, a review, `test/copying`, `main`.

## After that, in the owner's order
1. The system's log (bcachefs's messages unchanged, ours marked), and which disk of a set to plug in.
2. The file whose recorded amount of data does not fit: try it on Linux, then draft the question to upstream. The owner sends it.
3. The partitions of one drive together in Finder.
4. The engine in a process of its own ([decisions](docs/agents/decisions.md), 2026-12-28): ask the owner before it begins. It holds the disk read-only and starts again after a
   crash, but does not repeat what crashed; no time limit of ours, "stop" always works. Then `patches/0004` and `0015` to `0022` can go with the next move of the pin.
5. Branch `second-look` (below), the comparison with FSKit (goal 3), a real USB disk (goal 4).

Small, when the place is touched: the generator's row `damaged-inodes` refuses an unlucky layout (G84, in `../bcachefs-test-images`, `lib/bti/inodenode.py`); `list` and `cat` of a
single file in a folder with damaged names.

## Branches that are not merged
- **`second-look`** (`/var/tmp/macbcachefs/journal/wt`): a truncate that was cut off is no damage, a subvolume without a folder is named, and more. Written before
  "like Linux": check each rule against the decisions of 2026-12-30 first. Its rule that a file with a wrong recorded amount is damaged no longer holds. It brings
  G74 into `list -R` and `export`. Drafts, not tried: `e7.py`, `e3.py` in `/var/tmp/macbcachefs/tmp/second-look`, notes in `notes-rules.md` there. The whole
  old plan: this file at ec75a9d.
- **`fskit-trial`** (`/var/tmp/macbcachefs/fskit/wt`, not pushed): research, `docs/mount-fskit.md` there. A module of our own needs a paid Apple account.
- `rcu-both` is a counter-test, not for `main`.

## Open questions to the owner
None.
