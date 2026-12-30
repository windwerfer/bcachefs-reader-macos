// SPDX-License-Identifier: GPL-2.0
//! `export`: the tree below a directory of the image, written to the host.

use crate::doubt::Evidence;
use crate::ending::Good;
use crate::host;
use crate::host::{
    Dirs, Host, Id, Spot, There, id_of, refused, refuses_name, set_link_time, set_mode, set_time,
    single, time_of,
};
use crate::lost::{Lost, saved_name};
use crate::named::{Given, Names, Numbers, Spelled, folded, may_be_one};
use crate::out::{Out, gone, has_no_room, is_full, removed, written};
use crate::plan::{Plan, Planned, TOP};
use crate::report::{Report, Taken};
use crate::rescue::salvage;
use crate::walk::{
    Tree, below, doubted, follow, host_shown, kind, mode, of, other_kind, shown, walk,
};
use bcm_core::error::{Class, Error, Result};
use bcm_core::listing::{Kind, join};
use bcm_core::names::escape;
use bcm_core::newname::{Form, Refused};
use rustix::io::Errno;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// How to export.
#[derive(Clone, Copy)]
pub struct How {
    /// Save what can be read of the damaged files, and leave out the others, which an
    /// export before gave.
    pub rescue: bool,
    /// Those too.
    pub all: bool,
}

impl How {
    /// Whether the good files are wanted.
    fn good(&self) -> bool {
        !self.rescue || self.all
    }
}

/// The tree below @path, into @dir. An entry whose name the target does not take, or
/// holds for the same as one before it, gets another one, and that is said. A file or link whose name something had before is left out too, and counted;
/// a folder that was there is filled. Special files are left out, and each one is said. What cannot be read is
/// noted in @report, and the rest is exported; at
/// the end all that is not there, or not whole, goes to a list.
/// A damaged file is not exported, or to be rescued under the name of a part. One that
/// nobody can check is exported like a good one, and counted.
/// Links come last, so that nothing is ever written with one in place; the modes
/// and times of directories after them.
/// A file is read and written only where it has data, so one that claims any size costs what
/// its data cost.
pub fn export(
    img: &dyn Tree,
    target: &dyn Host,
    path: &[Vec<u8>],
    dir: &Path,
    how: How,
    report: &mut Report<'_>,
) -> Result<()> {
    let mut plan = planned(img, path, report).inspect_err(|e| {
        if matches!(e.class, Class::Read | Class::NotFound) {
            report.nothing_copied();
        }
    })?;
    plan.count();

    let open = Dirs::below(dir).map_err(|e| host(host_shown(dir), &e))?;
    let mut export = Export {
        img,
        target,
        at: path,
        dir,
        how,
        open,
        plan: &plan,
        names: RefCell::default(),
        spelled: RefCell::default(),
        given: Given::default(),
        doubted: doubted_above(img, path, report),
        folders: HashMap::new(),
        ours: HashMap::new(),
        made: Vec::new(),
        files: Good::default(),
    };
    let mut stopped = None;
    let links = plan.entries().filter(|e| e.kind == Kind::Symlink);
    let mut in_order = plan
        .entries()
        .filter(|e| e.kind != Kind::Symlink)
        .chain(links);
    let done = in_order.try_for_each(|e| {
        let done = export.entry(e, report);
        if done.is_err() {
            stopped = Some(export.shown(e));
        }
        done
    });
    export.finish_folders(report);
    let files = export.files;
    report.ended(files, how.rescue, stopped, img.details(), |text| {
        export.write_list(text)
    });
    done
}

/// All that is below @path. What cannot be read of it is noted in @report, but
/// without @path itself there is nothing.
fn planned(img: &dyn Tree, path: &[Vec<u8>], report: &mut Report<'_>) -> Result<Plan> {
    let way = follow(img, path)?;
    let (top, top_u) = (way.inum, way.inode);
    if kind(&top_u).map_err(|e| of(path, e))? != Kind::Dir {
        return Err(other_kind(path, "not a directory"));
    }
    let mut plan = Plan::new((top, &top_u), img.memory());
    report.keep();
    let read = walk(img, path, (top, top_u), true, report, &mut |e| {
        plan.add(e).map(|()| Evidence::default())
    });
    read.map_err(|e| match e.class {
        Class::TooBig => of(path, Error::new(e.class, e.msg + "; nothing was written")),
        _ => e,
    })?;
    Ok(plan)
}

/// The directory @path, as the first of an Export's @doubted, if the image
/// cannot be trusted on where it is or what it holds.
fn doubted_above(img: &dyn Tree, path: &[Vec<u8>], report: &mut Report<'_>) -> HashSet<usize> {
    if !doubted(img, path) {
        return HashSet::new();
    }
    report.unchecked_folder(&shown(path), DOUBTFUL_NAMES);
    HashSet::from([TOP])
}

const DOUBTFUL_NAMES: &str =
    "what the image says of the names in it is damaged: some may be missing";

/// Whether every other file would meet @e too.
fn ends_the_export(e: &io::Error) -> bool {
    is_full(e) || e.kind() == io::ErrorKind::ReadOnlyFilesystem
}

/// Dates that every target can hold, in seconds: from the first ones of FAT, in any time
/// zone, to the last ones of 32 bits.
const DATES: std::ops::Range<i64> = 315_619_200..1 << 31;

/// Whether the file of an export can have the date @there for @date, that of the image:
/// FAT keeps every other second, and some systems read its local time an hour off after a
/// change to or from summer time.
fn one_date((there, _): (i64, u32), (date, _): (i64, u32)) -> bool {
    const COARSE: u64 = 2;
    const HOUR: u64 = 3600;
    let apart = there.abs_diff(date);
    !DATES.contains(&date) || apart <= COARSE || apart.abs_diff(HOUR) <= COARSE
}

/// The file that Finder makes in a folder whose window is open, at any time. It can hold
/// comments, so it is kept.
const FINDERS: &[u8] = b".DS_Store";

/// A name for a part of a file, and as it is told.
struct Place {
    spot: Spot,
    told: String,
}

/// A new file for what is written of a file of the image.
struct Part {
    place: Place,
    out: Box<dyn Out>,
    /// Its name tells what it is a part of, so it may stay when something is missing.
    tagged: bool,
    /// When its folder changed last before it was made there.
    before: Option<(i64, u32)>,
}

/// Why an entry was not exported whole.
enum Failed<'a> {
    /// It is damaged: whether what could be read is kept, and why.
    Bad(bool, String),
    /// The host does not take it.
    Host(io::Error),
    /// The host takes neither its name nor another one for it: why.
    Name(String),
    /// Something that is not of this export has its name in the target.
    There(Taken),
    /// It is not known to be damaged, and only damaged files are wanted; whether the target has it from an
    /// export before.
    LeftOut(bool),
    /// Its holes make it larger than the target has room for: its data can be all there is
    /// of it, and other files fit.
    NoRoom(io::Error),
    /// It is whole, but under the name of a part, this one.
    Unnamed(io::Error, PathBuf),
    /// This directory above it could not be made.
    Folder(&'a Planned, Box<Failed<'a>>),
    /// A directory above it was left out, and that is said.
    Above,
}

/// What became of the attempt to make something under a name.
enum Placed<T> {
    Made(T),
    /// It is there already.
    There(There),
}

/// Whose a name in the target is.
enum Whose {
    Nobodys,
    /// That of the entry in question, which has it from an export before, or as something
    /// was there under its own name.
    Its(There),
    Anothers,
}

/// What makes an entry at a place in the target. It is told whether there is another name to
/// try if the target refuses the characters of this one.
type Make<'m, 'a, T> = dyn FnMut(&mut Export<'a>, &Spot, bool) -> io::Result<T> + 'm;

type Done<'a, T> = std::result::Result<T, Failed<'a>>;

/// What became of a directory of the image.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Folder {
    There,
    /// Not there, and made only once something is saved in it.
    Absent,
    /// Left out, and all below it.
    Gone,
}

struct Export<'a> {
    img: &'a dyn Tree,
    target: &'a dyn Host,
    at: &'a [Vec<u8>],
    dir: &'a Path,
    how: How,
    open: Dirs,
    plan: &'a Plan,
    /// Every name that the image has in the directory last asked for.
    names: RefCell<Option<(usize, Rc<Names>)>>,
    /// Every name that the target has in the directory last asked for.
    spelled: RefCell<Option<(usize, Spelled)>>,
    given: Given,
    /// The directories whose names cannot be trusted, and all below them; these and
    /// those that follow by their numbers in the plan.
    doubted: HashSet<usize>,
    /// The directories met so far.
    folders: HashMap<usize, Folder>,
    /// What this export made, and what it found under the name of an entry, which has that
    /// name then.
    ours: HashMap<Id, usize>,
    /// The directories it made, each after the one it is in.
    made: Vec<usize>,
    files: Good,
}

impl<'a> Export<'a> {
    /// @e exported, skipped, or noted in @report; an error ends the export.
    fn entry(&mut self, e: &'a Planned, report: &mut Report<'_>) -> Result<()> {
        if e.kind == Kind::Dir {
            self.names_of(e, report);
        }
        let done = match e.kind {
            _ if self.folder(e.above) == Folder::Gone => {
                if e.kind == Kind::Dir {
                    self.folders.insert(e.nth, Folder::Gone);
                }
                Ok(())
            }
            Kind::Dir => self.directory(e),
            Kind::File => self.file(e, report).map(|found| {
                self.files.copied += 1;
                self.note(e, found, report);
            }),
            Kind::Symlink => self.link(e, report),
            _ => {
                self.special(e, report);
                Ok(())
            }
        };
        self.tell_names(e, &done, report);
        done.or_else(|why| self.failed(e, why, report))
    }

    /// The new names of @e and of the directories above it said, if they were not yet and
    /// @done left something there.
    fn tell_names(&mut self, e: &Planned, done: &Done<'_, ()>, report: &mut Report<'_>) {
        if self.given.none() || self.folder(e.above) != Folder::There {
            return;
        }
        let mut nth = match (done, e.kind) {
            (Ok(()), Kind::Dir) if self.how.good() => e.nth,
            (Ok(()), Kind::File | Kind::Symlink) | (Err(Failed::There(_)), _) => e.nth,
            // what is said of a part has its name
            (Err(Failed::Bad(true, _)), _) => e.above,
            _ => return,
        };
        while nth != TOP {
            if self.given.name(nth).is_some() && self.given.first_told(nth) {
                let e = self.plan.get(nth);
                let new = escape(&self.place_of(nth));
                report.renamed(&self.shown(e), &new, e.kind == Kind::Dir);
            }
            nth = self.plan.get(nth).above;
        }
    }

    /// What was @found of @e, which is not known to be damaged, said if there is anything to say.
    fn note(&mut self, e: &Planned, found: Evidence, report: &mut Report<'_>) {
        if found.verdict().is_some() {
            report.unchecked(
                &self.shown(e),
                found.reasons(self.lost().damaged()).join("; "),
            );
        }
    }

    /// Why @e was not exported, noted; an error if that ends the export.
    fn failed(&mut self, e: &Planned, why: Failed<'_>, report: &mut Report<'_>) -> Result<()> {
        let path = self.shown(e);
        match why {
            Failed::Above => {}
            Failed::Folder(dir, why) => return self.failed(dir, *why, report),
            Failed::LeftOut(there) => {
                let mut lost = self.lost();
                self.suspect(e, &mut lost);
                if lost.verdict().is_some() {
                    self.files.unchecked += 1;
                    self.note(e, lost.evidence, report);
                    return Ok(());
                }
                self.files.left_out += 1;
                self.files.absent += u64::from(!there);
            }
            Failed::NoRoom(why) => {
                let size = e.inode.bi_size;
                let why = format!("its size of {size} bytes has no room in the target: {why}");
                report.unwritten(&path, why);
            }
            Failed::Bad(kept, why) => report.damaged_file(&path, kept, why),
            Failed::There(taken) => self.there(e, taken, report),
            Failed::Name(why) => report.refused_name(&path, why + &self.with_all_in(e)),
            Failed::Unnamed(why, part) => report.unwritten(
                &path,
                format_args!(
                    "all of it is in {}, which could not be renamed: {why}",
                    host_shown(&part)
                ),
            ),
            Failed::Host(why) => {
                let mut said = host(host_shown(&self.path(&self.place_of(e.nth))), &why);
                if ends_the_export(&why) {
                    return Err(said);
                }
                if why.kind() == io::ErrorKind::PermissionDenied {
                    said.msg += "; allow writing to its folder";
                    if !self.how.good() {
                        said.msg += ", or export with --rescue --all into an empty one";
                    }
                }
                report.unwritten(&path, said.msg + &self.with_all_in(e));
            }
        }
        Ok(())
    }

    /// @e left out, as its name was @taken in the target. What a first export says against
    /// a file or link a later one says too, but no file is read for it.
    fn there(&mut self, e: &Planned, taken: Taken, report: &mut Report<'_>) {
        let mut lost = self.lost();
        // of a folder it was said already
        if e.kind != Kind::Dir {
            self.suspect(e, &mut lost);
        }
        let path = self.shown(e);
        if lost.is_damaged() {
            let why = lost.skipped() + "; what has its name in the target is left as it is";
            return report.damaged_file(&path, false, why);
        }
        let unchecked = lost.verdict().is_some();
        let another = match taken {
            Taken::OtherKind(what) => {
                return report.other_kind(&path, what + &self.with_all_in(e));
            }
            // what the image says of a file in doubt can be what is wrong
            Taken::Differs(what) if !unchecked => Some(what),
            _ => None,
        };
        report.there(&path, another);
        if unchecked {
            self.files.unchecked_there += 1;
            self.note(e, lost.evidence, report);
        }
    }

    /// The path of @e in the image, whole.
    fn shown(&self, e: &Planned) -> String {
        below(self.at, &self.plan.path(e.nth))
    }

    /// What goes with @e if that is left out.
    fn with_all_in(&self, e: &Planned) -> String {
        match e.inside {
            n if n != 0 && e.kind == Kind::Dir => {
                format!("; what is in it, {n} in all, is left out too")
            }
            _ => String::new(),
        }
    }

    /// Where @path is on the host, to be shown.
    fn path(&self, path: &[u8]) -> PathBuf {
        self.dir.join(OsStr::from_bytes(path))
    }

    /// The path of the entry @nth in the target, from the top.
    fn place_of(&self, nth: usize) -> Vec<u8> {
        self.plan
            .path_by(nth, |e| self.given.name(e.nth).unwrap_or(&e.name))
    }

    /// Where @name is to be made in the directory at @above.
    fn spot_in(&mut self, above: &[u8], name: &[u8]) -> io::Result<Spot> {
        Ok(Spot {
            dir: self.open.open(self.target, above)?,
            name: name.to_vec(),
            path: self.path(&join(above, name)),
        })
    }

    /// What became of the directory with this number. One never met is none of the
    /// image's.
    fn folder(&self, nth: usize) -> Folder {
        match self.folders.get(&nth) {
            Some(folder) => *folder,
            None if nth == TOP => Folder::There,
            None => Folder::Gone,
        }
    }

    /// @make done for @e under its own name, or under another one if the target does not
    /// take that, or holds it for that of something else. The order in which names are tried
    /// comes from the image alone, and what is there is told by its spelling, size and date:
    /// so each export comes to the same names, also after one that was interrupted.
    fn placed<T>(
        &mut self,
        e: &'a Planned,
        make: &mut Make<'_, 'a, T>,
    ) -> Done<'a, (Spot, Placed<T>)> {
        let or_the_link = match e.kind {
            Kind::Symlink => format!(", or not a link to a path of {} bytes", e.inode.bi_size),
            _ => String::new(),
        };
        let refuse = |why| {
            Failed::Name(format!(
                "the target does not take this name{or_the_link}: {why}"
            ))
        };
        // it leads elsewhere, which is damage: not to be mended
        single(&e.name).map_err(refuse)?;
        let mut numbers = Numbers::new(Form::as_it_is(e.kind == Kind::Dir));
        loop {
            let (form, n) = (numbers.form, numbers.n);
            let name = form.of(&e.name, n);
            let new = name != e.name;
            if new
                && (self.names_in(e.above).may_be(&name)
                    || self.given.to_another(e.above, &name, e.nth))
            {
                numbers.go_on(&mut self.given, e.above, &e.name, true);
                continue;
            }
            let above = self.place_of(e.above);
            let spot = self.spot_in(&above, &name).map_err(Failed::Host)?;
            let after = |why| form.after(&e.name, n, why);
            let mut whose = self.whose(e, &spot, new);
            if let Ok(Whose::Nobodys) = whose {
                whose = match make(self, &spot, after(Refused::Characters).is_some()) {
                    Ok(made) => {
                        self.give(e, &name);
                        return Ok((spot, Placed::Made(made)));
                    }
                    Err(why) if why.kind() == io::ErrorKind::AlreadyExists => {
                        match self.whose(e, &spot, new) {
                            Ok(Whose::Nobodys) => Err(why),
                            whose => whose,
                        }
                    }
                    Err(why) => Err(why),
                };
            }
            match whose {
                Ok(Whose::Its(there)) => {
                    self.give(e, &name);
                    return Ok((spot, Placed::There(there)));
                }
                Ok(_) => numbers.go_on(&mut self.given, e.above, &e.name, false),
                Err(why) => match refused(&why) {
                    Some(what) => numbers = Numbers::new(after(what).ok_or_else(|| refuse(why))?),
                    None => return Err(Failed::Host(why)),
                },
            }
        }
    }

    /// @e has @name in the target.
    fn give(&mut self, e: &Planned, name: &[u8]) {
        if name != e.name {
            self.given.give(e.above, name, e.nth);
        }
    }

    /// What an export before, or somebody else, left under the name of @e or under the one
    /// that it gets. An error if that cannot be known.
    fn find(&mut self, e: &'a Planned) -> Done<'a, Option<There>> {
        // else what follows would take it for a name that is only not there
        single(&e.name)
            .map_err(|why| Failed::Name(format!("the target does not take this name: {why}")))?;
        let mut free = None;
        let found = self.placed(e, &mut |export, spot, _| -> io::Result<()> {
            match export.look(spot) {
                Err(why) if why.kind() == io::ErrorKind::NotFound => {}
                Err(why) => return Err(why),
                Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
            }
            // a system that refuses a name can also say that it is not there
            free.get_or_insert_with(|| spot.name.clone());
            Err(Errno::ILSEQ.into())
        });
        match found {
            Ok((_, Placed::There(there))) => Ok(Some(there)),
            Ok(_) | Err(Failed::Name(_)) => {
                if let Some(name) = free {
                    self.give(e, &name);
                }
                Ok(None)
            }
            Err(why) => Err(why),
        }
    }

    /// Whose the name @spot is, tried for @e, which has a @new one there or its own.
    fn whose(&mut self, e: &Planned, spot: &Spot, new: bool) -> io::Result<Whose> {
        let there = match self.look(spot) {
            Ok(there) => there,
            Err(why) if refuses_name(&why) => return Err(why),
            // what else is wrong, its use says
            Err(_) => return Ok(Whose::Nobodys),
        };
        let first = self.ours.get(&there.id).copied();
        if first.is_some_and(|first| first != e.nth && self.one_name(first, e, spot, &there))
            || self.is_spelled_for_another(e, spot, &there, new)
            || new && !self.same(e, spot, &there)
        {
            return Ok(Whose::Anothers);
        }
        self.ours.entry(there.id).or_insert(e.nth);
        Ok(Whose::Its(there))
    }

    /// Whether @there, which the entry @first has, is also at @spot because the names of the
    /// two are one in the target.
    fn one_name(&self, first: usize, e: &Planned, spot: &Spot, there: &There) -> bool {
        if self.plan.get(first).above != e.above {
            return false;
        }
        let first = self.place_of(first);
        let first = first.rsplit(|&b| b == b'/').next().unwrap_or_default();
        if first == spot.name {
            return true;
        }
        // an export gives each file one name, but what was there before can have several,
        // and some file systems tell no empty file from another
        let empty = there.kind == Some(Kind::File) && there.size == 0;
        self.spelled(e.above, spot, |spelled| {
            if spelled.has(first) && spelled.has(&spot.name) {
                return false;
            }
            !(there.linked || empty)
                || spelled.of(there).len() == 1
                || may_be_one(first, &spot.name)
        })
    }

    /// Whether @there, found at @spot for @e, has a name there that another entry has in the
    /// image, or a new one that only another can have been given.
    fn is_spelled_for_another(&self, e: &Planned, spot: &Spot, there: &There, new: bool) -> bool {
        let same = |name: &Vec<u8>| folded(name) == folded(&spot.name);
        self.spelled(e.above, spot, |spelled| {
            if spelled.has(&spot.name) {
                return false;
            }
            let mut real = spelled.of(there).iter();
            match new {
                true => real.any(same),
                // HFS+ and FAT can change how a letter is made up, but not its case
                false => real.any(|name| {
                    self.names_in(e.above).has(name) && (same(name) || !self.same(e, spot, there))
                }),
            }
        })
    }

    /// Whether @there, at @spot, can be what an export made of @e.
    fn same(&self, e: &Planned, spot: &Spot, there: &There) -> bool {
        if there.kind != Some(e.kind) {
            return false;
        }
        match e.kind {
            Kind::File => {
                let date = self.img.time(e.inode.bi_mtime);
                there.size == e.inode.bi_size && one_date(there.time, date)
            }
            Kind::Symlink => {
                let to = self.img.readlink(e.inum, &e.inode).ok();
                let there = self.target.leads_to(spot.dir.as_fd(), &spot.name).ok();
                to.is_some() && to == there
            }
            _ => true,
        }
    }

    /// What @ask says of the names in the target in the directory @dir, that of @spot.
    fn spelled<T>(&self, dir: usize, spot: &Spot, ask: impl FnOnce(&Spelled) -> T) -> T {
        let mut last = self.spelled.borrow_mut();
        let names = match last.take() {
            Some((of, names)) if of == dir => names,
            _ => Spelled::new(self.target, spot.dir.as_fd()),
        };
        ask(&last.insert((dir, names)).1)
    }

    /// @e was made at @spot, with this @id. What had that before is gone: some file systems
    /// use one again.
    fn mine(&mut self, e: &Planned, spot: &Spot, id: Id) {
        self.ours.insert(id, e.nth);
        if let Some((dir, names)) = self.spelled.get_mut()
            && *dir == e.above
        {
            names.add(&spot.name, id.1);
        }
    }

    /// How @there, which has the name of @e, differs from it, as far as its metadata show.
    fn compared(&self, e: &Planned, there: &There) -> Taken {
        let called = |kind| match kind {
            Some(Kind::File) => "a file",
            Some(Kind::Dir) => "a folder",
            Some(Kind::Symlink) => "a link",
            _ => "a special file",
        };
        if there.kind != Some(e.kind) {
            let (is, not) = (called(there.kind), called(Some(e.kind)));
            return Taken::OtherKind(format!("it is {is} in the target, and {not} in the image"));
        }
        if e.kind != Kind::File {
            return Taken::Alike;
        }
        let size = there.size != e.inode.bi_size;
        match (size, one_date(there.time, self.img.time(e.inode.bi_mtime))) {
            (true, false) => Taken::Differs("size and date"),
            (true, true) => Taken::Differs("size"),
            (false, false) => Taken::Differs("date"),
            (false, true) => Taken::Alike,
        }
    }

    fn look(&self, spot: &Spot) -> io::Result<There> {
        self.target.look(spot.dir.as_fd(), &spot.name)
    }

    /// The directory @e made, or the one that is there taken for it. If only what a file needs is made, it is looked for:
    /// an export before can have made it.
    fn directory(&mut self, e: &'a Planned) -> Done<'a, ()> {
        let folder = match self.how.good() {
            true => self.make(e).map(|()| Folder::There),
            false if self.folder(e.above) == Folder::Absent => Ok(Folder::Absent),
            false => self.look_for(e),
        };
        let now = *folder.as_ref().unwrap_or(&Folder::Gone);
        self.folders.insert(e.nth, now);
        folder.map(drop)
    }

    fn look_for(&mut self, e: &'a Planned) -> Done<'a, Folder> {
        Ok(match self.find(e)? {
            Some(_) => Folder::There,
            None => Folder::Absent,
        })
    }

    /// What to say of the file or link @e, not known to be damaged, where only the others
    /// are saved: an export before gave it, unless it could have no name.
    fn not_damaged(&mut self, e: &'a Planned) -> Failed<'a> {
        if self.folder(e.above) != Folder::There {
            return Failed::LeftOut(false);
        }
        match self.find(e) {
            Ok(there) => Failed::LeftOut(there.is_some()),
            Err(Failed::Name(why)) => Failed::Name(why),
            Err(_) => Failed::LeftOut(false),
        }
    }

    fn make(&mut self, e: &'a Planned) -> Done<'a, ()> {
        let (spot, placed) = self.placed(e, &mut |export, spot, _| {
            export.target.make_dir(spot.dir.as_fd(), &spot.name)
        })?;
        match placed {
            Placed::Made(()) => {
                self.made.push(e.nth);
                let path = self.place_of(e.nth);
                let dir = self.open.open(self.target, &path).map_err(Failed::Host)?;
                self.mine(e, &spot, id_of(&*dir).map_err(Failed::Host)?);
                if let Some(mode) = mode_of_folder(e) {
                    // all but what would close it to us, as a killed export never comes to
                    // finish_folders(), which tells what fails
                    let _ = set_mode(&*dir, mode | OPEN);
                }
                Ok(())
            }
            Placed::There(there) if there.kind == Some(Kind::Dir) => Ok(()),
            // a damaged file below it is not to be left out without a word
            Placed::There(_) if !self.how.good() => {
                Err(Failed::Host(io::ErrorKind::NotADirectory.into()))
            }
            Placed::There(there) => Err(Failed::There(self.compared(e, &there))),
        }
    }

    /// The directory with this number made, and those above it, as far as they are not
    /// there.
    fn need(&mut self, mut nth: usize) -> Done<'a, ()> {
        let plan = self.plan;
        let mut absent = Vec::new();
        while self.folder(nth) == Folder::Absent {
            let e = plan.get(nth);
            absent.push(e);
            nth = e.above;
        }
        if self.folder(nth) == Folder::Gone {
            return Err(Failed::Above);
        }
        for e in absent.into_iter().rev() {
            let made = self.make(e);
            let now = match made {
                Ok(()) => Folder::There,
                Err(_) => Folder::Gone,
            };
            self.folders.insert(e.nth, now);
            made.map_err(|why| Failed::Folder(e, Box::new(why)))?;
        }
        Ok(())
    }

    /// The directories made get their last modes and their times, now that nothing more is
    /// made in them: the deepest first, as one can be closed to its owner too.
    fn finish_folders(&mut self, report: &mut Report<'_>) {
        for nth in std::mem::take(&mut self.made).into_iter().rev() {
            let e = self.plan.get(nth);
            if mode_of_folder(e).is_none() {
                continue;
            }
            match self.open.open(self.target, &self.place_of(nth)) {
                Ok(dir) => self.attributes(e, &*dir, report),
                Err(why) => self.no_attribute(e, "mode and time", &why, report),
            }
        }
    }

    /// What is neither a file, a directory nor a link.
    fn special(&mut self, e: &Planned, report: &mut Report<'_>) {
        // it can be a file, if its inode is damaged or another's; not if its
        // directory says the same of it
        let mut lost = self.lost();
        let sure = e.listed == Some(e.kind) && e.entry.verdict().is_none();
        let path = self.shown(e);
        self.suspect(e, &mut lost);
        if !sure && lost.verdict().is_some() {
            report.damaged_file(&path, false, lost.reasons());
        } else if self.how.good() {
            report.unsupported(&path, "a special file");
        }
    }

    /// The link @e, to whatever it leads to. One that is known to be damaged leads
    /// nowhere, so it is never saved.
    fn link(&mut self, e: &'a Planned, report: &mut Report<'_>) -> Done<'a, ()> {
        let read = self.img.readlink(e.inum, &e.inode);
        let mut lost = self.lost();
        self.suspect(e, &mut lost);
        let to = match read {
            Ok(to) => to,
            Err(why) => {
                lost.why = Some(why);
                Vec::new()
            }
        };
        if lost.is_damaged() {
            return Err(bad(&lost, |why| why));
        }
        if !self.how.good() {
            return Err(self.not_damaged(e));
        }
        let placed = self.placed(e, &mut |export, spot, _| {
            export.target.link(&to, spot.dir.as_fd(), &spot.name)
        });
        match placed {
            Err(why) => Err(why),
            Ok((_, Placed::There(there))) => Err(Failed::There(self.compared(e, &there))),
            Ok((spot, Placed::Made(()))) => {
                self.files.links += 1;
                self.link_made(e, &spot, report);
                self.note(e, lost.evidence, report);
                Ok(())
            }
        }
    }

    fn link_made(&mut self, e: &'a Planned, spot: &Spot, report: &mut Report<'_>) {
        let dir = spot.dir.as_fd();
        if let Ok(id) = self.target.id(dir, &spot.name) {
            self.mine(e, spot, id);
        }
        let time = self.img.time(e.inode.bi_mtime);
        if let Err(why) = set_link_time(dir, &spot.name, time) {
            self.no_attribute(e, "time", &why, report);
        }
    }

    /// Whether the names in directory @e can be trusted, for what is below it.
    fn names_of(&mut self, e: &Planned, report: &mut Report<'_>) {
        let path = self.shown(e);
        let above = self.doubted.contains(&e.above);
        let evidence = self.img.evidence((e.inum, &e.inode));
        // a file's inode can say that it is a directory: an empty one then
        let file = || evidence.of_the_inode() && self.img.readdir(e.inum, &e.inode).0.is_empty();
        let damaged = self.lost().damaged();
        let entry = e.entry.reasons(damaged).join("; ");
        if !above && !entry.is_empty() {
            report.unchecked_folder(&path, entry);
        } else if !above && (self.img.doubtful_names(e.inum) || file()) {
            report.unchecked_folder(&path, DOUBTFUL_NAMES);
        } else {
            // below a doubted directory its own entry has not been said yet
            let mut why = entry;
            if why.is_empty() && evidence.of_the_inodes() {
                why = evidence.reasons(damaged).join("; ");
            }
            if !why.is_empty() {
                report.unchecked_folder(&path, why);
            }
            if !above {
                return;
            }
        }
        self.doubted.insert(e.nth);
    }

    /// For what there is against a file.
    fn lost(&self) -> Lost {
        Lost {
            disk_missing: self.img.disk_missing(),
            ..Lost::default()
        }
    }

    /// Whether something but its reads is against @e; what to @lost.
    fn suspect(&self, e: &Planned, lost: &mut Lost) {
        let file = self.img.evidence((e.inum, &e.inode));
        lost.evidence = file.and(e.entry.clone());
        if self.doubted.contains(&e.above) {
            lost.evidence.index.get_or_insert("names".into());
        }
    }

    /// The file @e. It has a name that says it is a part until it is whole, and keeps
    /// that if bcm is killed, or if something is missing and what there is was asked
    /// for. Otherwise nothing is left of it. Gives what was found of a whole one.
    fn file(&mut self, e: &'a Planned, report: &mut Report<'_>) -> Done<'a, Evidence> {
        if !self.how.good() {
            if !self.to_rescue(e) {
                return Err(self.not_damaged(e));
            }
            self.need(e.above)?;
        }
        // before all of @e is read for nothing
        let (to, placed) = self.placed(e, &mut |export, spot, other| {
            export.part_file(e, spot, other)
        })?;
        let part = match placed {
            Placed::Made(part) => part,
            Placed::There(there) if self.how.good() => {
                return Err(Failed::There(self.compared(e, &there)));
            }
            // the good file of an export before does no harm: @to is not made
            Placed::There(_) => self.part_file(e, &to, false).map_err(Failed::Host)?,
        };
        let Spot { dir, name, .. } = &part.place.spot;
        let (dir, name, before) = (dir.clone(), name.clone(), part.before);
        let done = self.in_pieces(e, &to, part, report);
        if done.is_err()
            && let Some(before) = before
            && let Err(why) = self.target.look(dir.as_fd(), &name)
            && why.kind() == io::ErrorKind::NotFound
        {
            // nothing was added; a folder of somebody else's does not let us, and its date
            // is then that of any program that makes a file there and removes it
            let _ = set_time(&*dir, before);
        }
        done
    }

    /// The whole file @part gets the name @to, or another one if the target refuses that only
    /// now.
    fn name_whole(
        &mut self,
        e: &'a Planned,
        part: &Spot,
        to: &Spot,
        id: Option<Id>,
    ) -> Done<'a, ()> {
        let rename =
            |export: &Self, to: &Spot| export.target.rename(to.dir.as_fd(), &part.name, &to.name);
        let unnamed = |why| Failed::Unnamed(why, part.path.clone());
        let again;
        let to = match rename(self, to) {
            Ok(()) => to,
            Err(why) if refuses_name(&why) || to.name == FINDERS => {
                let placed = self.placed(e, &mut |export, to, _| rename(export, to));
                match placed {
                    Ok((spot, Placed::Made(()))) => {
                        again = spot;
                        &again
                    }
                    Ok((_, Placed::There(there))) => {
                        let there = self.compared(e, &there);
                        return Err(match self.target.remove(part.dir.as_fd(), &part.name) {
                            Ok(()) => Failed::There(there),
                            Err(why) => unnamed(why),
                        });
                    }
                    Err(Failed::Name(why)) => {
                        return Err(Failed::Name(gone(self.target, part, why)));
                    }
                    Err(Failed::Host(why)) => return Err(unnamed(why)),
                    Err(why) => return Err(why),
                }
            }
            Err(why) => return Err(unnamed(why)),
        };
        if let Some(id) = id {
            self.mine(e, to, id);
        }
        Ok(())
    }

    /// Whether @e is damaged. Read only if nothing else says so, and
    /// only where it has data: its size may be any.
    fn to_rescue(&self, e: &Planned) -> bool {
        let suspect = || {
            let mut lost = self.lost();
            self.suspect(e, &mut lost);
            lost.is_damaged()
        };
        let (file, size) = ((e.inum, &e.inode), e.inode.bi_size);
        let unreadable = || {
            let mut from = 0;
            while let Some(data) = self.img.data_from(file, from).filter(|&at| at < size) {
                let start = data - data % self.img.piece();
                from = size.min(start.saturating_add(self.img.piece()));
                if self.img.read(file, start..from).is_err() {
                    return true;
                }
            }
            false
        };
        // again after the reads: they can meet more
        suspect() || unreadable() || suspect()
    }

    /// The file @e to @part, which gets the name @to if nothing is missing.
    fn in_pieces(
        &mut self,
        e: &'a Planned,
        to: &Spot,
        Part {
            place, out, tagged, ..
        }: Part,
        report: &mut Report<'_>,
    ) -> Done<'a, Evidence> {
        let (size, at) = (e.inode.bi_size, &place.spot);
        let rescue = self.how.rescue && tagged;
        let unnamed = self.how.rescue && !tagged;
        let mut lost = self.lost();
        let worthless = |lost: &Lost| match rescue {
            true => lost.why.is_some() && lost.unread == size,
            false => lost.is_damaged(),
        };
        let not_kept = |why: String| match unnamed {
            true => {
                format!("{why}; what could be read was not kept, as no NAME.incomplete can be made")
            }
            false => why,
        };
        let mut holes = false;
        let f = written(out, |out| {
            self.copy(e, rescue, &mut lost, &mut holes, out)?;
            // finish() sets the length, which can fill a disk without sparse files
            match worthless(&lost) {
                true => Err(io::ErrorKind::InvalidData.into()),
                false => Ok(()),
            }
        });
        let mut id = None;
        let done = f.and_then(|f| {
            id = id_of(&f).ok();
            self.attributes(e, &f, report);
            // a small file is not worth the wait for a disk
            self.target.close(f, size > self.img.piece())
        });
        match done {
            Ok(()) => {}
            Err(_) if worthless(&lost) => {
                return Err(bad(&lost, |why| gone(self.target, at, not_kept(why))));
            }
            Err(why) if has_no_room(&why) && self.doubted_size(e, &mut lost) => {
                let no_room = |lost: String| {
                    format!(
                        "{lost}; its size of {size} bytes may be wrong too, and has no room in \
                         the target ({why})"
                    )
                };
                return Err(bad(&lost, |why| gone(self.target, at, no_room(why))));
            }
            Err(why) => {
                let no_room = holes && is_full(&why);
                let why = removed(self.target, at, why);
                return Err(match no_room {
                    true => Failed::NoRoom(why),
                    false => Failed::Host(why),
                });
            }
        }
        if lost.is_damaged() {
            return Err(Failed::Bad(true, lost.kept(size, &place.told)));
        }
        self.name_whole(e, at, to, id)?;
        Ok(lost.evidence)
    }

    /// Whether there is anything against @e, so that its size may be wrong; what to @lost.
    fn doubted_size(&self, e: &Planned, lost: &mut Lost) -> bool {
        if lost.verdict().is_none() {
            self.suspect(e, lost);
        }
        lost.verdict().is_some()
    }

    /// @e to @out, up to the first place that cannot be read, or with @rescue
    /// all that can be; what is wrong with it to @lost. What has no data is stepped over,
    /// and @holes tells that something was.
    fn copy(
        &self,
        e: &Planned,
        rescue: bool,
        lost: &mut Lost,
        holes: &mut bool,
        out: &mut dyn Out,
    ) -> io::Result<()> {
        let (img, file, size) = (self.img, (e.inum, &e.inode), e.inode.bi_size);
        // the start of the piece that holds the byte @at
        let piece_of = |at: u64| match at < size {
            true => at - at % img.piece(),
            false => size,
        };
        let mut at = 0;
        while at < size {
            let end = size.min(at.saturating_add(img.piece()));
            let mut next = end;
            match img.read(file, at..end) {
                Ok(data) => out.write(&data)?,
                Err(why) if rescue => {
                    lost.why.get_or_insert(why);
                    match img.blind_to(file, at).map(piece_of) {
                        Some(blind) if blind > end => {
                            lost.unread += blind - at;
                            out.skip(blind - at)?;
                            *holes = true;
                            next = blind;
                        }
                        _ => lost.unread += salvage(img, file, at..end, out)?,
                    }
                }
                Err(why) => {
                    lost.why = Some(why);
                    return Ok(());
                }
            }
            at = next;
            if at < size {
                let data = piece_of(img.data_from(file, at).unwrap_or(size)).max(at);
                if data > at {
                    out.skip(data - at)?;
                    *holes = true;
                }
                at = data;
            }
        }
        self.suspect(e, lost);
        Ok(())
    }

    /// The mode and the time of @e, which @made is. Without them it is whole all the
    /// same: it is said.
    fn attributes(&self, e: &Planned, made: impl AsFd, report: &mut Report<'_>) {
        if let Err(why) = set_mode(&made, mode(&e.inode)) {
            self.no_attribute(e, "mode", &why, report);
        }
        if let Err(why) = set_time(&made, self.img.time(e.inode.bi_mtime)) {
            self.no_attribute(e, "time", &why, report);
        }
    }

    fn no_attribute(&self, e: &Planned, what: &str, why: &io::Error, report: &mut Report<'_>) {
        report.unwritten(
            &self.shown(e),
            format_args!("exported, but its {what} could not be set: {why}"),
        );
    }

    /// The names beside @to for what is saved of @e, but for those that an entry
    /// of the image has.
    fn places(&self, e: &Planned, to: &Spot) -> impl Iterator<Item = Place> {
        let name = to.name.clone();
        let names = self.names_in(e.above);
        (1..=MAX_FREE_NAMES).filter_map(move |n| {
            let this = saved_name(&name, n);
            let shown = |name: &[u8]| host_shown(Path::new(OsStr::from_bytes(name)));
            let told = match n {
                1 => shown(&this),
                _ => {
                    let (shown, first) = (shown(&this), shown(&saved_name(&name, 1)));
                    format!("{shown} ({first} is taken)")
                }
            };
            let spot = beside(&names, to, this)?;
            Some(Place { spot, told })
        })
    }

    /// The names beside @to for a part of @e where the target takes no longer ones.
    fn short_places(&self, e: &Planned, to: &Spot) -> impl Iterator<Item = Place> {
        let names = self.names_in(e.above);
        (1..=MAX_FREE_NAMES).filter_map(move |n| {
            let told = format!("bcm-{n}.tmp");
            let spot = beside(&names, to, told.clone().into_bytes())?;
            Some(Place { spot, told })
        })
    }

    /// The names that the image has in the directory with this number.
    fn names_in(&self, nth: usize) -> Rc<Names> {
        if let Some((of, names)) = &*self.names.borrow()
            && *of == nth
        {
            return names.clone();
        }
        let dir = self.plan.get(nth);
        // also of a directory that cannot be read to its end: what was found in it
        let (entries, _) = self.img.readdir(dir.inum, &dir.inode);
        let names = Rc::new(Names::of(entries.iter().map(|e| &*e.name)));
        self.names.replace(Some((nth, names.clone())));
        names
    }

    /// A new file for the parts of @e beside @to, under a name no entry of the
    /// image has. An error about the name if the target refuses its characters, and there is
    /// an @other one to try.
    fn part_file(&mut self, e: &Planned, to: &Spot, other: bool) -> io::Result<Part> {
        let before = time_of(&*to.dir).ok();
        let part = |(place, out), tagged| Part {
            place,
            out,
            tagged,
            before,
        };
        let why = match self.first_free(self.places(e, to)) {
            Ok(made) => return Ok(part(made, true)),
            Err(why) => why,
        };
        let refused = refused(&why);
        if refused.is_none() && why.kind() != io::ErrorKind::AlreadyExists
            || refused == Some(Refused::Characters) && other
        {
            return Err(why);
        }
        Ok(part(self.first_free(self.short_places(e, to))?, false))
    }

    /// A new file at the first of @places that is free.
    fn first_free(&self, places: impl Iterator<Item = Place>) -> io::Result<(Place, Box<dyn Out>)> {
        for place in places {
            let made = self.target.create(place.spot.dir.as_fd(), &place.spot.name);
            match made {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                made => return made.map(|out| (place, out)),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// @text in a new file in the target, under a name that the image does not have
    /// there, also for what is not exported; a file that is there is left alone. The
    /// name.
    fn write_list(&mut self, text: &str) -> Result<String> {
        let names = self.names_in(TOP);
        for n in 1..=MAX_FREE_NAMES {
            let name = match n {
                1 => "bcm-skipped.txt".into(),
                n => format!("bcm-skipped-{n}.txt"),
            };
            if names.may_be(name.as_bytes()) {
                continue;
            }
            let path = self.path(name.as_bytes());
            let said = |e| host(host_shown(&path), &e);
            let spot = self.spot_in(b"", name.as_bytes()).map_err(said)?;
            let out = match self.target.create(spot.dir.as_fd(), &spot.name) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                out => out.map_err(said)?,
            };
            let list = written(out, |out| out.write(text.as_bytes()));
            return match list.and_then(|f| self.target.close(f, true)) {
                Ok(()) => Ok(name),
                Err(e) => Err(said(removed(self.target, &spot, e))),
            };
        }
        Err(Error::new(
            Class::HostIo,
            format!(
                "{}: bcm-skipped.txt and {} names like it are taken",
                host_shown(self.dir),
                MAX_FREE_NAMES - 1
            ),
        ))
    }
}

/// The name @name beside @to, if it is none of @names, those that the image has there.
fn beside(names: &Names, to: &Spot, name: Vec<u8>) -> Option<Spot> {
    (!names.may_be(&name)).then(|| Spot {
        dir: to.dir.clone(),
        path: to.path.with_file_name(OsStr::from_bytes(&name)),
        name,
    })
}

/// Nothing of a file is exported; @say adds to why.
fn bad<'a>(lost: &Lost, say: impl FnOnce(String) -> String) -> Failed<'a> {
    Failed::Bad(false, say(lost.skipped()))
}

/// The rights that an export needs in a directory it fills.
const OPEN: u32 = 0o700;

/// The mode that the directory @e gets. One with something against its entry gets none, and
/// stays the user's alone: its inode may be that of another.
fn mode_of_folder(e: &Planned) -> Option<u32> {
    e.entry.verdict().is_none().then(|| mode(&e.inode))
}

/// How many names are tried for a part of a file, and for the list of what was
/// not copied.
const MAX_FREE_NAMES: u32 = 100;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ended;
    use crate::host::System;
    use crate::test_tree::{AppleLike, Making, PIECE, Picky, Scratch, TestTree, disk_with};
    use crate::trust::CUT_OFF;
    use bcm_core::names::unescape;
    use std::fs::File;
    use std::os::fd::BorrowedFd;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::time::{Duration, UNIX_EPOCH};

    const WHOLE: How = How {
        rescue: false,
        all: false,
    };
    const RESCUE: How = How {
        rescue: true,
        all: true,
    };

    /// An export of @img to @to: the exit code, and what it said.
    fn exported_by(host: &dyn Host, img: &TestTree, to: &Scratch) -> (i32, String) {
        ended(|report| export(img, host, &[], &to.0, WHOLE, report))
    }

    fn rescued(img: &TestTree, to: &Scratch) -> (i32, String) {
        ended(|report| export(img, &System, &[], &to.0, RESCUE, report))
    }

    fn exported(img: &TestTree, to: &Scratch) -> (i32, String) {
        exported_by(&System, img, to)
    }

    /// @said a line each, without the `bcm: ` that all but the last words have.
    fn lines(said: &str) -> Vec<&str> {
        said.lines()
            .map(|l| l.strip_prefix("bcm: ").unwrap_or(l))
            .collect()
    }

    const AGAIN: &str =
        "To save what can be read of the skipped files, run it again with --rescue.";

    /// The list in @to.
    fn list(to: &Scratch) -> Vec<String> {
        let text = String::from_utf8(to.read("bcm-skipped.txt")).unwrap();
        text.lines().map(str::to_owned).collect()
    }

    /// What @to holds, but for the lists.
    fn without_lists(to: &Scratch) -> Vec<String> {
        let mut held = to.holds();
        held.retain(|p| !p.starts_with("bcm-"));
        held
    }

    #[test]
    fn r2_r3_a_damaged_file_is_skipped_and_named() {
        let to = Scratch::new("unreadable");
        let img = TestTree::new()
            .dir("d")
            .file("d/a", b"one")
            .file_cut("d/b", b"two", 0)
            .file("d/c", b"three")
            .file("z", b"four");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["bcm-skipped.txt", "d/", "d/a", "d/c", "z"]);
        assert_eq!(to.read("d/c"), b"three");
        assert_eq!(
            list(&to),
            ["not read: /d/b: damaged: reading file data: EIO"]
        );
        let lines = lines(&said);
        assert_eq!(
            lines,
            [
                "not read: /d/b: damaged: reading file data: EIO",
                "Export finished with errors.",
                "  3 files copied",
                "  1 damaged file skipped",
                "  (list: bcm-skipped.txt)",
                "To save what can be read of the skipped file, run it again with --rescue.",
            ]
        );
    }

    #[test]
    fn a_directory_or_an_inode_that_cannot_be_read_does_not_end_the_export() {
        let to = Scratch::new("dir");
        let img = TestTree::new()
            .no_inode("a")
            .dir("bad")
            .file("bad/early", b"1")
            .cut_dir("bad")
            .dir("good")
            .file("good/f", b"2")
            .loop_to("good/up", "good");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(
            to.holds(),
            [
                "bad/",
                "bad/early",
                "bcm-skipped.txt",
                "good/",
                "good/f",
                "good/up/"
            ]
        );
        assert!(
            said.starts_with("bcm: not read: /a: unreadable: inode 1:"),
            "{said}"
        );
        assert!(said.contains("\nbcm: not read: /bad: unreadable: reading a directory: EIO\n"));
        assert!(said.contains(
            "\n  1 damaged file skipped\n  \
             2 folders that could not be read to their end\n  (list: bcm-skipped.txt)\n"
        ));
    }

    #[test]
    fn what_a_wrong_entry_leads_to_is_exported_only_by_the_right_one() {
        let to = Scratch::new("wrong-entry");
        let img = TestTree::new()
            .dir("z")
            .file("z/f", b"1")
            .loop_to("a", "z")
            .wrong_entry("a")
            .file("g", b"2")
            .loop_to("h", "g")
            .wrong_entry("h");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["a/", "bcm-skipped.txt", "g", "h", "z/", "z/f"]);
        let list = list(&to);
        assert_eq!(list.len(), 2, "{list:?}");
        assert!(list[0].starts_with("folder not checked: /a: its inode names another place"));
        assert!(list[1].starts_with("not checked: /h: its inode names another place"));
    }

    #[test]
    fn what_is_below_a_wrong_entry_cannot_be_checked_also_from_there() {
        let img = TestTree::new()
            .dir("d")
            .file("d/f.x", b"1")
            .wrong_entry("d");
        let to = Scratch::new("below-wrong");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["bcm-skipped.txt", "d/", "d/f.x"]);

        let to = Scratch::new("from-wrong");
        let (code, said) =
            ended(|report| export(&img, &System, &[b"d".to_vec()], &to.0, WHOLE, report));
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["bcm-skipped.txt", "f.x"]);
    }

    #[test]
    fn a_file_whose_change_was_cut_off_is_not_exported_as_good() {
        let img = TestTree::new()
            .file("f", b"1")
            .file("g", b"2")
            .cut_off_file("f");
        let to = Scratch::new("cut-off");
        assert_eq!(exported(&img, &to).0, 6);
        assert_eq!(to.holds(), ["bcm-skipped.txt", "g"]);

        let to = Scratch::new("cut-off-rescue");
        assert_eq!(rescued(&img, &to).0, 6);
        assert_eq!(to.holds(), ["bcm-skipped.txt", "f.incomplete", "g"]);
    }

    #[test]
    fn a_file_that_was_being_cut_is_exported_as_the_shorter_one() {
        let large = data(3 * PIECE);
        for size in [0, 5, PIECE, PIECE + 1] {
            let img = TestTree::new()
                .file("f", &large)
                .being_cut("f", size as u64);
            let to = Scratch::new("being-cut");
            let (code, said) = exported(&img, &to);
            assert_eq!(code, 0, "{said}");
            assert_eq!(to.holds(), ["f"]);
            assert!(to.read("f") == large[..size], "{size}");
        }
    }

    /// @len bytes, none of them zero.
    fn data(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8 + 1).collect()
    }

    #[test]
    fn r2_nothing_of_a_damaged_file_is_copied_unless_asked_for() {
        let img = TestTree::new()
            .file_cut("large", &data(3 * PIECE), 2 * PIECE)
            .file_bad("small", &data(PIECE), 512, &[7])
            .file("z", b"good");
        let to = Scratch::new("damaged");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["bcm-skipped.txt", "z"]);
        assert_eq!(
            lines(&said),
            [
                "not read: /large: damaged: reading file data: EIO",
                "not read: /small: damaged: reading file data: EIO",
                "Export finished with errors.",
                "  1 file copied",
                "  2 damaged files skipped",
                "  (list: bcm-skipped.txt)",
                AGAIN,
            ]
        );
    }

    #[test]
    fn r4_r6_a_rescued_file_has_all_that_can_be_read_at_its_place() {
        const EXTENT: usize = 512;
        for (name, len, bad) in [
            ("small-first", PIECE - 9, &[0][..]),
            ("small-middle", PIECE - 9, &[3, 4]),
            ("small-last", PIECE - 9, &[7]),
            ("large-first", 3 * PIECE + 9, &[0]),
            ("large-middle", 3 * PIECE + 9, &[8, 12]),
            ("large-last", 3 * PIECE + 9, &[24]),
            ("large-all-over", 3 * PIECE + 9, &[1, 9, 10, 23]),
        ] {
            let whole = data(len);
            let mut want = whole.clone();
            for b in bad {
                want[b * EXTENT..len.min((b + 1) * EXTENT)].fill(0);
            }
            let missing = want.iter().filter(|&&b| b == 0).count();
            let to = Scratch::new(name);
            let img = TestTree::new()
                .file_bad("f", &whole, EXTENT, bad)
                .file("g", b"good")
                .file("h", &whole);
            let (code, said) = rescued(&img, &to);
            assert_eq!(code, 6, "{said}");
            assert_eq!(to.holds(), ["bcm-skipped.txt", "f.incomplete", "g", "h"]);
            assert!(to.read("f.incomplete") == want, "{name}");
            assert!(to.read("h") == whole, "{name}");
            let part = to.0.join("f.incomplete");
            let line = format!(
                "not read: /f: damaged: reading file data: EIO; {missing} of its {len} bytes are \
                 missing, the rest is in f.incomplete, with zeroes in their place"
            );
            assert_eq!(list(&to), [&*line]);
            assert_eq!(
                lines(&said),
                [
                    &*line,
                    "Export finished with errors.",
                    "  2 files copied",
                    "  1 damaged file saved as NAME.incomplete, as far as it can be read",
                    "  (list: bcm-skipped.txt)",
                ]
            );
            let time = std::fs::metadata(part).unwrap().modified().unwrap();
            assert_eq!(time, UNIX_EPOCH + Duration::from_secs(1));
        }
    }

    #[test]
    fn r4_a_rescue_tells_the_files_of_which_nothing_is_left() {
        let to = Scratch::new("nothing");
        let img = TestTree::new()
            .file_cut("a", &data(3 * PIECE), 0)
            .file_cut("b", b"small", 0)
            .file_bad("c", &data(PIECE), 1024, &[2]);
        let (code, said) = rescued(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["bcm-skipped.txt", "c.incomplete"]);
        assert!(said.contains("/a: damaged: reading file data: EIO\n"));
        assert!(said.ends_with(
            "\n  1 damaged file saved as NAME.incomplete, as far as it can be read\n  \
             2 damaged files skipped\n  (list: bcm-skipped.txt)\n"
        ));
    }

    #[test]
    fn r2_r4_a_file_with_a_change_cut_off_is_damaged_though_all_of_it_was_read() {
        for (len, bad, up_to) in [
            (PIECE, &[][..], 0),
            (3 * PIECE, &[], 0),
            (3 * PIECE, &[2, 3], 1024),
        ] {
            let whole = data(len);
            let img = TestTree::new()
                .damaged()
                .file_bad("f", &whole, 512, bad)
                .cut_off_file("f")
                .file("g", &whole);
            let to = Scratch::new("doubt");
            let (code, said) = exported(&img, &to);
            assert_eq!(code, 6, "{said}");
            assert_eq!(to.holds(), ["bcm-skipped.txt", "g"]);
            assert!(said.contains("  1 damaged file skipped"), "{said}");

            let to = Scratch::new("doubt-rescue");
            let (code, said) = rescued(&img, &to);
            assert_eq!(code, 6, "{said}");
            assert_eq!(to.holds(), ["bcm-skipped.txt", "f.incomplete", "g"]);
            let mut want = whole.clone();
            bad.iter().for_each(|b| want[b * 512..][..512].fill(0));
            assert!(to.read("f.incomplete") == want);
            let missing =
                format!("up to {up_to} of its {len} bytes are missing, nobody can say where; ");
            let missing = if up_to == 0 { "" } else { &missing };
            let line = format!(
                "{CUT_OFF}; {missing}what was read is in f.incomplete, and some of it \
                 may be wrong or at a wrong place\n"
            );
            assert!(said.contains(&line), "{said}");
        }
    }

    #[test]
    fn a_tree_that_takes_too_much_memory_writes_nothing() {
        let tree = || {
            let mut img = TestTree::new();
            for n in 0..50 {
                img = img.file(&format!("f{n:02}"), b"1");
            }
            img
        };
        let to = Scratch::new("memory");
        let (code, said) = exported(&tree().memory(10_000), &to);
        assert_eq!(code, 8, "{said}");
        assert!(said.starts_with("bcm: /: more files and folders than bcm holds in memory"));
        assert!(
            said.contains("one at a time; nothing was written"),
            "{said}"
        );
        assert!(!to.0.exists());

        let (code, said) = exported(&tree().memory(1 << 20), &to);
        assert_eq!((code, to.holds().len()), (0, 50), "{said}");
    }

    /// A new file whose length cannot be set, if it is a part of any but `z`.
    fn no_room_at_the_end(at: BorrowedFd<'_>, name: &[u8]) -> io::Result<Box<dyn Out>> {
        struct Full(Box<dyn Out>);
        impl Out for Full {
            fn write(&mut self, data: &[u8]) -> io::Result<()> {
                self.0.write(data)
            }

            fn skip(&mut self, len: u64) -> io::Result<()> {
                self.0.skip(len)
            }

            fn finish(self: Box<Self>) -> io::Result<File> {
                Err(io::ErrorKind::StorageFull.into())
            }
        }
        let out = System.create(at, name)?;
        match name.ends_with(b".incomplete") && name != b"z.incomplete" {
            true => Ok(Box::new(Full(out))),
            false => Ok(out),
        }
    }

    #[test]
    fn a_damaged_file_with_a_size_the_disk_has_no_room_for_does_not_end_the_export() {
        let img = TestTree::new()
            .damaged()
            .file_cut("a", &data(3 * PIECE), 0)
            .file_cut("b", &data(3 * PIECE), PIECE)
            .file("c", &data(3 * PIECE))
            .cut_off_file("c")
            .file("z", b"1");
        let to = Scratch::new("no-room");
        let (code, said) = ended(|report| {
            export(
                &img,
                &Making(no_room_at_the_end),
                &[],
                &to.0,
                RESCUE,
                report,
            )
        });
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["bcm-skipped.txt", "z"]);
        let lines = lines(&said);
        assert_eq!(lines[0], "not read: /a: damaged: reading file data: EIO");
        for (line, name) in lines[1..3].iter().zip(["b", "c"]) {
            assert!(line.starts_with(&format!("not read: /{name}: damaged: ")));
            assert!(line.contains("; its size of 12288 bytes may be wrong too, and has no room"));
        }
        assert_eq!(lines[5], "  3 damaged files skipped");
    }

    #[test]
    fn a_rescue_of_an_intact_image_is_an_export() {
        let to = Scratch::new("rescue-intact");
        let img = TestTree::new()
            .file("a", &data(2 * PIECE))
            .file("b", b"small")
            .file("empty", b"");
        let (code, said) = rescued(&img, &to);
        assert_eq!(code, 0, "{said}");
        assert_eq!(to.holds(), ["a", "b", "empty"]);
        assert_eq!(said, "bcm: Export finished. 3 files copied.\n");
    }

    #[test]
    fn what_is_below_a_directory_with_doubtful_names_is_copied_and_listed() {
        let img = TestTree::new()
            .file("a", b"1")
            .dir("d")
            .doubtful_dir("d")
            .file("d/b", b"2")
            .dir("d/e")
            .file("d/e/c", &data(3 * PIECE))
            .dir("f")
            .file("f/g", b"4");
        let to = Scratch::new("names");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6);
        assert_eq!(
            to.holds(),
            [
                "a",
                "bcm-skipped.txt",
                "d/",
                "d/b",
                "d/e/",
                "d/e/c",
                "f/",
                "f/g"
            ]
        );
        for file in ["/d/b", "/d/e/c"] {
            let line =
                format!("not checked: {file}: the index that leads to it is damaged (names)");
            assert!(list(&to).contains(&line), "{file}");
        }
        assert_eq!(
            said,
            "bcm: Export finished with errors.\n  4 files copied\n  (list: bcm-skipped.txt)\n\
             Part of the disk's index is damaged. 2 files were copied that could not be checked.\n"
        );

        for (img, at) in [
            (&img, "d/e"),
            (
                &TestTree::new().dir("d").file("d/b", b"2").doubtful_dir(""),
                "d",
            ),
        ] {
            let path: Vec<_> = at.split('/').map(|c| c.as_bytes().to_vec()).collect();
            let to = Scratch::new("names-above");
            let (code, said) = ended(|report| export(img, &System, &path, &to.0, WHOLE, report));
            assert_eq!(code, 6, "{said}");
            assert_eq!(to.holds().len(), 2, "{said}");
        }
    }

    #[test]
    fn r1_a_file_that_its_damaged_inode_makes_something_else_is_named() {
        let to = Scratch::new("kind");
        let img = TestTree::new()
            .damaged()
            .bad_symlink("a")
            .cut_off_file("a")
            .listed_as("a", Kind::File)
            .bad_symlink("b")
            .dir("d")
            .cut_off_file("d")
            .dir("e")
            .cut_off_file("e")
            .file("e/f", b"1")
            .file("g", b"1");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        let lines = lines(&said);
        let start =
            format!("not read: /a: damaged: reading file data: EIO; {CUT_OFF}; its directory ");
        assert!(lines[0].starts_with(&start));
        assert_eq!(lines[1], "not read: /b: damaged: reading file data: EIO");
        assert_eq!(lines[2], "Export finished with errors.");
        assert_eq!(to.holds(), ["bcm-skipped.txt", "d/", "e/", "e/f", "g"]);
    }

    #[test]
    fn a_special_file_is_none_of_the_files_that_cannot_be_verified() {
        let img = || TestTree::new().file("a", b"1").pipe("p");
        for (img, code) in [
            (img(), 0),
            (img().unverified("p"), 0),
            (img().cut_off_file("p"), 0),
            (img().doubtful_dir(""), 6),
        ] {
            let to = Scratch::new("special");
            let (got, said) = exported(&img, &to);
            assert_eq!(got, code, "{said}");
            assert!(!said.contains("/p"), "{said}");
            let named = "not supported: /p: a special file".to_owned();
            assert!(list(&to).contains(&named), "{said}");
            assert!(
                said.contains("\n  1 special file (a pipe, socket or device) left out"),
                "{said}"
            );
            assert!(!said.contains(" /p: the index"), "{said}");
            assert!(!to.holds().contains(&"p".to_owned()));
        }
        // its directory calls it a file: that is what may be lost
        let img = img().unverified("p").listed_as("p", Kind::File);
        let (code, said) = exported(&img, &Scratch::new("no-special"));
        assert_eq!(code, 6, "{said}");
        assert!(said.contains("\n  1 damaged file skipped\n"), "{said}");
    }

    #[test]
    fn what_its_directory_calls_something_else_is_exported_and_listed() {
        let img = TestTree::new()
            .dir("d")
            .listed_as("d", Kind::File)
            .file("d/f", b"1")
            .file("f", b"to")
            .listed_as("f", Kind::Symlink)
            .file("good", b"1")
            .symlink("l", b"to")
            .listed_as("l", Kind::File);
        let to = Scratch::new("other-kind");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(
            to.holds(),
            ["bcm-skipped.txt", "d/", "d/f", "f", "good", "l -> to"]
        );
        for (what, name) in [("folder not", "d"), ("not", "f"), ("not", "l")] {
            let line = format!("{what} checked: /{name}: ");
            let named = |l: &String| l.starts_with(&line) && l.contains("disagree on what it is");
            assert!(list(&to).iter().any(named), "{said}");
        }
    }

    #[test]
    fn a_folder_whose_inode_cannot_be_checked_is_made_and_listed() {
        let to = Scratch::new("folder-inode");
        let img = TestTree::new()
            .dir("d")
            .perm("d", 0o750)
            .unverified("d")
            .file("d/f", b"1")
            .dir("e")
            .file("e/f", b"1");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["bcm-skipped.txt", "d/", "d/f", "e/", "e/f"]);
        assert_eq!(attributes(&to, "d"), (0o750, 1));
        assert_eq!(
            list(&to),
            ["folder not checked: /d: the index that leads to it is damaged (inodes)"]
        );
        assert_eq!(
            said,
            "bcm: Export finished with errors.\n  2 files copied\n  (list: bcm-skipped.txt)\n\
             Part of the disk's index is damaged.\n"
        );
    }

    #[test]
    fn with_the_whole_index_in_doubt_each_folder_is_named_too() {
        let to = Scratch::new("folder-journal");
        let img = TestTree::new()
            .damaged()
            .doubtful_dir("")
            .dir("d")
            .unverified_by("d", crate::doubt::ALL)
            // the btrees can be of different ages then, and so contradict each other
            .dir("e")
            .unverified_by("e", crate::doubt::ALL)
            .wrong_entry("e")
            .dir("e/f")
            .wrong_entry("e/f");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        for path in ["d", "e", "e/f"] {
            let start = format!("folder not checked: /{path}: ");
            let named = |l: &&String| l.starts_with(&start);
            assert_eq!(list(&to).iter().filter(named).count(), 1, "{path}: {said}");
        }
    }

    #[test]
    fn what_may_be_on_a_missing_disk_is_not_said_to_be_damaged() {
        let img = TestTree::new()
            .file_cut("a", b"one", 0)
            .file_cut("b", &data(3 * PIECE), PIECE)
            .file("c", b"3")
            .unverified("c")
            .without_a_disk();
        for how in [WHOLE, RESCUE] {
            let to = Scratch::new("no-disk");
            ended(|report| export(&img, &System, &[], &to.0, how, report));
            let list = list(&to);
            assert_eq!(list.len(), 3);
            for line in list {
                let may = line.matches("damaged, or on the missing disk").count();
                assert_eq!(may, line.matches("damaged").count(), "{line}");
                assert_eq!(may, 1, "{line}");
            }
        }
    }

    #[test]
    fn a_file_that_nobody_can_check_is_copied_and_told_from_a_damaged_one() {
        let img = TestTree::new()
            .file("a", b"1")
            .unverified("a")
            .file_cut("b", &data(3 * PIECE), PIECE)
            .unverified("b")
            .file("c", &data(3 * PIECE))
            .unverified("c");
        const INDEX: &str = "the index that leads to it is damaged (inodes)";
        const SAID: &str = "\nPart of the disk's index is damaged. 2 files were copied that could \
                            not be checked.";
        let to = Scratch::new("unchecked-index");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["a", "bcm-skipped.txt", "c"]);
        assert!(to.read("c") == data(3 * PIECE));
        assert_eq!(
            list(&to),
            [
                "not read: /b: damaged: reading file data: EIO".into(),
                format!("not checked: /a: {INDEX}"),
                format!("not checked: /c: {INDEX}"),
            ]
        );
        assert_eq!(said.matches(SAID).count(), 1, "{said}");
        assert!(!said.contains("not checked: "), "{said}");

        let to = Scratch::new("unchecked-index-rescue");
        let (code, said) = rescued(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["a", "b.incomplete", "bcm-skipped.txt", "c"]);
        assert_eq!(said.matches(SAID).count(), 1, "{said}");
        assert!(said.contains(&format!(
            "EIO; {INDEX}; up to {} of its {} bytes are missing, nobody can say where; ",
            2 * PIECE,
            3 * PIECE
        )));
    }

    #[test]
    fn a_rescue_of_damaged_files_alone_does_not_call_good_what_nobody_can_check() {
        let img = |bad: bool| {
            let img = TestTree::new()
                .file("a", b"1")
                .unverified("a")
                .symlink("l", b"a")
                .wrong_entry("l")
                .file("good", b"1");
            if bad {
                img.file_cut("z", b"two", 0)
            } else {
                img
            }
        };
        let how = How {
            all: false,
            ..RESCUE
        };
        for (img, skipped) in [(img(false), ""), (img(true), "\n  1 damaged file skipped")] {
            let to = Scratch::new("unchecked-only-rescue");
            let (code, said) = ended(|report| export(&img, &System, &[], &to.0, how, report));
            assert_eq!(code, 6, "{said}");
            let end = format!(
                "bcm: Export finished with errors.{skipped}\n  \
                 1 good file left out: --rescue --all copies it too\n  \
                 1 of these is not in this folder from an export before\n  \
                 (list: bcm-skipped.txt)\n\
                 Part of the disk's index is damaged. 2 files could not be checked.\n"
            );
            assert!(said.ends_with(&end), "{said}");
            assert_eq!(to.holds(), ["bcm-skipped.txt"]);
            let named = list(&to);
            for path in ["/a", "/l"] {
                let line = format!("not checked: {path}: ");
                assert!(named.iter().any(|l| l.starts_with(&line)), "{named:?}");
            }
        }
    }

    #[test]
    fn r7_a_rescue_leaves_the_file_there_that_has_the_name_of_a_bad_one() {
        let to = Scratch::new("only-there");
        std::fs::create_dir(&to.0).unwrap();
        std::fs::write(to.0.join("f"), b"mine").unwrap();
        let img = TestTree::new().file_bad("f", &data(3 * PIECE), 512, &[3]);
        let how = How {
            all: false,
            ..RESCUE
        };
        let (code, said) = ended(|report| export(&img, &System, &[], &to.0, how, report));
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["bcm-skipped.txt", "f", "f.incomplete"]);
        assert_eq!(to.read("f"), b"mine");
    }

    #[test]
    fn r4_r7_a_rescue_goes_into_the_folder_of_the_export_before() {
        const ONLY: How = How {
            all: false,
            ..RESCUE
        };
        let large = data(3 * PIECE);
        let img = TestTree::new()
            .file("a", b"1")
            .file_cut("b", b"two", 0)
            .symlink("l", b"a")
            .dir("d")
            .file("d/good", &large)
            .file_bad("d/bad", &large, 512, &[3])
            .file_cut("d/none", &large, 0)
            .file("d/maybe.x", b"2")
            .unverified("d/maybe.x")
            .dir("e")
            .file("e/good", b"1");
        for before in [0, 1, 2] {
            let to = Scratch::new("only");
            if before > 0 {
                exported(&img, &to);
            }
            let rescue = || ended(|report| export(&img, &System, &[], &to.0, ONLY, report));
            if before == 2 {
                rescue();
            }
            let held = to.holds();
            let (code, said) = rescue();
            assert_eq!(code, 6, "{said}");
            let mut new = to.holds();
            new.retain(|p| !held.contains(p));
            let want: &[&str] = match before {
                0 => &["bcm-skipped.txt", "d/", "d/bad.incomplete"],
                1 => &["bcm-skipped-2.txt", "d/bad.incomplete"],
                _ => &["bcm-skipped-3.txt", "d/bad.incomplete-2"],
            };
            assert_eq!(new, want);
            assert_eq!(
                said.contains("is in d/bad.incomplete-2 (")
                    || said.contains("bad.incomplete is taken)"),
                before == 2,
                "{said}"
            );
            let mut want = large.clone();
            want[3 * 512..4 * 512].fill(0);
            assert!(to.read("d/bad.incomplete") == want);
            assert!(said.contains(
                "\n  1 damaged file saved as NAME.incomplete, as far as it can be read\n  \
                 2 damaged files skipped\n"
            ));
            assert!(
                said.contains("\n  4 good files left out: --rescue --all copies them too\n")
                    && said.contains(" 1 file could not be checked."),
                "{said}"
            );
            assert_eq!(to.holds().contains(&"l -> a".to_owned()), before > 0);
        }
    }

    #[test]
    fn r7_a_rescued_part_takes_no_name_of_the_image_s_or_of_a_file_that_is_there() {
        let to = Scratch::new("part-names");
        std::fs::create_dir(&to.0).unwrap();
        std::fs::write(to.0.join("a.incomplete"), b"mine").unwrap();
        let bad = data(PIECE);
        let img = TestTree::new()
            .file_bad("a", &bad, 512, &[1])
            .file_bad("b", &bad, 512, &[1])
            .file("B.incomplete", b"the image's own")
            .file_bad("c", &bad, 512, &[1])
            .no_inode("C.incomplete")
            .file_bad("d", &bad, 512, &[1])
            .file_of("d.incomplete", 1 << 60);
        let (code, said) = ended(|report| {
            let host = Making(no_absurd_size);
            export(&img, &host, &[], &to.0, RESCUE, report)
        });
        assert_eq!(code, 3, "{said}");
        assert_eq!(
            to.holds(),
            [
                "B.incomplete",
                "a.incomplete",
                "a.incomplete-2",
                "b.incomplete-2",
                "bcm-skipped.txt",
                "c.incomplete-2",
                "d.incomplete-2"
            ]
        );
        assert_eq!(to.read("a.incomplete"), b"mine");
        assert_eq!(to.read("B.incomplete"), b"the image's own");
    }

    #[test]
    fn a_part_s_name_is_compared_folded_whole() {
        // a sigma ends the name as `\u{3c2}`, and is `\u{3c3}` before `.incomplete`
        let to = Scratch::new("sigma");
        let img = TestTree::new()
            .file_cut("\u{391}\u{3a3}", &[7; 3 * PIECE], PIECE)
            .file("\u{391}\u{3a3}.incomplete", b"the image's own")
            .file("z", b"1");
        let (code, said) = rescued(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.read("\u{391}\u{3a3}.incomplete"), b"the image's own");
        let part = to.read("\u{391}\u{3a3}.incomplete-2");
        assert_eq!(part[..PIECE], [7; PIECE]);
        assert_eq!(part[PIECE..], [0; 2 * PIECE]);
        assert_eq!(to.holds().len(), 4);
    }

    /// The system, which tells every name, and makes a file at @taken with it.
    fn while_somebody_makes(made: &RefCell<Vec<String>>, taken: Option<PathBuf>) -> impl Host {
        Making(
            move |at: BorrowedFd<'_>, name: &[u8]| -> io::Result<Box<dyn Out>> {
                let out = System.create(at, name)?;
                if let Some(taken) = &taken {
                    std::fs::write(taken, b"somebody's")?;
                }
                made.borrow_mut().push(escape(name));
                Ok(out)
            },
        )
    }

    #[test]
    fn every_file_gets_its_name_only_when_it_is_whole() {
        let to = Scratch::new("pieces");
        let made = RefCell::default();
        let large = [7; PIECE + 1];
        let img = TestTree::new()
            .file("empty", b"")
            .file("large", &large)
            .file("small", &[7; PIECE]);
        let (code, said) = exported_by(&while_somebody_makes(&made, None), &img, &to);
        assert_eq!(code, 0, "{said}");
        assert_eq!(
            made.into_inner(),
            ["empty.incomplete", "large.incomplete", "small.incomplete"]
        );
        assert_eq!(to.holds(), ["empty", "large", "small"]);
        assert_eq!(to.read("large"), large);
        let time = std::fs::metadata(to.0.join("large")).unwrap().modified();
        assert_eq!(time.unwrap(), UNIX_EPOCH + Duration::from_secs(1));
    }

    #[test]
    fn a_whole_file_whose_name_was_taken_meanwhile_keeps_the_part_s() {
        let to = Scratch::new("taken");
        let made = RefCell::default();
        let img = TestTree::new().file("f", &[7; 2 * PIECE]);
        let taken = while_somebody_makes(&made, Some(to.0.join("f")));
        let (code, said) = exported_by(&taken, &img, &to);
        assert_eq!(code, 3, "{said}");
        assert_eq!(to.read("f"), b"somebody's");
        assert_eq!(to.read("f.incomplete"), [7; 2 * PIECE]);
        let part = to.0.join("f.incomplete").display().to_string();
        let lines = lines(&said);
        assert!(
            lines[0].starts_with(&format!(
                "not written: /f: all of it is in {part}, which could not be renamed: "
            )),
            "{said}"
        );
        assert_eq!(
            lines[1..],
            [
                "Export finished with errors.",
                "  1 problem with writing to the target",
                "  (list: bcm-skipped.txt)"
            ]
        );
    }

    #[test]
    fn a_large_file_that_is_there_already_is_not_read() {
        let to = Scratch::new("there");
        let made = RefCell::default();
        std::fs::create_dir(&to.0).unwrap();
        std::fs::write(to.0.join("f"), b"mine").unwrap();
        let img = TestTree::new().file("f", &[7; 2 * PIECE]).file("g", b"1");
        let (code, said) = exported_by(&while_somebody_makes(&made, None), &img, &to);
        assert_eq!(code, 0, "{said}");
        assert_eq!(made.into_inner(), ["g.incomplete", "bcm-skipped.txt"]);
        assert_eq!(img.reads(), 1);
        assert_eq!(to.read("f"), b"mine");
        assert_eq!(to.read("g"), b"1");
    }

    const KILLED: &str = "BCM_TEST_EXPORT_KILLED";

    /// The other process of the next test: it writes the first piece of `f`, then
    /// waits to be killed. Without its variable it is no test.
    #[test]
    fn killed_half_way() {
        let Some(dir) = std::env::var_os(KILLED) else {
            return;
        };
        struct Stuck(Box<dyn Out>, u32);
        impl Out for Stuck {
            fn write(&mut self, data: &[u8]) -> io::Result<()> {
                self.1 += 1;
                if self.1 == 2 {
                    std::thread::sleep(Duration::from_secs(60));
                }
                self.0.write(data)
            }

            fn skip(&mut self, len: u64) -> io::Result<()> {
                self.0.skip(len)
            }

            fn finish(self: Box<Self>) -> io::Result<File> {
                self.0.finish()
            }
        }
        let img = TestTree::new()
            .file("a", b"1")
            .file("f", &[7; 3 * PIECE])
            .file("z", b"1");
        let stuck = Making(
            |at: BorrowedFd<'_>, name: &[u8]| -> io::Result<Box<dyn Out>> {
                Ok(Box::new(Stuck(System.create(at, name)?, 0)))
            },
        );
        let _ = ended(|report| export(&img, &stuck, &[], dir.as_ref(), WHOLE, report));
    }

    #[test]
    fn a_killed_export_leaves_no_part_under_the_file_s_name() {
        let to = Scratch::new("killed");
        let mut other = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "export::tests::killed_half_way"])
            .env(KILLED, &to.0)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let has_part =
            |name: &str| std::fs::metadata(to.0.join(name)).is_ok_and(|m| m.len() == PIECE as u64);
        for _ in 0..3000 {
            if has_part("f") || has_part("f.incomplete") {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        other.kill().unwrap();
        other.wait().unwrap();
        assert_eq!(to.holds(), ["a", "f.incomplete"]);
        assert_eq!(to.read("f.incomplete"), [7; PIECE]);
    }

    /// A new file on a disk that takes none of more than 16 TiB, as ext4, whatever this
    /// system has.
    fn no_absurd_size(at: BorrowedFd<'_>, name: &[u8]) -> io::Result<Box<dyn Out>> {
        struct Small(Box<dyn Out>);
        impl Out for Small {
            fn write(&mut self, data: &[u8]) -> io::Result<()> {
                self.0.write(data)
            }

            fn skip(&mut self, len: u64) -> io::Result<()> {
                match len > 16 << 40 {
                    true => Err(io::ErrorKind::FileTooLarge.into()),
                    false => self.0.skip(len),
                }
            }

            fn finish(self: Box<Self>) -> io::Result<File> {
                self.0.finish()
            }
        }
        Ok(Box::new(Small(System.create(at, name)?)))
    }

    #[test]
    fn a_huge_size_takes_neither_time_nor_room() {
        const HUGE: u64 = 1 << 42;
        let sound = TestTree::new()
            .file("a", b"one")
            .file("b", &data(3 * PIECE))
            .size_is("b", HUGE)
            .file("c", b"three");
        let bad = TestTree::new()
            .file_bad("b", &data(3 * PIECE), 512, &[0])
            .size_is("b", HUGE);
        for (img, code, held) in [(sound, 0, "b"), (bad, 6, "b.incomplete")] {
            let to = Scratch::new("huge");
            let (got, said) = rescued(&img, &to);
            assert_eq!(got, code, "{said}");
            let huge = std::fs::metadata(to.0.join(held)).unwrap();
            assert_eq!(huge.len(), HUGE);
            assert!(huge.blocks() < 1000, "{}", huge.blocks());
            assert!(img.reads() < 50, "{}", img.reads());
        }
    }

    #[test]
    fn a_hole_stays_as_long_as_it_is() {
        let mut data = data(9 * PIECE + 100);
        data[2 * PIECE + 7..6 * PIECE + 9].fill(0);
        let img = TestTree::new()
            .file("f", &data)
            .hole("f", 2 * PIECE + 7..6 * PIECE + 9);
        let to = Scratch::new("hole");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 0, "{said}");
        assert!(to.read("f") == data);
        assert_eq!(img.reads(), 7);
    }

    #[test]
    fn an_absurd_size_that_the_target_does_not_take_ends_nothing() {
        for size in [1 << 60, u64::MAX] {
            let img = || {
                TestTree::new()
                    .file("a", b"one")
                    .file("b", &data(3 * PIECE))
                    .size_is("b", size)
                    .file("c", b"three")
            };
            let host = Making(no_absurd_size);
            // nothing is against its size: it is the target that does not take it
            let to = Scratch::new("absurd");
            let (code, said) = exported_by(&host, &img(), &to);
            assert_eq!(code, 3, "{said}");
            assert_eq!(to.holds(), ["a", "bcm-skipped.txt", "c"]);
            assert!(list(&to)[0].starts_with("not written: /b: "), "{said}");

            let to = Scratch::new("absurd-doubt");
            let (code, said) = exported_by(&host, &img().unverified("b"), &to);
            assert_eq!(code, 6, "{said}");
            assert_eq!(to.holds(), ["a", "bcm-skipped.txt", "c"]);
            let why = format!("; its size of {size} bytes may be wrong too, and has no room in");
            assert!(list(&to)[0].contains(&why), "{said}");
        }
    }

    #[test]
    fn a_file_whose_holes_have_no_room_ends_nothing_and_a_full_disk_does() {
        let img = TestTree::new()
            .file("a", b"one")
            .file("b", &data(PIECE))
            .size_is("b", 1 << 42)
            .file("c", &data(PIECE))
            .file("d", b"four");
        let to = Scratch::new("no-holes");
        let full_at = |name: &'static [u8]| {
            Making(move |at: BorrowedFd<'_>, of: &[u8]| match of == name {
                true => no_room_at_the_end(at, of),
                false => System.create(at, of),
            })
        };
        let (code, said) = exported_by(&full_at(b"b.incomplete"), &img, &to);
        assert_eq!(code, 3, "{said}");
        assert_eq!(to.holds(), ["a", "bcm-skipped.txt", "c", "d"]);
        let line = "not written: /b: its size of 4398046511104 bytes has no room in the target: ";
        assert!(list(&to)[0].starts_with(line), "{said}");

        let to = Scratch::new("no-room-dense");
        let (code, said) = exported_by(&full_at(b"c.incomplete"), &img, &to);
        assert_eq!(code, 3, "{said}");
        assert!(said.contains("Export stopped at /c: "), "{said}");
    }

    #[test]
    fn a_rescue_steps_over_what_cannot_be_read_of_a_huge_file() {
        const HUGE: u64 = 1 << 42;
        let good = 100 * PIECE + PIECE / 2;
        for (blind, missing) in [
            (PIECE..good, (good - PIECE) as u64),
            // to its end and past it
            (PIECE..usize::MAX, HUGE - PIECE as u64),
        ] {
            let img = TestTree::new()
                .file_blind("f", &data(110 * PIECE), blind)
                .size_is("f", HUGE);
            let to = Scratch::new("blind");
            let (code, said) = rescued(&img, &to);
            assert_eq!(code, 6, "{said}");
            let line = format!("; {missing} of its {HUGE} bytes are missing, ");
            assert!(said.contains(&line), "{said}");
            let len = std::fs::metadata(to.0.join("f.incomplete")).unwrap().len();
            assert_eq!(len, HUGE);
            assert!(img.reads() < 100, "{}", img.reads());
        }
    }

    #[test]
    fn what_a_terminal_takes_as_a_command_is_escaped_in_host_paths() {
        let name = "\u{9b}31m\u{7f}";
        let shown = "\\xc2\\x9b31m\\x7f";
        let img = TestTree::new()
            .dir(name)
            .file_cut(&format!("{name}/part"), &[7; 2 * PIECE], PIECE)
            .file(&format!("{name}/there"), b"1");
        for (host, how, line) in [
            (&System as &dyn Host, RESCUE, "part.incomplete, "),
            (
                &disk_with(PIECE, io::ErrorKind::StorageFull),
                WHOLE,
                "there: ",
            ),
        ] {
            let to = Scratch::new("control");
            let (_, said) = ended(|report| export(&img, host, &[], &to.0, how, report));
            assert!(said.contains(shown) && said.contains(line), "{said}");
            assert!(!said.contains(['\u{9b}', '\u{7f}']), "{said}");
        }
        let to = Scratch::new("control-there");
        std::fs::create_dir_all(to.0.join(name)).unwrap();
        let (_, said) = exported(&img, &to);
        assert!(said.contains(shown), "{said}");
        assert!(!said.contains(['\u{9b}', '\u{7f}']), "{said}");
    }

    /// A new file on a disk that takes no name of a part, as one of short names.
    fn no_part(at: BorrowedFd<'_>, name: &[u8]) -> io::Result<Box<dyn Out>> {
        match name.ends_with(b".incomplete") {
            true => Err(Errno::NAMETOOLONG.into()),
            false => System.create(at, name),
        }
    }

    #[test]
    fn r6_a_part_that_cannot_have_a_name_is_not_kept() {
        let img = TestTree::new()
            .file_cut("x", &[7; 2 * PIECE], PIECE)
            .file("y", &[7; 2 * PIECE])
            .file_bad("z", &[7; PIECE], 512, &[1]);
        for (how, end) in [
            (WHOLE, ": damaged: reading file data: EIO\n"),
            (
                RESCUE,
                "EIO; what could be read was not kept, as no NAME.incomplete can be made\n",
            ),
        ] {
            let to = Scratch::new("no-part");
            let made = RefCell::new(Vec::<String>::new());
            let make = Making(
                |at: BorrowedFd<'_>, name: &[u8]| -> io::Result<Box<dyn Out>> {
                    let out = no_part(at, name)?;
                    made.borrow_mut().push(escape(name));
                    Ok(out)
                },
            );
            let (code, said) = ended(|report| export(&img, &make, &[], &to.0, how, report));
            assert_eq!(code, 6, "{said}");
            assert_eq!(to.holds(), ["bcm-skipped.txt", "y"]);
            assert_eq!(said.matches(end).count(), 2, "{said}");
            // R6: not even for a moment
            let short = "bcm-1.tmp";
            assert_eq!(*made.borrow(), [short, short, short, "bcm-skipped.txt"]);
        }
    }

    #[test]
    fn r4_r6_r7_a_file_whose_name_is_too_long_for_a_tag_is_saved_under_a_shorter_one() {
        let (x, large) = ("x".repeat(250), data(3 * PIECE));
        let name = |last: &str| format!("{x}{last}");
        let short = |tag: &str, n: usize| format!("{}{tag}", "x".repeat(n));
        let mut part = large.clone();
        part[512..1024].fill(0);
        let img = TestTree::new()
            .file_bad(&name("1.jpg")[1..], &large, 512, &[1])
            .file_bad(&name("2.jpg")[1..], &large, 512, &[1])
            .file(&name("3.jpg")[1..], &large)
            .unverified(&name("3.jpg")[1..])
            .file(&name("4.jpg")[1..], b"small")
            .unverified(&name("4.jpg")[1..])
            .file(&name("5.jpg")[1..], &large);
        let to = Scratch::new("long");
        let (code, said) = rescued(&img, &to);
        assert_eq!(code, 6, "{said}");
        let saved = [
            (short(".jpg.incomplete", 240), &part[..]),
            (short(".jpg.incomplete-2", 238), &part[..]),
            (name("3.jpg")[1..].to_owned(), &large[..]),
            (name("4.jpg")[1..].to_owned(), b"small"),
            (name("5.jpg")[1..].to_owned(), &large[..]),
        ];
        assert_eq!(to.holds().len(), saved.len() + 1, "{said}");
        for (name, data) in &saved {
            assert!(to.read(name) == *data, "{name}");
        }
        // the list has the name it had, and the one it has now
        let list = list(&to);
        for (line, (n, (now, _))) in list.iter().zip([1, 2].iter().zip(&saved)) {
            assert!(line.contains(&format!(": /{}{n}.jpg: ", &x[1..])), "{line}");
            assert!(line.contains(&format!(" is in {now}")), "{line}");
        }
    }

    #[test]
    fn a_full_disk_ends_the_export_at_once() {
        let img = TestTree::new()
            .file("a", &[1; PIECE])
            .file_cut("b", b"unreadable", 0)
            .file("c", &[2; 3 * PIECE])
            .file("d", b"small");
        for full in [io::ErrorKind::StorageFull, io::ErrorKind::QuotaExceeded] {
            let to = Scratch::new("full");
            let (code, said) = exported_by(&disk_with(2 * PIECE, full), &img, &to);
            assert_eq!(code, 3, "{said}");
            assert_eq!(to.holds(), ["a"]);
            let c = to.0.join("c").display().to_string();
            let lines = lines(&said);
            assert!(lines[0].starts_with("not read: /b: "), "{said}");
            assert!(lines[1].starts_with(&format!("Export stopped at /c: {c}: ")));
            assert!(lines[1].ends_with(". What comes after it was not copied; links come last."));
            assert_eq!(lines[2], "  1 file copied");
            assert!(
                lines[4].starts_with("  (the list of them could not be written: "),
                "{said}"
            );
            assert_eq!(lines[3], "  1 damaged file skipped");
            assert_eq!(lines.len(), 6);
        }
    }

    /// The system, but that a file of these many bytes shows only when it is closed
    /// that it was not stored; and whether that of each file was waited for.
    struct TellsLate(u64, io::ErrorKind, RefCell<Vec<bool>>);

    impl Host for TellsLate {
        fn close(&self, file: File, wait: bool) -> io::Result<()> {
            self.2.borrow_mut().push(wait);
            match file.metadata()?.len() == self.0 {
                true => Err(self.1.into()),
                false => System.close(file, wait),
            }
        }
    }

    #[test]
    fn an_error_that_comes_only_with_the_close_is_not_lost() {
        let large = data(2 * PIECE);
        let img = TestTree::new()
            .file("a", b"1")
            .file("b", &large)
            .file("z", b"four");
        for (size, name) in [(4, "z"), (large.len() as u64, "b")] {
            let to = Scratch::new("late");
            let late = TellsLate(size, io::ErrorKind::Other, RefCell::default());
            let (code, said) = exported_by(&late, &img, &to);
            assert_eq!(code, 3, "{said}");
            assert!(said.contains(&format!("bcm: not written: /{name}: ")));
            let mut want = vec!["a", "b", "bcm-skipped.txt", "z"];
            want.retain(|n| *n != name);
            assert_eq!(to.holds(), want);
            assert_eq!(*late.2.borrow(), [false, true, false, true]);
        }

        // a full one ends the export, as when a write says so
        let to = Scratch::new("late-full");
        let late = TellsLate(1, io::ErrorKind::StorageFull, RefCell::default());
        let (code, said) = exported_by(&late, &img, &to);
        assert_eq!(code, 3, "{said}");
        assert!(said.contains("Export stopped at /a: "), "{said}");
        assert_eq!(to.holds(), [""; 0]);
    }

    #[test]
    fn an_export_that_stopped_says_so_with_nothing_else_to_name() {
        let to = Scratch::new("stopped");
        let img = TestTree::new().dir("d").file("d/a", &[1; PIECE]);
        let full = disk_with(0, io::ErrorKind::StorageFull);
        let (code, said) = exported_by(&full, &img, &to);
        assert_eq!(code, 3, "{said}");
        assert!(said.starts_with("bcm: Export stopped at /d/a: "), "{said}");
        assert_eq!(said.lines().count(), 1);
        assert_eq!(to.holds(), ["d/"]);
    }

    #[test]
    fn the_list_of_an_export_that_stopped_says_that_it_ends_there() {
        let to = Scratch::new("stopped-list");
        let img = unreadable(101).file("y", b"1").file_cut("yy", b"2", 0);
        let full = Making(
            |at: BorrowedFd<'_>, name: &[u8]| -> io::Result<Box<dyn Out>> {
                match name {
                    b"y.incomplete" => Err(io::ErrorKind::StorageFull.into()),
                    name => System.create(at, name),
                }
            },
        );
        let (code, said) = exported_by(&full, &img, &to);
        assert_eq!(code, 3, "{said}");
        let text = list(&to);
        assert_eq!(
            text[0],
            "The export stopped at /y: what comes after it is not listed; links come last."
        );
        assert_eq!(text.len(), 102);
        assert!(text[101].starts_with("not read: /f100: "));
        assert!(said.contains("\nbcm: Export stopped at /y: "));
        assert!(!said.contains("yy"));
    }

    /// @to, with what is there before the export.
    fn holding(name: &str, files: &[(&str, &[u8])]) -> Scratch {
        let to = Scratch::new(name);
        std::fs::create_dir(&to.0).unwrap();
        for (path, data) in files {
            let path = to.0.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, data).unwrap();
        }
        to
    }

    #[test]
    fn an_existing_file_or_link_is_left_alone_and_the_rest_is_copied() {
        let to = holding("exists", &[("b", b"mine")]);
        symlink("nowhere", to.0.join("l")).unwrap();
        let img = TestTree::new()
            .file("a", b"1")
            .file("b", b"2")
            .file_cut("c", b"3", 0)
            .symlink("l", b"a")
            .symlink("m", b"a")
            .file("z", b"4");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(
            to.holds(),
            ["a", "b", "bcm-skipped.txt", "l -> nowhere", "m -> a", "z"]
        );
        assert_eq!(to.read("b"), b"mine");
        assert_eq!(
            list(&to),
            [
                "not read: /c: damaged: reading file data: EIO",
                "there already: /b: left as it is; it has a different size",
                "there already: /l: left as it is",
            ]
        );
        assert_eq!(
            lines(&said),
            [
                "not read: /c: damaged: reading file data: EIO",
                "Export finished with errors.",
                "  2 files copied",
                "  1 link copied",
                "  1 damaged file skipped",
                "  2 files were there already and were left as they are. 1 of them has a \
                 different size or date.",
                "  (list: bcm-skipped.txt)",
                "To save what can be read of the skipped file, run it again with --rescue.",
            ]
        );
    }

    /// In seconds: a date that every target can hold.
    const DATE: u64 = 1_700_000_000;

    #[test]
    fn a_second_export_gives_the_rest_and_calls_nothing_different() {
        let to = Scratch::new("second");
        let large = data(2 * PIECE);
        let whole = || {
            TestTree::new()
                .dir("d")
                .perm("d", 0o750)
                .file("d/a", b"1")
                .changed_at("d/a", DATE)
                .file("d/large", &large)
                .file("e", b"")
                .symlink("l", b"d")
        };
        assert_eq!(exported(&whole(), &to).0, 0);
        std::fs::remove_file(to.0.join("d/large")).unwrap();
        std::fs::write(to.0.join("d/large.incomplete"), b"of a killed one").unwrap();
        let (code, said) = exported(&whole(), &to);
        assert_eq!(code, 0, "{said}");
        assert_eq!(
            lines(&said),
            [
                "Export finished. 1 file copied.",
                "  3 files were there already and were left as they are",
                "  (list: bcm-skipped.txt)",
            ]
        );
        assert_eq!(
            to.holds(),
            [
                "bcm-skipped.txt",
                "d/",
                "d/a",
                "d/large",
                "d/large.incomplete",
                "e",
                "l -> d"
            ]
        );
        assert!(to.read("d/large") == large);
        assert_eq!(to.read("d/large.incomplete"), b"of a killed one");

        // and once more, beside the list of the last one
        let img = whole();
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 0, "{said}");
        assert_eq!(
            lines(&said),
            [
                "Export finished. 0 files copied.",
                "  4 files were there already and were left as they are",
                "  (list: bcm-skipped-2.txt)",
            ]
        );
        assert_eq!(img.reads(), 1, "only where the link leads");
    }

    #[test]
    fn a_file_that_is_there_is_compared_by_size_and_date() {
        const HOUR: i64 = 3600;
        let now = DATE as i64;
        let compared = |size: &[u8], there: i64, date: u64, doubt: bool| {
            let to = holding("compared", &[("f", size)]);
            let file = File::options().write(true).open(to.0.join("f")).unwrap();
            set_time(&file, (there, 999_999_999)).unwrap();
            let mut img = TestTree::new().file("f", b"1").changed_at("f", date);
            if doubt {
                img = img.unverified("f");
            }
            let (code, said) = exported(&img, &to);
            assert_eq!(code, if doubt { 6 } else { 0 }, "{said}");
            assert_eq!(img.reads(), 0);
            assert_eq!(to.read("f"), size);
            let list = list(&to);
            assert_eq!(list.len(), 1 + usize::from(doubt), "{list:?}");
            let line = list.last().unwrap();
            let why = line.strip_prefix("there already: /f: left as it is");
            let differs = said.contains(". It has a different size or date.\n");
            assert_eq!(differs, why != Some(""), "{said}");
            why.unwrap().to_owned()
        };
        let differs = |what: &str| format!("; it has a different {what}");
        for apart in [0, 2, -2, HOUR, -HOUR, HOUR + 2, 2 - HOUR] {
            assert_eq!(compared(b"1", now + apart, DATE, false), "", "{apart}");
        }
        for apart in [3, -3, HOUR - 3, HOUR + 3, 2 * HOUR] {
            let is = compared(b"1", now + apart, DATE, false);
            assert_eq!(is, differs("date"), "{apart}");
        }
        assert_eq!(compared(b"22", now, DATE, false), differs("size"));
        assert_eq!(
            compared(b"22", now + 9, DATE, false),
            differs("size and date")
        );
        // dates that some targets cannot hold
        for date in [1, 1 << 31, 1 << 40] {
            assert_eq!(compared(b"1", now, date, false), "", "{date}");
            assert_eq!(compared(b"22", now, date, false), differs("size"));
        }
        // the image's own size and date may be wrong
        assert_eq!(compared(b"22", now + 9, DATE, true), "");
    }

    #[test]
    fn a_later_export_says_again_what_nobody_can_check() {
        let img = || {
            TestTree::new()
                .file("a", b"1")
                .unverified("a")
                .file("b", b"2")
                .dir("d")
                .wrong_entry("d")
                .file("d/f", b"3")
                .symlink("l", b"a")
                .unverified("l")
        };
        let not_checked = |list: Vec<String>| -> Vec<String> {
            let lines = list.into_iter();
            lines.filter(|l| l.contains("not checked: ")).collect()
        };
        let to = Scratch::new("doubt-again");
        let (code, said) = exported(&img(), &to);
        assert_eq!(code, 6, "{said}");
        let first = not_checked(list(&to));
        assert_eq!(first.len(), 4, "{first:?}");
        std::fs::remove_file(to.0.join("bcm-skipped.txt")).unwrap();

        let again = img();
        let (code, said) = exported(&again, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(again.reads(), 1, "only where the link leads");
        assert_eq!(
            lines(&said),
            [
                "Export finished with errors.",
                "  4 files were there already and were left as they are",
                "  (list: bcm-skipped.txt)",
                "Part of the disk's index is damaged. 3 files that were there already could not \
                 be checked.",
            ]
        );
        assert_eq!(not_checked(list(&to)), first);

        // one that goes on after an interrupted one
        std::fs::remove_file(to.0.join("a")).unwrap();
        std::fs::remove_file(to.0.join("d/f")).unwrap();
        let (code, said) = exported(&img(), &to);
        assert_eq!(code, 6, "{said}");
        assert!(
            said.ends_with(
                " 2 files were copied that could not be checked. 1 file that was there already \
                 could not be checked.\n"
            ),
            "{said}"
        );
    }

    #[test]
    fn a_damaged_file_is_named_also_if_its_name_is_there() {
        let to = holding("damaged-there", &[("f", b"mine"), ("g/x", b"mine")]);
        let img = TestTree::new()
            .file("f", b"1")
            .cut_off_file("f")
            .file("g", b"1")
            .cut_off_file("g");
        for how in [WHOLE, RESCUE] {
            let (code, said) = ended(|report| export(&img, &System, &[], &to.0, how, report));
            assert_eq!(code, 6, "{said}");
            let line = |path| {
                format!(
                    "not read: /{path}: damaged: {CUT_OFF}; what has its name in the target is \
                     left as it is"
                )
            };
            assert_eq!(list(&to), [line("f"), line("g")]);
            assert!(said.contains("\n  2 damaged files skipped\n"), "{said}");
            assert!(!said.contains("there already"), "{said}");
            assert_eq!(without_lists(&to), ["f", "g/", "g/x"]);
            assert_eq!(to.read("f"), b"mine");
        }
    }

    #[test]
    fn files_that_are_one_file_in_the_target_are_not_one_name() {
        let to = holding("linked", &[("a", b"1")]);
        let mut img = TestTree::new().file("a", b"1");
        // a disk that finds a under A too has no A of its own
        let names = ["b", "A"].into_iter();
        for name in names.filter(|n| !to.0.join(n).exists()).collect::<Vec<_>>() {
            std::fs::hard_link(to.0.join("a"), to.0.join(name)).unwrap();
            img = img.file(name, b"1");
        }
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 0, "{said}");
        let there = format!("\n  {} files were there already ", to.holds().len() - 1);
        assert!(said.contains(&there), "{said}");
    }

    #[test]
    fn an_accent_written_in_two_ways_is_one_name_also_of_a_file_with_several() {
        let to = holding("linked-accent", &[("e\u{301}", b"1")]);
        std::fs::hard_link(to.0.join("e\u{301}"), to.0.join("other")).unwrap();
        for name in ["e\u{301}", "other"] {
            let file = File::options().write(true).open(to.0.join(name)).unwrap();
            set_time(&file, (DATE as i64, 0)).unwrap();
        }
        let img = TestTree::new()
            .file("e\u{301}", b"1")
            .changed_at("e\u{301}", DATE)
            .file("\u{e9}", b"2")
            .changed_at("\u{e9}", DATE);
        for there in ["1 file was", "2 files were"] {
            let (code, said) = exported_by(&AppleLike, &img, &to);
            assert_eq!(code, 0, "{said}");
            assert!(
                said.contains(&format!("\n  {there} there already")),
                "{said}"
            );
            assert_eq!(without_lists(&to), ["e\u{301}", "other", "\u{e9} 2"]);
        }
        assert_eq!(to.read("\u{e9} 2"), b"2");
    }

    #[test]
    fn a_name_that_is_taken_by_an_entry_of_the_export_is_not_there_already() {
        let img = TestTree::new()
            .file("README", b"first")
            .file("Readme", b"secon")
            .symlink("L", b"1")
            .symlink("l", b"2")
            .dir("D")
            .file("D/x", b"1")
            .dir("d")
            .file("d/x", b"2");
        let to = Scratch::new("one-name");
        for before in [false, true] {
            let (code, said) = exported_by(&AppleLike, &img, &to);
            assert_eq!(code, 0, "{said}");
            let there = "\n  6 files were there already and were left as they are\n";
            assert_eq!(said.contains(there), before, "{said}");
            let new = "\n  2 files have another name here than on the disk\n  \
                       1 folder has another name here than on the disk\n";
            assert!(said.contains(new), "{said}");
        }
        assert_eq!(
            without_lists(&to),
            [
                "D/", "D/x", "L -> 1", "README", "Readme 2", "d 2/", "d 2/x", "l 2 -> 2"
            ]
        );
    }

    #[test]
    fn a_folder_that_is_there_is_filled_and_keeps_its_mode_and_time() {
        let to = holding("fill", &[("d/mine", b"mine"), ("d/e/f", b"mine")]);
        std::fs::set_permissions(to.0.join("d"), PermissionsExt::from_mode(0o700)).unwrap();
        let img = TestTree::new()
            .dir("d")
            .file("d/a", b"1")
            .dir("d/e")
            .file("d/e/f", b"1")
            .file("d/e/g", b"2")
            .dir("d/new");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 0, "{said}");
        assert_eq!(
            to.holds(),
            [
                "bcm-skipped.txt",
                "d/",
                "d/a",
                "d/e/",
                "d/e/f",
                "d/e/g",
                "d/mine",
                "d/new/"
            ]
        );
        assert_eq!(to.read("d/e/f"), b"mine");
        let (mode, time) = attributes(&to, "d");
        assert_eq!(mode, 0o700);
        assert_ne!(time, 1);
        assert_eq!(attributes(&to, "d/new"), (0o755, 1));
    }

    #[test]
    fn a_folder_that_was_there_keeps_its_time_if_nothing_is_added() {
        let large = data(3 * PIECE);
        let img = || {
            TestTree::new()
                .dir("d")
                .file_bad("d/bad", &large, 512, &[20])
                .file_cut("d/none", b"1", 0)
                .file("d/good", b"1")
                .dir("e")
                .file_cut("e/f", b"1", 0)
        };
        let to = Scratch::new("folder-time");
        let time = |path: &str| {
            let m = to.0.join(path).symlink_metadata().unwrap();
            (m.mtime(), m.mtime_nsec())
        };
        assert_eq!(exported(&img(), &to).0, 6);
        let mine = (DATE as i64, 123_456_700);
        let set = || {
            for dir in ["d", "e"] {
                set_time(File::open(to.0.join(dir)).unwrap(), (mine.0, 123_456_700)).unwrap();
            }
        };
        set();
        assert_eq!(exported(&img(), &to).0, 6);
        assert_eq!([time("d"), time("e")], [mine; 2]);

        // a file is added, before others are tried in vain or after
        std::fs::remove_file(to.0.join("d/good")).unwrap();
        set();
        assert_eq!(exported(&img(), &to).0, 6);
        assert!(time("d") > mine);
        assert_eq!(time("e"), mine);
        set();
        assert_eq!(rescued(&img(), &to).0, 6);
        assert!(to.holds().contains(&"d/bad.incomplete".to_owned()));
        assert!(time("d") > mine);
        assert_eq!(time("e"), mine);
    }

    #[test]
    fn what_is_there_of_another_kind_is_left_alone_and_never_followed() {
        let outside = holding("kinds-outside", &[]);
        let to = holding("kinds", &[("d", b"mine"), ("f/x", b"mine")]);
        symlink(&outside.0, to.0.join("e")).unwrap();
        let img = TestTree::new()
            .dir("d")
            .file("d/x", b"1")
            .dir("e")
            .dir("e/sub")
            .file("e/sub/x", b"1")
            .file("f", b"1")
            .symlink("f2", b"x")
            .file("z", b"1");
        std::fs::write(to.0.join("f2"), b"mine").unwrap();
        for all in [false, true] {
            let how = if all { RESCUE } else { WHOLE };
            let (code, said) = ended(|report| export(&img, &System, &[], &to.0, how, report));
            assert_eq!(code, 7, "{said}");
            let left_out = [
                "left out: /d: it is a file in the target, and a folder in the image; what is in \
                 it, 1 in all, is left out too",
                "left out: /e: it is a link in the target, and a folder in the image; what is in \
                 it, 2 in all, is left out too",
                "left out: /f: it is a folder in the target, and a file in the image",
                "left out: /f2: it is a file in the target, and a link in the image",
            ];
            assert_eq!(list(&to), left_out);
            assert_eq!(lines(&said)[..4], left_out);
            assert!(said.contains(
                "\n  4 entries left out with all in them: something of another kind has their \
                 names in the target\n"
            ));
            assert_eq!(said.contains("1 file was there already"), all, "{said}");
        }
        assert_eq!(outside.holds(), [""; 0]);
        assert_eq!(
            (to.read("d"), to.read("f/x")),
            (b"mine".into(), b"mine".into())
        );
    }

    #[test]
    fn a_target_that_takes_no_more_ends_the_export_though_something_was_there() {
        let to = holding("there-full", &[("a", b"mine")]);
        let img = TestTree::new()
            .file("a", b"1")
            .file("b", &[1; PIECE])
            .file("c", b"1");
        for why in [
            io::ErrorKind::StorageFull,
            io::ErrorKind::ReadOnlyFilesystem,
        ] {
            let (code, said) = exported_by(&disk_with(0, why), &img, &to);
            assert_eq!(code, 3, "{said}");
            assert!(said.starts_with("bcm: Export stopped at /b: "), "{said}");
            assert!(said.contains("\n  1 file was there already "), "{said}");
            assert_eq!(to.holds(), ["a"]);
        }
    }

    #[test]
    fn a_second_rescue_of_all_leaves_the_good_files_and_saves_the_parts_anew() {
        let img = TestTree::new()
            .file("a", b"1")
            .file_bad("b", &data(PIECE), 512, &[1]);
        let to = Scratch::new("rescue-twice");
        assert_eq!(rescued(&img, &to).0, 6);
        let (code, said) = rescued(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(
            to.holds(),
            [
                "a",
                "b.incomplete",
                "b.incomplete-2",
                "bcm-skipped-2.txt",
                "bcm-skipped.txt"
            ]
        );
        assert!(said.contains("\n  1 file was there already "), "{said}");
    }

    #[test]
    fn each_name_of_a_file_becomes_a_file_of_its_own() {
        let to = Scratch::new("hard-links");
        let large = data(2 * PIECE);
        let img = TestTree::new()
            .file("a", b"1")
            .file("b", &large)
            .dir("d")
            .loop_to("d/a", "a")
            .loop_to("d/b", "b");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 0, "{said}");
        assert_eq!(to.holds(), ["a", "b", "d/", "d/a", "d/b"]);
        assert_eq!(to.read("d/a"), b"1");
        assert!(to.read("d/b") == large);
        for path in ["a", "b", "d/a", "d/b"] {
            assert_eq!(std::fs::metadata(to.0.join(path)).unwrap().nlink(), 1);
        }
    }

    /// Too long for a Mac too, whether it counts bytes or characters.
    /// The system with a Finder that makes its file in a new folder: at once, or just
    /// before that of the image gets its name.
    struct Finder(bool);

    impl Finder {
        fn comes(at: BorrowedFd<'_>) {
            drop(System.create(at, FINDERS));
        }
    }

    impl Host for Finder {
        fn make_dir(&self, at: BorrowedFd<'_>, name: &[u8]) -> io::Result<()> {
            System.make_dir(at, name)?;
            if self.0 {
                Self::comes(System.open_dir(at, name)?.as_fd());
            }
            Ok(())
        }

        fn rename(&self, at: BorrowedFd<'_>, from: &[u8], to: &[u8]) -> io::Result<()> {
            if to == FINDERS {
                Self::comes(at);
            }
            System.rename(at, from, to)
        }
    }

    #[test]
    fn a_file_that_finder_makes_is_there_already() {
        let img = TestTree::new()
            .dir("d")
            .file("d/.DS_Store", b"the image's")
            .file("d/z", b"1");
        for at_once in [true, false] {
            let to = Scratch::new("finder");
            let (code, said) = exported_by(&Finder(at_once), &img, &to);
            assert_eq!(code, 0, "{said}");
            assert_eq!(to.holds(), ["bcm-skipped.txt", "d/", "d/.DS_Store", "d/z"]);
            assert_eq!(to.read("d/.DS_Store"), b"", "Finder's own");
            assert!(said.contains("\n  1 file was there already "), "{said}");
        }
    }

    #[test]
    fn a_name_that_is_too_long_is_cut_and_keeps_its_ending() {
        let e = "\u{e9}".repeat(300);
        let img = TestTree::new()
            .file(&format!("{e}1.txt"), b"1")
            .file(&format!("{e}2.txt"), b"2")
            .dir(&"d".repeat(300))
            .file(&format!("{}/f", "d".repeat(300)), b"3");
        let cut = |n: usize, last: &str| format!("{}{last}", "\u{e9}".repeat(n));
        for (host, d, n) in [(Picky(b"", 255), 255, 125), (Picky(b"", 143), 143, 69)] {
            let to = Scratch::new("long-names");
            for _ in 0..2 {
                let (code, said) = exported_by(&host, &img, &to);
                assert_eq!(code, 0, "{said}");
                let dir = "d".repeat(d);
                assert_eq!(
                    without_lists(&to),
                    [
                        format!("{dir}/"),
                        format!("{dir}/f"),
                        cut(n - 1, " 2.txt"),
                        cut(n, ".txt")
                    ]
                );
                assert_eq!(to.read(&cut(n, ".txt")), b"1");
                assert_eq!(to.read(&cut(n - 1, " 2.txt")), b"2");
            }
        }
    }

    /// @n files that cannot be read, and one that can.
    fn unreadable(n: usize) -> TestTree {
        (0..n).fold(TestTree::new().file("z", b"last"), |img, i| {
            img.file_cut(&format!("f{i:03}"), b"x", 0)
        })
    }

    #[test]
    fn r3_all_failures_are_in_the_list_and_the_first_hundred_said() {
        for n in [1, 100, 101] {
            let to = Scratch::new("many");
            let (code, said) = exported(&unreadable(n), &to);
            assert_eq!(code, 6);
            assert_eq!(to.holds(), ["bcm-skipped.txt", "z"]);
            let (said, list) = (lines(&said), list(&to));
            assert_eq!(list.len(), n);
            assert_eq!(
                list[n - 1],
                format!("not read: /f{:03}: damaged: reading file data: EIO", n - 1)
            );
            assert_eq!(said[..n.min(100)], list[..n.min(100)]);
            // past the first hundred one line says that there are more
            let more = "not read: more, only counted from here on";
            assert_eq!(said.contains(&more), n > 100);
            assert_eq!(said.len(), n.min(101) + 5);
        }
    }

    #[test]
    fn the_list_overwrites_no_file() {
        let to = Scratch::new("list-taken");
        let img = unreadable(101).file("bcm-skipped.txt", b"the image's own");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6);
        assert_eq!(to.read("bcm-skipped.txt"), b"the image's own");
        assert!(said.contains("\n  101 damaged files skipped\n  (list: bcm-skipped-2.txt)\n"));
        assert!(
            to.read("bcm-skipped-2.txt")
                .starts_with(b"not read: /f000: ")
        );
    }

    #[test]
    fn the_list_has_no_name_of_the_image_s_whether_that_was_copied_or_not() {
        let to = Scratch::new("list-name");
        let img = unreadable(101)
            .file_cut("BCM-skipped.txt", b"unreadable", 0)
            .no_inode("bcm-skipped-2.txt")
            .dir("d")
            .file("d/bcm-skipped-3.txt", b"1");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6);
        assert_eq!(
            to.holds(),
            ["bcm-skipped-3.txt", "d/", "d/bcm-skipped-3.txt", "z"]
        );
        assert!(said.contains("\n  103 damaged files skipped\n  (list: bcm-skipped-3.txt)\n"));

        let to = Scratch::new("list-no-name");
        let taken = (2..=MAX_FREE_NAMES).map(|n| format!("bcm-skipped-{n}.txt"));
        let img = taken.fold(TestTree::new().no_inode("bcm-skipped.txt"), |img, n| {
            img.no_inode(&n)
        });
        let (code, said) = exported(&img.no_inode("one more"), &to);
        assert_eq!(code, 6);
        assert_eq!(to.holds(), [""; 0]);
        assert!(said.contains("\n  (the list of them could not be written: "));
        assert!(said.contains(": bcm-skipped.txt and 99 names like it are taken)\n"));
    }

    #[test]
    fn r3_special_files_do_not_hide_the_files_that_could_not_be_read() {
        let to = Scratch::new("pipes");
        let links = (0..150).fold(TestTree::new().dir("bin").dir("home"), |img, i| {
            img.pipe(&format!("bin/p{i:03}"))
        });
        let img = links
            .file_cut("home/a", b"1", 0)
            .file_cut("home/b", b"2", 0);
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        let list = list(&to);
        assert!(list[0].starts_with("not read: /home/a: "), "{said}");
        assert!(list[1].starts_with("not read: /home/b: "), "{said}");
        assert_eq!(list[2], "not supported: /bin/p000: a special file");
        assert_eq!(list.len(), 152);
        assert!(said.contains(
            "\n  2 damaged files skipped\n  \
             150 special files (pipes, sockets, devices) left out\n  \
             (list: bcm-skipped.txt)\n"
        ));
    }

    #[test]
    fn a_list_that_cannot_be_written_is_said_and_changes_no_code() {
        let to = Scratch::new("list-full");
        let full = disk_with(100, io::ErrorKind::StorageFull);
        let (code, said) = exported_by(&full, &unreadable(101), &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["z"]);
        let file = to.0.join("bcm-skipped.txt").display().to_string();
        assert!(said.contains(&format!(
            "\n  101 damaged files skipped\n  (the list of them could not be written: {file}: "
        )));
    }

    #[test]
    fn a_kind_that_is_not_supported_is_counted_and_no_error() {
        let to = Scratch::new("skipped");
        let img = TestTree::new().file("a", b"1").pipe("p");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 0);
        assert_eq!(
            lines(&said),
            [
                "Export finished. 1 file copied.",
                "  1 special file (a pipe, socket or device) left out",
                "  (list: bcm-skipped.txt)",
            ]
        );
        assert_eq!(to.holds(), ["a", "bcm-skipped.txt"]);
        assert_eq!(list(&to), ["not supported: /p: a special file"]);
    }

    #[test]
    fn an_unreadable_top_exports_nothing() {
        let to = Scratch::new("top");
        let (code, said) = exported(&TestTree::new().cut_dir(""), &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(
            said,
            "bcm: Export finished, but nothing was copied: /: reading a directory: EIO\n"
        );
        assert!(!to.0.exists());

        // the inode of what is to be exported
        let img = TestTree::new().no_inode("d");
        let (code, said) =
            ended(|report| export(&img, &System, &[b"d".to_vec()], &to.0, WHOLE, report));
        assert_eq!(code, 6, "{said}");
        let last = "bcm: Export finished, but nothing was copied: inode 1:";
        assert!(said.starts_with(last), "{said}");
        assert!(!to.0.exists());

        // not a folder, whatever the image
        let img = TestTree::new().file("f", b"1").unverified("f");
        let (code, said) =
            ended(|report| export(&img, &System, &[b"f".to_vec()], &to.0, WHOLE, report));
        assert_eq!((code, &*said), (2, "bcm: /f: not a directory\n"));

        // on a sound image it is only a wrong path
        let img = TestTree::new();
        let (code, said) =
            ended(|report| export(&img, &System, &[b"d".to_vec()], &to.0, WHOLE, report));
        assert_eq!((code, said.lines().count()), (5, 1), "{said}");
        assert!(!said.contains("Export"), "{said}");
    }

    /// Everything another export would be right to leave alone: the mode and time
    /// of @path in @to.
    fn attributes(to: &Scratch, path: &str) -> (u32, i64) {
        let m = to.0.join(path).symlink_metadata().unwrap();
        (m.mode() & 0o7777, m.mtime())
    }

    #[test]
    fn modes_and_times_are_set_but_no_right_of_somebody_else() {
        let to = Scratch::new("modes");
        let large = data(2 * PIECE);
        let img = TestTree::new()
            .dir("d")
            .perm("d", 0o3555)
            .dir("d/closed")
            .perm("d/closed", 0)
            .file("d/closed/f", b"1")
            .perm("d/closed/f", 0o4755)
            .symlink("d/closed/l", b"f")
            .file("d/large", &large)
            .perm("d/large", 0o2440)
            .dir("open")
            .perm("open", 0o777)
            .symlink("open/l", b"nowhere");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 0, "{said}");
        assert_eq!(
            said,
            "bcm: Export finished. 2 files copied.\n  2 links copied\n"
        );
        assert_eq!(attributes(&to, "d"), (0o555, 1));
        assert_eq!(attributes(&to, "d/closed"), (0, 1));
        assert_eq!(attributes(&to, "d/large"), (0o440, 1));
        assert_eq!(attributes(&to, "open"), (0o777, 1));
        assert_eq!(attributes(&to, "open/l").1, 1);
        to.unlock();
        assert_eq!(attributes(&to, "d/closed/f"), (0o755, 1));
        assert!(to.read("d/large") == large);
    }

    #[test]
    fn a_folder_has_its_rights_for_others_from_the_start() {
        let modes = [
            ("a", 0o755, 0o755),
            ("b", 0o750, 0o750),
            ("c", 0o555, 0o755),
            ("d", 0, 0o700),
            ("e", 0o3777, 0o777),
            ("wrong", 0o777, 0o700),
        ];
        let img = modes.iter().fold(TestTree::new(), |img, (dir, mode, _)| {
            let file = format!("{dir}/f");
            img.dir(dir).perm(dir, *mode).file(&file, b"1")
        });
        // what a kill at that moment would leave
        let met = RefCell::new(Vec::new());
        let host = Making(
            |at: BorrowedFd<'_>, name: &[u8]| -> io::Result<Box<dyn Out>> {
                let dir = File::from(at.try_clone_to_owned()?);
                met.borrow_mut().push(dir.metadata()?.mode() & 0o7777);
                System.create(at, name)
            },
        );
        let to = Scratch::new("early-modes");
        assert_eq!(exported_by(&host, &img.wrong_entry("wrong"), &to).0, 6);
        let want: Vec<_> = modes.iter().map(|m| m.2).collect();
        assert_eq!(met.borrow()[..want.len()], want);
    }

    #[test]
    fn an_export_that_stopped_gives_its_folders_their_modes() {
        let to = Scratch::new("stopped-modes");
        let img = TestTree::new()
            .dir("d")
            .perm("d", 0o750)
            .file("d/a", &[1; PIECE]);
        let (code, _) = exported_by(&disk_with(0, io::ErrorKind::StorageFull), &img, &to);
        assert_eq!(code, 3);
        assert_eq!(attributes(&to, "d"), (0o750, 1));
    }

    #[test]
    fn links_are_written_as_they_are() {
        let to = Scratch::new("links");
        let targets: [&[u8]; 6] = [
            b"/etc/passwd",
            b"../../out",
            b"nowhere",
            b"d",
            b"..",
            b"a//b/./c ",
        ];
        let img = targets
            .iter()
            .enumerate()
            .fold(TestTree::new().dir("d"), |img, (i, t)| {
                img.symlink(&format!("l{i}"), t)
            });
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 0, "{said}");
        for (i, t) in targets.iter().enumerate() {
            let is = std::fs::read_link(to.0.join(format!("l{i}"))).unwrap();
            assert_eq!(is.as_os_str().as_bytes(), *t);
        }
    }

    #[test]
    fn a_link_too_long_for_the_target_is_left_out_alone() {
        let to = Scratch::new("long-link");
        let img = TestTree::new()
            .symlink("a", &[b'x'; 5000])
            .symlink("b", b"f")
            .file("f", b"1");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 7, "{said}");
        assert_eq!(to.holds(), ["b -> f", "bcm-skipped.txt", "f"]);
        assert!(list(&to)[0].starts_with(
            "left out: /a: the target does not take this name, or not a link to a path of 5000 \
             bytes: "
        ));
    }

    #[test]
    fn r1_r2_a_link_that_is_known_to_be_damaged_is_not_written() {
        let img = TestTree::new()
            .damaged()
            .symlink("a", b"good")
            .bad_symlink("b")
            .symlink("c", b"wrong")
            .cut_off_file("c")
            .symlink("d.x", b"maybe")
            .unverified("d.x");
        let to = Scratch::new("bad-links");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        let held = ["a -> good", "bcm-skipped.txt", "d.x -> maybe"];
        assert_eq!(to.holds(), held);
        assert!(said.contains("\n  2 links copied\n  2 damaged files skipped\n"));
        assert!(said.contains(" 1 file was copied that could not be checked."));

        let to = Scratch::new("bad-links-rescue");
        let (code, said) = rescued(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), held);
    }

    #[test]
    fn r1_a_link_with_a_lost_target_is_never_written() {
        let img = TestTree::new()
            .damaged()
            .symlink("cut", b"to\0\0")
            .symlink("cut-off", b"to")
            .cut_off_file("cut-off")
            .symlink("empty", b"")
            .symlink("ended", b"to\0")
            .symlink("good", b"to")
            .symlink("lost", b"\0\0")
            .loop_to("wrong", "good")
            .wrong_entry("wrong");
        for rescue in [false, true] {
            let to = Scratch::new("lost-links");
            let (code, said) = match rescue {
                true => rescued(&img, &to),
                false => exported(&img, &to),
            };
            assert_eq!(code, 6, "{said}");
            assert_eq!(
                to.holds(),
                [
                    "bcm-skipped.txt",
                    "ended -> to",
                    "good -> to",
                    "wrong -> to"
                ],
                "{said}"
            );
            let list = list(&to);
            assert_eq!(list.len(), 5, "{list:?}");
            assert_eq!(list[1], format!("not read: /cut-off: damaged: {CUT_OFF}"));
            assert!(list[4].starts_with("not checked: /wrong: its inode names another"));
        }
    }

    #[test]
    fn r2_what_is_in_a_folder_with_a_wrong_entry_is_copied_and_the_folder_stays_closed() {
        let img = TestTree::new()
            .dir("d")
            .perm("d", 0o777)
            .wrong_entry("d")
            .symlink("d/l", b"to")
            .file("d/large", &data(2 * PIECE))
            .dir("d/sub")
            .symlink("d/sub/l", b"to")
            .dir("good")
            .perm("good", 0o777);
        let to = Scratch::new("wrong-folder");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(
            to.holds(),
            [
                "bcm-skipped.txt",
                "d/",
                "d/l -> to",
                "d/large",
                "d/sub/",
                "d/sub/l -> to",
                "good/"
            ]
        );
        assert!(said.contains(" 3 files were copied that could not be checked."));
        assert_eq!(attributes(&to, "good"), (0o777, 1));
        let (mode, time) = attributes(&to, "d");
        assert_eq!(mode, 0o700, "its inode may be another folder's");
        assert_ne!(time, 1);
    }

    #[test]
    fn r2_a_large_file_that_is_cut_off_leaves_no_part() {
        let large = data(3 * PIECE);
        let img = TestTree::new()
            .file("cut-off", &large)
            .cut_off_file("cut-off")
            .file("wrong", &large)
            .wrong_entry("wrong")
            .pipe("wrong-pipe")
            .wrong_entry("wrong-pipe");
        let to = Scratch::new("large-doubt");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["bcm-skipped.txt", "wrong"]);
        assert_eq!(list(&to).len(), 3, "{said}");

        let to = Scratch::new("large-doubt-rescue");
        let (code, said) = rescued(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(
            to.holds(),
            ["bcm-skipped.txt", "cut-off.incomplete", "wrong"]
        );
        assert!(to.read("wrong") == large);
    }

    #[test]
    fn nothing_is_written_through_a_link_of_the_image_s() {
        let outside = Scratch::new("outside");
        std::fs::create_dir(&outside.0).unwrap();
        let out = outside.0.as_os_str().as_bytes();
        let img = TestTree::new()
            .symlink("A", out)
            .dir("a")
            .file("a/f", b"1")
            .dir("a/d")
            .file("a/d/large", &data(3 * PIECE));
        for host in [&System as &dyn Host, &AppleLike] {
            let to = Scratch::new("through");
            let (code, said) = exported_by(host, &img, &to);
            let mut held = to.holds();
            held.retain(|p| p.starts_with("a/"));
            assert_eq!(held, ["a/", "a/d/", "a/d/large", "a/f"]);
            // here a Mac, or a test on one, has only the folder
            let link =
                to.0.join("A")
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_symlink());
            assert_eq!(code, 0, "{said}");
            let new = "\n  1 file has another name here than on the disk\n";
            assert_eq!(said.contains(new), !link, "{said}");
            assert!(link || to.holds()[0].starts_with("A 2 -> "));
        }
        assert_eq!(outside.holds(), [""; 0]);
    }

    #[test]
    fn a_rescue_goes_through_no_link_that_is_there() {
        let (to, outside) = (Scratch::new("there-link"), Scratch::new("there-outside"));
        for dir in [&to, &outside] {
            std::fs::create_dir(&dir.0).unwrap();
        }
        symlink(&outside.0, to.0.join("d")).unwrap();
        let img = TestTree::new()
            .dir("d")
            .file_bad("d/f", &data(PIECE), 512, &[1])
            .dir("d/e")
            .file_bad("d/e/f", &data(PIECE), 512, &[1]);
        let how = How {
            all: false,
            ..RESCUE
        };
        let (code, said) = ended(|report| export(&img, &System, &[], &to.0, how, report));
        assert_eq!(code, 3, "{said}");
        assert_eq!(outside.holds(), [""; 0]);
        assert!(said.contains("not written: /d/f: "), "{said}");
    }

    #[test]
    fn of_names_that_are_one_in_the_target_the_first_keeps_it_and_the_others_get_a_number() {
        let to = Scratch::new("same-names");
        let large = data(2 * PIECE);
        let img = TestTree::new()
            .file("README.txt", b"first")
            .file("Readme.txt", b"second")
            .file("readme.txt", &large)
            .file("readme 3.TXT", b"the image's own")
            .dir("D")
            .file("D/x", b"1")
            .dir("d")
            .file("d/y", b"2")
            .dir("d/e")
            .symlink("d/e/l", b"x")
            .symlink("L", b"1")
            .symlink("l", b"2")
            .file("\u{e9}", b"composed")
            .file("e\u{301}", b"decomposed");
        let (code, said) = exported_by(&AppleLike, &img, &to);
        assert_eq!(code, 0, "{said}");
        assert_eq!(
            without_lists(&to),
            [
                "D/",
                "D/x",
                "L -> 1",
                "README.txt",
                "Readme 2.txt",
                "d 2/",
                "d 2/e/",
                "d 2/e/l -> x",
                "d 2/y",
                "e\u{301}",
                "l 2 -> 2",
                "readme 3.TXT",
                "readme 4.txt",
                "\u{e9} 2",
            ]
        );
        assert_eq!(to.read("README.txt"), b"first");
        assert_eq!(to.read("Readme 2.txt"), b"second");
        assert!(to.read("readme 4.txt") == large);
        assert_eq!(to.read("e\u{301}"), b"decomposed");
        assert_eq!(to.read("\u{e9} 2"), b"composed");
        assert_eq!(
            list(&to),
            [
                "other name: /Readme.txt -> Readme 2.txt",
                "other name: /d -> d 2",
                "other name: /readme.txt -> readme 4.txt",
                "other name: /\u{e9} -> \u{e9} 2",
                "other name: /l -> l 2",
            ]
        );
        assert_eq!(
            lines(&said),
            [
                "Export finished. 8 files copied.",
                "  3 links copied",
                "  4 files have another name here than on the disk",
                "  1 folder has another name here than on the disk",
                "  (list: bcm-skipped.txt)",
            ]
        );
    }

    #[test]
    fn a_later_export_finds_the_changed_names_whatever_was_missing() {
        // all of one size and date, so that only the names tell them apart
        let names = [
            "README", "ReadMe", "Readme", "a:b", "a?b", "readme", "\u{e9}", "e\u{301}",
        ];
        let mut img = TestTree::new();
        for dir in ["", "D/", "d/", "x:y/"] {
            if !dir.is_empty() {
                img = img.dir(dir.trim_end_matches('/'));
            }
            for name in names {
                let path = format!("{dir}{name}");
                let data = format!("{path:-<20}");
                img = img.file(&path, data.as_bytes()).changed_at(&path, DATE);
            }
            img = img.symlink(&format!("{dir}L"), b"1");
            img = img.symlink(&format!("{dir}l"), b"2");
        }
        img = img.file_named(b"\xff", b"1");
        let host = Picky(b":?", 255);
        let to = Scratch::new("found-again");
        assert_eq!(exported_by(&host, &img, &to).0, 0);
        let whole = without_lists(&to);
        let all = whole.iter().filter(|p| !p.ends_with('/')).count();
        assert_eq!(all, 4 * (names.len() + 2) + 1, "{whole:?}");
        let contents = |held: &[String]| -> Vec<Vec<u8>> {
            let files = held
                .iter()
                .filter(|p| !p.contains(" -> ") && !p.ends_with('/'));
            files.map(|p| to.read(p)).collect()
        };
        let data = contents(&whole);

        // killed after any number of entries, or some removed by hand
        for (nth, step) in (0..all).map(|n| (n, all)).chain([(0, 2), (1, 2), (0, 1)]) {
            let gone: Vec<_> = whole.iter().filter(|p| !p.ends_with('/')).collect();
            let gone: Vec<_> = gone.into_iter().skip(nth).step_by(step).collect();
            for path in &gone {
                let path = path.split(" -> ").next().unwrap();
                std::fs::remove_file(to.0.join(path)).unwrap();
            }
            let (code, said) = exported_by(&host, &img, &to);
            assert_eq!(code, 0, "{said}");
            assert_eq!(without_lists(&to), whole, "without {gone:?}");
            assert!(contents(&whole) == data, "without {gone:?}");
            let there = format!("\n  {} files were there already", all - gone.len());
            assert_eq!(said.contains(&there), all - gone.len() > 1, "{said}");
            for list in to.holds().iter().filter(|p| p.starts_with("bcm-")) {
                std::fs::remove_file(to.0.join(list)).unwrap();
            }
        }
    }

    #[test]
    fn a_changed_name_leaves_the_user_s_own_files_alone() {
        let to = holding(
            "own-numbers",
            &[("Readme 2", b"mine"), ("a\u{ff1a}b", b"mine")],
        );
        std::fs::create_dir(to.0.join("Readme 3")).unwrap();
        let img = TestTree::new()
            .file("README", b"first")
            .file("Readme", b"second")
            .file("a:b", b"third");
        for before in [false, true] {
            let (code, said) = exported_by(&Picky(b":", 255), &img, &to);
            assert_eq!(code, 0, "{said}");
            let there = "\n  3 files were there already and were left as they are\n";
            assert_eq!(said.contains(there), before, "{said}");
            assert_eq!(
                without_lists(&to),
                [
                    "README",
                    "Readme 2",
                    "Readme 3/",
                    "Readme 4",
                    "a\u{ff1a}b",
                    "a\u{ff1a}b 2"
                ]
            );
        }
        assert_eq!(to.read("Readme 2"), b"mine");
        assert_eq!(to.read("Readme 4"), b"second");
        assert_eq!(to.read("a\u{ff1a}b"), b"mine");
        assert_eq!(to.read("a\u{ff1a}b 2"), b"third");
    }

    #[test]
    fn a_number_that_the_image_has_itself_is_left_to_it_in_any_order() {
        // the image's own one is met first, between the others, or last
        for own in ["README 2.txt", "Readme 2.txt", "readme 2.txt"] {
            // all of one size and date, so that only the names tell them apart
            let img = || {
                ["README.txt", "Readme.txt", own]
                    .iter()
                    .fold(TestTree::new().dir("D.x").dir("d.x"), |img, name| {
                        let data = format!("{name:-<20}");
                        img.file(name, data.as_bytes()).changed_at(name, DATE)
                    })
                    .dir("D.x 2")
                    .file("D.x 2/own", b"1")
                    .file("d.x/f", b"1")
            };
            let to = Scratch::new("own-two");
            for before in [false, true] {
                let (code, said) = exported_by(&AppleLike, &img(), &to);
                assert_eq!(code, 0, "{said}");
                let there = said.contains("\n  5 files were there already ");
                assert_eq!(there, before, "{said}");
                assert_eq!(said.contains("finished. 0 files copied."), before, "{said}");
                let mut want = [
                    "D.x/",
                    "D.x 2/",
                    "D.x 2/own",
                    "d.x 3/",
                    "d.x 3/f",
                    "README.txt",
                    "Readme 3.txt",
                    own,
                ];
                want.sort_unstable();
                assert_eq!(without_lists(&to), want);
                for (name, of) in [
                    ("README.txt", "README.txt"),
                    ("Readme 3.txt", "Readme.txt"),
                    (own, own),
                ] {
                    assert_eq!(to.read(name), format!("{of:-<20}").as_bytes(), "{name}");
                }
            }
        }
    }

    #[test]
    fn a_name_new_in_the_image_takes_none_that_was_given_before() {
        let to = Scratch::new("new-in-image");
        let old = || {
            TestTree::new()
                .file("Readme", b"aaaa")
                .file("readme", b"bbbb")
        };
        assert_eq!(exported_by(&AppleLike, &old(), &to).0, 0);
        assert_eq!(without_lists(&to), ["Readme", "readme 2"]);
        let new = old().file("README", b"cccc").file("ReadMe", b"dddd");
        for _ in 0..2 {
            assert_eq!(exported_by(&AppleLike, &new, &to).0, 0);
        }
        let held = without_lists(&to);
        assert_eq!(held, ["README 3", "ReadMe 4", "Readme", "readme 2"]);
        let data = held.iter().map(|p| to.read(p)).collect::<Vec<_>>();
        assert_eq!(data, [b"cccc", b"dddd", b"aaaa", b"bbbb"]);
    }

    #[test]
    fn what_the_target_refuses_in_a_name_becomes_a_lookalike() {
        let large = data(2 * PIECE);
        let img = TestTree::new()
            .file_named(b"a\xff", b"1")
            .file_named(b"b:\xff.x", &large)
            .file("a_", b"2")
            .file("c?", b"3")
            .file("c*", b"4")
            .dir("d:e")
            .file("d:e/f|", b"5")
            .symlink("l:", b"d:e/f|")
            .file("fine", b"6");
        let expected = [
            (
                &AppleLike as &dyn Host,
                vec![
                    "a_",
                    "a_ 2",
                    "b:_.x",
                    "c*",
                    "c?",
                    "d:e/",
                    "d:e/f|",
                    "fine",
                    "l: -> d:e/f|",
                ],
            ),
            (
                &Picky(b":?*|", 255),
                vec![
                    "a_",
                    "a_ 2",
                    "b\u{ff1a}_.x",
                    "c\u{ff0a}",
                    "c\u{ff1f}",
                    "d\u{ff1a}e/",
                    "d\u{ff1a}e/f\u{ff5c}",
                    "fine",
                    "l\u{ff1a} -> d:e/f|",
                ],
            ),
        ];
        for (host, held) in expected {
            let to = Scratch::new("lookalikes");
            for before in [false, true] {
                let (code, said) = exported_by(host, &img, &to);
                assert_eq!(code, 0, "{said}");
                assert_eq!(without_lists(&to), held);
                assert_eq!(
                    said.contains("\n  8 files were there already "),
                    before,
                    "{said}"
                );
            }
            assert_eq!(to.read("a_"), b"2");
            assert_eq!(to.read("a_ 2"), b"1");
            assert!(to.read(held[2]) == large);
            assert_eq!(list(&to)[0], "other name: /a\\xff -> a_ 2");
        }
    }

    /// A disk on which all empty files have one inode, as FAT gives none to them; whether
    /// its folders say the same of them.
    struct OneEmpty(bool);

    impl OneEmpty {
        const INODE: u64 = 999_999_999;
    }

    impl Host for OneEmpty {
        fn look(&self, at: BorrowedFd<'_>, name: &[u8]) -> io::Result<There> {
            let mut there = System.look(at, name)?;
            if there.size == 0 {
                there.id.1 = Self::INODE;
            }
            Ok(there)
        }

        fn names(&self, at: BorrowedFd<'_>) -> io::Result<Vec<(Vec<u8>, u64)>> {
            let names = System.names(at)?;
            if !self.0 {
                return Ok(names);
            }
            Ok(names
                .into_iter()
                .map(|(name, _)| {
                    let inode = self.look(at, &name).unwrap().id.1;
                    (name, inode)
                })
                .collect())
        }
    }

    #[test]
    fn empty_files_with_one_inode_are_not_one_name() {
        let img = TestTree::new()
            .file("a", b"")
            .file("b", b"")
            .dir("d")
            .file("d/a", b"")
            .file("d/b", b"");
        for listed_so in [true, false] {
            let to = Scratch::new("empty");
            for there in ["", "4 files were", "4 files were"] {
                let (code, said) = exported_by(&OneEmpty(listed_so), &img, &to);
                assert_eq!(code, 0, "{said}");
                assert!(said.contains(there), "{said}");
                assert_eq!(without_lists(&to), ["a", "b", "d/", "d/a", "d/b"]);
            }
        }
        let img = TestTree::new().file("A", b"").file("a", b"");
        let to = Scratch::new("empty-one-name");
        for _ in 0..2 {
            assert_eq!(exported_by(&AppleLike, &img, &to).0, 0);
            assert_eq!(without_lists(&to), ["A", "a 2"]);
        }
    }

    #[test]
    fn a_name_that_is_refused_only_for_the_whole_file_is_changed_then() {
        /// Takes a part's name with a dot at the end, but not the file's.
        struct Late;
        impl Host for Late {
            fn rename(&self, at: BorrowedFd<'_>, from: &[u8], to: &[u8]) -> io::Result<()> {
                match to.ends_with(b".") {
                    true => Err(Errno::INVAL.into()),
                    false => System.rename(at, from, to),
                }
            }
        }
        let img = TestTree::new().file("a.", b"1").file("b.", b"2");
        let to = Scratch::new("late");
        for before in [false, true] {
            let (code, said) = exported_by(&Late, &img, &to);
            assert_eq!(code, 0, "{said}");
            assert_eq!(
                said.contains("\n  2 files were there already "),
                before,
                "{said}"
            );
            assert_eq!(without_lists(&to), ["a\u{ff0e}", "b\u{ff0e}"]);
        }
    }

    /// Whatever this system does with such names.
    #[test]
    fn each_name_is_there_as_it_is_or_as_the_list_says() {
        let names: [&[u8]; 10] = [
            b"README",
            b"Readme",
            b"a:b",
            b"back\\slash",
            b"not\xfftext",
            "\u{e9}".as_bytes(),
            "e\u{301}".as_bytes(),
            "..\u{2215}x".as_bytes(),
            b"CON",
            &[b'n'; 300],
        ];
        let to = Scratch::new("each-name");
        let img = names
            .iter()
            .fold(TestTree::new(), |img, n| img.file_named(n, n));
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 0, "{said}");
        let list = list(&to);
        let mut changed = 0;
        for name in names {
            let old = format!("other name: /{} -> ", escape(name));
            let new = list.iter().find_map(|l| l.strip_prefix(&old));
            changed += usize::from(new.is_some());
            let now = new.map_or(name.to_vec(), |new| unescape(new).unwrap());
            let data = std::fs::read(to.0.join(OsStr::from_bytes(&now))).unwrap();
            assert_eq!(data, name, "{said}");
        }
        assert_eq!(list.len(), changed);
        assert_eq!(to.holds().len(), names.len() + 1);
        if cfg!(target_os = "linux") {
            assert_eq!(changed, 1, "only what is too long: {said}");
        }
    }

    #[test]
    fn a_name_that_leads_elsewhere_is_left_out_and_nothing_else() {
        let to = Scratch::new("elsewhere");
        let up = Scratch::new("elsewhere-up");
        // a second entry of the same name would lead to the first one's inode
        let img = TestTree::new()
            .file_named(b".", b"1")
            .file_named(b"", b"1")
            .file_named(b"nul\0", b"1")
            .file_named(b"../elsewhere-up", b"1")
            .file_named(b"/etc", b"1")
            .dir_named(b"")
            .dir_named(b"..")
            .file("z", b"1");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 6, "{said}");
        assert_eq!(to.holds(), ["bcm-skipped.txt", "z"]);
        assert_eq!(list(&to).len(), 7, "{said}");
        assert!(!up.0.exists());
    }

    #[test]
    fn a_tree_deeper_than_any_path_is_written_whole() {
        const DEPTH: usize = 60;
        let to = Scratch::new("deep");
        let name = "n".repeat(200);
        let (mut img, mut path) = (TestTree::new(), String::new());
        for _ in 0..DEPTH {
            path += &name;
            img = img.dir(&path);
            path += "/";
        }
        let img = img
            .file(&format!("{path}small"), b"1")
            .file(&format!("{path}large"), &data(2 * PIECE))
            .symlink(&format!("{path}link"), b"small");
        let (code, said) = exported(&img, &to);
        assert_eq!(code, 0, "{said}");
        let mut dirs = Dirs::below(&to.0).unwrap();
        let end = dirs.open(&System, path.trim_end_matches('/').as_bytes());
        let end = end.unwrap();
        for name in [&b"small"[..], b"large", b"link"] {
            assert!(System.id(end.as_fd(), name).is_ok());
        }
    }

    #[test]
    fn a_rescue_into_a_folder_that_cannot_be_written_says_what_to_do() {
        let to = Scratch::new("closed");
        let img = TestTree::new()
            .dir("d")
            .perm("d", 0o555)
            .file_bad("d/f", &data(3 * PIECE), 512, &[1])
            .file("z", b"1");
        assert_eq!(exported(&img, &to).0, 6);
        let how = How {
            all: false,
            ..RESCUE
        };
        let (code, said) = ended(|report| export(&img, &System, &[], &to.0, how, report));
        // root can write there
        if to.holds().contains(&"d/f.incomplete".to_owned()) {
            return;
        }
        assert_eq!(code, 3, "{said}");
        assert!(said.contains("allow writing to its folder, or export with --rescue --all"));
    }

    const ONLY: How = How {
        all: false,
        ..RESCUE
    };

    #[test]
    fn a_rescue_tells_what_is_not_there_from_an_export_before() {
        let img = TestTree::new().file("a", b"1").dir("d").file("d/b", b"2");
        let to = Scratch::new("nothing-before");
        for (before, last) in [
            (
                false,
                "2 of these are not in this folder from an export before",
            ),
            (
                true,
                "2 good files left out: --rescue --all copies them too",
            ),
        ] {
            if before {
                exported(&img, &to);
            }
            let (code, said) = ended(|report| export(&img, &System, &[], &to.0, ONLY, report));
            assert_eq!(code, 0, "{said}");
            assert_eq!(
                said.contains("There is nothing to rescue."),
                before,
                "{said}"
            );
            assert!(said.trim_end().ends_with(last), "{said}");
        }
    }

    #[test]
    fn a_rescue_finds_the_names_that_an_export_before_changed() {
        let img = TestTree::new()
            .file("README", b"1")
            .file("Readme", b"2")
            .file("a:b", b"3")
            .dir("d:e")
            .file("d:e/f", b"4")
            .symlink("l:", b"x");
        let host = Picky(b":", 255);
        let to = Scratch::new("rescue-changed");
        assert_eq!(exported_by(&host, &img, &to).0, 0);
        let held = to.holds();
        let (code, said) = ended(|report| export(&img, &host, &[], &to.0, ONLY, report));
        assert_eq!(code, 0, "{said}");
        assert_eq!(
            lines(&said),
            [
                "Export finished. There is nothing to rescue.",
                "  5 good files left out: --rescue --all copies them too"
            ]
        );
        assert_eq!(to.holds(), held);
    }

    #[test]
    fn a_rescued_part_has_the_changed_name_with_its_tag() {
        let bad = |img: TestTree, path: &str| img.file_bad(path, &data(PIECE), 512, &[1]);
        let mut img = TestTree::new();
        img = bad(img, "A:").file("a:", b"good");
        img = bad(img.file("README", b"good"), "Readme");
        img = bad(img, "X")
            .file("x", b"good")
            .file("readme", b"good, too");
        let host = Picky(b":", 255);
        let good = ["README", "a\u{ff1a} 2", "readme 3", "x"];
        let parts = |x: &str| {
            let mut all = ["A\u{ff1a}.incomplete", "Readme 2.incomplete", x].map(str::to_owned);
            all.sort();
            all
        };
        for (exported_before, how, x) in [
            (true, ONLY, "X 2.incomplete"),
            (true, RESCUE, "X 2.incomplete"),
            (false, RESCUE, "X.incomplete"),
        ] {
            let to = Scratch::new("tagged");
            if exported_before {
                assert_eq!(exported_by(&host, &img, &to).0, 6);
                assert_eq!(without_lists(&to), good);
            }
            let (code, said) = ended(|report| export(&img, &host, &[], &to.0, how, report));
            assert_eq!(code, 6, "{said}");
            let mut want: Vec<_> = good.iter().map(|&s| s.to_owned()).collect();
            want.extend(parts(x));
            want.sort();
            assert_eq!(without_lists(&to), want, "{said}");
            assert!(said.contains("is in Readme 2.incomplete"), "{said}");
        }
    }

    #[test]
    fn a_rescue_saves_nothing_in_a_folder_of_another_name() {
        let img = TestTree::new()
            .dir("D")
            .file_bad("D/f", &data(PIECE), 512, &[1])
            .dir("d")
            .file_bad("d/f", &data(PIECE), 512, &[1])
            .dir("d/e")
            .file_bad("d/e/f", &data(PIECE), 512, &[1]);
        for before in [false, true] {
            let to = Scratch::new("same-folder");
            if before {
                assert_eq!(exported_by(&AppleLike, &img, &to).0, 6);
            }
            let (code, said) = ended(|report| export(&img, &AppleLike, &[], &to.0, ONLY, report));
            assert_eq!(code, 6, "{said}");
            assert_eq!(
                without_lists(&to),
                [
                    "D/",
                    "D/f.incomplete",
                    "d 2/",
                    "d 2/e/",
                    "d 2/e/f.incomplete",
                    "d 2/f.incomplete"
                ]
            );
            let new = "\n  1 folder has another name here than on the disk\n";
            assert!(said.contains(new), "{said}");
        }
    }
}
