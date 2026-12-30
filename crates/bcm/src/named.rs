// SPDX-License-Identifier: GPL-2.0
//! The names that an export gives in the target, and what it finds there: a second
//! export has to come to the same ones.

use crate::host::{Host, There};
use bcm_core::newname::Form;
use std::collections::{HashMap, HashSet};
use std::os::fd::BorrowedFd;

/// @name with small letters: near enough to how a Mac compares names to choose one
/// that no entry of the image will want.
pub fn folded(name: &[u8]) -> String {
    String::from_utf8_lossy(name).to_lowercase()
}

/// Whether @a and @b can lead to one file where neither the case counts nor how an accent is
/// written: as one character, or as a mark of its own. Without tables of all characters this
/// can say so of two names that end alike and differ in more than that, but only if one has
/// such a mark.
pub fn may_be_one(a: &[u8], b: &[u8]) -> bool {
    // accents, the parts of Korean syllables, and the marks of Japanese ones
    let mark =
        |c| matches!(c, '\u{300}'..='\u{36f}' | '\u{1100}'..='\u{11ff}' | '\u{3099}'..='\u{309a}');
    let plain_end = |name: &str| {
        let end = name.rsplit(|c: char| !c.is_ascii()).next();
        end.map_or(String::new(), str::to_owned)
    };
    let (a, b) = (folded(a), folded(b));
    a == b
        || !a.is_ascii()
            && !b.is_ascii()
            && (a.contains(mark) || b.contains(mark))
            && plain_end(&a) == plain_end(&b)
}

/// The names that the image has in a directory, exported or not.
#[derive(Default)]
pub struct Names {
    exact: HashSet<Vec<u8>>,
    folded: HashSet<String>,
}

impl Names {
    pub fn of<'a>(names: impl Iterator<Item = &'a [u8]>) -> Self {
        let mut all = Names::default();
        for name in names {
            all.exact.insert(name.to_vec());
            all.folded.insert(folded(name));
        }
        all
    }

    /// Whether one of them may be @name in the target.
    pub fn may_be(&self, name: &[u8]) -> bool {
        self.folded.contains(&folded(name))
    }

    pub fn has(&self, name: &[u8]) -> bool {
        self.exact.contains(name)
    }
}

/// The names in a directory of the target, as they are spelled there.
#[derive(Default)]
pub struct Spelled {
    exact: HashSet<Vec<u8>>,
    by_inode: HashMap<u64, Vec<Vec<u8>>>,
}

impl Spelled {
    /// Those in @dir. Without the right to read it none is known.
    pub fn new(host: &dyn Host, dir: BorrowedFd<'_>) -> Self {
        let mut all = Spelled::default();
        for (name, inode) in host.names(dir).unwrap_or_default() {
            all.add(&name, inode);
        }
        all
    }

    pub fn add(&mut self, name: &[u8], inode: u64) {
        if self.exact.insert(name.to_vec()) {
            self.by_inode.entry(inode).or_default().push(name.to_vec());
        }
    }

    pub fn has(&self, name: &[u8]) -> bool {
        self.exact.contains(name)
    }

    /// The names of @there: many if its file system gives all empty files one inode, as
    /// FAT may.
    pub fn of(&self, there: &There) -> &[Vec<u8>] {
        self.by_inode.get(&there.id.1).map_or(&[], Vec::as_slice)
    }
}

/// The names given to entries that cannot have their own. Entries and directories are
/// told by their numbers in the plan.
#[derive(Default)]
pub struct Given {
    new: HashMap<usize, Vec<u8>>,
    /// The entry that has a new name, by its directory and the name, folded().
    owners: HashMap<(usize, String), usize>,
    /// The first number that may be free, by the directory and the name with the first
    /// one: none is tried again and again, however many names come to the same one.
    next: HashMap<(usize, String), u64>,
    told: HashSet<usize>,
}

impl Given {
    /// The new name of the entry @nth, if it has one.
    pub fn name(&self, nth: usize) -> Option<&[u8]> {
        self.new.get(&nth).map(Vec::as_slice)
    }

    pub fn none(&self) -> bool {
        self.new.is_empty()
    }

    /// Whether another entry than @nth has @name in the directory @dir.
    pub fn to_another(&self, dir: usize, name: &[u8], nth: usize) -> bool {
        let owner = self.owners.get(&(dir, folded(name)));
        owner.is_some_and(|&owner| owner != nth)
    }

    pub fn give(&mut self, dir: usize, name: &[u8], nth: usize) {
        self.owners.insert((dir, folded(name)), nth);
        self.new.insert(nth, name.to_vec());
    }

    /// Whether nobody was told yet of the new name of @nth.
    pub fn first_told(&mut self, nth: usize) -> bool {
        self.told.insert(nth)
    }
}

/// The numbers to try for one entry, in one form.
pub struct Numbers {
    pub form: Form,
    pub n: u64,
    /// Whether all before this one are taken for every entry that comes.
    all_taken: bool,
}

impl Numbers {
    pub fn new(form: Form) -> Self {
        Numbers {
            form,
            n: 1,
            all_taken: true,
        }
    }

    /// The next one for @name in @dir: this one is taken, and @always if for any entry.
    pub fn go_on(&mut self, given: &mut Given, dir: usize, name: &[u8], always: bool) {
        let key = (dir, folded(&self.form.of(name, 2)));
        if self.n == 1 {
            self.n = given.next.get(&key).copied().unwrap_or(2);
            return;
        }
        self.n += 1;
        self.all_taken &= always;
        if self.all_taken {
            given.next.insert(key, self.n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_its_accents_written_either_way_can_be_one() {
        let one = |a: &str, b: &str| {
            assert_eq!(
                may_be_one(a.as_bytes(), b.as_bytes()),
                may_be_one(b.as_bytes(), a.as_bytes())
            );
            may_be_one(a.as_bytes(), b.as_bytes())
        };
        assert!(one("A.txt", "a.TXT"));
        assert!(one("a\u{e9}.txt", "ae\u{301}.TXT"));
        assert!(one("\u{ac00}", "\u{1100}\u{1161}"));
        assert!(one("\u{304c}", "\u{304b}\u{3099}"));
        assert!(!one("a", "b"));
        assert!(!one("e.txt", "e\u{301}.txt"));
        assert!(!one("\u{e9}.txt", "\u{fc}.txt"));
        assert!(!one("\u{e9}1", "e\u{301}2"));
    }
}
