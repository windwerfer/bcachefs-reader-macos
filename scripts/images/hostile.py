#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Runs bcm on damaged copies of the images of a bundle: cut short, or with some bits changed (docs/test-images.md).

  hostile.py BUNDLE BCM [--wide] [--row ROW]... [--seeds N] [--jobs N]
  hostile.py BUNDLE BCM --row ROW --seed SEED --variant NAME    one of them again, as a recipe names it

bcachefs-test-images makes 32 variants of an image from a seed. Each must end without a crash, a hang, too much memory or a
change of the image, and no answer may pass off wrong data as right. What nobody can decide is counted, not hidden.
Exit codes: 0 all right, 1 a failure (each is named, with its recipe), 2 usage. As check.py, of which this is a part.
"""

import argparse
import collections
import concurrent.futures
import os
import re
import shutil
import struct
import sys
import tempfile

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import check  # noqa: E402
from bti import hostile, manifest, rows, superblock  # noqa: E402  check.py has set the path
from check import esc, unesc  # noqa: E402

DEFAULT = ("unclean",)  # for every push: its journal is replayed, and it is quick
CATS = 2  # files that an export did not give, and as many that it gave, read by cat
SAYS_DAMAGE = (check.OPEN, check.READ)  # the exit codes that say that the image is damaged, or not to be read
NAME = 7  # a name that the target does not take
SAYS_READ = (check.READ, check.HOST)  # and of these an answer names what is wrong; ask() lets HOST pass only as limited()
KILLED = 60  # seconds after its lost+found was made in which the format of an unclean row is surely killed (bti/build.py)
ZEROES = bytes(check.BLOCK)
SAID = re.compile(rb"^(?:bcm: )?(not read|not checked|folder not checked|not written|left out|not supported): /(.*)$", re.M)
LAST_WORDS = re.compile(rb"^(?:bcm: )?Export (?:finished|stopped)", re.M)  # crates/bcm/src/ending.rs
JOURNAL_V1, JOURNAL_V2, MEMBERS_V2 = 0, 9, 11  # fields of the superblock (fs/format.rs)

SECTOR = 512
JSET_MAGIC = 0x245235c1a3625032  # with the first half of the internal UUID: how a journal entry begins (fs/sb/io.rs)
UUID, HEADER = 40, struct.Struct("<QQIIIIQ")  # its place in the superblock; an entry from byte 16, up to its last_seq
CRC32C, NO_FLUSH = 1, 1 << 5  # in the flags of an entry: the kind of its checksum, in the lowest 4 bits; it is no flush
NAMES = re.compile(rb"btrees: .*\b(?:dirents|inodes|subvolumes|snapshots)\b")  # in the details of an export's list: files may be missing
MISSING = b", and files may be missing."  # the end of check.sentence()
REPLAYED = re.compile(rb"replaying entries \d+-(\d+)")  # fs/journal/read.rs, on stderr

# What nobody can decide, counted by these names
OLDER_SAID = "an older state, said with exit 6"
OLDER = "the state of the flush before the newest, said to be cut off"
UNNAMED = "export: missing, and only the sentence on the index says so"
UNLISTED = "list: missing, and only the sentence on the index says so"
NOT_FOUND = "cat: not found, and only the sentence on the index says so"
LISTED = "list: another entry, and only the sentence on the index says so"
UNCHECKED = "wrong in a file that is named as not checked"
LIMITED = "the size it claims is more than a file may have here"
TOO_LARGE = re.compile(rb"file too large", re.I)  # what a system says of a write past check.MAX_FILE
UNWRITTEN = re.compile(rb"^(?:bcm: )?(?:not written: |standard output: ).*$", re.M)
RECIPES = (UNNAMED, UNLISTED, NOT_FOUND, LISTED, UNCHECKED)  # said to be damaged, but worth a look

# Rows whose superblock has no checksum, so that another field in it cannot be seen. By decision nothing is said of a missing
# checksum, as on Linux (docs/agents/decisions.md, 2026-12-30). Only for a bit that was changed in the superblock itself.
NO_CHECKSUM = ("v1.37-empty",)
FIELD = "show-super: another field in a superblock without a checksum (%s)" % ", ".join(NO_CHECKSUM)

Task = collections.namedtuple("Task", "number seed name how")  # number: which image file of the row is damaged
Result = collections.namedtuple("Result", "task verdict failures undecided example runs peak")


def blocks(path, how=None):
    """The bytes of the file @path, changed as @how says (hostile.variants)."""
    kind, what = how or ("flip", ())
    left = what if kind == "truncate" else os.path.getsize(path)
    bits = what if kind == "flip" else ()
    at = 0
    with open(path, "rb") as f:
        while left > 0:
            block = bytearray(f.read(min(check.BLOCK, left)))
            if not block:
                return
            for bit in bits:
                if at <= bit // 8 < at + len(block):
                    block[bit // 8 - at] ^= 1 << bit % 8
            yield block
            at += len(block)
            left -= len(block)


def write(path, content):
    """The blocks @content as the file @path, with holes for zeroes."""
    with open(path, "wb") as f:
        for block in content:
            if ZEROES.startswith(block):
                f.seek(len(block), os.SEEK_CUR)
            else:
                f.write(block)
        f.truncate()


def holds(path, content):
    """Whether the file @path is the blocks @content."""
    with open(path, "rb") as f:
        return all(f.read(len(block)) == block for block in content) and not f.read(1)


def journal(path):
    """The byte ranges of the journal of the image @path, as its superblock lists them."""
    with open(path, "rb") as f:
        data = f.read(superblock.SB_OFFSET + check.BLOCK)
    sb = superblock.SB_OFFSET
    at, end = sb + superblock.SB_FIELDS, sb + superblock.length(data, sb)
    fields = {}
    while at < end:
        u64s, kind = struct.unpack_from("<II", data, at)
        if not u64s:
            break
        fields[kind] = data[at + 8:at + u64s * 8]
        at += u64s * 8
    # each member has the same length, given first; its bucket size in sectors is at 26 (fs/sb/members_format.rs)
    member = 8 + data[sb + 122] * struct.unpack_from("<H", fields[MEMBERS_V2])[0]
    bucket = struct.unpack_from("<H", fields[MEMBERS_V2], member + 26)[0] * 512
    numbers = [n for n, in struct.iter_unpack("<Q", fields.get(JOURNAL_V2, fields.get(JOURNAL_V1, b"")))]
    runs = zip(numbers[::2], numbers[1::2]) if JOURNAL_V2 in fields else ((n, 1) for n in numbers)
    return [(start * bucket, (start + n) * bucket) for start, n in runs if n]


def crc32c(data):
    crc = 0xffffffff
    for byte in data:
        crc = CRC_TABLE[(crc ^ byte) & 0xff] ^ crc >> 8
    return crc ^ 0xffffffff


def crc_table():
    for n in range(256):
        for _ in range(8):
            n = n >> 1 ^ (0x82f63b78 if n & 1 else 0)
        yield n


CRC_TABLE = tuple(crc_table())


def entries(path, ranges):
    """(number, whether it is a flush, its bytes) of each whole entry in the journal of the image @path, which is in the byte
    @ranges."""
    with open(path, "rb") as f:
        f.seek(superblock.SB_OFFSET + UUID)
        magic = struct.unpack("<Q", f.read(8))[0] ^ JSET_MAGIC
        for start, end in ranges:
            f.seek(start)
            data = f.read(end - start)
            for at in range(0, len(data) - 16 - HEADER.size, SECTOR):
                found, seq, _, flags, u64s, _, last_seq = HEADER.unpack_from(data, at + 16)
                if found != magic or flags & 15 != CRC32C:
                    continue
                entry = data[at:at + 16 + HEADER.size + u64s * 8]
                if crc32c(entry[16:]) == struct.unpack_from("<I", entry)[0]:
                    yield seq, not flags & NO_FLUSH and last_seq != 0, entry


def no_checksum(path):
    """Whether the superblock of the image @path has no checksum."""
    with open(path, "rb") as f:
        return superblock.csum_type(f.read(superblock.SB_OFFSET + superblock.SB_FIELDS), superblock.SB_OFFSET) == 0


def superblock_of(path):
    """The byte range of each copy of the superblock of the image @path: without a checksum any of them may be read."""
    with open(path, "rb") as f:
        data = f.read(superblock.SB_OFFSET + superblock.SB_FIELDS)
    size = superblock.length(data, superblock.SB_OFFSET)
    return [(at, at + size) for at in superblock.offsets(data)]


def seconds(mtime):
    return int(mtime.partition(".")[0])


def touches(how, ranges):
    """Whether the change @how is in one of the byte @ranges."""
    if how[0] == "truncate":
        return any(end > how[1] for _, end in ranges)
    return any(start <= bit // 8 < end for bit in how[1] for start, end in ranges)


def limited(a):
    """Whether the answer @a ended with HOST for nothing but files that are larger than a file may be here."""
    lines = UNWRITTEN.findall(a.err)
    return a.code == check.HOST and bool(lines) and all(TOO_LARGE.search(line) for line in lines)


def spoken(text):
    """path -> what bcm says of it in @text: a set of "not read" and so on. A path can hold ": ", which also ends it, so
    each beginning of a line up to one counts."""
    out = collections.defaultdict(set)
    for what, rest in SAID.findall(text):
        for end in re.finditer(rb": ", rest):
            out[check.plain(rest[:end.start()])].add(what.decode())
    return out


def missing_is_said(says, path):
    """Whether bcm @says that @path, or a folder it is in, is not all there."""
    while True:
        if says.get(path, set()) - set(check.UNCHECKED):
            return True
        if not path:
            return False
        path = path.rpartition(b"/")[0]


def starts_as(path, entry):
    """Whether the data of @entry, if it is known, is the beginning of the file @path."""
    if entry["kind"] != "f" or entry["sha256"] == "-":
        return True
    with open(path, "rb") as f:
        return check.hashlib.sha256(f.read(entry["size"])).hexdigest() == entry["sha256"]


def could_be(whole, entry, born, path):
    """Whether @entry can be what format, killed at any time, had made of @whole, the entry of the manifest, in the
    filesystem that was @born then (seconds), from the file @path. It
    makes a file with its mode and a time of its own, writes the data, and sets the size and the right time last."""
    if whole is None or entry["kind"] != whole["kind"] or entry["target"] != whole["target"]:
        return False
    if entry["perm"] not in (whole["perm"], whole["perm"] & 0o777):  # an export leaves out setuid and the like
        return False
    if entry["mtime"] != whole["mtime"] and whole["mtime"] != manifest.UNKNOWN and \
            not born <= seconds(entry["mtime"]) <= born + KILLED:
        return False
    return entry["size"] <= whole["size"] and starts_as(path, entry)


class Target:
    """A row whose undamaged answers are known: from its manifest, and as recorded in the bundle, where check.py has
    compared them with the manifest."""
    def __init__(self, bundle, name, directory):
        entry = bundle.rows[name]
        if name in check.REFUSED or name in check.DAMAGED or name in check.PLANNED:
            raise check.BadBundle("%s is refused or damaged as it is: there is no right answer to compare with" % name)
        answers = bundle.answers.get(name, {})
        self.name, self.secret = name, bundle.secret(name)
        self.images = bundle.unpack(name, directory)
        self.unclean = "unclean" in entry["flags"]
        self.manifest = bundle.truth(name)
        try:
            self.listing = answers["list"].encode("latin-1")
            self.super = answers["show-super"].encode()
            data = {unesc(p): sha for p, sha in answers["export"].items()} if self.unclean else {
                p: e["sha256"] for p, e in self.manifest.items()}
        except KeyError as e:
            raise check.BadBundle("%s: no recorded answer to %s; make the bundle with --export" % (name, e)) from e
        self.empty = "empty" in entry["flags"]
        self.subvolumes = check.subvolumes(bundle.read(entry["ops"]) if entry["ops"] else b"")
        listed = check.without_lost_found(check.listed(self.listing))
        self.truth = {p: dict(e, sha256=data.get(p, "-")) for p, e in listed.items()}
        self.superblocks = [superblock_of(path) if name in NO_CHECKSUM and no_checksum(path) else [] for path in self.images]
        self.journals = [journal(path) for path in self.images] if self.unclean else []
        written = [e for path, ranges in zip(self.images, self.journals) for e in entries(path, ranges)]
        *_, self.before, newest = [None, None] + sorted({seq for seq, flush, _ in written if flush})  # the last two flushes
        # What may be missing in the state of the flush before the newest: a file is there from the entry with its name on
        old, new = (b"".join(data for seq, _, data in written if self.before and low < seq <= high)
                    for low, high in ((0, self.before), (self.before, newest)))
        self.recent = {p for p in self.truth for name in (p.rpartition(b"/")[2],) if name in new and name not in old}
        self.tree = os.fsencode(rows.generate(name, directory)[0]) if self.unclean else b""  # what format was given
        self.born = seconds(check.listed(self.listing)[check.LOST_FOUND]["mtime"]) if self.unclean else 0

    def tasks(self, seeds):
        """The variants of each image file, from the generator's seed for it and @seeds - 1 more."""
        for number, path in enumerate(self.images):
            first = hostile.seed(os.path.basename(path)[:-len(".img")])
            for seed in [first] + ["%s:%d" % (first, n) for n in range(1, seeds)]:
                for name, how in hostile.listing(path, seed):
                    yield Task(number, seed, name, how)


class Attack:
    """All commands on one damaged copy, made in @directory."""
    def __init__(self, target, task, reader, directory):
        self.target, self.task, self.reader = target, task, reader
        self.out = os.path.join(directory, "out")
        self.images = [os.path.join(directory, os.path.basename(path)) for path in target.images]
        self.failures, self.codes = [], []
        self.undecided, self.example = collections.Counter(), {}
        # The journal of a filesystem that was shut down cleanly is not read, so no other state is right there.
        self.may_be_older = target.unclean and touches(task.how, target.journals[task.number])

    def content(self, number):
        return blocks(self.target.images[number], self.task.how if number == self.task.number else None)

    def fail(self, kind, command, text):
        self.failures.append((kind, command, text))

    def wrong(self, command, answer, text):
        self.fail("wrong answer", command, "exit %d: %s: %s" % (answer.code, text, check.tail(answer.err)))

    def count(self, what, command, text=""):
        self.undecided[what] += 1
        self.example.setdefault(what, ("%s: %s" % (command, text)).rstrip(": "))

    def ask(self, command, *args, whole=None):
        """bcm's answer, None if it has none. An image that changed is put right again."""
        try:
            a = self.reader.ask([":".join(self.images) if arg == check.IMAGE else arg for arg in args], self.target.secret,
                                command != "cat", whole)
        except check.Crash as e:
            self.fail(e.kind, command, str(e))
            return None
        finally:
            for number, path in enumerate(self.images):
                if not holds(path, self.content(number)):
                    self.fail("image changed", command, os.path.basename(path))
                    write(path, self.content(number))
        self.codes.append(a.code)
        if a.code == check.NOT_FOUND and command == "cat":
            pass  # cat() judges it
        elif a.code not in (check.OK, NAME) + SAYS_DAMAGE and not limited(a):
            self.wrong(command, a, "an exit code that does not say that the image is damaged")
        elif a.code and not a.err:
            self.wrong(command, a, "no message")
        elif a.code == check.OPEN and a.size:
            self.wrong(command, a, "output of a filesystem that was not opened")
        elif a.code == check.HOST:
            self.count(LIMITED, command, check.tail(a.err))
        return a

    def run(self):
        """The variant's result; Hang ends it at once."""
        for number, path in enumerate(self.images):
            write(path, self.content(number))
        verdict = None
        try:
            self.super()
            self.list()
            self.subvolumes()
            self.cat(self.export())
            self.rescue()
        except check.Hang as e:
            self.fail("hang", "run", str(e))
        if not self.failures:
            verdict = ("undecided" if any(self.undecided[what] for what in (OLDER, FIELD)) else
                       "right" if not any(self.codes) else
                       "refused" if set(self.codes) <= {check.OK, check.OPEN} else "damage said")
        return Result(self.task, verdict, self.failures, self.undecided, self.example, self.reader.asked,
                      self.reader.peak)

    def older(self, command, a, path, entry):
        """Whether @entry, None if it is missing, can be what @path was before the last changes: a file of the row that
        is not there yet, or not all of it. The answer @a has to say so: with the words on what was cut off if it is the state of the flush directly
        before the newest one of the undamaged journal, by the number that the engine gives, and then only what this journal
        names first after that flush may be missing; else it has to end with READ. If bcm knows
        of other damage alone, the state can also be newer than the right one, as nothing tells any more which changes in the
        btrees never got into the journal; then it has to name everything that is not right, whatever its age."""
        said = check.OLDER_STATE in a.err
        if said:
            right = a.code == check.READ
        else:
            replayed = {int(n) for n in REPLAYED.findall(a.err)}
            right = a.code in (check.OK, check.NOT_FOUND) and check.UNSAFE in a.err and replayed == {self.target.before} and (
                entry is not None or path in self.target.recent)
        if not self.may_be_older or not right:
            return False
        if entry is not None and not could_be(self.target.manifest.get(path), entry, self.target.born,
                                              os.path.join(self.target.tree, path)):
            return False
        self.count(OLDER_SAID if said else OLDER, command, esc(path) + ("" if entry else " is missing"))
        return True

    def super(self):
        a = self.ask("show-super", "show-super", check.IMAGE)
        if not a or a.code != check.OK or a.out == self.target.super:
            return
        difference = check.first_difference(self.target.super, a.out)
        if self.task.how[0] == "flip" and touches(self.task.how, self.target.superblocks[self.task.number]):
            self.count(FIELD, "show-super", difference.lstrip(": "))
        else:
            self.wrong("show-super", a, "not the superblock" + difference)

    def index(self, command, a, lists=None):
        """The sentence in which the answer @a says that the index is damaged, b"" if it does not. It comes once, in the right
        words and with exit code READ. After an export with these @lists its number is that of the files which the list names
        as not checked, and it says that files may be missing if and only if the list says that names, inodes, subvolumes or snapshots are."""
        found = check.SENTENCE.findall(a.err)
        said = found[0] if found else b""
        count = re.search(rb"(\d+) files? ", said)
        n = int(count[1]) if count else 0
        missing = said.endswith(MISSING)
        if len(found) > 1 or said and said != check.sentence(n, "copied" if command == "export" else None, missing):
            self.wrong(command, a, "other words on the index: %r" % found)
        if said and a.code not in SAYS_READ and not (a.code == check.NOT_FOUND and command == "cat"):
            self.wrong(command, a, "the index is said to be damaged, but not by the exit code")
        if check.NOTE.search(a.err):
            self.wrong(command, a, "a note")
        if lists is None:
            return said
        lines, details = check.unchecked(lists), b"\n".join(check.DETAILS.findall(lists))
        if n != lines:
            self.wrong(command, a, "%d files not checked, but %d in the list" % (n, lines))
        if not said and b"\nfolder not checked: /" in b"\n" + lists:
            self.wrong(command, a, "a folder not checked, but not a word on the index")
        if lists and missing != bool(NAMES.search(details)):
            self.wrong(command, a, "whether files may be missing does not fit the list: %r" % details)
        return said

    def list(self):
        a = self.ask("list", "list", "-R", check.IMAGE)
        if not a:
            return
        said = self.index("list", a)
        text = re.sub(rb"^(d \d+ \d+ )\S+( lost\+found)$", rb"\1-\2", a.out, flags=re.M) if self.target.empty else a.out
        if text == self.target.listing:
            return
        try:
            got = check.without_lost_found(check.listed(text))
        except ValueError as e:
            return self.wrong("list", a, "not a listing: %s" % e)
        truth = self.target.truth
        other = [p for p in sorted(set(truth) | set(got)) if p not in truth or p not in got or
                 any(truth[p][k] != got[p][k] for k in check.LISTED)]
        older = [p for p in other if self.older("list", a, p, dict(got[p], sha256="-") if p in got else None)]
        other = [p for p in other if p not in older]
        if a.code == check.OK:
            if other or not older:
                self.wrong("list", a, "%d entries are not right%s" % (
                    len(other), check.first_difference(self.target.listing, text)))
        elif a.code == check.READ:
            says = spoken(a.err)
            for path in other:
                if missing_is_said(says, path):
                    continue
                if path not in got and said.endswith(MISSING):
                    self.count(UNLISTED, "list", esc(path))
                elif path in got and said:
                    self.count(LISTED, "list", esc(path))
                else:
                    self.wrong("list", a, "%s: %s, and not a word of it" % (
                        esc(path), "not right" if path in got else "missing"))

    def subvolumes(self):
        a = self.ask("subvolumes", "subvolumes", check.IMAGE)
        got = a and check.DELETED.sub(rb"\1", a.out)
        if a and a.code == check.OK and got != self.target.subvolumes:
            self.wrong("subvolumes", a, "not right" + check.first_difference(self.target.subvolumes, got))

    def exported(self, command, *options):
        """bcm's answer to an export, what it wrote, by the paths in the image, and what it says of which path."""
        a = self.ask(command, "export", *options, check.IMAGE, self.out)
        if a and a.code in SAYS_READ and not LAST_WORDS.search(a.err):
            self.wrong(command, a, "no last words")
        try:
            got, lists = check.exported(self.out) if os.path.isdir(self.out) else ({}, b"")
        finally:
            shutil.rmtree(self.out, ignore_errors=True)
        got, _ = check.own_names(got, lists)
        said = self.index(command, a, lists) if a else b""
        return a, got, spoken((a.err if a else b"") + b"\n" + lists), said

    def given(self, command, a, got, says, said):
        """That each entry in @got, under its real name, is right, or that the list names it as not checked, and that this is
        @said with exit code READ. A file that is known to be damaged ("not read") must not be there."""
        truth = check.copied(self.target.truth)
        for path, entry in sorted(got.items()):
            want, named = truth.get(path), says.get(path, set())
            wrong = ["is not in the image"] if want is None else [k for k in manifest.FIELDS if entry[k] != want[k]]
            if entry["kind"] == "f" and "not read" in named:
                self.wrong(command, a, "%s: known to be damaged, but there" % esc(path))
            elif not wrong:
                continue
            elif "not checked" in named or entry["kind"] == "d" and named:
                if a.code in SAYS_READ and (said or "not read" in named):
                    self.count(UNCHECKED, command, esc(path))
                else:
                    self.wrong(command, a, "%s: %s: named, but not by the exit code" % (esc(path), ", ".join(wrong)))
            elif not self.older(command, a, path, entry):
                self.wrong(command, a, "%s: %s: not a word of it" % (esc(path), ", ".join(wrong)))

    def export(self):
        """The files to ask cat for: some that the export did not give, and some that it gave."""
        a, got, says, said = self.exported("export")
        truth = check.copied(self.target.truth)
        if a:
            self.given("export", a, got, says, said)
            for path in sorted(set(truth) - set(got)):
                if missing_is_said(says, path):
                    if a.code == check.OK and truth[path]["kind"] not in check.SPECIAL:
                        self.wrong("export", a, "%s: missing" % esc(path))
                elif self.older("export", a, path, None):
                    pass
                elif a.code == check.OPEN:
                    pass
                elif a.code in SAYS_READ and said.endswith(MISSING):
                    self.count(UNNAMED, "export", esc(path))
                else:
                    self.wrong("export", a, "%s: missing without a word" % esc(path))
        files = sorted(p for p, e in truth.items() if e["kind"] == "f")
        return check.spread([p for p in files if p not in got], CATS) + check.spread([p for p in files if p in got], CATS)

    def cat(self, files):
        for path in files:
            want = self.target.truth[path]
            a = self.ask("cat", "cat", check.IMAGE, esc(path), whole=want["size"])
            if not a:
                continue
            said = self.index("cat", a)
            if a.code == check.NOT_FOUND and said.endswith(MISSING):
                self.count(NOT_FOUND, "cat", esc(path))
            elif a.code == check.NOT_FOUND and not self.older("cat", a, path, None):
                self.wrong("cat", a, "%s: it is in the image" % esc(path))
            if a.sha256 == want["sha256"] or a.code not in (check.OK,) + SAYS_READ:
                continue
            if a.code == check.HOST and a.padded == want["sha256"]:
                continue  # all of it, and the zeroes of a size that is too large
            if a.code in SAYS_READ and (said or not self.whole(a)):
                continue
            if not self.older("cat", a, path, dict(want, size=a.size, sha256=a.sha256)):
                self.wrong("cat", a, "%s: other content, %d bytes" % (esc(path), a.size))

    @staticmethod
    def whole(a):
        """Whether cat has nothing to say against the file: that some of it cannot be read, or is damaged."""
        return not re.search(rb"^bcm: (?!The newest changes).*(?:damaged|unreadable|reading|EIO)", a.err, re.M)

    def rescue(self):
        """What is saved has a name that says so, and is named; under a real name it must be right."""
        a, got, says, said = self.exported("rescue", "--rescue")
        if not a:
            return
        saved = {p for p, e in got.items() if e["kind"] != "d" and re.search(rb"\.incomplete", p.rpartition(b"/")[2])
                 and p not in self.target.truth}
        folders = {p for p, e in got.items() if e["kind"] == "d" and p in self.target.truth}  # for what is saved in them
        self.given("rescue", a, {p: e for p, e in got.items() if p not in saved | folders}, says, said)
        if saved and a.code == check.OK:
            self.wrong("rescue", a, "%d files saved from an image that is not said to be damaged" % len(saved))
        text = check.plain(a.err) + b"".join(says)
        for path in sorted(saved):
            if path.rpartition(b"/")[2] not in text and not self.is_said(says, path):
                self.wrong("rescue", a, "%s: saved without a word" % esc(path))

    @staticmethod
    def is_said(says, saved):
        """Whether bcm @says something of the file that was @saved under another name."""
        return any(re.sub(rb"\.incomplete(-\d+)?", b"", saved) == p for p in says)


def attack(target, task, program, limit, memory, directory):
    with tempfile.TemporaryDirectory(dir=directory) as d:
        return Attack(target, task, check.Reader(program, limit, memory), d).run()


def attack_all(jobs, tasks, *args):
    """The result of each of @tasks, @jobs at a time; @args as attack() takes them, the target first."""
    target, *others = args
    if jobs == 1:
        for task in tasks:
            yield attack(target, task, *others)
        return
    pool = concurrent.futures.ProcessPoolExecutor(jobs)
    try:
        for f in [pool.submit(attack, target, task, *others) for task in tasks]:
            yield f.result()
    finally:
        pool.shutdown(cancel_futures=True)


class Tally:
    """What came of all variants."""
    def __init__(self):
        self.report, self.recipes = check.Report({}), []
        self.verdicts, self.undecided, self.variants = collections.Counter(), collections.defaultdict(list), 0
        self.hung = self.runs = self.peak = 0

    def add(self, target, r):
        name = "%s, image %d, seed %s, %s" % (target.name, r.task.number, r.task.seed, r.task.name)
        self.variants += 1
        self.runs += r.runs
        self.peak = max(self.peak, r.peak)
        self.verdicts[r.verdict or "failed"] += 1
        for kind, command, text in r.failures:
            self.report.fail(kind, name, command, text)
        self.hung += any(kind == "hang" for kind, _, _ in r.failures)
        for what, n in r.undecided.items():
            self.undecided[what].append((n, "%s: %s" % (name, r.example[what])))
        if r.failures or r.verdict == "undecided" or any(r.undecided[what] for what in RECIPES):
            self.recipes.append("%s\t%d\t%s\t%s" % (target.name, r.task.number, r.task.seed,
                                                    hostile.line(r.task.name, r.task.how).rstrip("\n")))

    def end(self):
        for what, where in sorted(self.undecided.items()):
            print("not decided: %s: %d times in %d variants, first in: %s" % (
                what, sum(n for n, _ in where), len(where), where[0][1]))
        if self.recipes:
            print("recipes: row, image, seed, variant, what, size or bits")
            print("\n".join(self.recipes))
        return self.report.end()


def run(options):
    bundle = check.Bundle(options.bundle, False)
    healthy = [r for r in bundle.rows if r not in check.REFUSED and r not in check.DAMAGED and r not in check.PLANNED]
    chosen = options.row or (healthy if options.wide else DEFAULT)
    unknown = set(chosen) - set(bundle.rows)
    if unknown:
        raise check.BadBundle("no such row: %s" % ", ".join(sorted(unknown)))
    program, tally, wanted = os.path.abspath(options.bcm), Tally(), 0
    print("hostile: %s" % check.Reader(program, options.limit).ask(["version"]).out.decode().strip(), flush=True)
    for name in chosen:
        with tempfile.TemporaryDirectory(prefix="hostile.") as work:
            target = Target(bundle, name, work)
            tasks = list(target.tasks(options.seeds))
            if options.seed:
                tasks = [Task(n, options.seed, *v) for n, path in enumerate(target.images)
                         for v in hostile.listing(path, options.seed)]
            if options.variant:
                tasks = [t for t in tasks if t.name == options.variant]
            wanted += len(tasks)
            before = collections.Counter(tally.verdicts)
            for result in attack_all(options.jobs, tasks, target, program, options.limit, options.memory << 20, work):
                tally.add(target, result)
                if tally.hung == check.MAX_HANGS:
                    break
            print("%-20s %s" % (name, ", ".join("%s %d" % v for v in sorted((tally.verdicts - before).items()))), flush=True)
        if tally.hung == check.MAX_HANGS:
            tally.report.fail("hang", name, "run", "not all was asked: %d variants hung" % tally.hung)
            break
    if not wanted:
        raise check.BadBundle("no such variant")
    code = tally.end()
    print("hostile: %s: %d variants of %d rows, %d runs of bcm, at most %d MiB of memory: %s" % (
        "FAILED" if code else "ok", tally.variants, len(chosen), tally.runs, tally.peak >> 20,
        ", ".join("%s %d" % v for v in sorted(tally.verdicts.items()))))
    return code


def positive(text):
    if int(text) < 1:
        raise ValueError(text)
    return int(text)


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("bundle")
    parser.add_argument("bcm")
    which = parser.add_mutually_exclusive_group()
    which.add_argument("--wide", action="store_true", help="every row that is not refused or damaged as it is")
    which.add_argument("--row", action="append", default=[], help="only this row (repeatable)")
    parser.add_argument("--seeds", type=positive, default=1, help="how many times 32 variants of each image file (default: 1)")
    parser.add_argument("--seed", help="this seed instead")
    parser.add_argument("--variant", help="only the variants of this name")
    parser.add_argument("--jobs", type=positive, default=1, help="variants at a time (default: 1)")
    parser.add_argument("--limit", type=positive, default=60, help="seconds one run of bcm may take (default: 60)")
    parser.add_argument("--memory", type=positive, default=check.MAX_MEMORY >> 20,
                        help="MiB of memory one run may hold (default: %(default)s)")
    options = parser.parse_args(argv)
    check.keep_out_of_tmp()
    os.environ.setdefault("TMPDIR", tempfile.gettempdir())  # for the processes of --jobs
    try:
        return run(options)
    except (check.BadBundle, check.Crash, check.Hang) as e:
        print("FAIL: %s" % e)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
