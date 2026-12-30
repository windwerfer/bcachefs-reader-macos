// SPDX-License-Identifier: GPL-2.0
//! What a command could not give: each entry named on stderr as it is met,
//! all of them counted at the end, and which error the command ends with.

use crate::damage::{Damage, State, index_damaged};
use crate::ending::{Ending, Good, count};
use bcm_core::error::{Class, Error, Result};
use bcm_core::names::shorten;
use std::fmt::Display;
use std::io::Write;

/// The most lines that name an entry, of each kind: a hostile image can hold
/// any number of unreadable ones. The engine's own log is not counted: `fs/`
/// writes a line or more for each.
const MAX_NAMED: u64 = 100;

/// What is said of a disk whose last changes were cut off.
const CUT_OFF: &str =
    "This disk was not removed safely. The last changes were cut off and are lost.";

/// What is said of a disk that lost data before this use of it.
const MARKED: &str = "This disk is marked as having lost data earlier.";

/// What is no error, but to be said.
#[derive(Debug, Default)]
pub struct Notes {
    /// The last changes were cut off when the disk was used last.
    pub cut_off: bool,
    pub marked: bool,
    /// Not all disks were given: the words for that.
    pub missing: Option<String>,
}

/// The most bytes kept of what an export did not copy, for its list: a
/// hostile image can have any number of long paths.
const MAX_KEPT: usize = 16 << 20;

pub struct Report<'a> {
    err: &'a mut dyn Write,
    unread: u64,
    /// Those of them that are directories, and files of which a part was kept.
    folders: u64,
    parts: u64,
    /// Files and links that are given, though nobody can check them.
    unchecked: u64,
    /// Directories of which that is so.
    unchecked_folders: u64,
    unwritten: u64,
    /// Entries left out for their names.
    names: u64,
    /// Files and links, and directories, that have another name in the target.
    renamed: u64,
    renamed_folders: u64,
    unsupported: u64,
    /// Files and links left out, as the target had one of their name, and those of them that
    /// have another size or date there.
    there: u64,
    differ: u64,
    /// Entries left out, as something of another kind has their name in the target.
    other_kind: u64,
    /// What is named, for a command that ends with a list.
    kept: Option<Kept>,
    /// How an export ended, for its last words.
    ending: Option<Ending>,
}

/// What is named, in groups: first what was lost, then the files that nobody
/// can check, and, which are no errors, what has another name in the target, what is not
/// supported and what the target had already, first what differs from the image. The
/// first ones get their room in MAX_KEPT from the later ones.
#[derive(Default)]
struct Kept {
    groups: [Group; 6],
    bytes: usize,
}

const LOST: usize = 0;
const UNVERIFIED: usize = 1;
const RENAMED: usize = 2;
const UNSUPPORTED: usize = 3;
const DIFFERENT: usize = 4;
const THERE: usize = 5;

/// What stands before the old name and the new one.
const NEW_NAME: &str = "other name";

/// By what a name was taken in the target before this export.
pub enum Taken {
    /// Nothing in its metadata differs from the image. Whether it is the same is not known.
    Alike,
    /// Its size or its date does: which.
    Differs(&'static str),
    /// It is not of the kind that the image has: what it is, so that the entry is not there
    /// in any form.
    OtherKind(String),
}

/// The first entries of a kind.
#[derive(Default)]
struct Group {
    entries: Vec<Named>,
    /// All there were, also those past MAX_KEPT.
    all: usize,
}

/// An entry of the image, and what became of it.
struct Named {
    what: &'static str,
    path: String,
    why: String,
}

impl Named {
    fn new(what: &'static str, path: &str, why: impl Display) -> Self {
        Named {
            what,
            path: path.to_owned(),
            why: why.to_string(),
        }
    }

    fn bytes(&self) -> usize {
        size_of::<Named>() + self.path.len() + self.why.len()
    }
}

impl Kept {
    fn add(&mut self, group: usize, named: Named) {
        let (first, later) = self.groups.split_at_mut(group + 1);
        for g in later.iter_mut().rev() {
            while self.bytes + named.bytes() > MAX_KEPT {
                let Some(last) = g.entries.pop() else {
                    break;
                };
                self.bytes -= last.bytes();
            }
        }
        first[group].add(named, &mut self.bytes);
    }

    fn is_empty(&self) -> bool {
        self.groups.iter().all(|g| g.all == 0)
    }

    /// What is kept, in the order of the list.
    fn entries(&self) -> impl Iterator<Item = &Named> {
        self.groups.iter().flat_map(|g| &g.entries)
    }

    /// The list, a line each, after what is to be said @first.
    fn text(&self, first: Option<&str>) -> String {
        let mut text = first.map_or(String::new(), |s| format!("{s}\n"));
        for e in self.entries() {
            text += &match e.what {
                NEW_NAME => format!("{NEW_NAME}: {} -> {}\n", e.path, e.why),
                what => format!("{what}: {}: {}\n", e.path, e.why),
            };
        }
        let [lost, unverified, renamed, unsupported, different, there] =
            self.groups.each_ref().map(Group::left_out);
        let there = different + there;
        let more = lost + unverified + renamed + unsupported + there;
        if more != 0 {
            text += &format!(
                "... and {more} more ({lost} not read or not written, {unverified} not checked, \
                 {renamed} with another name, {unsupported} not supported, {there} there already): this list ends at {MAX_KEPT} bytes\n"
            );
        }
        text
    }
}

impl Group {
    /// Once one is left out all after it are: the list says where it ends.
    fn add(&mut self, named: Named, bytes: &mut usize) {
        let with = *bytes + named.bytes();
        if with <= MAX_KEPT && self.left_out() == 0 {
            *bytes = with;
            self.entries.push(named);
        }
        self.all += 1;
    }

    fn left_out(&self) -> usize {
        self.all - self.entries.len()
    }
}

impl<'a> Report<'a> {
    pub fn new(err: &'a mut dyn Write) -> Self {
        Report {
            err,
            unread: 0,
            folders: 0,
            parts: 0,
            unchecked: 0,
            unchecked_folders: 0,
            unwritten: 0,
            names: 0,
            renamed: 0,
            renamed_folders: 0,
            unsupported: 0,
            there: 0,
            differ: 0,
            other_kind: 0,
            kept: None,
            ending: None,
        }
    }

    /// Keep what is named from here on for ended().
    pub fn keep(&mut self) {
        self.kept = Some(Kept::default());
    }

    /// @line on stderr. With stderr gone there is nobody to tell.
    pub fn say(&mut self, line: impl Display) {
        let _ = writeln!(self.err, "bcm: {line}");
    }

    /// What is known of the image before anything of it is read, for a command that can
    /// run for hours: end() says it again, with what the reads found.
    pub fn begin(&mut self, damage: Option<Damage>, notes: Notes) {
        self.notes(notes, damage.is_some());
        for line in damage.iter().flat_map(|d| d.lines(None)) {
            self.say(line);
        }
    }

    /// @path of the image cannot be read, or not whole.
    pub fn unread(&mut self, path: &str, why: impl Display) {
        self.unread += 1;
        self.name("not read", self.unread, path, why);
    }

    /// The file @path of the image is damaged, and what could be read of it was @kept or not.
    pub fn damaged_file(&mut self, path: &str, kept: bool, why: impl Display) {
        self.parts += u64::from(kept);
        self.unread(path, why);
    }

    /// Nobody can check the file or link @path of the image, given or left out: the end says
    /// how many there are, and only the list of an export names them.
    pub fn unchecked(&mut self, path: &str, why: impl Display) {
        self.unchecked += 1;
        self.list(UNVERIFIED, "not checked", path, why);
    }

    /// The same of the directory @path.
    pub fn unchecked_folder(&mut self, path: &str, why: impl Display) {
        self.unchecked_folders += 1;
        self.list(UNVERIFIED, "folder not checked", path, why);
    }

    fn list(&mut self, group: usize, what: &'static str, path: &str, why: impl Display) {
        if let Some(kept) = &mut self.kept {
            kept.add(group, Named::new(what, path, why));
        }
    }

    /// @path of the image was not written to the host, or not whole.
    pub fn unwritten(&mut self, path: &str, why: impl Display) {
        self.unwritten += 1;
        self.name("not written", self.unwritten, path, why);
    }

    /// The host cannot hold @path of the image under its name, or cannot give it whole.
    pub fn refused_name(&mut self, path: &str, why: impl Display) {
        self.names += 1;
        self.left_out(path, why);
    }

    /// The entry @path of the image, a @folder or not, is @new in the target: no error. The end
    /// says how many there are, and only the list names them.
    pub fn renamed(&mut self, path: &str, new: &str, folder: bool) {
        match folder {
            true => self.renamed_folders += 1,
            false => self.renamed += 1,
        }
        self.list(RENAMED, NEW_NAME, path, new);
    }

    /// @path of the image is of a kind that is not exported: no error. The end says how many
    /// there are, and only the list names them.
    pub fn unsupported(&mut self, path: &str, why: impl Display) {
        self.unsupported += 1;
        self.list(UNSUPPORTED, "not supported", path, why);
    }

    /// The file or link @path of the image was in the target already, and has @another size or
    /// date there: no error. The end says how many there are, and only the list names them.
    pub fn there(&mut self, path: &str, another: Option<&str>) {
        self.there += 1;
        self.differ += u64::from(another.is_some());
        let (group, why) = match another {
            None => (THERE, "left as it is".into()),
            Some(what) => (
                DIFFERENT,
                format!("left as it is; it has a different {what}"),
            ),
        };
        self.list(group, "there already", path, why);
    }

    /// @path of the image is not in the target, as something of another kind has its name.
    pub fn other_kind(&mut self, path: &str, why: impl Display) {
        self.other_kind += 1;
        self.left_out(path, why);
    }

    fn left_out(&mut self, path: &str, why: impl Display) {
        self.name("left out", self.names + self.other_kind, path, why);
    }

    fn name(&mut self, what: &'static str, nth: u64, path: &str, why: impl Display) {
        let named = Named::new(what, path, why);
        self.first_ones(nth, &named);
        if let Some(kept) = &mut self.kept {
            kept.add(LOST, named);
        }
    }

    /// @named, the @nth of its kind, said if it is one of the first.
    fn first_ones(&mut self, nth: u64, named: &Named) {
        if nth <= MAX_NAMED {
            self.say_named(named);
        } else if nth == MAX_NAMED + 1 {
            let what = named.what;
            self.say(format_args!("{what}: more, only counted from here on"));
        }
    }

    fn say_named(&mut self, e: &Named) {
        let path = shorten(e.path.clone());
        self.say(format_args!("{}: {path}: {}", e.what, e.why));
    }

    /// An export came to its end, or to the path @stopped, with these @good files.
    /// If something was lost or left out, all that was named since keep() goes to a list,
    /// which @write_list makes of its text; it gives the list's name.
    pub fn ended(
        &mut self,
        good: Good,
        rescue: bool,
        stopped: Option<String>,
        details: Option<String>,
        write_list: impl FnOnce(&str) -> Result<String>,
    ) {
        let kept = self.kept.take().unwrap_or_default();
        let list = (!kept.is_empty()).then(|| {
            let stop = stopped.as_ref().map(|path| {
                format!(
                    "The export stopped at {path}: what comes after it is not listed; \
                     links come last."
                )
            });
            let details = details.map(|d| format!("Damaged parts of the index: {d}"));
            let first: Vec<_> = stop.into_iter().chain(details).collect();
            let first = (!first.is_empty()).then(|| first.join("\n"));
            write_list(&kept.text(first.as_deref())).map_err(|e| e.msg)
        });
        self.ending = Some(Ending {
            good,
            unsupported: self.unsupported,
            there: self.there,
            differ: self.differ,
            other_kind: self.other_kind,
            unchecked: self.unchecked,
            damaged: self.unread - self.folders,
            parts: self.parts,
            folders: self.folders,
            unwritten: self.unwritten,
            names: self.names,
            renamed: self.renamed,
            renamed_folders: self.renamed_folders,
            list,
            stopped: stopped.map(shorten),
            damage: Vec::new(),
            nothing: false,
            rescue,
        });
    }

    /// An export came to nothing: what it was to copy could not be read, or not found.
    /// Of the latter end() says so only if the damage can be why.
    pub fn nothing_copied(&mut self) {
        self.ending = Some(Ending {
            nothing: true,
            ..Ending::default()
        });
    }

    /// Whether something of the image could not be read, or not be trusted.
    pub fn any_unread(&self) -> bool {
        self.unread != 0 || self.unchecked != 0 || self.unchecked_folders != 0
    }

    /// What reading @path gave; an entry the image does not give is noted, for
    /// the command to go on with the next one. Any other error ends it.
    pub fn past_unread(&mut self, path: &str, r: Result<()>, folder: bool) -> Result<()> {
        match r {
            Err(e) if e.class == Class::Read => {
                self.folders += u64::from(folder);
                match self.kept {
                    Some(_) => self.unread(path, format_args!("unreadable: {e}")),
                    None => self.unread(path, e),
                }
                Ok(())
            }
            r => r,
        }
    }

    /// What there is to say of an image, @damaged or not. Without its disks the damage
    /// says so itself.
    fn notes(&mut self, notes: Notes, damaged: bool) {
        if notes.cut_off {
            self.say(CUT_OFF);
        }
        if notes.marked {
            self.say(MARKED);
        }
        if damaged {
            return;
        }
        if let Some(missing) = notes.missing {
            self.say(missing);
        }
    }

    /// The end of a command that came to @done on an image with @damage and
    /// @notes. All there is to say is said,
    /// but for the last, which is its error; its class is that of @done, else
    /// of what was not written, else of what was not read, else of a name.
    pub fn end(&mut self, done: Result<()>, damage: Option<Damage>, notes: Notes) -> Result<()> {
        if done.as_ref().is_err_and(|e| e.class == Class::NotFound) {
            self.ending = None;
        }
        self.notes(notes, damage.is_some());
        let class = match &done {
            Err(e) => Some(e.class),
            Ok(()) if self.unwritten != 0 => Some(Class::HostIo),
            Ok(()) if self.any_unread() || damage.is_some() => Some(Class::Read),
            Ok(()) if self.names + self.other_kind != 0 => Some(Class::Name),
            Ok(()) => None,
        };
        let state = damage.as_ref().map_or(State::Healthy, Damage::state);
        // a rescue of damaged files alone leaves them out
        let (left, there) = match &self.ending {
            Some(e) => (e.good.unchecked, e.good.unchecked_there),
            None => (self.unchecked, 0),
        };
        let files: Vec<_> = [
            (
                self.unchecked - left - there,
                "file was copied that could not be checked",
                "files were copied that could not be checked",
            ),
            (
                there,
                "file that was there already could not be checked",
                "files that were there already could not be checked",
            ),
            (
                left,
                "file could not be checked",
                "files could not be checked",
            ),
        ]
        .into_iter()
        .filter(|&(n, ..)| n != 0)
        .map(|(n, one, many)| count(n, one, many))
        .collect();
        let files = files.join(". ");
        let files = (!files.is_empty()).then_some(&*files);
        let damage = match damage {
            Some(damage) => damage.lines(files),
            None if self.unchecked + self.unchecked_folders != 0 => {
                vec![index_damaged(files, false)]
            }
            None => Vec::new(),
        };
        let mut words = Vec::new();
        if let Some(mut ending) = self.ending.take() {
            ending.damage = damage;
            let why = done.err().map_or(String::new(), |e| e.msg);
            words.push(ending.text(state, &why));
        } else {
            if self.unread != 0 {
                words.push(format!(
                    "not read, in all: {}. What is in an unreadable directory is not counted.",
                    self.unread
                ));
            }
            if self.names != 0 {
                words.push(format!("left out, in all: {}", self.names));
            }
            words.extend(damage);
            words.extend(done.err().map(|e| e.msg));
        }
        let last = match class {
            Some(_) => words.pop(),
            None => None,
        };
        for w in words {
            self.say(w);
        }
        class.map_or(Ok(()), |c| Err(Error::new(c, last.unwrap_or_default())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(done: Result<()>, damage: bool, unread: bool) -> (Result<()>, String) {
        let mut err = Vec::new();
        let mut report = Report::new(&mut err);
        if unread {
            report.unread("/f", "EIO");
        }
        let r = report.end(
            done,
            damage.then(|| Damage::of_btrees(&["extents"])),
            Notes::default(),
        );
        (r, String::from_utf8_lossy(&err).into_owned())
    }

    #[test]
    fn a_long_command_says_what_is_known_before_it_begins() {
        let begin = |damage, cut_off| {
            let mut err = Vec::new();
            let notes = Notes {
                cut_off,
                ..Notes::default()
            };
            Report::new(&mut err).begin(damage, notes);
            String::from_utf8(err).unwrap()
        };
        assert_eq!(begin(None, false), "");
        let said = begin(None, true);
        assert_eq!(said, format!("bcm: {CUT_OFF}\n"));
        let said = begin(Some(Damage::of_btrees(&["snapshots"])), false);
        assert!(
            said.starts_with("bcm: Part of the disk's index is damaged"),
            "{said}"
        );
    }

    #[test]
    fn a_damaged_image_never_ends_well() {
        assert_eq!(end(Ok(()), false, false), (Ok(()), String::new()));
        let (r, said) = end(Ok(()), true, false);
        let e = r.unwrap_err();
        assert_eq!(e.class, Class::Read);
        assert_eq!(e.msg, "Part of the disk's index is damaged.");
        assert!(said.is_empty(), "run() says the error");

        let missing = || Error::new(Class::NotFound, "/a: no such file or directory");
        let (r, said) = end(Err(missing()), true, false);
        let e = r.unwrap_err();
        assert_eq!(e, missing());
        assert!(said.starts_with("bcm: Part of the disk's index is damaged"));
    }

    #[test]
    fn a_name_not_found_is_just_that_whatever_the_image() {
        let missing = || Error::new(Class::NotFound, "/a: no such file or directory");
        for export in [false, true] {
            for damage in [None, Some(Damage::of_btrees(&["dirents"]))] {
                let mut err = Vec::new();
                let mut report = Report::new(&mut err);
                if export {
                    report.nothing_copied();
                }
                let r = report.end(Err(missing()), damage, Notes::default());
                assert_eq!(r, Err(missing()));
            }
        }
        let other = Error::new(Class::HostIo, "standard output: full");
        let (r, _) = end(Err(other), true, false);
        assert_eq!(r.unwrap_err().class, Class::HostIo);
    }

    #[test]
    fn files_that_nobody_can_check_are_an_error_said_once() {
        for (export, want) in [
            (true, "1 file was copied that could not be checked."),
            (false, "1 file could not be checked."),
        ] {
            let mut err = Vec::new();
            let mut report = Report::new(&mut err);
            report.keep();
            report.unchecked("/f", "inodes");
            report.unchecked_folder("/d", "inodes");
            if export {
                let details = Some("btrees: inodes".into());
                report.ended(GOOD, false, None, details, |text| {
                    assert!(text.starts_with("Damaged parts of the index: btrees: inodes\n"));
                    assert!(text.contains("not checked: /f: inodes\nfolder not checked: /d: "));
                    Ok("list".into())
                });
            }
            let e = report.end(Ok(()), None, Notes::default()).unwrap_err();
            assert_eq!(e.class, Class::Read);
            let want = format!("Part of the disk's index is damaged. {want}");
            assert!(e.msg.ends_with(&want), "{}", e.msg);
            assert!(err.is_empty());
        }
    }

    const GOOD: Good = Good {
        copied: 3,
        links: 0,
        left_out: 0,
        absent: 0,
        unchecked: 0,
        unchecked_there: 0,
    };

    /// An export's list, and all it said, that met what @met notes.
    fn listed(met: impl FnOnce(&mut Report<'_>)) -> (String, String) {
        let mut err = Vec::new();
        let mut report = Report::new(&mut err);
        report.keep();
        met(&mut report);
        let mut text = String::new();
        report.ended(GOOD, false, None, None, |t| {
            text = t.into();
            Ok("list".into())
        });
        report.end(Ok(()), None, Notes::default()).unwrap_err();
        (text, String::from_utf8(err).unwrap())
    }

    #[test]
    fn r3_an_export_s_own_words_come_last_whichever_code_wins() {
        let mut err = Vec::new();
        let mut report = Report::new(&mut err);
        report.keep();
        report.unwritten("/f", "refused");
        report.ended(GOOD, false, None, None, |_| Ok("list".into()));
        let e = report
            .end(
                Ok(()),
                Some(Damage::of_btrees(&["inodes"])),
                Notes::default(),
            )
            .unwrap_err();
        assert_eq!(e.class, Class::HostIo);
        assert_eq!(
            e.msg,
            "Export finished with errors.\n  3 files copied\n  \
             1 problem with writing to the target\n  (list: list)\n\
             Part of the disk's index is damaged, and files may be missing."
        );
        let said = String::from_utf8(err).unwrap();
        assert_eq!(said, "bcm: not written: /f: refused\n");
    }

    #[test]
    fn a_list_past_its_size_says_where_it_ends() {
        let path = format!("/{}", "p".repeat(MAX_KEPT / 200));
        let (text, said) = listed(|report| (0..300).for_each(|_| report.unread(&path, "EIO")));
        let listed = text.lines().count() - 1;
        assert!((190..200).contains(&listed), "{listed}");
        assert!(text.len() <= MAX_KEPT + 100);
        let last = format!(
            "... and {0} more ({0} not read or not written, 0 not checked, 0 with \
             another name, 0 not supported, 0 there already): \
             this list ends at 16777216 bytes",
            300 - listed
        );
        assert_eq!(text.lines().last(), Some(last.as_str()));
        assert!(said.len() < 150 * 1200, "{}", said.len());
    }

    #[test]
    fn what_is_not_supported_takes_no_place_in_the_list_from_what_was_lost() {
        let path = |of: &str| format!("/{of}{}", "p".repeat(MAX_KEPT / 200));
        let (text, _) = listed(|report| {
            for _ in 0..300 {
                report.unsupported(&path("link"), "a symlink");
            }
            for _ in 0..50 {
                report.unread(&path("lost"), "EIO");
                report.unwritten(&path("lost"), "refused");
            }
            report.unsupported("/short", "a symlink");
        });
        let kinds: Vec<_> = text
            .lines()
            .map(|l| l.split(": ").next().unwrap())
            .collect();
        let lost = ["not read", "not written"].repeat(50);
        assert_eq!(kinds[..100], lost);
        let links = kinds.len() - 101;
        assert!((90..100).contains(&links), "{links}");
        assert!(
            kinds[100..100 + links]
                .iter()
                .all(|k| *k == "not supported")
        );
        assert!(text.len() <= MAX_KEPT + 200);
        let last = format!(
            "... and {0} more (0 not read or not written, 0 not checked, 0 with \
             another name, {0} not supported, 0 there already): \
             this list ends at 16777216 bytes",
            301 - links
        );
        assert_eq!(text.lines().last(), Some(last.as_str()));
    }

    #[test]
    fn what_was_there_comes_last_in_the_list_first_what_differs() {
        let path = |of: &str| format!("/{of}{}", "p".repeat(MAX_KEPT / 200));
        let (text, said) = listed(|report| {
            for _ in 0..300 {
                report.there(&path("there"), None);
            }
            report.there("/other", Some("size"));
            report.other_kind("/kind", "it is a link");
            report.unsupported("/pipe", "a special file");
            report.unread("/lost", "EIO");
        });
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(
            lines[..4],
            [
                "left out: /kind: it is a link",
                "not read: /lost: EIO",
                "not supported: /pipe: a special file",
                "there already: /other: left as it is; it has a different size",
            ]
        );
        assert!(lines[4].starts_with("there already: /there"));
        assert!(lines[4].ends_with("p: left as it is"));
        let left_out = 300 - (lines.len() - 5);
        let more = format!(" 0 not supported, {left_out} there already): this list ends at ");
        assert!(lines.last().unwrap().contains(&more));
        assert!(!said.contains("there already"), "{said}");
    }

    #[test]
    fn r3_damaged_files_come_first_in_the_list_and_are_counted_apart() {
        let (text, said) = listed(|report| {
            for _ in 0..150 {
                report.unchecked("/fine", "extents");
            }
            report.damaged_file("/bad", false, "EIO");
        });
        assert_eq!(text.lines().next(), Some("not read: /bad: EIO"));
        assert_eq!(
            text.lines()
                .filter(|l| *l == "not checked: /fine: extents")
                .count(),
            150
        );
        assert!(!said.contains("/fine"), "{said}");
        assert!(said.contains("bcm: not read: /bad: EIO\n"));

        // and get their room from the others
        let path = |of: &str| format!("/{of}{}", "p".repeat(MAX_KEPT / 200));
        let (text, _) = listed(|report| {
            for _ in 0..300 {
                report.unchecked(&path("fine"), "extents");
            }
            report.unread(&path("lost"), "EIO");
        });
        assert!(text.starts_with("not read: /lost"));
        assert!(text.len() <= MAX_KEPT + 200);
    }

    #[test]
    fn what_was_not_read_is_counted_before_the_damage_is_said() {
        let (r, said) = end(Ok(()), true, true);
        assert!(
            r.unwrap_err()
                .msg
                .starts_with("Part of the disk's index is damaged")
        );
        assert!(said.starts_with("bcm: not read: /f: EIO\nbcm: not read, in all: 1."));
        assert_eq!(said.lines().count(), 2);
    }

    #[test]
    fn an_export_without_a_disk_says_so_once_and_not_that_files_are_damaged() {
        let mut err = Vec::new();
        let mut report = Report::new(&mut err);
        report.keep();
        report.damaged_file("/f", false, "EIO");
        report.ended(GOOD, false, None, None, |_| Ok("bcm-skipped.txt".into()));
        let e = report
            .end(
                Ok(()),
                Some(Damage::of_a_missing_device()),
                Notes::default(),
            )
            .unwrap_err();
        assert_eq!(e.class, Class::Read);
        assert_eq!(e.msg.matches("missing").count(), 1, "{}", e.msg);
        assert!(!e.msg.contains("damaged") && !e.msg.contains("--rescue"));
        assert_eq!(String::from_utf8(err).unwrap(), "bcm: not read: /f: EIO\n");
    }

    #[test]
    fn a_missing_disk_is_said_without_any_other_error() {
        for damaged in [false, true] {
            let mut err = Vec::new();
            let damage = damaged.then(Damage::of_a_missing_device);
            let notes = Notes {
                missing: Some("note: one is missing".into()),
                ..Notes::default()
            };
            let r = Report::new(&mut err).end(Ok(()), damage, notes);
            assert_eq!(r.is_err(), damaged);
            let said = String::from_utf8(err).unwrap();
            // the error says what to do
            let want = if damaged {
                "bcm: a device of this filesystem is missing (1 of 2 found): files may be missing \
                 or wrong. What was read is still there.\n"
            } else {
                "bcm: note: one is missing\n"
            };
            assert_eq!(said, want);
        }
    }

    #[test]
    fn a_disk_not_removed_safely_and_a_mark_are_a_line_each_and_no_error() {
        let lines = format!("bcm: {CUT_OFF}\nbcm: {MARKED}\n");
        for damaged in [false, true] {
            for export in [false, true] {
                let mut err = Vec::new();
                let mut report = Report::new(&mut err);
                if export {
                    report.keep();
                    report.ended(GOOD, false, None, None, |_| Ok("list".into()));
                }
                let damage = damaged.then(|| Damage::of_btrees(&["inodes"]));
                let notes = Notes {
                    cut_off: true,
                    marked: true,
                    ..Notes::default()
                };
                assert_eq!(report.end(Ok(()), damage, notes).is_ok(), !damaged);
                let said = String::from_utf8(err).unwrap();
                let last = "bcm: Export finished. 3 files copied.\n";
                let last = if export && !damaged { last } else { "" };
                assert_eq!(said, format!("{lines}{last}"));
            }
        }
    }

    #[test]
    fn r1_an_older_state_never_ends_well() {
        const OLDER: &str = "The newest changes on this disk are damaged and were left out.";
        let damage = || Some(Damage::of_an_older_state());
        let mut err = Vec::new();
        let r = Report::new(&mut err).end(Ok(()), damage(), Notes::default());
        assert_eq!(r, Err(Error::new(Class::Read, OLDER)));

        for rescue in [false, true] {
            let mut report = Report::new(&mut err);
            report.keep();
            report.ended(GOOD, rescue, None, None, |_| Ok("list".into()));
            let r = report.end(Ok(()), damage(), Notes::default());
            let said = format!("Export finished with errors.\n  3 files copied\n{OLDER}");
            assert_eq!(r, Err(Error::new(Class::Read, said)));
        }
        assert!(err.is_empty());
    }

    #[test]
    fn only_what_the_image_does_not_give_is_gone_past() {
        let mut err = Vec::new();
        let mut report = Report::new(&mut err);
        let full = || Err(Error::new(Class::HostIo, "standard output: full"));
        assert_eq!(report.past_unread("/f", full(), false), full());
        assert_eq!(report.end(Ok(()), None, Notes::default()), Ok(()));
        assert!(err.is_empty());
    }
}
