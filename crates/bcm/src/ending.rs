// SPDX-License-Identifier: GPL-2.0
//! The last words of an export: short, with numbers instead of names. Each
//! entry was named when it was met, and is in the list.

use crate::damage::{State, give_all};

/// The good files and links of an export: those left out were not asked for.
#[derive(Default, Clone, Copy)]
pub struct Good {
    pub copied: u64,
    pub links: u64,
    pub left_out: u64,
    /// Those of them that are not in the target from an export before either.
    pub absent: u64,
    /// And those left out that nobody can check, which are none of the good ones.
    pub unchecked: u64,
    /// Files and links that the target had already and that nobody can check.
    pub unchecked_there: u64,
}

/// What an export came to.
#[derive(Default)]
pub struct Ending {
    pub good: Good,
    /// Files and links left out, as the target had one of their name.
    pub there: u64,
    /// Those of them that have a size or a date there that is not the image's.
    pub differ: u64,
    /// Entries left out, as something of another kind has their name in the target.
    pub other_kind: u64,
    /// Special files.
    pub unsupported: u64,
    /// Files that the image does not give, or not whole.
    pub damaged: u64,
    /// Those of them of which a part was kept.
    pub parts: u64,
    /// Files and links that nobody can check, as the index is damaged: copied, there already
    /// or left out.
    pub unchecked: u64,
    /// What there is to say of the damage of the image, a line each.
    pub damage: Vec<String>,
    /// Directories that could not be read to their end.
    pub folders: u64,
    /// What the target did not take, or not as it should.
    pub unwritten: u64,
    /// Entries left out because the target does not take their names, nor others for them.
    pub names: u64,
    /// Files and links that have another name in the target.
    pub renamed: u64,
    /// And directories.
    pub renamed_folders: u64,
    /// The name of the list of all that is not there, or why there is none.
    pub list: Option<Result<String, String>>,
    /// Where it stopped early.
    pub stopped: Option<String>,
    /// What was to be exported could not be read at all.
    pub nothing: bool,
    pub rescue: bool,
}

/// @n of something: @one, or @many.
pub fn count(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// How many there are of a kind, and what one and what many are called.
type Kind = (u64, &'static str, &'static str);

impl Ending {
    fn any_lost(&self) -> bool {
        self.damaged + self.folders + self.unwritten + self.names + self.other_kind != 0
    }

    /// The first line of it.
    fn headline(&self, state: State, why: &str, copied: &str) -> String {
        match (&self.stopped, state) {
            _ if self.nothing => format!("Export finished, but nothing was copied: {why}"),
            (Some(path), _) => {
                format!(
                    "Export stopped at {path}: {why}. What comes after it was not copied; links come last."
                )
            }
            (None, State::DiskMissing(given, disks)) => format!(
                "Export finished, but a disk of this file system is missing ({given} of {disks} \
                 given)."
            ),
            (None, State::Damaged) => "Export finished with errors.".into(),
            (None, _) if self.any_lost() || !self.damage.is_empty() => {
                "Export finished with errors.".into()
            }
            (None, _) if self.good.absent != 0 => {
                "Export finished. No damaged files, but some good ones are not here yet.".into()
            }
            (None, _) if self.good.left_out != 0 => {
                "Export finished. There is nothing to rescue.".into()
            }
            (None, _) => format!("Export finished. {copied}."),
        }
    }

    /// It in words, of an image in this @state. @why is what stopped it.
    pub fn text(&self, state: State, why: &str) -> String {
        let copied = count(self.good.copied, "file copied", "files copied");
        let mut text = self.headline(state, why, &copied);
        let early = self.nothing || self.stopped.is_some();
        if let (true, State::DiskMissing(given, disks)) = (early, state) {
            text +=
                &format!("\n  a disk of this file system is missing ({given} of {disks} given)");
        }
        let whole = !early && state == State::Healthy && !self.any_lost() && self.damage.is_empty();
        if !whole && self.good.copied != 0 {
            text += &format!("\n  {copied}");
        }
        if self.good.links != 0 {
            text += &format!(
                "\n  {}",
                count(self.good.links, "link copied", "links copied")
            );
        }
        let disk_missing = matches!(state, State::DiskMissing(..));
        self.lost(disk_missing, &mut text);
        if self.good.left_out != 0 {
            let files = "good files left out: --rescue --all copies them too";
            text += "\n  ";
            text += &count(
                self.good.left_out,
                "good file left out: --rescue --all copies it too",
                files,
            );
        }
        if self.good.absent != 0 {
            text += "\n  ";
            text += &count(
                self.good.absent,
                "of these is not in this folder from an export before",
                "of these are not in this folder from an export before",
            );
        }
        for (n, one, many) in [
            (
                self.renamed,
                "file has another name here than on the disk",
                "files have another name here than on the disk",
            ),
            (
                self.renamed_folders,
                "folder has another name here than on the disk",
                "folders have another name here than on the disk",
            ),
        ] {
            if n != 0 {
                text += &format!("\n  {}", count(n, one, many));
            }
        }
        self.there(&mut text);
        if self.unsupported != 0 {
            text += "\n  ";
            text += &count(
                self.unsupported,
                "special file (a pipe, socket or device) left out",
                "special files (pipes, sockets, devices) left out",
            );
        }
        match &self.list {
            Some(Ok(name)) => text += &format!("\n  (list: {name})"),
            Some(Err(why)) => {
                text += &format!("\n  (the list of them could not be written: {why})");
            }
            None => {}
        }
        if disk_missing {
            text += &format!("\n{} Then export again into an empty folder.", give_all());
            return text;
        }
        for line in &self.damage {
            text += &format!("\n{line}");
        }
        let skipped = self.damaged - self.parts;
        if skipped != 0 && !self.rescue {
            let files = if skipped == 1 { "file" } else { "files" };
            text += &format!(
                "\nTo save what can be read of the skipped {files}, run it again with --rescue."
            );
        }
        text
    }

    /// What the target had already.
    fn there(&self, text: &mut String) {
        if self.there != 0 {
            *text += "\n  ";
            *text += &count(
                self.there,
                "file was there already and was left as it is",
                "files were there already and were left as they are",
            );
        }
        *text += &match (self.there, self.differ) {
            (_, 0) => String::new(),
            (1, _) => ". It has a different size or date.".into(),
            (_, 1) => ". 1 of them has a different size or date.".into(),
            (_, n) => format!(". {n} of them have a different size or date."),
        };
        if self.other_kind != 0 {
            *text += "\n  ";
            *text += &count(
                self.other_kind,
                "entry left out with all in it: something of another kind has its name in the \
                 target",
                "entries left out with all in them: something of another kind has their names in \
                 the target",
            );
        }
    }

    /// A line for each kind of what is not there, or not known to be good. With a
    /// @disk_missing nobody can tell what is damaged and what is only there.
    fn lost(&self, disk_missing: bool, text: &mut String) {
        let kinds = match disk_missing {
            true => self.without_a_disk(),
            false => self.damaged_kinds(),
        };
        for (n, one, many) in kinds.into_iter().chain(self.other_kinds()) {
            if n != 0 {
                *text += &format!("\n  {}", count(n, one, many));
            }
        }
    }

    fn without_a_disk(&self) -> Vec<Kind> {
        vec![
            (
                self.parts,
                "file saved as NAME.incomplete, as far as it can be read",
                "files saved as NAME.incomplete, as far as they can be read",
            ),
            (
                self.damaged - self.parts,
                "file skipped that cannot be read",
                "files skipped that cannot be read",
            ),
            (
                self.unchecked - self.good.unchecked - self.good.unchecked_there,
                "file copied that could not be checked",
                "files copied that could not be checked",
            ),
            (
                self.good.unchecked_there,
                "file that was there already could not be checked",
                "files that were there already could not be checked",
            ),
            (
                self.good.unchecked,
                "file left out that could not be checked",
                "files left out that could not be checked",
            ),
        ]
    }

    fn damaged_kinds(&self) -> Vec<Kind> {
        vec![
            (
                self.parts,
                "damaged file saved as NAME.incomplete, as far as it can be read",
                "damaged files saved as NAME.incomplete, as far as they can be read",
            ),
            (
                self.damaged - self.parts,
                "damaged file skipped",
                "damaged files skipped",
            ),
        ]
    }

    fn other_kinds(&self) -> [Kind; 3] {
        [
            (
                self.folders,
                "folder that could not be read to its end",
                "folders that could not be read to their end",
            ),
            (
                self.unwritten,
                "problem with writing to the target",
                "problems with writing to the target",
            ),
            (
                self.names,
                "entry left out with all in it: the target does not take its name, or its link",
                "entries left out with all in them: the target does not take their names, or their \
                 links",
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copied(copied: u64) -> Good {
        Good {
            copied,
            ..Good::default()
        }
    }

    fn listed() -> Option<Result<String, String>> {
        Some(Ok("bcm-skipped.txt".into()))
    }

    #[test]
    fn r1_r3_a_damaged_image_ends_with_numbers_and_what_to_do() {
        let end = Ending {
            good: copied(1195),
            damaged: 5,
            list: listed(),
            ..Ending::default()
        };
        assert_eq!(
            end.text(State::Damaged, ""),
            "Export finished with errors.\n  \
             1195 files copied\n  \
             5 damaged files skipped\n  \
             (list: bcm-skipped.txt)\n\
             To save what can be read of the skipped files, run it again with --rescue."
        );
        let one = Ending {
            good: copied(1),
            damaged: 1,
            ..end
        };
        assert_eq!(
            one.text(State::Healthy, ""),
            "Export finished with errors.\n  \
             1 file copied\n  \
             1 damaged file skipped\n  \
             (list: bcm-skipped.txt)\n\
             To save what can be read of the skipped file, run it again with --rescue."
        );
    }

    #[test]
    fn r4_a_rescue_tells_the_parts_from_what_is_lost() {
        let end = Ending {
            damaged: 7,
            parts: 5,
            list: listed(),
            rescue: true,
            ..Ending::default()
        };
        assert_eq!(
            end.text(State::Damaged, ""),
            "Export finished with errors.\n  \
             5 damaged files saved as NAME.incomplete, as far as they can be read\n  \
             2 damaged files skipped\n  \
             (list: bcm-skipped.txt)"
        );
    }

    #[test]
    fn files_that_nobody_can_check_are_copied_and_said_once() {
        let end = Ending {
            good: copied(1195),
            damaged: 3,
            unchecked: 312,
            damage: vec!["Part of the disk's index is damaged.".into()],
            list: listed(),
            ..Ending::default()
        };
        for state in [State::Damaged, State::Healthy] {
            assert_eq!(
                end.text(state, ""),
                "Export finished with errors.\n  \
                 1195 files copied\n  \
                 3 damaged files skipped\n  \
                 (list: bcm-skipped.txt)\n\
                 Part of the disk's index is damaged.\n\
                 To save what can be read of the skipped files, run it again with --rescue."
            );
        }
        let only = Ending { damaged: 0, ..end };
        let said = only.text(State::Healthy, "");
        assert!(said.starts_with("Export finished with errors."), "{said}");
        assert!(!said.contains("--rescue"), "{said}");
    }

    #[test]
    fn a_rescue_counts_the_good_files_it_leaves_out() {
        let mut end = Ending {
            damaged: 5,
            parts: 5,
            good: Good {
                left_out: 1195,
                ..Good::default()
            },
            rescue: true,
            ..Ending::default()
        };
        assert_eq!(
            end.text(State::Damaged, ""),
            "Export finished with errors.\n  \
             5 damaged files saved as NAME.incomplete, as far as they can be read\n  \
             1195 good files left out: --rescue --all copies them too"
        );
        (end.damaged, end.parts, end.good.left_out) = (0, 0, 1);
        assert_eq!(
            end.text(State::Healthy, ""),
            "Export finished. There is nothing to rescue.\n  \
             1 good file left out: --rescue --all copies it too"
        );
        (end.good.left_out, end.good.absent) = (3, 2);
        assert_eq!(
            end.text(State::Healthy, ""),
            "Export finished. No damaged files, but some good ones are not here yet.\n  \
             3 good files left out: --rescue --all copies them too\n  \
             2 of these are not in this folder from an export before"
        );
    }

    #[test]
    fn r1_damage_is_said_though_no_file_shows_it() {
        let end = Ending {
            good: copied(2),
            ..Ending::default()
        };
        assert_eq!(
            end.text(State::Damaged, ""),
            "Export finished with errors.\n  2 files copied"
        );
    }

    #[test]
    fn an_intact_image_ends_with_one_line() {
        let mut end = Ending {
            good: copied(1200),
            ..Ending::default()
        };
        assert_eq!(
            end.text(State::Healthy, ""),
            "Export finished. 1200 files copied."
        );
        end.unsupported = 1;
        assert_eq!(
            end.text(State::Healthy, ""),
            "Export finished. 1200 files copied.\n  \
             1 special file (a pipe, socket or device) left out"
        );
    }

    #[test]
    fn what_was_there_is_counted_apart_from_what_was_copied() {
        let end = |there, differ| {
            let end = Ending {
                there,
                differ,
                list: listed(),
                ..Ending::default()
            };
            end.text(State::Healthy, "")
        };
        let said = |there: &str| {
            format!("Export finished. 0 files copied.\n  {there}\n  (list: bcm-skipped.txt)")
        };
        let many = "12 files were there already and were left as they are";
        let one = "1 file was there already and was left as it is";
        assert_eq!(end(12, 0), said(many));
        for (n, differ) in [(1, "1 of them has"), (2, "2 of them have")] {
            let differ = format!("{many}. {differ} a different size or date.");
            assert_eq!(end(12, n), said(&differ));
        }
        assert_eq!(end(1, 0), said(one));
        let differs = format!("{one}. It has a different size or date.");
        assert_eq!(end(1, 1), said(&differs));

        let mut end = Ending {
            damaged: 1,
            other_kind: 1,
            ..Ending::default()
        };
        let kind = "something of another kind has";
        assert_eq!(
            end.text(State::Healthy, ""),
            format!(
                "Export finished with errors.\n  \
                 1 damaged file skipped\n  \
                 1 entry left out with all in it: {kind} its name in the target\n\
                 To save what can be read of the skipped file, run it again with --rescue."
            )
        );
        (end.damaged, end.other_kind) = (0, 2);
        assert_eq!(
            end.text(State::Healthy, ""),
            format!(
                "Export finished with errors.\n  \
                 2 entries left out with all in them: {kind} their names in the target"
            )
        );
    }

    #[test]
    fn what_has_another_name_is_counted_and_no_error() {
        let end = |renamed, renamed_folders| {
            let end = Ending {
                good: copied(9),
                renamed,
                renamed_folders,
                list: listed(),
                ..Ending::default()
            };
            end.text(State::Healthy, "")
        };
        let said = |what: &str| {
            format!("Export finished. 9 files copied.\n  {what}\n  (list: bcm-skipped.txt)")
        };
        let last = "another name here than on the disk";
        assert_eq!(end(3, 0), said(&format!("3 files have {last}")));
        let both = format!("1 file has {last}\n  1 folder has {last}");
        assert_eq!(end(1, 1), said(&both));
        assert_eq!(end(0, 2), said(&format!("2 folders have {last}")));
    }

    #[test]
    fn without_a_disk_no_file_is_called_damaged() {
        let mut end = Ending {
            good: copied(3),
            damaged: 2,
            unchecked: 1,
            list: listed(),
            ..Ending::default()
        };
        let joined = if cfg!(windows) { ';' } else { ':' };
        let give = format!(
            "Give all its image files together, joined by `{joined}`. Then export again into an \
             empty folder."
        );
        let state = State::DiskMissing(1, 2);
        let first = "Export finished, but a disk of this file system is missing (1 of 2 given).";
        assert_eq!(
            end.text(state, ""),
            format!(
                "{first}\n  3 files copied\n  \
                 2 files skipped that cannot be read\n  \
                 1 file copied that could not be checked\n  \
                 (list: bcm-skipped.txt)\n{give}"
            )
        );
        end.good.unchecked = 1;
        let said = end.text(state, "");
        assert!(said.contains("\n  1 file left out that could not be checked\n"));
        assert!(!said.contains(" copied that "), "{said}");
        (end.good.unchecked, end.good.unchecked_there) = (0, 1);
        let said = end.text(state, "");
        let there = "\n  1 file that was there already could not be checked\n";
        assert!(said.contains(there), "{said}");
        assert!(!said.contains(" copied that "), "{said}");
        end.good.unchecked_there = 0;
        (end.parts, end.rescue) = (1, true);
        assert_eq!(
            end.text(state, ""),
            format!(
                "{first}\n  3 files copied\n  \
                 1 file saved as NAME.incomplete, as far as it can be read\n  \
                 1 file skipped that cannot be read\n  \
                 1 file copied that could not be checked\n  \
                 (list: bcm-skipped.txt)\n{give}"
            )
        );
        end.stopped = Some("/c".into());
        let stopped = end.text(state, "full");
        assert!(stopped.starts_with("Export stopped at /c: full."));
        assert!(stopped.contains("\n  a disk of this file system is missing (1 of 2 given)\n"));
    }

    #[test]
    fn an_export_that_could_read_nothing_says_so_whatever_the_image() {
        let end = Ending {
            nothing: true,
            ..Ending::default()
        };
        let first = "Export finished, but nothing was copied: /: EIO";
        for state in [State::Healthy, State::Damaged] {
            assert_eq!(end.text(state, "/: EIO"), first);
        }
        let said = end.text(State::DiskMissing(1, 2), "/: EIO");
        let missing = "\n  a disk of this file system is missing (1 of 2 given)\nGive all its ";
        assert!(said.starts_with(&format!("{first}{missing}")), "{said}");
    }

    #[test]
    fn an_export_that_stopped_says_where_first() {
        let end = Ending {
            good: copied(3),
            folders: 1,
            unwritten: 2,
            list: Some(Err("full".into())),
            stopped: Some("/c".into()),
            ..Ending::default()
        };
        assert_eq!(
            end.text(State::Healthy, "out/c: no space"),
            "Export stopped at /c: out/c: no space. What comes after it was not copied; links come last.\n  \
             3 files copied\n  \
             1 folder that could not be read to its end\n  \
             2 problems with writing to the target\n  \
             (the list of them could not be written: full)"
        );
    }
}
