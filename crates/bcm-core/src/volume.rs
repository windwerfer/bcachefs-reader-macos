// SPDX-License-Identifier: GPL-2.0
//! What a mount is called: Finder shows it, and every user of the Mac can read it in the
//! list of mounts.

use crate::names::invisible;
use std::path::Path;

/// The most bytes of a name: what the kernel keeps of a mount's source is 1024, with the
/// path of a socket in it, and Finder shows less than this.
const MAX: usize = 128;

/// The name for a filesystem with this @label: that, else the name of its @image file.
/// Always one that mount_nfs takes as the only part of a path.
pub fn name(label: &[u8], image: &Path) -> String {
    let file = image.file_stem().unwrap_or_default().as_encoded_bytes();
    let usable = usable(label).or_else(|| usable(file));
    usable.unwrap_or_else(|| "disk".into())
}

/// @name with `_` for what cannot be in one: `/`, and `,` and `:`, at which mount_nfs cuts
/// (parse_fs_locations() in mount_nfs.c), what is no character, and what cannot be seen.
/// None if nothing else is in it.
fn usable(name: &[u8]) -> Option<String> {
    let mut out = String::new();
    for c in String::from_utf8_lossy(name).trim().chars() {
        // Finder hides what begins with a dot, and `.` and `..` are no names
        let bad = matches!(c, '/' | ',' | ':' | char::REPLACEMENT_CHARACTER)
            || (c == '.' && out.is_empty())
            || (c.is_whitespace() && c != ' ')
            || c.is_control()
            || invisible(c);
        let c = if bad { '_' } else { c };
        if out.len() + c.len_utf8() > MAX {
            break;
        }
        out.push(c);
    }
    out.truncate(out.trim_end().len());
    out.contains(|c| !matches!(c, '_' | ' ' | '.'))
        .then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_is_the_name_and_else_the_file() {
        for (label, image, want) in [
            (&b"Photos 2024"[..], "/x/a.img", "Photos 2024"),
            (b"", "/x/a.b.img", "a.b"),
            (b"  ", "a", "a"),
            (b"\0", "/x/.img", "_img"),
            (b"", "/", "disk"),
            (b"///", "/x/...", "disk"),
            (" Müll é ".as_bytes(), "a", "Müll é"),
        ] {
            assert_eq!(name(label, Path::new(image)), want, "{label:?} {image}");
        }
    }

    #[test]
    fn a_hostile_label_stays_one_name() {
        for (label, want) in [
            (&b"a,evil:/x"[..], "a_evil__x"),
            (b"..", "disk"),
            (b".hidden", "_hidden"),
            (b"a on /m (nfs", "a on _m (nfs"),
            (b"a\nb\tc\x1b[2J", "a_b_c_[2J"),
            (b"a\xffb", "a_b"),
            ("a\u{202e}gpj".as_bytes(), "a_gpj"),
        ] {
            assert_eq!(name(label, Path::new("/")), want, "{label:?}");
        }
        for long in ["x".repeat(5000), "é".repeat(5000)] {
            assert_eq!(name(long.as_bytes(), Path::new("/")).len(), MAX);
        }
    }
}
