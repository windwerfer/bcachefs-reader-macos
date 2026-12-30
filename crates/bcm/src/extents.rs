// SPDX-License-Identifier: GPL-2.0
//! What a copy steps over: one extent can claim 2 TiB without data, and a hole can be longer
//! still. A step costs a few look-ups, however long it is. All units are sectors.
//!
//! `fs/` finds what is at a sector by the next extent, so it cannot read a hole either if the
//! node that may hold that extent is damaged. What follows the last extent that was found is
//! therefore not known, and never taken for zeroes.

/// What an extent has, as a read finds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holds {
    /// Data, at least at its first sector.
    Data,
    /// Nothing: it reads as zeroes.
    Zeroes,
    /// Data that cannot be read.
    Unreadable,
    /// Nothing, and only a read tells whether `fs/` takes that for zeroes or for damage.
    Nothing,
}

/// The rest of an extent.
#[derive(Clone, Copy, Debug)]
pub struct Extent {
    pub start: u64,
    pub end: u64,
    /// It is so up to @end, but for data, of which a part can be less.
    pub holds: Holds,
}

/// The extents of a file.
pub trait Extents {
    type Error;

    /// The first extent that ends after @at, from @at on if it starts before: None if there is
    /// none. A whiteout is one too, as a read finds it.
    fn next(&self, at: u64) -> Result<Option<Extent>, Self::Error>;

    /// Up to where the extents cannot be looked up, those at @at being unknown.
    fn unknown_to(&self, at: u64) -> u64;

    /// Whether a read at @at succeeds.
    fn reads(&self, at: u64) -> bool;
}

/// Where before @end the first sector at @from or after it is that has data or cannot be read.
/// What is before it reads as zeroes.
pub fn data_from<E: Extents>(file: &E, from: u64, end: u64) -> Option<u64> {
    let mut at = from;
    while at < end {
        let Ok(next) = file.next(at) else {
            return Some(at);
        };
        let e = next?;
        let start = at.max(e.start);
        let nothing = e.start >= e.end
            || match e.holds {
                Holds::Zeroes => true,
                Holds::Nothing => file.reads(start),
                Holds::Data | Holds::Unreadable => false,
            };
        if !nothing || e.end <= at {
            return Some(start).filter(|&start| start < end);
        }
        at = e.end;
    }
    None
}

/// Up to where nothing can be read from @at on, if that is known without a try.
pub fn blind_to<E: Extents>(file: &E, at: u64) -> Option<u64> {
    let end = match file.next(at) {
        Err(_) => file.unknown_to(at),
        Ok(Some(e)) if e.start <= at => match e.holds {
            Holds::Unreadable => e.end,
            Holds::Nothing if !file.reads(at) => e.end,
            _ => return None,
        },
        Ok(_) => return None,
    };
    Some(end).filter(|&end| end > at)
}

/// The most sectors that a block of a stripe can have.
const STRIPE_BLOCK_MAX: u64 = u16::MAX as u64;

/// What a pointer of an extent says of it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pointer {
    pub unwritten: bool,
    /// A copy that may be given up at any time.
    pub cached: bool,
    /// Its disk is there, and the copy was not given up.
    pub there: bool,
    pub in_stripe: bool,
}

/// What an extent with these @pointers has from its sector @skip on, as `fs/` picks the one to
/// read (`pick_read_device()`).
pub fn pointed_to(poisoned: bool, skip: u64, pointers: impl IntoIterator<Item = Pointer>) -> Holds {
    if poisoned {
        return Holds::Unreadable;
    }
    let (mut data, mut dirty) = (false, false);
    for p in pointers {
        if p.unwritten {
            return Holds::Zeroes;
        }
        dirty |= !p.cached;
        data |= p.there || p.in_stripe && skip < STRIPE_BLOCK_MAX;
    }
    match (data, dirty) {
        (true, _) => Holds::Data,
        (false, true) => Holds::Unreadable,
        // only copies, which are gone
        (false, false) => Holds::Nothing,
    }
}

#[cfg(test)]
pub mod stand_in {
    use super::*;
    use std::cell::Cell;
    use std::ops::Range;

    /// The extents of a file in the leaves of a btree. An extent is in the leaf that its end is
    /// in, and a look-up goes on from leaf to leaf, as in `fs/`.
    #[derive(Default)]
    pub struct Map {
        extents: Vec<Extent>,
        /// Where each leaf ends, and whether it can be read; the last one has no end.
        leaves: Vec<(u64, bool)>,
        /// Reads of an extent that holds Nothing fail.
        pub refuses: bool,
        pub lookups: Cell<u64>,
    }

    impl Map {
        pub fn new(extents: &[(u64, u64, Holds)], leaves: &[(u64, bool)]) -> Self {
            let extent = |&(start, end, holds)| Extent { start, end, holds };
            Map {
                extents: extents.iter().map(extent).collect(),
                leaves: leaves.to_vec(),
                ..Map::default()
            }
        }

        /// @range of the file in bytes, data as sevens; None if a part cannot be read.
        pub fn read(&self, range: Range<u64>) -> Option<Vec<u8>> {
            let mut data = vec![0; (range.end - range.start) as usize];
            let mut at = range.start / 512;
            while at * 512 < range.end {
                let Some(e) = self.next(at).ok()? else { break };
                let start = (at.max(e.start) * 512).min(range.end);
                let end = (e.end.saturating_mul(512)).min(range.end);
                if start < end {
                    match e.holds {
                        Holds::Unreadable => return None,
                        Holds::Nothing if self.refuses => return None,
                        Holds::Zeroes | Holds::Nothing => {}
                        Holds::Data => {
                            let from = start.max(range.start) - range.start;
                            data[from as usize..(end - range.start) as usize].fill(7);
                        }
                    }
                }
                at = e.end;
            }
            Some(data)
        }
    }

    impl Extents for Map {
        type Error = ();

        fn next(&self, at: u64) -> Result<Option<Extent>, ()> {
            self.lookups.set(self.lookups.get() + 1);
            // instead of a test that never ends
            assert!(self.lookups.get() < 10_000, "it is read piece by piece");
            let next = self.extents.iter().filter(|e| e.end > at);
            let next = next.min_by_key(|e| e.end);
            // the leaves that a look-up goes through on its way there
            let last = next.map_or(u64::MAX, |e| e.end);
            let mut begin = 0;
            for &(end, good) in &self.leaves {
                if !good && end > at && begin < last {
                    return Err(());
                }
                begin = end;
            }
            Ok(next.copied())
        }

        fn unknown_to(&self, at: u64) -> u64 {
            let leaf = self.leaves.iter().find(|leaf| leaf.0 > at);
            leaf.map_or(u64::MAX, |leaf| leaf.0)
        }

        fn reads(&self, at: u64) -> bool {
            self.read(at * 512..(at + 1) * 512).is_some()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Holds::{Data, Nothing, Unreadable, Zeroes};
    use super::stand_in::Map;
    use super::*;
    use crate::ended;
    use crate::export::{How, export};
    use crate::host::System;
    use crate::test_tree::{PIECE, Scratch, TestTree};

    const TIB: u64 = 1 << 31;
    /// As long as a file can say it is.
    const END: u64 = 1 << 60;

    /// data_from() from the start of a file of these extents and leaves.
    fn first(extents: &[(u64, u64, Holds)], leaves: &[(u64, bool)]) -> Option<u64> {
        data_from(&Map::new(extents, leaves), 0, END)
    }

    #[test]
    fn whatever_has_no_data_is_stepped_over_by_extent() {
        let file = [
            (8 * TIB, 10 * TIB, Zeroes),
            (10 * TIB, 12 * TIB, Nothing),
            (20 * TIB, 20 * TIB + 8, Data),
            (END - 8, END, Zeroes),
        ];
        let map = Map::new(&file, &[]);
        assert_eq!(data_from(&map, 0, END), Some(20 * TIB));
        assert_eq!(data_from(&map, 20 * TIB + 3, END), Some(20 * TIB + 3));
        assert_eq!(data_from(&map, 20 * TIB + 8, END), None);
        assert!(map.lookups.get() < 12, "{}", map.lookups.get());
        // what lies past the end of the file is none of it
        assert_eq!(data_from(&map, 0, 20 * TIB), None);
        assert_eq!(data_from(&map, 0, 9 * TIB), None);
        assert_eq!(first(&[], &[]), None);
    }

    #[test]
    fn a_node_that_cannot_be_read_is_no_hole() {
        let file = [(8 * TIB, 9 * TIB, Zeroes), (30 * TIB, 31 * TIB, Data)];
        // after a hole, in the middle: all before it is stepped over at once
        let leaves = [(9 * TIB, true), (20 * TIB, false), (u64::MAX, true)];
        let map = Map::new(&file, &leaves);
        assert_eq!(data_from(&map, 0, END), Some(9 * TIB));
        assert_eq!(blind_to(&map, 9 * TIB), Some(20 * TIB));
        assert_eq!(data_from(&map, 20 * TIB, END), Some(30 * TIB));
        // what the node before it has no extent for may be in it
        let leaves = [(10 * TIB, true), (20 * TIB, false), (u64::MAX, true)];
        let map = Map::new(&file, &leaves);
        assert_eq!(data_from(&map, 0, END), Some(9 * TIB));
        assert_eq!(blind_to(&map, 9 * TIB), Some(10 * TIB));
        assert_eq!(blind_to(&map, 10 * TIB), Some(20 * TIB));
        // at the end, and the only one
        let leaves = [(9 * TIB, true), (u64::MAX, false)];
        let map = Map::new(&file[..1], &leaves);
        assert_eq!(data_from(&map, 0, END), Some(9 * TIB));
        assert_eq!(blind_to(&map, 9 * TIB), Some(u64::MAX));
        assert_eq!(first(&[], &[(u64::MAX, false)]), Some(0));
    }

    #[test]
    fn only_what_cannot_be_read_is_blind() {
        let file = [
            (0, 8, Data),
            (8, 2 * TIB, Unreadable),
            (3 * TIB, 4 * TIB, Nothing),
        ];
        let mut map = Map::new(&file, &[]);
        assert_eq!(blind_to(&map, 0), None);
        assert_eq!(blind_to(&map, 8), Some(2 * TIB));
        assert_eq!(blind_to(&map, 2 * TIB), None);
        assert_eq!(blind_to(&map, 3 * TIB), None);
        assert_eq!(data_from(&map, 2 * TIB, END), None);
        map.refuses = true;
        assert_eq!(blind_to(&map, 3 * TIB), Some(4 * TIB));
        assert_eq!(data_from(&map, 2 * TIB, END), Some(3 * TIB));
    }

    #[test]
    fn extents_that_make_no_sense_hide_no_data_and_end() {
        // one without a length, and one that ends before it starts
        let file = [(8, 8, Data), (u64::MAX - 8, 16, Data), (24, 32, Data)];
        assert_eq!(first(&file, &[]), Some(24));
        assert_eq!(first(&[(0, u64::MAX, Zeroes)], &[]), None);
        /// The same extent, wherever one looks.
        struct Stuck;
        impl Extents for Stuck {
            type Error = ();
            fn next(&self, _: u64) -> Result<Option<Extent>, ()> {
                let (start, end, holds) = (0, 8, Zeroes);
                Ok(Some(Extent { start, end, holds }))
            }
            fn unknown_to(&self, _: u64) -> u64 {
                0
            }
            fn reads(&self, _: u64) -> bool {
                true
            }
        }
        assert_eq!(data_from(&Stuck, 0, END), Some(8));
        assert_eq!(blind_to(&Stuck, 8), None);
    }

    #[test]
    fn pointers_say_what_a_read_finds() {
        let none = Pointer::default();
        let there = Pointer {
            there: true,
            ..none
        };
        let cached = Pointer {
            cached: true,
            ..none
        };
        let unwritten = Pointer {
            unwritten: true,
            ..there
        };
        let stripe = Pointer {
            in_stripe: true,
            ..none
        };
        for (poisoned, skip, pointers, holds) in [
            (false, 0, &[there][..], Data),
            (false, u64::MAX, &[none, there], Data),
            (false, 0, &[none, none], Unreadable),
            (true, 0, &[there], Unreadable),
            (true, 0, &[unwritten], Unreadable),
            (false, 0, &[unwritten], Zeroes),
            (false, 0, &[cached], Nothing),
            (false, 0, &[cached, none], Unreadable),
            (
                false,
                0,
                &[Pointer {
                    cached: true,
                    ..there
                }],
                Data,
            ),
            (false, 0, &[stripe], Data),
            // no stripe is as long as that
            (false, STRIPE_BLOCK_MAX, &[stripe], Unreadable),
        ] {
            let got = pointed_to(poisoned, skip, pointers.iter().copied());
            assert_eq!(got, holds, "{poisoned} {skip} {pointers:?}");
        }
    }

    /// The exit code of an export of a file f of @size bytes with the extents @map, of what is
    /// said of it, and how many reads it took.
    fn exported(name: &str, map: Map, size: u64, rescue: bool, all: bool) -> (i32, String, u64) {
        let img = TestTree::new().file_mapped("f", size, map);
        let to = Scratch::new(name);
        let how = How { rescue, all };
        let (code, said) = ended(|report| export(&img, &System, &[], &to.0, how, report));
        (code, said, img.reads())
    }

    #[test]
    fn an_export_ends_whatever_the_extents_claim() {
        const SIZE: u64 = 1 << 43;
        let piece = PIECE as u64 / 512;
        // a hole of 4 TiB, then space without data up to a node that cannot be read
        let holes = [(4 * TIB, 5 * TIB, Zeroes), (5 * TIB, 6 * TIB, Nothing)];
        let bad = || Map::new(&holes, &[(6 * TIB, true), (u64::MAX, false)]);
        for (rescue, all) in [(false, false), (true, false), (true, true)] {
            let (code, said, reads) = exported("claims-bad", bad(), SIZE, rescue, all);
            assert_eq!(code, 6, "{said}");
            assert!(said.contains("/f: damaged: "), "{said}");
            assert!(reads < 50, "{reads}");
        }
        let (_, said, _) = exported("claims-missing", bad(), SIZE, true, true);
        let missing = SIZE - 6 * TIB * 512;
        assert!(
            said.contains(&format!("; {missing} of its {SIZE} bytes are missing, ")),
            "{said}"
        );

        let good = [(0, piece, Data), (piece, 4 * TIB, Zeroes)];
        let (code, said, reads) = exported("claims-good", Map::new(&good, &[]), SIZE, false, false);
        assert_eq!((code, reads), (0, 1), "{said}");
    }
}
