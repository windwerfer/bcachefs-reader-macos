// SPDX-License-Identifier: GPL-2.0
//! The files an export writes on the host.

use crate::host::{Host, Spot};
use crate::walk::host_shown;
use bcm_core::sparse::SparseFile;
use std::fs::File;
use std::io;
use std::os::fd::AsFd;

/// A file being exported.
pub trait Out {
    /// @data at the end of what was written so far.
    fn write(&mut self, data: &[u8]) -> io::Result<()>;

    /// @len zeroes there, in no time.
    fn skip(&mut self, len: u64) -> io::Result<()>;

    /// The file, all of it written.
    fn finish(self: Box<Self>) -> io::Result<File>;
}

impl Out for SparseFile {
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        SparseFile::write(self, data)
    }

    fn skip(&mut self, len: u64) -> io::Result<()> {
        SparseFile::skip(self, len)
    }

    fn finish(self: Box<Self>) -> io::Result<File> {
        SparseFile::finish(*self)
    }
}

pub fn is_full(e: &io::Error) -> bool {
    use io::ErrorKind::{QuotaExceeded, StorageFull};
    matches!(e.kind(), QuotaExceeded | StorageFull)
}

/// Whether @e means that a file of that size cannot be there: the disk is full, or never
/// takes one so large.
pub fn has_no_room(e: &io::Error) -> bool {
    use io::ErrorKind::{FileTooLarge, InvalidInput};
    is_full(e) || matches!(e.kind(), FileTooLarge | InvalidInput)
}

/// @out, all of it written by @write; closed if that fails, so that it can be
/// removed.
pub fn written(
    mut out: Box<dyn Out>,
    write: impl FnOnce(&mut dyn Out) -> io::Result<()>,
) -> io::Result<File> {
    write(&mut *out)?;
    out.finish()
}

/// @why, the file @spot removed, of which not enough could be read.
pub fn gone(host: &dyn Host, spot: &Spot, why: String) -> String {
    match host.remove(spot.dir.as_fd(), &spot.name) {
        Ok(()) => why,
        Err(e) => format!(
            "{why}; {} is INCOMPLETE and could not be removed ({e}): delete it",
            host_shown(&spot.path)
        ),
    }
}

/// @e, the file @spot removed, which it left incomplete.
pub fn removed(host: &dyn Host, spot: &Spot, e: io::Error) -> io::Error {
    match host.remove(spot.dir.as_fd(), &spot.name) {
        Ok(()) => e,
        Err(why) => io::Error::new(
            e.kind(),
            format!("{e}; the file is INCOMPLETE and could not be removed ({why}): delete it"),
        ),
    }
}
