// SPDX-License-Identifier: GPL-2.0
//! bcm, the bcachefs reader on the command line: `show-super`, `list`, `cat`, `export`,
//! `subvolumes` and `mount` on a bcachefs image file, read-only, through bcachefs's own
//! `fs/`. Every failure is an error with a stable exit code
//! (`bcm_core::error::Class`), never a panic of ours.

pub mod damage;
mod door;
mod doubt;
mod ending;
pub mod engine;
mod export;
mod host;
mod journal;
mod lost;
mod mount;
mod nfs;
mod origin;
mod out;
mod plan;
mod report;
mod rescue;
pub mod stderr;
#[cfg(test)]
mod test_tree;
mod trust;
mod unlock;
mod walk;

use bcachefs_kernel::posix::inode::InodeUnpacked;
use bcachefs_kernel::snapshots::subvolume::SubvolInum;
use bcm_core::cli::{self, Command, Source};
use bcm_core::error::{Class, Error, Result};
use bcm_core::listing::{Entry, Kind, Subvol};
use bcm_core::volume;
use doubt::Evidence;
use engine::Image;
use export::{How, export};
use host::System;
use mount::Mount;
use report::Report;
use std::ffi::OsString;
use std::io::Write;
use walk::{Tree, below, doubted, follow, kind, leaf, mode, of, other_kind, shown, walk};

const UPSTREAM: &str = include_str!("../../../UPSTREAM");

fn upstream_short() -> &'static str {
    UPSTREAM
        .lines()
        .find_map(|l| l.strip_prefix("short="))
        .unwrap_or("unknown")
}

fn host(what: impl std::fmt::Display, e: &std::io::Error) -> Error {
    Error::new(Class::HostIo, format!("{what}: {e}"))
}

fn write_out(out: &mut dyn Write, bytes: &[u8]) -> Result<()> {
    out.write_all(bytes)
        .map_err(|e| host("standard output", &e))
}

/// Runs @args (without the program name); the exit code.
pub fn run(args: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let r = cli::parse(args).and_then(|c| dispatch(c, out, err));
    let flushed = out.flush();
    let r = r.and_then(|()| flushed.map_err(|e| host("standard output", &e)));
    exit_code(r, err)
}

/// The exit code of a command that came to @r, its error said.
fn exit_code(r: Result<()>, err: &mut dyn Write) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            Report::new(err).say(&e);
            e.class.exit_code()
        }
    }
}

fn dispatch(c: Command, out: &mut dyn Write, err: &mut dyn Write) -> Result<()> {
    match c {
        Command::Help => write_out(out, format!("{}\n", cli::USAGE).as_bytes()),
        Command::Version => write_out(
            out,
            format!(
                "bcm {} (bcachefs reader {}, bcachefs-tools {} with our patches)\n",
                env!("CARGO_PKG_VERSION"),
                option_env!("BCM_COMMIT").unwrap_or("commit unknown"),
                upstream_short()
            )
            .as_bytes(),
        ),
        Command::ShowSuper { source } => {
            let img = Image::open_super(&source)?;
            write_out(out, img.super_text()?.as_bytes())?;
            Report::new(err).end(Ok(()), None, img.notes())
        }
        Command::List {
            source,
            path,
            recursive,
        } => reading(&source, err, |img, report| {
            list(img, &path, recursive, out, report)
        }),
        Command::Cat {
            source,
            path,
            max_output,
        } => reading(&source, err, |img, report| {
            cat(img, &path, max_output, out, report)
        }),
        Command::Export {
            source,
            dir,
            path,
            max_output,
            rescue,
            all,
        } => reading(&source, err, |img, report| {
            let how = How {
                max_output,
                rescue,
                all,
            };
            export(img, &System, &path, &dir, how, report)
        }),
        Command::Subvolumes { source } => reading(&source, err, |img, report| {
            let (found, read) = img.subvolumes();
            subvolumes(found, out, report)?;
            read
        }),
        Command::Mount {
            source,
            folder,
            way,
        } => {
            let mount = Mount::new(folder, way)?;
            reading(&source, err, |img, report| {
                report.begin(img.damage(false), img.notes());
                let image = Image::first_path(&source.image);
                let name = volume::name(&img.label(), &image);
                mount.serve(img, &name, out, report)
            })
        }
    }
}

/// @command on @source's filesystem. If part of it could not be read, or
/// `fs/` lost data on the way, it fails, whatever the command could give.
fn reading(
    source: &Source,
    err: &mut dyn Write,
    command: impl FnOnce(&Image, &mut Report<'_>) -> Result<()>,
) -> Result<()> {
    let img = Image::open(source)?;
    let mut report = Report::new(err);
    let done = command(&img, &mut report);
    let unread = report.any_unread() || done.as_ref().is_err_and(|e| e.class == Class::Read);
    report.end(done, img.damage(unread), img.notes())
}

fn entry(img: &dyn Tree, path: Vec<u8>, inum: SubvolInum, bi: &InodeUnpacked) -> Result<Entry> {
    let kind = kind(bi)?;
    if let Some(why) = img.cut_off(inum).damage {
        return Err(Error::new(Class::Read, why));
    }
    let (mtime_sec, mtime_nsec) = img.time(bi.bi_mtime);
    let target = match kind {
        Kind::Symlink => Some(img.readlink(inum, bi)?),
        _ => None,
    };
    Ok(Entry {
        path,
        kind,
        perm: mode(bi) & 0o7777,
        size: bi.bi_size,
        mtime_sec,
        mtime_nsec,
        target,
    })
}

/// A line for each subvolume that was @found; one that cannot be told is noted.
fn subvolumes(
    found: Vec<(u64, Result<Subvol>)>,
    out: &mut dyn Write,
    report: &mut Report<'_>,
) -> Result<()> {
    for (id, subvol) in found {
        match subvol {
            Ok(s) => write_out(out, format!("{}\n", s.line()).as_bytes())?,
            Err(e) => report.unread(&format!("subvolume {id}"), e),
        }
    }
    Ok(())
}

/// Why nobody can check the line of @inum, of this @kind, that @entry leads to. A special
/// file is none to be checked, if its directory, which has it @listed, says the same of it.
fn of_the_line(
    img: &dyn Tree,
    inum: SubvolInum,
    (kind, listed): (Kind, Option<Kind>),
    entry: Evidence,
) -> Evidence {
    match kind {
        Kind::File => entry.and(img.inode_evidence(inum)).and(img.cut_off(inum)),
        Kind::Dir | Kind::Symlink => entry.and(img.inode_evidence(inum)),
        _ if listed == Some(kind) && entry.verdict().is_none() => entry,
        _ => entry.and(img.inode_evidence(inum)),
    }
}

fn list(
    img: &dyn Tree,
    path: &[Vec<u8>],
    recursive: bool,
    out: &mut dyn Write,
    report: &mut Report<'_>,
) -> Result<()> {
    let way = follow(img, path)?;
    let (inum, bi) = (way.inum, way.inode);
    let top = kind(&bi).map_err(|e| of(path, e))?;
    if top != Kind::Dir {
        let line = entry(img, leaf(path).to_vec(), inum, &bi);
        let line = line.map_err(|e| of(path, e))?.line();
        write_out(out, format!("{line}\n").as_bytes())?;
        let found = of_the_line(img, inum, (top, None), way.entries);
        if found.verdict().is_some() {
            report.unchecked(&below(path, b""), found.why());
        }
        return Ok(());
    }
    if doubted(img, path) {
        report.unchecked_folder(&below(path, b""), way.entries.why());
    }
    walk(img, path, (inum, bi), recursive, report, &mut |e| {
        let line = entry(img, e.path.clone(), e.inum, &e.inode)?.line();
        write_out(out, format!("{line}\n").as_bytes())?;
        let mut found = of_the_line(img, e.inum, (e.kind, e.listed), e.entry.clone());
        if e.doubted && matches!(e.kind, Kind::File | Kind::Symlink) {
            found.index.get_or_insert_with(|| "names".into());
        }
        Ok(found)
    })
}

/// What to do about what a limit refuses, @sizes of an image that is @damaged or
/// not: past the limit a wrong size would only fill the disk with zeroes.
fn advice(damaged: bool, sizes: &str) -> String {
    match damaged {
        true => format!(
            "the image is damaged or not all of it was given, so {sizes}, use a larger \
             --max-output BYTES, or --no-limit"
        ),
        false => "raise it with --max-output BYTES, or --no-limit".into(),
    }
}

/// Refuses @bytes of output past @max, before anything is written.
fn within_limit(what: &str, bytes: u64, max: u64, advice: &str) -> Result<()> {
    if bytes <= max {
        return Ok(());
    }
    Err(Error::new(
        Class::TooBig,
        format!(
            "{what}: {bytes} bytes (holes included), more than the output limit of {max}; \
             nothing was written ({advice})"
        ),
    ))
}

fn cat(
    img: &dyn Tree,
    path: &[Vec<u8>],
    max_output: u64,
    out: &mut dyn Write,
    report: &mut Report<'_>,
) -> Result<()> {
    let way = follow(img, path)?;
    let (inum, bi) = (way.inum, way.inode);
    match kind(&bi).map_err(|e| of(path, e))? {
        Kind::File => {
            let advice = advice(img.damaged(), "this size may be wrong; if it looks right");
            within_limit(&shown(path), bi.bi_size, max_output, &advice)?;
            img.read_file((inum, &bi), &mut |d| write_out(out, d))?;
            let evidence = img.evidence((inum, &bi)).and(way.entries);
            evidence.refused().map_err(|e| of(path, e))?;
            if evidence.verdict().is_some() {
                report.unchecked(&below(path, b""), evidence.why());
            }
            Ok(())
        }
        k => {
            let no = format!("not a regular file (type {})", k.letter());
            Err(other_kind(path, &no))
        }
    }
}

/// A command of a test: its exit code, and what it said.
#[cfg(test)]
fn ended(command: impl FnOnce(&mut Report<'_>) -> Result<()>) -> (i32, String) {
    use report::Notes;
    let mut err = Vec::new();
    let mut report = Report::new(&mut err);
    let done = command(&mut report);
    let done = report.end(done, None, Notes::default());
    let code = exit_code(done, &mut err);
    (code, String::from_utf8_lossy(&err).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use test_tree::TestTree;

    /// cat() of @path of @img to @out, what it notes left out.
    fn cat_to(
        img: &TestTree,
        path: &[Vec<u8>],
        max_output: u64,
        out: &mut dyn Write,
    ) -> Result<()> {
        cat(
            img,
            path,
            max_output,
            out,
            &mut Report::new(&mut Vec::new()),
        )
    }

    /// @img listed whole: the exit code, stdout's last columns, and stderr.
    fn listed(img: &TestTree) -> (i32, Vec<String>, String) {
        let mut out = Vec::new();
        let (code, said) = ended(|report| list(img, &[], true, &mut out, report));
        let out = String::from_utf8(out).unwrap();
        let paths = out.lines().map(|l| l.splitn(5, ' ').last().unwrap().into());
        (code, paths.collect(), said)
    }

    #[test]
    fn a_listing_goes_on_past_what_cannot_be_read() {
        let img = TestTree::new()
            .no_inode("a")
            .dir("bad")
            .file("bad/early", b"1")
            .cut_dir("bad")
            .dir("d")
            .bad_symlink("d/l")
            .file_cut("d/m", b"only its data is unreadable", 0)
            .file("z", b"1");
        let (code, paths, said) = listed(&img);
        assert_eq!(code, 6, "{said}");
        assert_eq!(paths, ["bad", "d", "z", "bad/early", "d/m"]);
        let named: Vec<_> = said.lines().collect();
        assert_eq!(named.len(), 4, "{said}");
        assert!(named[0].starts_with("bcm: not read: /a: inode 1:"));
        assert_eq!(named[1], "bcm: not read: /bad: reading a directory: EIO");
        assert_eq!(named[2], "bcm: not read: /d/l: reading file data: EIO");
        assert!(named[3].starts_with("bcm: not read, in all: 3."));
    }

    #[test]
    fn a_listing_ends_at_the_limit_of_its_memory() {
        let mut img = TestTree::new();
        for n in 0..50 {
            img = img.dir(&format!("d{n:02}"));
        }
        let (code, paths, said) = listed(&img.memory(4 << 20));
        assert_eq!((code, paths.len()), (0, 50), "{said}");
        let mut img = TestTree::new();
        for n in 0..50 {
            img = img.dir(&format!("d{n:02}"));
        }
        let (code, _, said) = listed(&img.memory(4000));
        assert_eq!(code, 8, "{said}");
        assert!(said.contains("more files and folders than bcm holds in memory"));
    }

    #[test]
    fn a_directory_reached_twice_is_not_entered_again() {
        let img = TestTree::new()
            .dir("d")
            .loop_to("d/back", "d")
            .loop_to("d/top", "")
            .file("z", b"1");
        let (code, paths, said) = listed(&img);
        assert_eq!(code, 6, "{said}");
        assert_eq!(paths, ["d", "z", "d/back", "d/top"]);
        assert!(
            said.contains(
                "bcm: not read: /d/back: a directory reached twice: the image is damaged\n"
            )
        );
        assert!(said.contains("bcm: not read, in all: 2."));
    }

    #[test]
    fn an_entry_that_its_inode_does_not_know_is_given_and_counted() {
        let img = TestTree::new()
            .dir("a")
            .dir("a/b")
            .file("a/b/f", b"1")
            .file("g", b"1")
            .loop_to("again", "a/b")
            .loop_to("h", "g")
            .wrong_entry("again")
            .wrong_entry("h");
        let (code, paths, said) = listed(&img);
        assert_eq!(code, 6, "{said}");
        assert_eq!(paths, ["a", "again", "g", "h", "a/b", "a/b/f"]);
        assert_eq!(said, format!("bcm: {ONE}\n"));

        let path = |p: &str| p.split('/').map(|c| c.into()).collect::<Vec<Vec<u8>>>();
        let cat = |p| {
            let mut out = Vec::new();
            let (code, _) = ended(|report| cat(&img, &path(p), 9, &mut out, report));
            (code, out)
        };
        let one = || b"1".to_vec();
        assert_eq!(cat("a/b/f"), (0, one()));
        // also what is below it; what is not there is just that
        assert_eq!([cat("h"), cat("again/f")], [(6, one()), (6, one())]);
        assert_eq!((cat("again/none").0, cat("h/none").0), (5, 5));
        let list = |p| ended(|report| list(&img, &path(p), false, &mut Vec::new(), report));
        assert_eq!((list("a/b").0, list("again").0, list("h").0), (0, 6, 6));
    }

    #[test]
    fn what_its_directory_calls_something_else_is_given_and_counted() {
        let img = TestTree::new()
            .dir("d")
            .listed_as("d", Kind::File)
            .file("d/f", b"1")
            .file("f", b"1")
            .listed_as("f", Kind::Symlink)
            .file("g", b"1");
        let (code, paths, said) = listed(&img);
        assert_eq!(code, 6, "{said}");
        assert_eq!(paths, ["d", "f", "g", "d/f"]);
        assert_eq!(said, format!("bcm: {}\n", ONE.replace("1 file", "2 files")));
        for path in [&[b"f".to_vec()][..], &[b"d".to_vec(), b"f".to_vec()]] {
            let mut out = Vec::new();
            let (code, said) = ended(|report| cat(&img, path, 9, &mut out, report));
            assert_eq!((code, &out[..]), (6, &b"1"[..]), "{said}");
        }
    }

    #[test]
    fn a_file_whose_change_was_cut_off_is_neither_listed_nor_read_as_right() {
        let img = TestTree::new()
            .file("f", b"12")
            .file("g", b"1")
            .cut_off_file("f");
        let (code, paths, said) = listed(&img);
        assert_eq!((code, paths), (6, vec!["g".to_owned()]), "{said}");
        assert!(said.contains("bcm: not read: /f: a change in the middle of it was cut off"));

        let mut out = Vec::new();
        let e = cat_to(&img, &[b"f".to_vec()], 9, &mut out).unwrap_err();
        assert_eq!((e.class, &out[..]), (Class::Read, &b"12"[..]));
        assert_eq!(cat_to(&img, &[b"g".to_vec()], 9, &mut out), Ok(()));
    }

    #[test]
    fn a_file_that_nobody_can_verify_is_given_with_an_error() {
        let img = TestTree::new().file("f", b"12").dir("d");
        let img = img.cut_offs_unread();
        let (code, paths, said) = listed(&img);
        assert_eq!((code, paths), (6, vec!["d".into(), "f".into()]));
        assert_eq!(said, format!("bcm: {ONE}\n"));

        let f = [b"f".to_vec()];
        let mut out = Vec::new();
        let (code, said) = ended(|report| list(&img, &f, false, &mut out, report));
        assert_eq!(code, 6, "{said}");
        assert!(out.ends_with(b"f\n"));

        let unverified = TestTree::new().file("f", b"12").unverified("f");
        for (img, what) in [(&img, "logged_ops"), (&unverified, "inodes")] {
            let mut out = Vec::new();
            let (code, said) = ended(|report| cat(img, &f, 9, &mut out, report));
            assert_eq!((code, &out[..]), (6, &b"12"[..]), "{what}");
            assert_eq!(said, format!("bcm: {ONE}\n"));
        }
    }

    /// What is said once of a file that nobody can check.
    const ONE: &str = "Part of the disk's index is damaged. 1 file could not be checked.";

    #[test]
    fn what_nobody_can_check_is_listed_and_counted() {
        let img = TestTree::new()
            .dir("d")
            .unverified("d")
            .file("d/f", b"1")
            .unverified_by("d/f", doubt::ALL)
            .file("data", b"1")
            .unverified_by("data", "extents")
            .file("good", b"1");
        let (code, paths, said) = listed(&img);
        assert_eq!(code, 6, "{said}");
        assert_eq!(paths, ["d", "data", "good", "d/f"]);
        assert_eq!(said, format!("bcm: {ONE}\n"));

        let path = [b"d".to_vec(), b"f".to_vec()];
        let mut out = Vec::new();
        let (code, said) = ended(|report| list(&img, &path, false, &mut out, report));
        assert_eq!(code, 6, "{said}");
        assert!(out.ends_with(b"f\n"));
        assert_eq!(said, format!("bcm: {ONE}\n"));
    }

    #[test]
    fn what_is_below_a_wrong_entry_or_damaged_names_is_counted() {
        const THREE: &str =
            "bcm: Part of the disk's index is damaged. 3 files could not be checked.\n";
        let tree = || {
            TestTree::new()
                .dir("d")
                .file("d/f", b"1")
                .dir("d/e")
                .symlink("d/e/l", b"f")
                .file("d/e/g", b"1")
                .pipe("d/e/p")
                .file("good", b"1")
        };
        for img in [
            tree().listed_as("d", Kind::File),
            tree().wrong_entry("d"),
            tree().doubtful_dir("d"),
        ] {
            let (code, paths, said) = listed(&img);
            assert_eq!((code, paths.len(), &*said), (6, 7, THREE));
        }
        // also if the listing starts below it
        let img = tree().doubtful_dir("d");
        let path = [b"d".to_vec(), b"e".to_vec()];
        let (code, said) = ended(|report| list(&img, &path, true, &mut Vec::new(), report));
        assert_eq!((code, said), (6, THREE.replace('3', "2")));
    }

    #[test]
    fn a_special_file_is_counted_only_if_it_may_be_something_else() {
        let img = || TestTree::new().pipe("p");
        let one = format!("bcm: {ONE}\n");
        for (img, want) in [
            (img().unverified("p"), (0, "")),
            (img().listed_as("p", Kind::File), (6, &*one)),
        ] {
            let (code, _, said) = listed(&img);
            assert_eq!((code, &*said), want);
        }
    }

    #[test]
    fn a_subvolume_that_cannot_be_told_is_named_and_the_others_listed() {
        let good = |id: u32, path: &str| {
            let s = Subvol {
                id,
                ro: false,
                snapshot: false,
                state: bcm_core::listing::SubvolState::Live,
                creation_parent: 0,
                fs_path_parent: 0,
                path: path.into(),
            };
            (u64::from(id), Ok(s))
        };
        let bad = Err(Error::new(Class::Read, "its path: EIO"));
        let found = vec![good(1, "/"), (7, bad), good(8, "/s")];
        let mut out = Vec::new();
        let (code, said) = ended(|report| subvolumes(found, &mut out, report));
        assert_eq!(code, 6, "{said}");
        assert_eq!(out, b"1 - 0 0 /\n8 - 0 0 /s\n");
        assert!(
            said.starts_with("bcm: not read: subvolume 7: its path: EIO\n"),
            "{said}"
        );
    }

    #[test]
    fn a_file_that_was_being_cut_is_listed_and_read_as_the_shorter_one() {
        let img = TestTree::new().file("f", b"12345").being_cut("f", 2);
        let mut out = Vec::new();
        let (code, said) = ended(|report| list(&img, &[], true, &mut out, report));
        assert_eq!((code, &*said), (0, ""));
        assert_eq!(out, b"f 0644 2 1.000000000 f\n");
        out.clear();
        let (code, said) = ended(|report| cat(&img, &[b"f".to_vec()], 2, &mut out, report));
        assert_eq!((code, &*said, &out[..]), (0, "", &b"12"[..]));
    }

    #[test]
    fn a_link_whose_target_is_lost_is_not_listed_as_right() {
        let img = TestTree::new()
            .damaged()
            .symlink("empty", b"")
            .symlink("ended", b"to\0")
            .symlink("good", b"to")
            .symlink("zeroes", b"\0\0");
        let (code, paths, said) = listed(&img);
        assert_eq!(code, 6, "{said}");
        assert_eq!(paths, ["ended -> to", "good -> to"]);
        assert!(said.contains("bcm: not read, in all: 2."), "{said}");
    }

    #[test]
    fn a_directory_with_a_path_too_long_is_not_entered() {
        let (mut img, mut path) = (TestTree::new(), String::new());
        for _ in 0..130 {
            path += &format!("{}/", "d".repeat(250));
            img = img.dir(path.trim_end_matches('/'));
        }
        let (code, paths, _) = listed(&img);
        assert_eq!((code, paths.len()), (0, 130));

        let img = img
            .dir(&format!("{path}{}", "e".repeat(250)))
            .file(&format!("{path}{}/f", "e".repeat(250)), b"1")
            .file(&format!("{path}z"), b"1");
        let (code, paths, said) = listed(&img);
        assert_eq!((code, paths.len()), (6, 131), "{said}");
        assert!(paths[130].ends_with("/z"));
        assert!(said.contains(": a directory whose path is too long;"));
        assert!(said.len() < 2000, "{}", said.len());
    }

    fn run_args(a: &[&str]) -> (i32, String, String) {
        let args: Vec<OsString> = a.iter().map(OsString::from).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run(&args, &mut out, &mut err);
        (
            code,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        )
    }

    #[test]
    fn help_and_version() {
        let (code, out, _) = run_args(&[]);
        assert_eq!(code, 0);
        assert!(out.starts_with("usage: bcm"));
        let (code, out, _) = run_args(&["version"]);
        assert_eq!(code, 0);
        assert!(out.starts_with("bcm ") && out.contains(upstream_short()));
        assert_ne!(upstream_short(), "unknown");
    }

    #[test]
    fn usage_errors_exit_2() {
        let (code, out, err) = run_args(&["frobnicate"]);
        assert_eq!((code, out.as_str()), (2, ""));
        assert!(err.starts_with("bcm: unknown command"));
    }

    #[test]
    fn a_missing_image_is_a_host_error() {
        let missing = std::env::temp_dir().join("bcm-test-no-such-image.img");
        let p = missing.to_str().unwrap_or("bcm-test-no-such-image.img");
        for cmd in [
            &["list", p][..],
            &["cat", p, "a"],
            &["show-super", p],
            &["export", p, "out"],
            &["subvolumes", p],
        ] {
            let (code, _, err) = run_args(cmd);
            assert_eq!(code, Class::HostIo.exit_code(), "{cmd:?}: {err}");
            assert!(err.contains("bcm-test-no-such-image.img"));
        }
    }

    #[test]
    fn output_over_the_limit_is_refused() {
        let img = TestTree::new().file("f", b"12345678901");
        let cat = |img: &TestTree, max| cat_to(img, &[b"f".to_vec()], max, &mut Vec::new());
        assert_eq!(cat(&img, 11), Ok(()));
        let e = cat(&img, 10).unwrap_err();
        assert_eq!(e.class, Class::TooBig);
        assert!(
            e.msg
                .ends_with("(raise it with --max-output BYTES, or --no-limit)")
        );

        let e = cat(&img.damaged(), 10).unwrap_err();
        assert_eq!(e.class, Class::TooBig);
        assert!(
            e.msg
                .contains("this size may be wrong; if it looks right, use a larger ")
        );
        assert!(e.msg.ends_with(" --max-output BYTES, or --no-limit)"));
    }
}
