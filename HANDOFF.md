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
Bring branch `copying` (`/var/tmp/macbcachefs/words/wt`, on GitHub as `test/copying`, 4a236c0) to `main`. It has all that was decided on 2026-12-30 about copying: files that are
there are skipped and compared by size and date, other names for what the target cannot hold, no limit, special files as a number. The first review's findings are
fixed. A second review of `a7e7ab0..4a236c0` was stopped after a few minutes, without a report: begin it anew (checkout `/var/tmp/macbcachefs/copying-review`,
trial images and `cargo.sh` in `copying-review-work` beside it). Weigh most: `extents.rs` (data passed off as zeroes) and names (a file lost or taken for another).
GitHub's run of 4a236c0 is 52768795506: read its result first (`/var/tmp/macbcachefs/tmp/wait-runs.sh RUN`, `job-info.sh JOB`). Then:
1. Fix what they find. Also: a renamed bundle is to be called `X 2.app`, as in Finder, not `X.app 2`.
2. GitHub's checks on `test/copying` again. It had no Apple Silicon Mac free twice that day ("not acquired by Runner"): a job that never started has not passed; then
   ask `realMac`. Then `main`, and look at all four Macs there.
3. New samples for the kit, as its check needs the files `names` and `names-case`; test bundles need their answers recorded again.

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
