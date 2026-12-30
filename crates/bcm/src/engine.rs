// SPDX-License-Identifier: GPL-2.0
//! The image, through bcachefs's own `fs/`: opened read-only and without
//! changes (no write is ever issued, the journal replays in memory), as
//! upstream's `list` and `fusemount` open one. Names are bytes throughout.

use crate::damage::{Damage, Watch, devices_given, missing_devices, not_all_given};
use crate::doubt::{ALL, Evidence};
use crate::extents::{self, Extent, Extents, Holds, Pointer};
use crate::report::Notes;
use crate::trust::{self, CutOff, Named};
use crate::walk::{File, Listed, Tree, host_shown, too_many_names};
use crate::{host, origin, unlock};
use bcachefs_kernel::btree::bkey::prelude::Form;
use bcachefs_kernel::btree::bkey::{BkeySC, BkeyV, POS_MIN, pos, spos};
use bcachefs_kernel::btree::iter::{BtreeIter, BtreeIterFlags};
use bcachefs_kernel::btree::trans_attempt::TransAttempt;
use bcachefs_kernel::c;
use bcachefs_kernel::data::inline_data::InlineDataRef;
use bcachefs_kernel::data::reflink::Indirect;
use bcachefs_kernel::data::reflink_format::ReflinkP;
use bcachefs_kernel::data::{
    extents::ReadFlags,
    ptrs::{BkeyVPtrs, Ptrs},
    read::{self, Rbio},
};
use bcachefs_kernel::errcode::{BchError, Found};
use bcachefs_kernel::format::{self, BkeyType, Bpos, Btree, DegradedAction, ErrorAction};
use bcachefs_kernel::fs::{Fs, FsFlag, OpenFs};
use bcachefs_kernel::opts::OptsGiven;
use bcachefs_kernel::os::bio::{BioBox, BioSubmit, Buffer, io_buf};
use bcachefs_kernel::os::rcu::{self, GraceDomain};
use bcachefs_kernel::os::unicode::UnicodeMap;
use bcachefs_kernel::os::workqueue::Queue;
use bcachefs_kernel::posix::dirent_format::DIRENT_NAME_MAX;
use bcachefs_kernel::posix::inode::{self, InodeUnpacked};
use bcachefs_kernel::posix::logged_ops_format::{
    LoggedOpFinsert, LoggedOpFinsertState, LoggedOpTruncate, LoggedOpsInum,
};
use bcachefs_kernel::posix::{dirent, namei, str_hash};
use bcachefs_kernel::snapshots::format::{Subvolume, SubvolumeState};
use bcachefs_kernel::snapshots::subvolume::{self, SubvolInum};
use bcachefs_kernel::util::Printbuf;
use bcachefs_kernel::util::alloc::Flags;
use bcachefs_kernel::util::errno::Errno;
use bcachefs_kernel::util::os_str::{OsStr, OsStrExt};
use bcachefs_kernel::util::sleep::Sleep;
use bcachefs_kernel::util::task::{Join, WaitSync, waiter};
use bcm_core::cli::Source;
use bcm_core::error::{Class, Error, Result};
use bcm_core::listing::{Kind, Subvol, SubvolState};
use bcm_core::names::printable;
use rustix::fs::OFlags;
use std::cell::OnceCell;
use std::ffi::CString;
use std::ops::{ControlFlow, Range, RangeInclusive};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Once;

/// The most one read asks for: as upstream's tools.
const MAX_IO: u64 = 1 << 20;

/// The longest symlink target Linux writes (PATH_MAX): a symlink inode
/// claiming more is damaged, and is not read into memory whole.
pub const SYMLINK_MAX: u64 = 4096;

/// @what failed with @e. The source file that @e names is told the same whatever
/// bcm was built on: a compiler on Windows writes `\` between its parts.
pub fn engine_error(class: Class, what: &str, e: &BchError) -> Error {
    let e = e.to_string().replace('\\', "/");
    Error::new(class, format!("{what}: {e}"))
}

/// The process's part of opening a filesystem, once: the shrinker thread, and
/// this thread's task and RCU registration (upstream's shrinkers_init()).
fn process_init() {
    INIT.call_once(bcachefs_kernel::os::shrinker::linux_shrinkers_init);
}

static INIT: Once = Once::new();

/// Before the process leaves: the frees the last Fs drop deferred have run
/// (maybe_rcu_alloc's work, which drops the Fs itself), then the RCU
/// callbacks those queued, so the engine is not freeing memory when the
/// process ends its threads (../winbcachefs/docs/agents/wine-exit.md, wine-exit-hang.md).
pub fn settle() {
    if INIT.is_completed() {
        bcachefs_kernel::util::maybe_rcu_alloc::barrier();
        GraceDomain::RCU.barrier();
    }
}

/// The member files of @image: one path, or several joined as in PATH (`;`
/// on Windows, `:` elsewhere), for a filesystem on more than one image file. If
/// all of @image is the path of something, it is that one: a name can have a `:`.
fn devices(image: &Path) -> Result<Vec<CString>> {
    let paths: Vec<_> = match image.exists() {
        true => vec![image.to_owned()],
        false => std::env::split_paths(image).collect(),
    };
    let devs = paths
        .into_iter()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| {
            check_readable(&p)?;
            device(&p)
        })
        .collect::<Result<Vec<_>>>()?;
    if devs.is_empty() {
        return Err(Error::new(Class::Usage, "no image file given"));
    }
    Ok(devs)
}

/// The engine's form of a path, as `bcachefs_kernel::path_to_cstr()` makes it:
/// the bytes on Unix, WTF-8 on Windows, so no name is changed on the way.
fn device(image: &Path) -> Result<CString> {
    CString::new(image.as_os_str().as_encoded_bytes())
        .map_err(|_| Error::new(Class::Usage, "an image path with a NUL byte"))
}

/// What a missing or unreadable image file looks like, before fs/ says it
/// differently: a host error, not a damaged filesystem. What is neither a file nor
/// a disk is not opened: the open of a pipe waits for somebody to write to it.
fn check_readable(image: &Path) -> Result<()> {
    let said = |e| host(host_shown(image), &e);
    let kind = std::fs::metadata(image).map_err(said)?.file_type();
    // a Mac's /dev/rdisk is a character device
    let disk = kind.is_block_device() || (cfg!(target_os = "macos") && kind.is_char_device());
    if !kind.is_file() && !disk {
        return Err(Error::new(
            Class::HostIo,
            format!("{}: neither a file nor a disk", host_shown(image)),
        ));
    }
    std::fs::OpenOptions::new()
        .read(true)
        // should it have become a pipe since
        .custom_flags(OFlags::NONBLOCK.bits().cast_signed())
        .open(image)
        .map(drop)
        .map_err(said)
}

fn read_only_opts() -> OptsGiven {
    let mut o = OptsGiven::default();
    o.set_noexcl(true);
    o.set_nochanges(true);
    o.set_read_only(true);
    o.set_norecovery(true);
    o.set_degraded(DegradedAction::very);
    o.set_errors(ErrorAction::continue_);
    o
}

pub struct Image {
    fs: OpenFs,
    watch: Watch,
    /// Read when first asked for.
    cut_off: OnceCell<CutOff>,
}

impl Image {
    /// @source opened read-only, its journal replayed in memory.
    pub fn open(source: &Source) -> Result<Image> {
        Self::open_with(source, read_only_opts())
    }

    /// @source's superblock and members only: no btree read, no version check,
    /// as upstream's show-super opens one.
    pub fn open_super(source: &Source) -> Result<Image> {
        let mut o = read_only_opts();
        o.set_nostart(true);
        o.set_no_version_check(true);
        Self::open_with(source, o)
    }

    fn open_with(source: &Source, mut opts: OptsGiven) -> Result<Image> {
        let image = &source.image;
        let devs = devices(image)?;
        process_init();
        let key = unlock::user_key(&devs, &opts, source.passphrase_file.as_deref())?;
        let not_opened = |e: BchError| {
            let what = format!("{}: not opened", host_shown(image));
            let mut e = engine_error(Class::Open, &what, &e);
            if let Some(missing) = missing_devices(&devs, &read_only_opts()) {
                e.msg += &format!("; {missing}");
            }
            e
        };
        let as_opened = opts;
        let fs = OpenFs::open(devs.iter().map(|d| d.as_c_str()), &mut opts, key.as_ref())
            .map_err(not_opened)?;
        let watch = Watch::new(&fs, &devs, &as_opened);
        Ok(Image {
            fs,
            watch,
            cut_off: OnceCell::new(),
        })
    }

    pub fn fs(&self) -> &Fs {
        &self.fs
    }

    /// What the reads so far may have missed, the image being damaged or not
    /// all of it given; @unread, whether one of them failed.
    pub fn damage(&self, unread: bool) -> Option<Damage> {
        self.watch.damage(&self.fs, unread)
    }

    /// What to say of the image though nothing of it is known to be lost.
    pub fn notes(&self) -> Notes {
        let (given, devices) = devices_given(&self.fs);
        Notes {
            // the missing disks may have the last changes
            cut_off: self.watch.cut_off() && given == devices,
            marked: self.watch.marked(&self.fs),
            missing: not_all_given(given, devices),
        }
    }

    /// @r, a read's: whether it met damage noted.
    fn noted<T>(&self, r: T) -> T {
        self.watch.poll(&self.fs);
        r
    }

    /// What the filesystem is called: empty if it has no label.
    pub fn label(&self) -> Vec<u8> {
        let fs = self.fs();
        let lock = fs.sb_lock();
        let mut members = fs.online_members();
        let label = members.find_map(|ca| {
            let sb = fs.dev_sb(&lock, &ca)?;
            Some(sb.sb().label().to_vec())
        });
        label.unwrap_or_default()
    }

    /// The first of the paths that @image joins (see devices()).
    pub fn first_path(image: &Path) -> PathBuf {
        let first = || std::env::split_paths(image).find(|p| !p.as_os_str().is_empty());
        let joined = (!image.exists()).then(first).flatten();
        joined.unwrap_or_else(|| image.to_owned())
    }

    /// The superblock, as upstream's show-super prints it above the member
    /// list: the default fields, ext and errors.
    pub fn super_text(&self) -> Result<String> {
        use bcachefs_kernel::format::SbFieldTypes;
        use bcachefs_kernel::sb::{SbFieldType, io};
        let fs = self.fs();
        let mut buf = Printbuf::new();
        buf.set_human_readable(true);
        // upstream's src/wrappers/sb_display.rs
        buf.tabstop_push(44);
        let fields = SbFieldTypes::ext | SbFieldType::errors;
        let mut printed = false;
        for ca in fs.online_members() {
            let sb = {
                let lock = fs.sb_lock();
                let Some(sb) = fs.dev_sb(&lock, &ca) else {
                    continue;
                };
                io::SbBuf::from_sb(sb.sb())
            };
            io::sb_to_text(&mut buf, Some(fs), sb.sb().as_unvalidated(), false, fields);
            printed = true;
        }
        if !printed {
            return Err(Error::new(
                Class::Read,
                "no device of the filesystem is online",
            ));
        }
        // the label is the image's
        Ok(printable(buf.as_bytes()))
    }

    /// A damaged superblock can say 0, and next_multiple_of(0) panics.
    fn block(&self) -> u64 {
        self.fs().block_bytes().max(512)
    }

    /// Where the extents of @range of file @inum start and end, and every block
    /// of those that `fs/` reads in parts, to @cuts.
    fn extent_ends(
        &self,
        inum: SubvolInum,
        range: &Range<u64>,
        cuts: &mut Vec<u64>,
    ) -> std::result::Result<(), BchError> {
        let (fs, block) = (self.fs(), self.block());
        let mut add = |k: BkeySC<'_>, at: Range<u64>| {
            cuts.extend([at.start, at.end]);
            let in_parts = |k: BkeySC<'_, Ptrs>| k.ptrs_decoded(fs).any(|d| !d.p.crc.is_encoded());
            if k.arm::<Ptrs>().is_some_and(in_parts) {
                cuts.extend(at.step_by(block as usize));
            }
        };
        let trans = bcachefs_kernel::btree_trans!(fs);
        let (first, end) = (range.start >> 9, range.end.div_ceil(512));
        let mut shared = Vec::new();
        let mut iter = BtreeIter::new(
            &trans,
            Btree::extents,
            pos(inum.inum, first),
            BtreeIterFlags::TRIM,
        );
        subvolume::for_each_in_subvolume_max(
            &trans,
            &mut iter,
            pos(inum.inum, end),
            inum.subvol,
            BtreeIterFlags::TRIM,
            |_, _, k| {
                let at = k.k.start_offset() << 9..k.k.p.offset << 9;
                if let Some(p) = k.arm::<ReflinkP>() {
                    shared.push((at.start, p.v().idx(), u64::from(k.k.size)));
                }
                add(k, at);
                Ok(())
            },
        )?;
        drop(iter);
        for (start, idx, size) in shared {
            let mut iter =
                BtreeIter::new(&trans, Btree::reflink, pos(0, idx), BtreeIterFlags::TRIM);
            let end = idx.saturating_add(size);
            iter.for_each_max(&trans, pos(0, end), |_, _, k| {
                let at = |sector: u64| start + ((sector.clamp(idx, end) - idx) << 9);
                add(k, at(k.k.start_offset())..at(k.k.p.offset));
                Ok(())
            })?;
        }
        Ok(())
    }

    /// @len bytes of the file from @offset, a multiple of the block size;
    /// holes as zeroes.
    fn read_aligned(
        &self,
        inum: SubvolInum,
        bi: &InodeUnpacked,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>> {
        let fs = self.fs();
        let mut buf = io_buf(len, Flags::empty())
            .map_err(|_| Error::new(Class::Read, format!("no memory for a read of {len} bytes")))?;
        let opts = bcachefs_kernel::posix::inode_opts::get_inode(fs, bi);
        let bio = BioBox::new(Buffer::nr_vecs(&&mut *buf), c::req_op_REQ_OP_READ, |b| {
            let into = &mut *buf;
            Rbio::new(
                opts,
                inum.subvol,
                None,
                b.init_from(move |bio| Ok(Buffer::fill(bio, into))),
            )
        });
        let mut b = bio.map_err(|e| engine_error(Class::Read, "setting up a read", &e))?;
        b.bio_mut().set_opf(c::req_op_REQ_OP_READ | c::REQ_SYNC);
        b.bio_mut().set_sector(offset >> 9);

        let flags = ReadFlags::retry_if_stale | ReadFlags::user_mapped;
        let mut join = Join::new();
        let wait = join
            .spawn(
                Queue::system_dfl(),
                fs.tasks(),
                move || async move { read::read(fs, b.erased(), inum, flags).await },
                waiter::Sync::current(),
            )
            .map_err(|e| Error::new(Class::Read, format!("starting a read: {e}")))?;
        match self.noted(wait.wait_sync(Sleep::UNINTERRUPTIBLE)) {
            Some(Ok(())) => {}
            Some(Err(e)) => return Err(engine_error(Class::Read, "reading file data", &e)),
            None => {
                return Err(Error::new(
                    Class::Read,
                    "a read's task ended without a result",
                ));
            }
        }
        Ok(buf[..len].to_vec())
    }

    /// Every subvolume by its ID, or why it cannot be told; and the error that the
    /// reading of them ended with.
    pub fn subvolumes(&self) -> (Vec<(u64, Result<Subvol>)>, Result<()>) {
        let mut keys: Vec<(u64, Option<Subvolume>)> = Vec::new();
        let read = {
            let trans = bcachefs_kernel::btree_trans!(self.fs());
            let flags = BtreeIterFlags::empty();
            let mut iter = BtreeIter::new(&trans, Btree::subvolumes, POS_MIN, flags);
            iter.for_each(&trans, |_, _, k| {
                keys.push((k.k.p.offset, subvolume::val(k)));
                Ok(())
            })
        };
        let read = self
            .noted(read)
            .map_err(|e| engine_error(Class::Read, "reading the subvolumes", &e));
        let found = keys.into_iter().map(|(id, v)| (id, self.subvolume(id, v)));
        (found.collect(), read)
    }

    /// The subvolume with this ID, whose key holds @v; None if that is no subvolume's.
    /// Its path is as upstream's inum_to_path() finds it, with a note in it when the
    /// walk up stopped.
    fn subvolume(&self, id: u64, v: Option<Subvolume>) -> Result<Subvol> {
        let (Ok(id), Some(v)) = (u32::try_from(id), v) else {
            let why = "its ID or its key is none of a subvolume: the image is damaged";
            return Err(Error::new(Class::Read, why));
        };
        let root = SubvolInum {
            subvol: id,
            inum: v.inode.get(),
        };
        let trans = bcachefs_kernel::btree_trans!(self.fs());
        let mut path = Printbuf::new();
        let found = trans.lockrestart_do(|t| namei::inum_to_path(t, root, &mut path));
        self.noted(found)
            .map_err(|e| engine_error(Class::Read, "its path", &e))?;
        Ok(Subvol {
            id,
            ro: v.ro(),
            snapshot: v.snap(),
            state: match v.state_compat() {
                SubvolumeState::live => SubvolState::Live,
                SubvolumeState::unlinked => SubvolState::Unlinked,
                SubvolumeState::deleted => SubvolState::Deleted,
                s => SubvolState::Unknown(s.0),
            },
            creation_parent: v.creation_parent.get(),
            fs_path_parent: v.fs_path_parent.get(),
            path: path.as_bytes().to_vec(),
        })
    }

    fn cut_offs(&self) -> &CutOff {
        self.cut_off.get_or_init(|| self.read_cut_off())
    }

    /// The files with an operation that recovery would finish, which this reader does
    /// only for a truncate. One that only has to be forgotten is none.
    fn read_cut_off(&self) -> CutOff {
        let mut files = CutOff::default();
        let trans = bcachefs_kernel::btree_trans!(self.fs());
        let ops = u64::from(LoggedOpsInum::LOGGED_OPS_INUM_logged_ops.0);
        let (start, flags) = (pos(ops, 0), BtreeIterFlags::empty());
        let mut iter = BtreeIter::new(&trans, Btree::logged_ops, start, flags);
        let read = iter.for_each_max(&trans, pos(ops, u64::MAX), |_, _, k| {
            let room = if let Some(op) = k.arm::<LoggedOpTruncate>() {
                let op = op.v();
                files.add_cut(op.subvol.get(), op.inum.get(), op.new_i_size.get())
            } else if let Some(op) = k.arm::<LoggedOpFinsert>() {
                let op = op.v();
                let done = op.state.get() == LoggedOpFinsertState::LOGGED_OP_FINSERT_finish;
                done || files.add(op.subvol.get(), op.inum.get())
            } else {
                true
            };
            Ok(match room {
                true => ControlFlow::Continue(()),
                false => ControlFlow::Break(()),
            })
        });
        // a filesystem that was shut down cleanly has none
        if self.noted(read).is_err() && !self.fs().flags.get(FsFlag::clean_recovery) {
            files.incomplete();
        }
        files
    }

    /// What the inode that @name in @dir leads to says of that entry, and the
    /// place that it remembers.
    fn named(
        &self,
        dir: SubvolInum,
        hash: &str_hash::HashInfo<'_>,
        name: &[u8],
    ) -> std::result::Result<(Named, trust::Place), BchError> {
        let trans = bcachefs_kernel::btree_trans!(self.fs());
        let flags = BtreeIterFlags::empty();
        trans.lockrestart_do(|t| {
            let mut iter = BtreeIter::uninit(t.trans());
            let k = dirent::lookup_key(t, &mut iter, dir, hash, OsStr::from_bytes(name), flags)?;
            let at = (k.k.p.inode, k.k.p.offset);
            let d_type = dirent::Dirent::from(k).d_type();
            let inum = dirent::lookup_target(t, dir, k)?;
            let (bi, mut snapshot) = newest_inode(t, inum)?;
            let mut named = trust::named(at, d_type, &bi);
            if named == Named::IfRemembered {
                let mut iter = BtreeIter::uninit(t.trans());
                let k = namei::inode_get_dirent(t, &mut iter, &bi, &mut snapshot).found()?;
                let same = k
                    .and_then(dirent::Dirent::new)
                    .is_some_and(|d| namei::dirent_points_to_inode(d, &bi));
                if same {
                    named = Named::Right;
                }
            }
            Ok((named, (bi.bi_dir, bi.bi_dir_offset)))
        })
    }

    /// Where the shared data is that the extents of @inum point to.
    fn shared(&self, inum: SubvolInum) -> Vec<(Btree, RangeInclusive<Bpos>)> {
        let mut keys = Vec::new();
        let trans = bcachefs_kernel::btree_trans!(self.fs());
        let (start, flags) = (pos(inum.inum, 0), BtreeIterFlags::TRIM);
        let mut iter = BtreeIter::new(&trans, Btree::extents, start, flags);
        let end = pos(inum.inum, u64::MAX);
        // what cannot be read here is no node to trust: evidence() finds it
        let _ = subvolume::for_each_in_subvolume_max(
            &trans,
            &mut iter,
            end,
            inum.subvol,
            flags,
            |_, _, k| {
                if let Some(p) = k.arm::<ReflinkP>() {
                    let (idx, size) = (p.v().idx(), u64::from(k.k.size));
                    let shared = spos(0, idx, 0)..=spos(0, idx.saturating_add(size), u32::MAX);
                    keys.push((Btree::reflink, shared));
                }
                Ok(())
            },
        );
        keys
    }
}

/// Inode @inum as its subvolume has it now, and that one's snapshot. The one way to
/// look up an inode here: inode::find_by_inum() and all else that goes through the
/// key cache can give an older state of it, or none, as the journal is not replayed
/// into the btrees.
fn newest_inode(
    t: &TransAttempt<'_, '_>,
    inum: SubvolInum,
) -> std::result::Result<(InodeUnpacked, u32), BchError> {
    let snapshot = subvolume::lookup_live(t, inum.subvol)?.snapshot();
    let bi = inode::find_by_inum_snapshot(t, inum.inum, snapshot, BtreeIterFlags::empty())?;
    Ok((bi, snapshot))
}

/// Whether a directory that ignores case by @map can have the entry @name: one that is
/// not UTF-8 or too long has no form to look for, and `fs/` gives an error for it.
fn folds(map: &UnicodeMap, name: &[u8]) -> bool {
    let mut folded = [0; DIRENT_NAME_MAX as usize + 1];
    map.casefold(OsStr::from_bytes(name), &mut folded).is_ok()
}

/// The extents of a file.
struct ExtentsOf<'a>(&'a Image, SubvolInum, &'a InodeUnpacked);

impl ExtentsOf<'_> {
    /// What @k has from its sector @skip on, if it has the data itself.
    fn holds(&self, k: BkeySC<'_>, skip: u64) -> Holds {
        let fs = self.0.fs();
        if let Some(data) = InlineDataRef::of(k) {
            return match data.poisoned() || data.verify().is_err() {
                true => Holds::Unreadable,
                false if data.read_from((skip as usize) << 9).is_empty() => Holds::Zeroes,
                false => Holds::Data,
            };
        }
        if k.is::<format::Error>() {
            return Holds::Unreadable;
        }
        // as pick_read_device(): what has no pointers has no data, whatever it is
        let Some(ptrs) = k.arm::<Ptrs>() else {
            return Holds::Zeroes;
        };
        let rcu = rcu::read_lock();
        let pointers = ptrs.ptrs_decoded(fs).map(|d| Pointer {
            unwritten: d.ptr.unwritten(),
            cached: d.ptr.cached(),
            there: fs.dev_rcu(d.ptr.dev().into(), &rcu).is_some_and(|ca| {
                ca.is_online() && !(d.ptr.cached() && ca.dev_ptr_stale(d.ptr, &rcu))
            }),
            in_stripe: d.p.has_ec,
        });
        extents::pointed_to(ptrs.poisoned(fs), skip, pointers)
    }

    /// The first extent at sector @idx of the shared ones or after it, in sectors from @idx on.
    fn shared(&self, idx: u64, len: u64) -> Extent {
        let trans = bcachefs_kernel::btree_trans!(self.0.fs());
        let flags = BtreeIterFlags::empty();
        let mut iter = BtreeIter::new(&trans, Btree::reflink, pos(0, idx), flags);
        // where nothing is shared, up to the next that is
        let mut there = (len, Holds::Unreadable);
        let last = pos(0, idx.saturating_add(len));
        let found = iter.for_each_max(&trans, last, |_, _, k| {
            if k.k.key_type() == BkeyType::whiteout {
                return Ok(ControlFlow::Continue(()));
            }
            there = match idx.checked_sub(k.k.start_offset()) {
                None => (k.k.start_offset() - idx, Holds::Unreadable),
                Some(skip) => {
                    let holds = match self.holds(k, skip) {
                        // not what a pointer may lead to
                        Holds::Zeroes if !k.is::<Indirect>() => Holds::Nothing,
                        holds => holds,
                    };
                    (k.k.p.offset.saturating_sub(idx), holds)
                }
            };
            Ok(ControlFlow::Break(()))
        });
        if self.0.noted(found).is_err() {
            let at = spos(0, idx.saturating_add(1), 0);
            let end = origin::unreadable_to(self.0.fs(), Btree::reflink, at);
            let end = if end.inode == 0 { end.offset } else { u64::MAX };
            there = (end.saturating_sub(idx).max(1), Holds::Unreadable);
        }
        Extent {
            start: 0,
            end: there.0.min(len),
            holds: there.1,
        }
    }
}

impl Extents for ExtentsOf<'_> {
    type Error = BchError;

    fn next(&self, at: u64) -> std::result::Result<Option<Extent>, BchError> {
        let &ExtentsOf(img, inum, _) = self;
        let mut shared = None;
        let found = {
            let trans = bcachefs_kernel::btree_trans!(img.fs());
            // a read finds a whiteout too, and what is after it need not be readable
            let flags = BtreeIterFlags::NOFILTER_WHITEOUTS;
            let mut iter = BtreeIter::new(&trans, Btree::extents, pos(inum.inum, at), flags);
            let found = subvolume::for_each_in_subvolume_max(
                &trans,
                &mut iter,
                pos(inum.inum, u64::MAX),
                inum.subvol,
                flags,
                |_, _, k| {
                    // but not one of this kind
                    if k.k.key_type() == BkeyType::whiteout {
                        return Ok(ControlFlow::Continue(()));
                    }
                    let (start, end) = (k.k.start_offset(), k.k.p.offset);
                    let skip = at.saturating_sub(start);
                    shared = k
                        .arm::<ReflinkP>()
                        .map(|p| p.v().idx().saturating_add(skip));
                    let holds = self.holds(k, skip);
                    Ok(ControlFlow::Break(Some(Extent { start, end, holds })))
                },
            );
            img.noted(found)?
        };
        let (Some(e), Some(idx)) = (found, shared) else {
            return Ok(found);
        };
        let start = at.max(e.start);
        if start >= e.end {
            return Ok(found);
        }
        let of_it = self.shared(idx, e.end - start);
        Ok(Some(Extent {
            start,
            end: start + of_it.end,
            holds: of_it.holds,
        }))
    }

    fn unknown_to(&self, at: u64) -> u64 {
        let &ExtentsOf(img, inum, _) = self;
        // an extent is where it ends
        let at = spos(inum.inum, at.saturating_add(1), 0);
        let end = origin::unreadable_to(img.fs(), Btree::extents, at);
        match end.inode == inum.inum {
            true => end.offset,
            false => u64::MAX,
        }
    }

    fn reads(&self, at: u64) -> bool {
        let &ExtentsOf(img, inum, bi) = self;
        let block = img.block() as usize;
        img.read_aligned(inum, bi, at.saturating_mul(512), block)
            .is_ok()
    }
}

impl Tree for Image {
    fn inode(&self, inum: SubvolInum) -> Result<InodeUnpacked> {
        let found = {
            let trans = bcachefs_kernel::btree_trans!(self.fs());
            trans.lockrestart_do(|t| newest_inode(t, inum).map(|(bi, _)| bi))
        };
        let bi = self.noted(found).map_err(|e| {
            engine_error(
                Class::Read,
                &format!("inode {}:{}", inum.subvol, inum.inum),
                &e,
            )
        })?;
        Ok(self.cut_offs().finished(inum, bi))
    }

    /// @name in directory @dir, if it is there.
    fn lookup(
        &self,
        dir: SubvolInum,
        dir_u: &InodeUnpacked,
        name: &[u8],
    ) -> Result<Option<SubvolInum>> {
        let fs = self.fs();
        let hash = str_hash::hash_info_init(fs, dir_u)
            .map_err(|e| engine_error(Class::Read, "a directory's hash", &e))?;
        match self.noted(dirent::lookup(fs, dir, &hash, OsStr::from_bytes(name))) {
            Ok(i) => Ok(Some(i)),
            Err(e) if e.matches(Errno::ENOENT) => Ok(None),
            Err(_) if hash.cf_encoding.is_some_and(|map| !folds(map, name)) => Ok(None),
            Err(e) => Err(engine_error(Class::Read, "a lookup", &e)),
        }
    }

    fn readdir_within(
        &self,
        dir: SubvolInum,
        dir_u: &InodeUnpacked,
        room: u64,
    ) -> (Vec<Listed>, Result<()>) {
        let fs = self.fs();
        let mut hash = match str_hash::hash_info_init(fs, dir_u) {
            Ok(hash) => hash,
            Err(e) => {
                let e = engine_error(Class::Read, "a directory's hash", &e);
                return (Vec::new(), Err(e));
            }
        };
        let mut found = Entries::new(room);
        let read = found.read_in_pieces(|found| {
            self.noted(dirent::readdir(fs, dir, &mut hash, found))
                .map_err(|e| engine_error(Class::Read, "reading a directory", &e))
        });
        let mut entries = found.entries;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        (entries, read)
    }

    fn piece(&self) -> u64 {
        MAX_IO
    }

    fn damaged(&self) -> bool {
        self.damage(false).is_some()
    }

    fn details(&self) -> Option<String> {
        self.damage(false)?.details()
    }

    fn disk_missing(&self) -> bool {
        let (given, disks) = devices_given(self.fs());
        given < disks
    }

    fn read(&self, (inum, bi): File<'_>, range: Range<u64>) -> Result<Vec<u8>> {
        self.watch.file(bi.bi_sectors);
        let len = (range.end - range.start) as usize;
        let aligned = len.next_multiple_of(self.block() as usize);
        let mut data = self.read_aligned(inum, bi, range.start, aligned)?;
        data.truncate(len);
        Ok(data)
    }

    /// The ends of its extents, as `fs/` checks one that has a checksum or is
    /// compressed whole; every block of one that is neither.
    fn cuts(&self, (inum, _): File<'_>, range: Range<u64>) -> Option<Vec<u64>> {
        let mut cuts = Vec::new();
        self.extent_ends(inum, &range, &mut cuts).ok()?;
        cuts.retain(|c| c % self.block() == 0);
        Some(cuts)
    }

    fn data_from(&self, (inum, bi): File<'_>, from: u64) -> Option<u64> {
        let end = bi.bi_size.div_ceil(512);
        let data = extents::data_from(&ExtentsOf(self, inum, bi), from >> 9, end)?;
        Some(from.max(data.saturating_mul(512)))
    }

    fn blind_to(&self, (inum, bi): File<'_>, from: u64) -> Option<u64> {
        let end = extents::blind_to(&ExtentsOf(self, inum, bi), from >> 9)?;
        Some(end.saturating_mul(512))
    }

    fn evidence(&self, (inum, _): File<'_>) -> Evidence {
        let extents = spos(inum.inum, 0, 0)..=spos(inum.inum, u64::MAX, u32::MAX);
        let mut keys = vec![(Btree::extents, extents)];
        keys.extend(self.shared(inum));
        let index = self.inode_evidence(inum).index.or_else(|| {
            let bad = |k: &&(Btree, _)| origin::damaged(self.fs(), k.0, &k.1);
            keys.iter().find(bad).map(|k| k.0.to_string())
        });
        let found = Evidence {
            index,
            ..Evidence::default()
        };
        found.and(self.cut_off(inum))
    }

    fn inode_evidence(&self, file: SubvolInum) -> Evidence {
        let inode = spos(0, file.inum, 0)..=spos(0, file.inum, u32::MAX);
        if self.watch.untied(self.fs()) {
            Evidence::of_the_index(ALL)
        } else if origin::damaged(self.fs(), Btree::inodes, &inode) {
            Evidence::of_the_index(&Btree::inodes.to_string())
        } else {
            Evidence::default()
        }
    }

    fn names_back(&self, (dir, dir_u): File<'_>, name: &[u8]) -> Evidence {
        let unknown = || Evidence::of_the_index("dirents");
        let Ok(hash) = str_hash::hash_info_init(self.fs(), dir_u) else {
            return unknown();
        };
        match self.noted(self.named(dir, &hash, name)) {
            Ok((Named::Right, _)) => Evidence::default(),
            Ok((Named::Wrong, _)) => trust::wrong_entry(),
            Ok((Named::OtherKind, _)) => trust::other_kind(),
            // the entry it remembers is not there, or was lost
            Ok((Named::IfRemembered, (dir, offset))) => {
                let entry = spos(dir, offset, 0)..=spos(dir, offset, u32::MAX);
                match origin::damaged(self.fs(), Btree::dirents, &entry) {
                    true => unknown(),
                    false => trust::wrong_entry(),
                }
            }
            Err(_) => unknown(),
        }
    }

    fn cut_off(&self, file: SubvolInum) -> Evidence {
        self.cut_offs().evidence(file)
    }

    fn doubtful_names(&self, dir: SubvolInum) -> bool {
        let names = spos(dir.inum, 0, 0)..=spos(dir.inum, u64::MAX, u32::MAX);
        let subvol = u64::from(dir.subvol);
        let subvol = spos(0, subvol, 0)..=spos(0, subvol, u32::MAX);
        self.watch.untied(self.fs())
            || origin::damaged(self.fs(), Btree::dirents, &names)
            || origin::damaged(self.fs(), Btree::subvolumes, &subvol)
    }

    fn readlink(&self, inum: SubvolInum, bi: &InodeUnpacked) -> Result<Vec<u8>> {
        check_symlink_size(bi.bi_size)?;
        trust::link(self, (inum, bi))
    }

    /// Seconds and nanoseconds of @t, an inode time in the filesystem's units.
    fn time(&self, t: u64) -> (i64, u32) {
        let ts = self.fs().time_to_timespec(t as i64);
        (ts.tv_sec, ts.tv_nsec as u32)
    }
}

fn check_symlink_size(size: u64) -> Result<()> {
    if size > SYMLINK_MAX {
        return Err(Error::new(
            Class::Read,
            format!(
                "a symlink of {size} bytes, more than any target ({SYMLINK_MAX}): the image is damaged"
            ),
        ));
    }
    Ok(())
}

/// The most entries that one call of the engine's readdir gives. It looks up each
/// subvolume in one transaction, which has room for some 1020 (docs/pitfalls.md).
const READDIR_PIECE: usize = 128;

/// Why readdir was told to stop, at an entry that it then gives again.
#[derive(Clone, Copy, PartialEq)]
enum Full {
    Piece,
    Room,
}

/// A directory's entries, read a piece at a time.
struct Entries {
    pos: u64,
    entries: Vec<Listed>,
    /// How many bytes they may take, and how many of those are left.
    room: u64,
    left: u64,
    /// How many more this piece may have.
    piece: usize,
    full: Option<Full>,
}

impl Entries {
    fn new(room: u64) -> Self {
        Entries {
            // 0 and 1 are `.` and `..`, which readdir's caller adds
            pos: 2,
            entries: Vec::new(),
            room,
            left: room,
            piece: READDIR_PIECE,
            full: None,
        }
    }

    /// Calls @readdir, which goes on from the position reached, until it has no more.
    /// What was found before an error stays.
    fn read_in_pieces(&mut self, mut readdir: impl FnMut(&mut Self) -> Result<()>) -> Result<()> {
        loop {
            let from = self.pos;
            (self.piece, self.full) = (READDIR_PIECE, None);
            readdir(self)?;
            match self.full {
                None => return Ok(()),
                Some(Full::Room) => return Err(too_many_names(self.room)),
                Some(Full::Piece) if self.pos <= from => {
                    let why = "reading a directory does not get on: the image is damaged";
                    return Err(Error::new(Class::Read, why));
                }
                Some(Full::Piece) => {}
            }
        }
    }
}

impl dirent::DirEmit for Entries {
    fn pos(&self) -> u64 {
        self.pos
    }

    fn set_pos(&mut self, pos: u64) {
        self.pos = pos;
    }

    fn emit(&mut self, name: &[u8], _pos: u64, _ino: u64, d_type: dirent::DType) -> bool {
        if self.piece == 0 {
            self.full = Some(Full::Piece);
            return false;
        }
        let listed = Listed {
            name: name.to_vec(),
            // the kind's bits of a mode; a subvolume's fit none
            kind: Kind::from_mode(u32::from(d_type.0) << 12),
        };
        match self.left.checked_sub(listed.bytes()) {
            Some(left) => {
                self.left = left;
                self.piece -= 1;
                self.entries.push(listed);
            }
            None => self.full = Some(Full::Room),
        }
        self.full.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bcachefs_kernel::errcode::Errcode;

    fn scratch(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("bcm-engine-{}-{name}", std::process::id()));
        std::fs::write(&p, b"").unwrap();
        p
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_unicode_reaches_the_engine_unchanged() {
        use std::os::unix::ffi::OsStrExt;
        let p = Path::new(std::ffi::OsStr::from_bytes(b"dir/a\xffb.img"));
        assert_eq!(device(p).unwrap().as_bytes(), b"dir/a\xffb.img");
    }

    #[cfg(windows)]
    #[test]
    fn an_unpaired_surrogate_reaches_the_engine_as_wtf8() {
        use std::os::windows::ffi::OsStringExt;
        let p = std::ffi::OsString::from_wide(&[u16::from(b'a'), 0xd800, u16::from(b'b')]);
        assert_eq!(device(Path::new(&p)).unwrap().as_bytes(), b"a\xed\xa0\x80b");
        assert_eq!(
            device(Path::new(&p)).unwrap(),
            bcachefs_kernel::path_to_cstr(&p)
        );
    }

    /// The `/` is put there only where a compiler on Windows built it.
    #[test]
    fn an_error_names_its_source_the_same_wherever_bcm_was_built() {
        let (e, line) = (BchError::from(Errcode::stripe_read), line!());
        let e = engine_error(Class::Read, "reading", &e);
        assert!(
            e.msg.ends_with(&format!(" at {}:{line}", file!())),
            "{}",
            e.msg
        );
    }

    #[test]
    fn one_image_is_one_member() {
        let a = scratch("one");
        let devs = devices(&a).unwrap();
        assert_eq!(devs, [CString::new(a.to_str().unwrap()).unwrap()]);
        std::fs::remove_file(a).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_image_with_the_separator_in_its_name_is_one_member() {
        let a = scratch("12:30.img");
        let devs = devices(&a).unwrap();
        assert_eq!(devs, [CString::new(a.to_str().unwrap()).unwrap()]);
        std::fs::remove_file(a).unwrap();
    }

    #[test]
    fn a_path_list_is_every_member_in_order() {
        let (a, b) = (scratch("a"), scratch("b"));
        let list = std::env::join_paths([&a, &b]).unwrap();
        let devs = devices(Path::new(&list)).unwrap();
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[1].to_str().unwrap(), b.to_str().unwrap());
        std::fs::remove_file(a).unwrap();
        std::fs::remove_file(b).unwrap();
    }

    /// @entries, each at its position, as the engine's readdir and dir_emit() give them.
    fn give(entries: &[(u64, String)], found: &mut Entries) {
        use bcachefs_kernel::posix::dirent::{DType, DirEmit};
        let from = found.pos();
        for (pos, name) in entries.iter().filter(|e| e.0 >= from) {
            found.set_pos(*pos);
            if !found.emit(name.as_bytes(), *pos, 0, DType::dir) {
                return;
            }
            found.set_pos(pos + 1);
        }
    }

    /// @count entries with gaps between their positions, and their names.
    fn directory(count: usize) -> (Vec<(u64, String)>, Vec<Vec<u8>>) {
        let entries = (0..count).map(|i| (2 + 3 * i as u64, format!("{i:04}")));
        let entries: Vec<_> = entries.collect();
        let names = entries.iter().map(|e| e.1.clone().into_bytes()).collect();
        (entries, names)
    }

    fn names(found: &Entries) -> Vec<Vec<u8>> {
        found.entries.iter().map(|e| e.name.clone()).collect()
    }

    #[test]
    fn a_directory_read_in_pieces_has_each_entry_once() {
        const P: usize = READDIR_PIECE;
        for count in [0, 1, P - 1, P, P + 1, 2 * P, 2 * P + 1, 1100] {
            let (entries, want) = directory(count);
            let (mut found, mut calls) = (Entries::new(u64::MAX), 0);
            let read = found.read_in_pieces(|found| {
                let before = found.entries.len();
                give(&entries, found);
                assert!(found.entries.len() - before <= P);
                calls += 1;
                Ok(())
            });
            assert!(read.is_ok(), "{count}");
            assert!(names(&found) == want, "{count}");
            assert_eq!(calls, count.div_ceil(P).max(1), "{count}");
        }
    }

    #[test]
    fn a_listing_ends_where_its_room_does() {
        let (entries, want) = directory(300);
        for fit in [0, 2, READDIR_PIECE, READDIR_PIECE + 1, 299] {
            let room = fit as u64 * (size_of::<Listed>() as u64 + 4) + 3;
            let mut found = Entries::new(room);
            let read = found.read_in_pieces(|found| {
                give(&entries, found);
                Ok(())
            });
            assert_eq!(read.unwrap_err().class, Class::TooBig, "{fit}");
            assert!(names(&found) == want[..fit], "{fit}");
        }
    }

    #[test]
    fn an_error_in_a_later_piece_keeps_what_was_found() {
        let (entries, want) = directory(300);
        let mut found = Entries::new(u64::MAX);
        let read = found.read_in_pieces(|found| {
            if found.entries.is_empty() {
                give(&entries, found);
                return Ok(());
            }
            give(&entries[..200], found);
            Err(Error::new(Class::Read, "a bad node"))
        });
        assert_eq!(read.unwrap_err().msg, "a bad node");
        assert!(names(&found) == want[..200]);
    }

    #[test]
    fn a_directory_that_does_not_get_on_is_an_error() {
        let (entries, _) = directory(300);
        let mut found = Entries::new(u64::MAX);
        let read = found.read_in_pieces(|found| {
            found.pos = 2;
            give(&entries, found);
            Ok(())
        });
        let e = read.unwrap_err();
        assert_eq!(e.class, Class::Read);
        assert!(e.msg.contains("does not get on"), "{}", e.msg);
        assert_eq!(found.entries.len(), 2 * READDIR_PIECE);
    }

    #[test]
    fn a_name_that_cannot_ignore_case_is_told_from_one_that_can() {
        // the version that bcachefs has: 12.1.0
        let map = UnicodeMap::load((12 << 16) | (1 << 8)).unwrap();
        for name in ["", "Name", "Stra\u{df}e", &"n".repeat(512)] {
            assert!(folds(&map, name.as_bytes()), "{name}");
        }
        for name in [&b"a\xff"[..], b"\x80a", &[b'n'; 513]] {
            assert!(!folds(&map, name), "{}", name.escape_ascii());
        }
    }

    #[test]
    fn a_symlink_longer_than_any_target_is_refused() {
        assert!(check_symlink_size(0).is_ok());
        assert!(check_symlink_size(SYMLINK_MAX).is_ok());
        assert_eq!(
            check_symlink_size(SYMLINK_MAX + 1).unwrap_err().class,
            Class::Read
        );
        assert_eq!(check_symlink_size(u64::MAX).unwrap_err().class, Class::Read);
    }

    #[test]
    fn what_is_neither_a_file_nor_a_disk_is_refused_and_not_waited_for() {
        let pipe = std::env::temp_dir().join(format!("bcm-engine-{}-pipe", std::process::id()));
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        for image in [pipe.clone(), std::env::temp_dir()] {
            let (to, from) = std::sync::mpsc::channel();
            std::thread::spawn(move || to.send(devices(&image)));
            let e = from.recv_timeout(std::time::Duration::from_secs(60));
            let e = e.expect("it waits for a writer").unwrap_err();
            assert_eq!(e.class, Class::HostIo);
            assert!(e.msg.ends_with(": neither a file nor a disk"), "{}", e.msg);
        }
        std::fs::remove_file(pipe).unwrap();
    }

    #[test]
    fn a_missing_member_is_a_host_error_and_none_is_usage() {
        let a = scratch("present");
        let gone = std::env::temp_dir().join("bcm-engine-surely-not-there.img");
        let list = std::env::join_paths([&a, &gone]).unwrap();
        assert_eq!(devices(Path::new(&list)).unwrap_err().class, Class::HostIo);
        assert_eq!(devices(Path::new("")).unwrap_err().class, Class::Usage);
        std::fs::remove_file(a).unwrap();
    }
}
