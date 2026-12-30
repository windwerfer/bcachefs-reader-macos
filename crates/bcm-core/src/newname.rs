// SPDX-License-Identifier: GPL-2.0
//! What becomes of a name that the target of an export refuses, or has already for
//! another file. The same as in `winbcachefs` (its `winname.rs`), but only after the
//! target has refused the name.

/// How much of a name's length a character takes.
pub type Width = fn(char) -> usize;

/// The longest name of most file systems, in the units of its Width.
pub const MAX_NAME: usize = 255;

/// The longest names that file systems take, the longest first: APFS, exFAT and NTFS;
/// most others, and every call of some systems; eCryptfs, as in the encrypted folders
/// of some network disks.
const LIMITS: [(Width, usize); 3] = [
    (char::len_utf16, MAX_NAME),
    (char::len_utf8, MAX_NAME),
    (char::len_utf8, 143),
];

/// An ending longer than this is none, if the name has to be shortened.
const MAX_ENDING: usize = 32;

/// What a target refuses of a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    Characters,
    Length,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Characters {
    AsTheyAre,
    /// `_` for each byte that is no character.
    Text,
    /// And a lookalike for each one that FAT, exFAT or NTFS cannot hold.
    Lookalikes,
}

/// How a name is written in the target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Form {
    characters: Characters,
    /// How many of LIMITS were tried; the last of them holds.
    limits: usize,
}

impl Form {
    /// A name as the image has it.
    pub const AS_IT_IS: Form = Form {
        characters: Characters::AsTheyAre,
        limits: 0,
    };

    /// The next form to try for the @n-th name for @name, whose @refused was what the
    /// target did not take. None if there is no other.
    pub fn after(self, name: &[u8], n: u64, refused: Refused) -> Option<Form> {
        let now = self.of(name, n);
        let mut next = self;
        loop {
            match (refused, next.characters) {
                (Refused::Characters, Characters::AsTheyAre) => next.characters = Characters::Text,
                (Refused::Characters, Characters::Text) => {
                    next.characters = Characters::Lookalikes;
                }
                (Refused::Characters, Characters::Lookalikes) => return None,
                (Refused::Length, _) if next.limits == LIMITS.len() => return None,
                (Refused::Length, _) => next.limits += 1,
            }
            if next.of(name, n) != now {
                return Some(next);
            }
        }
    }

    /// The @n-th name for @name: from the second on it has that number.
    pub fn of(self, name: &[u8], n: u64) -> Vec<u8> {
        if self == Self::AS_IT_IS && n == 1 {
            return name.to_vec();
        }
        let text = match self.characters {
            Characters::Lookalikes => lookalikes(&text(name)),
            _ => text(name),
        };
        let number = match n {
            1 => String::new(),
            n => format!(" ({n})"),
        };
        let limit = self.limits.checked_sub(1).and_then(|n| LIMITS.get(n));
        let (stem, ending) = match limit {
            Some(&(width, max)) => split_to_fit(&text, &number, width, max),
            None => split_ending(&text),
        };
        let mut new = format!("{stem}{number}{ending}");
        if self.characters == Characters::Lookalikes {
            // only a cut leaves one of these at the end
            new.truncate(new.trim_end_matches(['.', ' ']).len());
        }
        new.into_bytes()
    }
}

/// @name with `_` for each byte that is no character.
pub fn text(name: &[u8]) -> String {
    let mut text = String::with_capacity(name.len());
    for chunk in name.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().map(|_| '_'));
    }
    text
}

/// What looks like @c: the picture of a control character or a space, else the
/// fullwidth form.
fn lookalike(c: char) -> char {
    let new = match c {
        '\0'..=' ' => u32::from(c) + 0x2400,
        '!'..='~' => u32::from(c) + 0xfee0,
        _ => return c,
    };
    char::from_u32(new).unwrap_or('_')
}

/// @name with a lookalike for each character that FAT, exFAT and NTFS cannot hold, and
/// for a dot or space at its end.
fn lookalikes(name: &str) -> String {
    let reserved = |c| {
        matches!(
            c,
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\0'..='\u{1f}'
        )
    };
    let mended = |c| if reserved(c) { lookalike(c) } else { c };
    let mut new: String = name.chars().map(mended).collect();
    if let Some(last @ ('.' | ' ')) = new.chars().next_back() {
        new.pop();
        new.push(lookalike(last));
    }
    new
}

/// @name before its last dot, and from there on. A dot at the start or the end of a
/// name begins no ending.
fn split_ending(name: &str) -> (&str, &str) {
    let dots = name.len() - name.trim_start_matches('.').len();
    let ending = name[dots..].rfind('.').map(|at| dots + at);
    let ending = ending.filter(|at| at + 1 < name.len());
    name.split_at(ending.unwrap_or(name.len()))
}

/// @name in two parts, its ending apart, for @add to come between or behind them. If that
/// is longer than @max, the first part is cut between two characters; the ending stays if
/// it is short.
pub fn split_to_fit<'a>(name: &'a str, add: &str, width: Width, max: usize) -> (&'a str, &'a str) {
    let long = |s: &str| s.chars().map(width).sum::<usize>();
    let (mut stem, mut ending) = split_ending(name);
    if long(name) + long(add) <= max {
        return (stem, ending);
    }
    if long(ending) > MAX_ENDING {
        (stem, ending) = (name, "");
    }
    let mut left = max.saturating_sub(long(add) + long(ending));
    let end = stem.char_indices().find(|&(_, c)| {
        let fits = left.checked_sub(width(c));
        left = fits.unwrap_or(0);
        fits.is_none()
    });
    (&stem[..end.map_or(stem.len(), |(at, _)| at)], ending)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All forms of @name that a target can refuse for the same reason, without a number.
    fn forms(name: &[u8], why: Refused) -> Vec<String> {
        let next = |form: &Form| form.after(name, 1, why);
        std::iter::successors(next(&Form::AS_IT_IS), next)
            .map(|form| String::from_utf8(form.of(name, 1)).unwrap())
            .collect()
    }

    #[test]
    fn a_name_changes_no_more_than_the_target_asks_for() {
        assert_eq!(Form::AS_IT_IS.of(b"a:\xff", 1), b"a:\xff");
        let forms = |name| forms(name, Refused::Characters);
        assert_eq!(forms(b"a:\xff\xfe.b"), ["a:__.b", "a\u{ff1a}__.b"]);
        assert_eq!(forms(b"a:b"), ["a\u{ff1a}b"]);
        assert_eq!(forms(b"cut\xe2\x82"), ["cut__"]);
        assert_eq!(forms(b"a?."), ["a\u{ff1f}\u{ff0e}"]);
        assert_eq!(forms(b"a "), ["a\u{2420}"]);
        assert_eq!(forms(b"a\x01"), ["a\u{2401}"]);
        assert_eq!(forms("r\u{e9}sum\u{e9}.txt".as_bytes()), [""; 0]);
    }

    #[test]
    fn a_number_comes_before_the_ending() {
        for (name, want) in [
            ("Readme", "Readme (2)"),
            ("Readme.txt", "Readme (2).txt"),
            ("a.tar.gz", "a.tar (2).gz"),
            (".profile", ".profile (2)"),
            ("end.", "end. (2)"),
        ] {
            let new = Form::AS_IT_IS.of(name.as_bytes(), 2);
            assert_eq!(String::from_utf8(new).unwrap(), want);
        }
        assert_eq!(Form::AS_IT_IS.of(b"\xff", 12), b"_ (12)");
    }

    #[test]
    fn a_long_name_is_cut_at_a_character_and_keeps_its_ending() {
        let forms = |name: &str| forms(name.as_bytes(), Refused::Length);
        let e = |n: usize| format!("{}.txt", "\u{e9}".repeat(n));
        assert_eq!(forms(&e(300)), [e(251), e(125), e(69)]);
        // which some targets take: only what is refused gets shorter
        assert_eq!(forms(&e(200)), [e(125), e(69)]);
        assert_eq!(forms(&"n".repeat(150)), ["n".repeat(143)]);
        assert_eq!(forms(&"n".repeat(143)), [""; 0]);

        let name = "\u{e9}".repeat(300);
        let form = Form::AS_IT_IS.after(name.as_bytes(), 1, Refused::Length);
        let numbered = form.unwrap().of(name.as_bytes(), 10);
        let want = format!("{} (10)", "\u{e9}".repeat(250));
        assert_eq!(numbered, want.as_bytes());
        // one that fits only without its number
        let name = [b'n'; 255];
        assert_eq!(
            Form::AS_IT_IS
                .after(&name, 1, Refused::Length)
                .unwrap()
                .limits,
            3
        );
        let form = Form::AS_IT_IS.after(&name, 2, Refused::Length).unwrap();
        assert_eq!(form.of(&name, 2).len(), 255);
    }

    #[test]
    fn a_cut_leaves_no_end_that_the_target_refuses() {
        let name = format!("{}. {}:", "n".repeat(253), "m".repeat(60));
        let form = Form::AS_IT_IS
            .after(name.as_bytes(), 1, Refused::Length)
            .and_then(|f| f.after(name.as_bytes(), 1, Refused::Characters));
        let new = form.unwrap().of(name.as_bytes(), 1);
        assert_eq!(new, [b'n'; 253]);
    }
}
