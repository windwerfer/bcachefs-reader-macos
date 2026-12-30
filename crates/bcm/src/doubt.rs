// SPDX-License-Identifier: GPL-2.0
//! What there is against a file that could be read.

use bcm_core::error::{Class, Error, Result};

/// What the image shows against a file that could be read.
#[derive(Debug, Clone, Default)]
pub struct Evidence {
    /// What is wrong with the file itself.
    pub damage: Option<&'static str>,
    /// Why nobody can tell: what of the index that leads to it is damaged.
    pub index: Option<String>,
    /// Or what in the index contradicts it.
    pub conflict: Option<&'static str>,
}

/// The index, when no part of it is tied to the rest: a journal that is damaged.
pub const ALL: &str = "all of it";

impl Evidence {
    /// That what is read from @btree cannot be believed.
    pub fn of_the_index(btree: &str) -> Self {
        Evidence {
            index: Some(btree.into()),
            ..Evidence::default()
        }
    }

    /// Both together.
    pub fn and(self, other: Evidence) -> Self {
        Evidence {
            damage: self.damage.or(other.damage),
            index: self.index.or(other.index),
            conflict: self.conflict.or(other.conflict),
        }
    }

    pub fn verdict(&self) -> Option<Verdict> {
        if self.damage.is_some() {
            Some(Verdict::Damaged)
        } else if self.index.is_some() || self.conflict.is_some() {
            Some(Verdict::Unverified)
        } else {
            None
        }
    }

    /// All reasons; @damaged is what to call the index.
    pub fn reasons(&self, damaged: &str) -> Vec<String> {
        let index = self.index.iter();
        let mut why: Vec<_> = self.damage.iter().map(|&d| d.to_owned()).collect();
        why.extend(self.conflict.map(str::to_owned));
        why.extend(index.map(|i| format!("the index that leads to it is {damaged} ({i})")));
        why
    }

    /// All reasons in one, for a command that does not ask for missing disks.
    pub fn why(&self) -> String {
        self.reasons("damaged, or not all of it could be read")
            .join("; ")
    }

    /// An error if the file is known to be damaged. One that nobody can check is given.
    pub fn refused(&self) -> Result<()> {
        match self.verdict() {
            Some(Verdict::Damaged) => Err(Error::new(Class::Read, self.why())),
            _ => Ok(()),
        }
    }

    /// Whether it is found through a damaged index of the inodes.
    pub fn of_the_inodes(&self) -> bool {
        matches!(self.index.as_deref(), Some("inodes" | ALL))
    }

    /// Whether its inode, which says what kind of file it is, may be wrong.
    pub fn of_the_inode(&self) -> bool {
        self.damage.is_some() || self.conflict.is_some() || self.index.as_deref() == Some("inodes")
    }
}

/// What a file is that is not known to be good. Told apart for the user: one
/// broken place in the index can stand for any number of good files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Its data cannot all be read, or is known not to be all.
    Damaged,
    /// It reads well, but what leads to it is damaged.
    Unverified,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_pieces_of_evidence_are_kept_both() {
        let index = Evidence::of_the_index("dirents");
        assert_eq!(Evidence::default().verdict(), None);
        assert_eq!(Evidence::default().refused(), Ok(()));
        assert_eq!(index.verdict(), Some(Verdict::Unverified));
        assert_eq!(index.refused(), Ok(()), "it is given");

        let damaged = Evidence {
            damage: Some("a"),
            ..Evidence::default()
        };
        let both = damaged.and(index);
        assert_eq!(both.verdict(), Some(Verdict::Damaged));
        let said = both.refused().unwrap_err().msg;
        assert!(said.starts_with("a; the index that leads to it is "));
        assert!(said.ends_with(" (dirents)"), "{said}");
    }

    #[test]
    fn an_index_that_says_nothing_of_the_kind_of_a_file() {
        let bad = |index: &str| Evidence {
            index: Some(index.into()),
            ..Evidence::default()
        };
        assert!(bad("inodes").of_the_inode());
        assert!(!bad("extents").of_the_inode());
        assert!(!Evidence::default().of_the_inode());
    }
}
