// SPDX-License-Identifier: GPL-2.0
//! What there is against a file, in words and as a name for what is kept of it.

use crate::doubt::{Evidence, Verdict};
use bcm_core::error::Error;
use bcm_core::newname::{MAX_NAME, Width, split_to_fit, text};

/// What there is against a file.
#[derive(Default)]
pub struct Lost {
    /// How many bytes could not be read: zeroes in what is exported.
    pub unread: u64,
    /// The first reason for that.
    pub why: Option<Error>,
    /// Why the rest cannot be trusted. Where in it is not known.
    pub evidence: Evidence,
    /// Not all disks were given: what is against it may only mean that.
    pub disk_missing: bool,
}

impl Lost {
    pub fn verdict(&self) -> Option<Verdict> {
        match self.why {
            Some(_) => Some(Verdict::Damaged),
            None => self.evidence.verdict(),
        }
    }

    /// Whether it is known to be damaged.
    pub fn is_damaged(&self) -> bool {
        self.verdict() == Some(Verdict::Damaged)
    }

    pub fn damaged(&self) -> &'static str {
        match self.disk_missing {
            true => "damaged, or on the missing disk",
            false => "damaged",
        }
    }

    /// All reasons.
    pub fn reasons(&self) -> String {
        let mut why: Vec<_> = self.why.iter().map(Error::to_string).collect();
        why.extend(self.evidence.reasons(self.damaged()));
        // what a link's target could not be read for can be evidence too
        why.dedup();
        why.join("; ")
    }

    /// The report's line for the file, of which nothing is kept.
    pub fn skipped(&self) -> String {
        format!("{}: {}", self.damaged(), self.reasons())
    }

    /// And if what could be read of its @size bytes is in @part, beside where the
    /// file would be.
    pub fn kept(&self, size: u64, part: &str) -> String {
        let why = self.skipped();
        let certain = self.evidence.damage.is_none() && self.evidence.index.is_none();
        if certain {
            return format!(
                "{why}; {} of its {size} bytes are missing, the rest is in {part}, with zeroes in \
                 their place",
                self.unread
            );
        }
        let missing = match self.unread {
            0 => String::new(),
            n => format!("up to {n} of its {size} bytes are missing, nobody can say where; "),
        };
        format!(
            "{why}; {missing}what was read is in {part}, and some of it may be wrong or at a \
             wrong place"
        )
    }
}

/// The name for what is saved of a damaged file called @name; the @n-th to be tried. One
/// that would be too long for this host is shortened before its ending.
pub fn saved_name(name: &[u8], n: u32) -> Vec<u8> {
    let width: Width = if cfg!(windows) {
        char::len_utf16
    } else {
        char::len_utf8
    };
    let tag = tag(n);
    match std::str::from_utf8(name) {
        Err(_) if name.len() + tag.len() <= MAX_NAME => [name, tag.as_bytes()].concat(),
        Err(_) => name_within(&text(name), &tag, width).into_bytes(),
        Ok(name) => name_within(name, &tag, width).into_bytes(),
    }
}

fn tag(n: u32) -> String {
    match n {
        1 => ".incomplete".into(),
        n => format!(".incomplete-{n}"),
    }
}

/// @name with @tag, on a host where a character takes @width of MAX_NAME.
fn name_within(name: &str, tag: &str, width: Width) -> String {
    let (stem, ending) = split_to_fit(name, tag, width, MAX_NAME);
    format!("{stem}{ending}{tag}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_a_file_is_told_by_its_name() {
        assert_eq!(saved_name(b"a.b", 1), b"a.b.incomplete");
        assert_eq!(saved_name(b"a.b", 2), b"a.b.incomplete-2");
        assert_eq!(saved_name(b"a\xff", 1), b"a\xff.incomplete");
        let long = [&[b'x'; 250][..], b"\xff"].concat();
        assert_eq!(saved_name(&long, 1), saved_name(&[b'x'; 251], 1));
    }

    #[test]
    fn a_name_too_long_with_what_is_added_is_cut_before_its_ending() {
        let part = |name: &str, n| name_within(name, &tag(n), char::len_utf8);
        let name = format!("{}.jpg", "x".repeat(251));
        let x = |n| "x".repeat(n);
        assert_eq!(part(&name, 1), format!("{}.jpg.incomplete", x(240)));
        assert_eq!(part(&name, 2), format!("{}.jpg.incomplete-2", x(238)));
        // the longest that needs no cut, and what has no ending
        let whole = x(244);
        assert_eq!(part(&whole, 1), format!("{whole}.incomplete"));
        assert_eq!(part(&x(245), 1), format!("{whole}.incomplete"));
        let sentence = format!("Mr. {}", x(251));
        assert_eq!(part(&sentence, 1), format!("Mr. {}.incomplete", x(240)));
    }

    #[test]
    fn a_name_is_cut_between_characters_and_as_long_as_the_host_allows() {
        // 2 bytes and one unit; 4 bytes and two units
        for (c, count, by_bytes, by_units) in [('\u{e9}', 125, 119, 125), ('\u{1f600}', 63, 59, 63)]
        {
            let name = format!("a{}.jpg", c.to_string().repeat(count));
            let cut = |n: usize| format!("a{}.jpg.incomplete", c.to_string().repeat(n));
            for (width, want) in [
                (char::len_utf8 as fn(char) -> usize, by_bytes),
                (char::len_utf16, by_units),
            ] {
                assert_eq!(name_within(&name, &tag(1), width), cut(want));
            }
        }
        let units = "\u{1f600}".repeat(127);
        let got = name_within(&units, &tag(1), char::len_utf16);
        assert_eq!(got, format!("{}.incomplete", "\u{1f600}".repeat(122)));
    }
}
