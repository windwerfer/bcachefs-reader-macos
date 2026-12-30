#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""Tests of check.py, with a stand-in for bcm that tells the truth, or one lie at a time. No engine and no real image:
the image files hold a few bytes, their trees and manifests are bcachefs-test-images's own.
Linux only (a Mac's disk does not take the row `names`). Run by scripts/images/test-check.sh."""

import contextlib
import io
import json
import os
import re
import shutil
import sys
import tempfile
import types
import unittest
from unittest import mock

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import check  # noqa: E402
import hostile  # noqa: E402
from bti import build, manifest, pack, rows  # noqa: E402  check.py has set the path

ROWS = ["v1.40-plain", "names", "v1.37-empty", "casefold", "multi-2dev", "encrypted", "unclean", "snapshots", "symlinks",
        "smoke-mixed", "trust", "future-minor-ok", "future-major", "damaged-dirent", "wrong-entries", "cut-off",
        "cut-off-clean", "damaged-inodes"]
SUPER = "".join("Field %d: value\n" % i for i in range(check.MIN_SUPER_LINES))
UPSTREAM = "#!/bin/sh\ncat <<'END'\n%sDevice 0: the host's disk\nEND\n" % SUPER
GHOST = "/mixed/ghost: no such inode\n"
LOST = {"path": "lost+found", "kind": "d", "perm": 0o700, "size": 0, "mtime": "1.000000000", "sha256": "-", "target": ""}
LIMIT = "20"
SUBVOLUMES = {
    "snapshots": "1 - 0 0 /\n2 ro,snapshot 1 1 /snaps/s1\n3 snapshot 1 1 /snaps/s2\n4 - 0 1 /vol\n"
                 "5 ro,snapshot 4 4 /vol/x/nested-snap\n6 ro,snapshot 1 1 /snaps/s3\n",
    "trust": "1 - 0 0 /\n2 - 0 1 /vols/a\n3 - 0 2 /vols/a/in-renamed\n4 ro,snapshot 2 1 /snaps/of-a\n"
             "5 - 0 1 /vols/renamed\n6 deleted 0 0 (a remark)\n7 snapshot 0 1 /snaps/of-gone\n"
             "8 ro,snapshot,deleted 6 0 (a remark)\n"}
LAST_WORDS = {
    "parts": "damaged file* saved as NAME.incomplete", "skipped": "damaged file* skipped",
    "left_out": "good file* left out: --rescue --all"}
# The row trust with its damage, as a right answer has it: what is refused, what is given but cannot be checked, and the folders
UNREAD = ["text/gone", "text/longer"]
UNSURE = ["kinds/file-as-folder", "kinds/file-as-link", "kinds/folder-as-file/inside.txt", "kinds/link-as-file", "links/a/lost",
          "names/to-file"]
UNSURE_FOLDERS = ["kinds/folder-as-file", "names/to-folder", "names/to-subvolume"]
CUT = ["cut/inserted.bin", "cut/collapsed.bin"]
TRUNCATED, TRUNCATED_TO = "cut/truncated.bin", 5000
NODE = ["many/d06/f48.txt", "many/d06/f49.txt"] + [
    p for d in ("07", "08", "09") for p in ["many/d" + d] + ["many/d%s/f%02d.txt" % (d, i) for i in range(50)]]


def index(files=0, given=None, missing=False):
    return "bcm: %s\n" % check.sentence(files, given, missing).decode()


# (what is tried, row, the lie, the failure it must give). Together they try each comparison of check.py.
LIES = [
    ("super: a line", "v1.40-plain", {"command": "show-super", "out": ["Field 7: value", "Field 7: other"]},
     "wrong answer: v1.40-plain: show-super: not upstream's text: line 8"),
    ("super: exit code", "v1.40-plain", {"command": "show-super", "code": 6}, "show-super: exit 6 instead of 0"),
    ("super of a refused image", "future-major", {"command": "show-super", "code": 6}, "refusal: show-super: not as on Linux"),
    ("list: exit code", "v1.40-plain", {"command": "list", "code": 6}, "list: exit 6 instead of 0"),
    ("a note on a row that was shut down", "v1.40-plain", {"command": "list", "more": "bcm: %s\n" % check.UNSAFE.decode()},
     "v1.40-plain: list: nothing was lost, but bcm says: This disk was not removed safely"),
    ("the same on a damaged row", "cut-off-clean", {"command": "cat", "more": "bcm: %s\n" % check.UNSAFE.decode()},
     "cut-off-clean: cat: nothing was lost, but bcm says: This disk"),
    ("an older state of a row that was shut down", "trust",
     {"command": "subvolumes", "code": 6, "more": "bcm: %s\n" % check.OLDER_STATE.decode()},
     "trust: subvolumes: nothing was lost, but bcm says: The newest changes"),
    ("a killed fixture lost nothing", "cut-off", {"command": "list", "more": "bcm: %s\n" % check.UNSAFE.decode()},
     "cut-off: list: nothing was lost, but bcm says: This disk"),
    ("a mark that is not there", "trust", {"command": "list", "more": "bcm: %s\n" % check.MARKED.decode()},
     "trust: list: nothing was lost, but bcm says: This disk is marked"),
    ("a note", "trust", {"command": "cat", "more": "bcm: note: /names/good.txt: x\n"}, "trust: cat: a note"),
    ("a sound index is said to be damaged: list", "trust", {"command": "list", "more": index()}, "trust: list: the index is sound"),
    ("the same of cat", "v1.40-plain", {"command": "cat", "more": index(1)}, "v1.40-plain: cat: the index is sound"),
    ("the same of a row with damaged files", "cut-off", {"command": "list", "more": index()}, "cut-off: list: the index is sound"),
    ("list: an entry is missing", "v1.40-plain", {"command": "list", "out": [r"^[^\n]* modes/readonly\n", ""]},
     "only in image: modes/readonly"),
    ("list: an entry too many", "v1.40-plain", {"command": "list", "out": [r"\Z", "d 0755 0 1.000000000 more\n"]},
     "only in bcm: more"),
    ("list: kind", "v1.40-plain", {"command": "list", "out": [r"^f(?=[^\n]* modes/readonly$)", "p"]},
     "modes/readonly: kind image f, bcm p"),
    ("list: mode", "v1.40-plain", {"command": "list", "out": [r"0444(?=[^\n]* modes/readonly$)", "0445"]},
     "modes/readonly: perm image 0444, bcm 0445"),
    ("list: size", "v1.40-plain", {"command": "list", "out": [r"3(?= \S+ modes/readonly$)", "4"]},
     "modes/readonly: size image 3, bcm 4"),
    ("list: time", "v1.40-plain", {"command": "list", "out": [r"\S+(?= modes/readonly$)", "7.000000000"]},
     "modes/readonly: mtime image"),
    ("list: a link's target", "v1.40-plain", {"command": "list", "out": ["-> nowhere", "-> somewhere"]},
     "links/dangling: target image nowhere/at/all, bcm somewhere/at/all"),
    ("list: order", "v1.40-plain", {"command": "list", "out": [r"\A([^\n]*\n)([^\n]*\n)", r"\2\1"]},
     "list: not the text from Linux"),
    ("list: no listing", "v1.40-plain", {"command": "list", "out": [r"\A", "nonsense\n"]}, "list: not a listing"),
    ("list: only Linux knows it", "snapshots", {"command": "list", "out": [r"\S+(?= vol$)", "7.000000000"]},
     "list: not the text from Linux"),
    ("list of an unclean image: nothing", "unclean", {"command": "list", "out": [r"\A.*\Z", ""]}, "list: nothing listed"),
    ("list of an unclean image: strange", "unclean", {"command": "list", "out": [r"\Z", "d 0755 0 1.000000000 more\n"]},
     "only in bcm: more"),
    ("list of an unclean image: mode", "unclean", {"command": "list", "out": [r"0644", "0600"]}, "perm image 0644, bcm 0600"),
    ("list of a damaged image: success", "damaged-dirent", {"command": "list", "code": 0}, "list: exit 0 instead of 6"),
    ("list of a damaged image: silence", "damaged-dirent", {"command": "list", "err": "damaged"},
     "list: the damaged /mixed/ghost is not named"),
    ("list of a damaged image: healthy one missing", "damaged-dirent",
     {"command": "list", "out": [r"^[^\n]* mixed/file-3.txt\n", ""]}, "only in image: mixed/file-3.txt"),
    ("a downgrade is not mentioned", "future-minor-ok", {"command": "list", "err": ""}, "says nothing of: Version downgrade"),
    ("cat: content", "v1.40-plain", {"command": "cat", "args": "modes/readonly", "out": ["ro", "rw"]},
     "cat: modes/readonly: other content"),
    ("cat: exit code", "v1.40-plain", {"command": "cat", "args": "modes/readonly", "code": 6},
     "cat: modes/readonly: other content: exit code 6"),
    ("cat: no such file, success", "v1.40-plain", {"command": "cat", "args": "/no such/file", "code": 0},
     "cat: exit 0 instead of 5"),
    ("cat: no such file, output", "v1.40-plain", {"command": "cat", "args": "/no such/file", "out": [r"\Z", "x"]},
     "cat: output for a file that is not there"),
    ("cat: the damaged entry", "damaged-dirent", {"command": "cat", "args": "ghost", "code": 0},
     "cat: exit 0 for the damaged entry"),
    ("cat: another case", "casefold", {"command": "cat", "args": "README.TXT", "code": 5}, "cat: README.TXT: other content"),
    ("cat of an unclean image", "unclean", {"command": "cat", "args": "d0/", "out": [r"\Z", "x"]}, "other content"),
    ("subvolumes: a line", "snapshots", {"command": "subvolumes", "out": ["ro,snapshot", "snapshot"]},
     "subvolumes: not those that were made: line 2"),
    ("subvolumes: exit code", "snapshots", {"command": "subvolumes", "code": 6}, "subvolumes: exit 6 instead of 0"),
    ("subvolumes: a deleted one is not said to be so", "trust", {"command": "subvolumes", "out": ["^6 deleted", "6 -"]},
     "subvolumes: not those that were made: line 6"),
    ("subvolumes: a renamed one", "trust", {"command": "subvolumes", "out": ["in-renamed", "in"]}, "made: line 3"),
    ("list of planned damage: success", "wrong-entries", {"command": "list", "code": 0}, "list: exit 0 instead of 6"),
    ("list of planned damage: one is not named", "wrong-entries", {"command": "list", "err": "bcm: not read: /text/gone: x\n"},
     "in expected.tsv: not read: text/longer"),
    ("list of planned damage: a good one is named", "cut-off", {"command": "list", "err": "bcm: not read: /cut/good.bin: x\n"},
     "wrong answer: cut-off: list: not read: cut/good.bin"),
    ("list of planned damage: a good one is missing", "cut-off-clean",
     {"command": "list", "out": [r"^[^\n]* cut/finished.bin\n", ""]}, "only in image: cut/finished.bin"),
    ("list of planned damage: a damaged one is given", "cut-off",
     {"command": "list", "out": [r"\Z", "f 0644 1 1.000000000 cut/inserted.bin\n"]},
     "in expected.tsv: only in image: cut/inserted.bin"),
    ("list of planned damage: a wrong folder is followed", "wrong-entries",
     {"command": "list", "out": [r"\Z", "f 0644 1 1.000000000 names/to-folder/x\n"]}, "only in bcm: names/to-folder/x"),
    ("list of a damaged node: silence", "damaged-inodes", {"command": "list", "err": ""},
     "list: of the index it says nothing, not"),
    ("list of a damaged node: another number", "damaged-inodes", {"command": "list", "err": index(151, missing=True)},
     "list: of the index it says"),
    ("list of a damaged node: twice", "damaged-inodes", {"command": "list", "more": index(152, missing=True)},
     "list: of the index it says"),
    ("list of a damaged node: files may be missing, unsaid", "damaged-inodes", {"command": "list", "err": index(152)},
     "list: of the index it says"),
    ("list of planned damage: files may be missing, for nothing", "wrong-entries",
     {"command": "list", "unsaid": "index is damaged", "more": index(6, missing=True)}, "list: of the index it says"),
    ("list of planned damage: what is in a wrong folder is not counted", "wrong-entries",
     {"command": "list", "unsaid": "index is damaged", "more": index(5)}, "list: of the index it says"),
    ("list of planned damage: the index", "wrong-entries", {"command": "list", "unsaid": "index is damaged"},
     "list: of the index it says nothing"),
    ("list of a damaged node: a file is named", "damaged-inodes",
     {"command": "list", "more": "bcm: not checked: /cut/good.bin: x\n"}, "list: not checked: cut/good.bin"),
    ("list of a damaged node: another mode", "damaged-inodes",
     {"command": "list", "out": [r"0755(?=[^\n]* many/d06$)", "0754"]}, "many/d06: perm image 0755, bcm 0754"),
    ("cat of a wrong entry", "wrong-entries", {"command": "cat", "args": "names/to-file$", "code": 0, "out": [r"\Z", "x"]},
     "cat: names/to-file: exit 0, other content"),
    ("cat of a wrong entry, another code", "wrong-entries", {"command": "cat", "args": "names/to-file$", "code": 5},
     "cat: names/to-file: exit 5, other content"),
    ("cat of a wrong entry, not a word", "wrong-entries", {"command": "cat", "args": "names/to-file$", "err": "x"},
     "cat: of the index it says nothing"),
    ("cat of a wrong entry, more than one", "wrong-entries", {"command": "cat", "args": "names/to-file$", "err": index(2)},
     "cat: of the index it says"),
    ("cat of a file that was cut off: success", "cut-off", {"command": "cat", "args": "inserted", "code": 0},
     "in expected.tsv: cut/inserted.bin: exit 6, right content"),
    ("cat of a file that was cut off: content", "cut-off", {"command": "cat", "args": "inserted", "out": [r"\Z", "x"]},
     "cut/inserted.bin: exit 6, other content"),
    ("cat of a truncated file: code", "cut-off", {"command": "cat", "args": "truncated", "code": 6},
     "wrong answer: cut-off: cat: cut/truncated.bin: exit 6, other content"),
    ("cat of a truncated file: content", "cut-off", {"command": "cat", "args": "truncated", "out": [r"\Z", "x"]},
     "wrong answer: cut-off: cat: cut/truncated.bin: exit 0, other content"),
    ("list of a truncated file: its old size", "cut-off-clean",
     {"command": "list", "out": [r"5000(?= \S+ cut/truncated.bin$)", "40027"]},
     "in expected.tsv: cut/truncated.bin: size image 40027, bcm 5000"),
    ("cat of a good file beside: code", "cut-off", {"command": "cat", "args": "many/", "code": 6}, ": exit 6, right content"),
    ("cat of a good file beside: content", "damaged-inodes", {"command": "cat", "args": "many/d0[^67]", "out": [r"\Z", "x"]},
     ": exit 0, other content"),
    ("cat of a file in the damaged node: success", "damaged-inodes", {"command": "cat", "args": "many/d07", "code": 0},
     ": exit 0, right content"),
    ("cat of a file in the damaged node: not a word", "damaged-inodes", {"command": "cat", "args": "many/d07", "err": "x"},
     "cat: of the index it says nothing"),
    ("cat of a good file beside: the index", "damaged-inodes", {"command": "cat", "args": "cut/", "more": index()},
     "exit 0, but the index is said to be damaged"),
    ("cat of no such file, in a damaged node", "damaged-inodes", {"command": "cat", "args": "/no such/file", "code": 6},
     "cat: exit 6 instead of 5"),
    ("no passphrase", "encrypted", {"command": "list", "code": 0}, "passphrase: no passphrase: exit 0"),
    ("the passphrase is printed", "encrypted", {"command": "list", "err": rows.PASSPHRASE.decode()},
     "passphrase: no passphrase: it was printed"),
    ("one of two images", "multi-2dev", {"command": "list", "args": r"\A[^:]*-1.img", "code": 0}, "multi-2dev-1.img alone: exit 0"),
    ("one of two images, other code", "multi-2dev", {"command": "list", "args": r"\A[^:]*-1.img", "code": 6}, "on Linux 4"),
    ("refusal: success", "future-major", {"command": "subvolumes", "code": 0}, "refusal: subvolumes: exit 0, want 4"),
    ("refusal: another message", "future-major", {"command": "cat", "err": "no"}, "refusal: cat: exit 4, want 4 and 'Unsupp"),
    ("refusal: output", "future-major", {"command": "list", "out": [r"\Z", "x"]}, "refusal: list: exit 4, want 4"),
    ("a write to the image", "v1.40-plain", {"command": "subvolumes", "write": 1},
     "image changed: v1.40-plain: subvolumes: v1.40-plain.img"),
    ("a write, then a crash", "v1.40-plain", {"command": "subvolumes", "write": 1, "crash": 1},
     "image changed: v1.40-plain: subvolumes: v1.40-plain.img"),
    ("a crash", "v1.40-plain", {"command": "subvolumes", "crash": 1}, "crash: v1.40-plain: subvolumes: subvolumes"),
    ("an unknown exit code", "v1.40-plain", {"command": "subvolumes", "code": 101}, "crash: v1.40-plain: subvolumes"),
]

READONLY = ["chmod", "modes/readonly", 0o644]  # a step, as all in "tree": STEPS in fake_bcm.py
EXPORT_LIES = [
    ("exit code", "v1.40-plain", {"code": 3}, "export: exit 3 instead of 0"),
    ("a file is missing, in silence", "v1.40-plain", {"tree": [READONLY, ["unlink", "modes/readonly"]]},
     "missing without a word: modes/readonly"),
    ("a file is missing", "v1.40-plain", {"tree": [READONLY, ["unlink", "modes/readonly"]], "code": 7, "err": "no room for /modes/readonly"},
     "wrong answer: v1.40-plain: export: missing modes/readonly"),
    ("a file too many", "v1.40-plain", {"tree": [["write", "more", ""]]}, "export: only in bcm: more"),
    ("content", "v1.40-plain", {"tree": [READONLY, ["write", "modes/readonly", "rw\n"]]}, "modes/readonly: sha256 image"),
    ("size", "v1.40-plain", {"tree": [READONLY, ["append", "modes/readonly", "x"]]}, "modes/readonly: size image 3, bcm 4"),
    ("mode", "v1.40-plain", {"tree": [READONLY]}, "modes/readonly: perm image 0444, bcm 0644"),
    ("time", "v1.40-plain", {"tree": [READONLY, ["touch", "modes/readonly"]]}, "modes/readonly: mtime image"),
    ("a directory's time", "v1.40-plain", {"tree": [["touch", "modes"]]}, "export: modes: mtime image"),
    ("a link's target", "v1.40-plain",
     {"tree": [["unlink", "links/dangling"], ["symlink", "links/dangling", "else"]]}, "links/dangling: target image"),
    ("a pipe is not counted", "v1.40-plain", {"err": ""}, "export: 0 special files counted, not 1"),
    ("a pipe is copied", "v1.40-plain", {"tree": [["mkfifo", "special-fifo"]]},
     "expectation: v1.40-plain: export: did not occur, so correct or remove its line in expected.tsv: missing special-fifo"),
    ("a refused image", "future-major", {"tree": [["mkdir", ""], ["write", "x", ""]]}, "refusal: export wrote files"),
    ("a damaged image: success", "damaged-dirent", {"code": 0}, "export: exit 0 instead of 6"),
    ("a damaged image: silence", "damaged-dirent", {"err": ""}, "export: the damaged /mixed/ghost is not named"),
    ("an unclean image: content", "unclean", {"tree": [["append to all", "d1", "x"]]}, "sha256 image"),
    ("a write to the image", "v1.40-plain", {"write": 1}, "image changed: v1.40-plain: export: v1.40-plain.img"),
    ("planned damage: success", "wrong-entries", {"code": 0}, "export: exit 0 instead of 6"),
    ("planned damage: a damaged file is there", "cut-off", {"tree": [["write", "cut/inserted.bin", ""]]},
     "in expected.tsv: missing cut/inserted.bin"),
    ("a damaged file is there, right and named", "cut-off", {"tree": [["write", "cut/collapsed.bin", "x"]]},
     "in expected.tsv: missing cut/collapsed.bin"),
    ("planned damage: a wrong entry is followed", "wrong-entries",
     {"tree": [["write", "names/to-folder/inside.txt", ""]]}, "only in bcm: names/to-folder/inside.txt"),
    ("planned damage: silence", "wrong-entries", {"err": "4 special files left out", "unlisted": "."}, "missing without a word: text/gone"),
    ("planned damage: other data in a file not checked", "wrong-entries", {"tree": [["append", "names/to-file", "x"]]},
     "in expected.tsv: names/to-file: content 7a68538163e30e96"),
    ("planned damage: one not checked is not named", "wrong-entries", {"unlisted": "/names/to-file: "},
     "export: of the index it says"),
    ("the same, and the number fits", "wrong-entries",
     {"unlisted": "/names/to-file: ", "unsaid": "index is damaged", "more": index(5, "copied")},
     "in expected.tsv: not checked: names/to-file"),
    ("planned damage: files may be missing, for nothing", "wrong-entries",
     {"unsaid": "index is damaged", "more": index(6, "copied", True)}, "export: of the index it says"),
    ("planned damage: a part of the index", "wrong-entries", {"list": "Damaged parts of the index: btrees: inodes\n"},
     "export: the list says of the index"),
    ("a damaged node: other data", "damaged-inodes", {"tree": [["append", "many/d07/f03.txt", "x"]]},
     "export: many/d07/f03.txt: sha256 image"),
    ("a damaged node: a file of it is missing", "damaged-inodes", {"tree": [["unlink unseen", "many/d07/f03.txt"]]},
     "export: missing many/d07/f03.txt"),
    ("a damaged node: not a word", "damaged-inodes", {"unsaid": "index is damaged"}, "export: of the index it says nothing"),
    ("a damaged node: another number", "damaged-inodes", {"unsaid": "index is damaged", "more": index(151, "copied", True)},
     "export: of the index it says"),
    ("a damaged node: files may be missing, unsaid", "damaged-inodes",
     {"unsaid": "index is damaged", "more": index(152, "copied")}, "export: of the index it says"),
    ("a damaged node: a file is not in the list", "damaged-inodes",
     {"unlisted": "/many/d09/f49.txt: ", "unsaid": "index is damaged", "more": index(151, "copied", True)},
     "export: does not name as not checked: many/d09/f49.txt"),
    ("a damaged node: a good file is in the list", "damaged-inodes",
     {"list": "not checked: /cut/good.bin: x\n", "unsaid": "index is damaged", "more": index(153, "copied", True)},
     "export: not checked: cut/good.bin"),
    ("a damaged node: a file is named on stderr", "damaged-inodes", {"more": "bcm: not checked: /many/d07/f03.txt: x\n"},
     "export: not checked: many/d07/f03.txt: on stderr"),
    ("a damaged node: a folder is not named", "damaged-inodes", {"unlisted": "/many/d08: "},
     "export: does not name as folder not checked: many/d08"),
    ("a damaged node: a good folder is named", "damaged-inodes", {"list": "folder not checked: /many/d05: x\n"},
     "wrong answer: damaged-inodes: export: folder not checked: many/d05"),
    ("a damaged node: which part is not in the list", "damaged-inodes", {"unlisted": "Damaged parts"},
     "export: the list says of the index"),
    ("planned damage: another verdict", "wrong-entries",
     {"unlisted": "/links/a/lost: ", "more": "bcm: not read: /links/a/lost: x\n"},
     "wrong answer: wrong-entries: export: not read: links/a/lost"),
    ("planned damage: the number of files", "cut-off", {"unsaid": "2 damaged files"},
     "export: damaged files skipped: 0 in the last words, not 2"),
    ("planned damage: a truncated file is not cut", "cut-off", {"tree": [["append", "cut/truncated.bin", "x"]]},
     "wrong answer: cut-off: export: cut/truncated.bin: size image 40027, bcm 5001"),
    ("a healthy image: the index", "trust", {"more": index()}, "trust: export: the index is sound"),
    ("a healthy image: exit 6", "trust", {"code": 6}, "trust: export: exit 6 instead of 0"),
    ("a healthy image: a file in the list", "trust", {"list": "not checked: /names/good.txt: x\n"},
     "trust: export: not checked: names/good.txt"),
    ("another healthy image: a file in the list", "v1.40-plain", {"list": "not checked: /modes/readonly: x\n"},
     "v1.40-plain: export: not checked: modes/readonly"),
    ("another healthy image: a folder in the list", "v1.40-plain", {"list": "folder not checked: /modes: x\n"},
     "v1.40-plain: export: folder not checked: modes"),
    ("a damaged image: a good file in the list", "damaged-dirent", {"list": "not read: /mixed/file-3.txt: x\n"},
     "damaged-dirent: export: not read: mixed/file-3.txt"),
    ("a healthy image: a file is named", "trust", {"more": "bcm: not read: /names/good.txt: x\n"},
     "wrong answer: trust: export: not read: names/good.txt"),
    ("a special file is not named", "trust", {"unlisted": "/nodes/char: "}, "does not name as not supported: nodes/char"),
    ("a special file is named on the screen", "trust", {"more": "bcm: not supported: /nodes/char: x\n"},
     "export: not supported: nodes/char: on stderr"),
    ("the number of files", "v1.40-plain", {"unsaid": "files copied"}, "export: files copied: 0 in the last words"),
    ("the number of links", "symlinks", {"unsaid": "links copied"}, "export: links copied: 0 in the last words"),
    ("a note about a good file", "v1.40-plain", {"more": "bcm: note: /modes/readonly: x\n"}, "v1.40-plain: export: a note"),
    ("a damaged node: a good file is missing", "damaged-inodes",
     {"tree": [["unlink unseen", "many/d05/f00.txt"]]},
     "export: missing many/d05/f00.txt"),
]
# A second export into the folder of the first
AGAIN_LIES = [
    ("another exit code", "v1.40-plain", {"code": 3}, "export: again: exit 3, not 0"),
    ("damage is not said again", "cut-off", {"code": 0}, "export: again: exit 0, not 6"),
    ("what nobody can check is called good", "damaged-inodes", {"code": 0}, "export: again: exit 0, not 6"),
    ("what nobody can check is called copied", "damaged-inodes",
     {"unsaid": "; that were there already", "more": "bcm: Part of the disk's index is damaged. 3 files were copied that could not be checked.\n"},
     "export: of the index it says "),
    ("what nobody can check is not listed", "damaged-inodes", {"unlisted": "^not checked: "},
     "export: again: its list has not the same that was not checked"),
    ("a file is overwritten", "v1.40-plain", {"tree": [["append", "d0/d1/d2/d3/f0.txt", "x"]]},
     "export: again: changed d0/d1/d2/d3/f0.txt"),
    ("a folder gets another mode", "v1.40-plain", {"tree": [["chmod", "modes", 0o700]]}, "export: again: changed modes"),
    ("something is copied", "v1.40-plain", {"more": "  1 file copied\n"}, "export: files copied: 1 in the last words, not 0"),
    ("what is there is not counted", "v1.40-plain", {"unsaid": "there already"},
     "export: files there already: 0 in the last words"),
    ("its own files are called different", "v1.40-plain", {"more": "1 of them has a different size or date.\n"},
     "export: again: its own files are called different"),
]
RESCUE_LIES = [
    ("a healthy image: exit code", "trust", {"code": 6}, "rescue: exit 6 instead of 0"),
    ("a healthy image: a file is saved", "trust", {"tree": [["write", "x.incomplete", "x"]]},
     "rescue: x.incomplete: other data"),
    ("success", "cut-off", {"code": 0}, "rescue: exit 0 instead of 6"),
    ("one is not saved", "cut-off", {"tree": [["unlink", "cut/inserted.bin.incomplete"]]},
     "in expected.tsv: cut/inserted.bin.incomplete: the data of cut/inserted.bin"),
    ("other data", "cut-off-clean", {"tree": [["append", "cut/inserted.bin.incomplete", "x"]]},
     "rescue: cut/inserted.bin.incomplete: other data"),
    ("the name of a good file", "cut-off", {"tree": [["rename", "cut/inserted.bin.incomplete", "inserted.bin"]]},
     "rescue: cut/inserted.bin: the data of cut/inserted.bin"),
    ("silence", "cut-off", {"err": "", "unlisted": "."}, "saved without a word: cut/inserted.bin.incomplete"),
    ("an empty folder", "cut-off", {"tree": [["mkdir", "names"]]}, "rescue: an empty folder: names"),
    ("a file of a damaged node is saved", "damaged-inodes", {"tree": [["write", "f03.unverified.txt", "x"]]},
     "rescue: f03.unverified.txt: other data"),
    ("a folder of a damaged node is not named", "damaged-inodes", {"unlisted": "/many/d08: "},
     "rescue: does not name as folder not checked: many/d08"),
    ("files that nobody can check are called good", "wrong-entries",
     {"unlisted": "^not checked: ", "unsaid": "index is damaged|good files", "more": "  9999 good files left out\n" + index()},
     "rescue: good files left out: 9999 in the last words"),
    ("one that nobody can check is not named", "wrong-entries", {"unlisted": "/links/a/lost: "},
     "in expected.tsv: not checked: links/a/lost"),
    ("files that nobody can check are not counted", "wrong-entries", {"unsaid": "index is damaged", "more": index()},
     "rescue: of the index it says"),
    ("files that are not there are counted as copied", "damaged-inodes", {"unsaid": "index is damaged", "more": index(152, "copied", True)},
     "rescue: of the index it says"),
    ("one is not in the list", "cut-off", {"unlisted": "/cut/inserted.bin: "},
     "rescue: not read: cut/inserted.bin: not in the list"),
    ("the number of what is saved", "cut-off", {"unsaid": "2 damaged files"},
     "rescue: damaged files saved: 0 in the last words, not 2"),
    ("the number of what is left out", "trust", {"unsaid": "good files left out"},
     "rescue: good files left out: 0 in the last words"),
    ("a write to the image", "trust", {"write": 1}, "image changed: trust: export: trust.img"),
]
# The same for hostile.py, on one variant: what is tried, row, the lies, the failure they must give
FIRST = r"[^\n]* modes/readonly\n"
GONE = {"command": "export", "tree": [READONLY, ["unlink unseen", "modes/readonly"]]}
ENDED = "bcm: Export finished with errors.\n"
PARTS = "Damaged parts of the index: btrees: %s\n"
WRONG = {"command": "export", "code": 6, "tree": [READONLY, ["append", "modes/readonly", "x"]]}
DOUBTED = dict(WRONG, err=ENDED + index(1, "copied"), list="not supported: /special-fifo: x\nnot checked: /modes/readonly: x\n")
SAVED_ONE = {"command": "rescue", "tree": [["write", "x.incomplete", "x"]]}
TOO_LARGE = "File too large (os error 27)\n"  # on Linux and on macOS
TOO_LARGE_CAT = {"command": "cat", "code": 3, "err": "bcm: standard output: " + TOO_LARGE, "out": [r"\Z", ""]}
UNWRITTEN = dict(GONE, code=3)
UNWRITTEN_LINE = "bcm: not written: /modes/readonly: out: "
OTHER_NAME = {"command": "export", "tree": [["rename unseen", "modes/readonly", "readonly (2)"]]}
HOSTILE_LIES = [
    ("a file has another name, and nothing says so", "v1.40-plain", [OTHER_NAME], "modes/readonly: missing without a word"),
    ("not zeroes after the data", "v1.40-plain", [dict(TOO_LARGE_CAT, bytes="\0" * 4096 + "x")], "cat: exit 3: d0/d1/d2/d3/f0.txt: other content"),
    ("cat fails on its output", "v1.40-plain", [dict(TOO_LARGE_CAT, err="bcm: standard output: x\n")],
     "cat: exit 3: an exit code that does not say"),
    ("a file is not written", "v1.40-plain", [dict(UNWRITTEN, more=UNWRITTEN_LINE + "x\n")],
     "export: exit 3: an exit code that does not say"),
    ("one is too large, another not written", "v1.40-plain",
     [dict(UNWRITTEN, more=UNWRITTEN_LINE + TOO_LARGE + "bcm: not written: /d0: x\n")], "export: exit 3: an exit code that does not say"),
    ("the limit of the output is gone", "v1.40-plain", [{"command": "cat", "code": 8, "err": "x"}],
     "cat: exit 8: an exit code that does not say"),
    ("a crash", "v1.40-plain", [{"command": "list", "crash": 1}], "crash: v1.40-plain, image 0, seed "),
    ("an unknown exit code", "v1.40-plain", [{"command": "cat", "code": 101}], "exit code 101"),
    ("a file that is there is not found", "v1.40-plain", [{"command": "cat", "code": 5}], "cat: exit 5: d0/d1/d2/d3/f0.txt: it is in the image"),
    ("an exit code for something else", "v1.40-plain", [{"command": "list", "code": 5}], "list: exit 5: an exit code that does"),
    ("no message", "v1.40-plain", [{"command": "list", "code": 6, "err": ""}], "list: exit 6: no message"),
    ("output of what was refused", "v1.40-plain", [{"command": "list", "code": 4, "err": "x"}], "that was not opened"),
    ("super", "v1.40-plain", [{"command": "show-super", "out": ["Field 7: value", "x"]}], "not the superblock: line 8"),
    ("subvolumes", "v1.40-plain", [{"command": "subvolumes", "out": [r"\Z", "2 - 0 0 /x\n"]}], "subvolumes: exit 0: not right: "),
    ("list: an entry is missing", "v1.40-plain", [{"command": "list", "out": [r"^" + FIRST, ""]}], "1 entries are not right"),
    ("list: a mode", "v1.40-plain", [{"command": "list", "out": [r"0444(?= " + FIRST + ")", "0445"]}], "entries are not right"),
    ("list: nonsense", "v1.40-plain", [{"command": "list", "code": 6, "err": "x", "out": [r"\A", "x\n"]}], "not a listing"),
    ("cat: wrong data, exit 0", "v1.40-plain", [{"command": "cat", "out": [r"\Z", "x"]}], "cat: exit 0: "),
    ("a file is missing without a word", "v1.40-plain", [GONE], "export: exit 0: modes/readonly: missing without a word"),
    ("a missing file is named, exit 0", "v1.40-plain", [dict(GONE, more="bcm: not read: /modes/readonly: x\n")],
     "export: exit 0: modes/readonly: missing: "),
    ("a pipe is missing without a word", "v1.40-plain", [{"command": "export", "unlisted": "/special-fifo: "}],
     "special-fifo: missing without a word"),
    ("another file is named", "v1.40-plain", [dict(GONE, code=7, more="bcm: not read: /modes/readonly2: x\n")],
     "export: exit 7: modes/readonly: missing without a word"),
    ("a file is missing, and only the exit code says so", "v1.40-plain", [dict(GONE, code=6, err=ENDED)],
     "export: exit 6: modes/readonly: missing without a word"),
    ("the same, but not that files may be missing", "v1.40-plain", [dict(GONE, code=6, err=ENDED + index())],
     "export: exit 6: modes/readonly: missing without a word"),
    ("files may be missing, but the list names another part", "v1.40-plain",
     [dict(GONE, code=6, err=ENDED + index(missing=True), list=PARTS % "extents")], "whether files may be missing does not fit"),
    ("the list names inodes, and not that files may be missing", "v1.40-plain",
     [{"command": "export", "code": 6, "err": ENDED + index(), "list": PARTS % "inodes"}], "whether files may be missing does not"),
    ("the list names snapshots, and not that files may be missing", "v1.40-plain",
     [{"command": "export", "code": 6, "err": ENDED + index(), "list": PARTS % "snapshots"}], "whether files may be missing does not"),
    ("wrong data, exit 6 but not named", "v1.40-plain", [dict(WRONG, err=ENDED + index())],
     "export: exit 6: modes/readonly: perm, size, mtime, sha256: not a word of it"),
    ("wrong data, not checked, exit 0", "v1.40-plain", [dict(DOUBTED, code=0)],
     "export: exit 0: modes/readonly: perm, size, mtime, sha256: named, but not by the exit code"),
    ("wrong data, not checked, without the sentence", "v1.40-plain", [dict(DOUBTED, err=ENDED)],
     "export: exit 6: modes/readonly: perm, size, mtime, sha256: named, but not by the exit code"),
    ("wrong data, not checked, another number", "v1.40-plain", [dict(DOUBTED, err=ENDED + index(2, "copied"))],
     "export: exit 6: 2 files not checked, but 1 in the list"),
    ("wrong data, not checked, other words", "v1.40-plain", [dict(DOUBTED, err=ENDED + index(1))], "other words on the index"),
    ("wrong data, not checked, said twice", "v1.40-plain", [dict(DOUBTED, err=ENDED + index(1, "copied") * 2)],
     "other words on the index"),
    ("wrong data of a file known to be damaged", "v1.40-plain", [dict(WRONG, err=ENDED, list="not read: /modes/readonly: x\n")],
     "export: exit 6: modes/readonly: known to be damaged, but there"),
    ("a folder not checked, without the sentence", "v1.40-plain",
     [{"command": "export", "code": 6, "err": ENDED, "list": "folder not checked: /modes: x\n"}], "but not a word on the index"),
    ("the index of a listing, exit 0", "v1.40-plain", [{"command": "list", "more": index()}], "but not by the exit code"),
    ("the index of cat, exit 0", "v1.40-plain", [{"command": "cat", "more": index(1)}], "but not by the exit code"),
    ("a note", "v1.40-plain", [{"command": "cat", "more": "bcm: note: /x: y\n"}], "cat: exit 0: a note"),
    ("cat: wrong data, exit 6, not a word", "v1.40-plain", [{"command": "cat", "code": 6, "err": "x\n", "out": [r"\Z", "x"]}],
     "cat: exit 6: d0/d1/d2/d3/f0.txt: other content"),
    ("cat: not found, not that files may be missing", "v1.40-plain", [{"command": "cat", "code": 5, "err": index()}],
     "it is in the image"),
    ("list: exit 6, another entry, not a word", "v1.40-plain",
     [{"command": "list", "code": 6, "err": "x", "out": ["-> nowhere", "-> x"]}], "not right, and not a word of it"),
    ("list: exit 6, an entry is missing, not a word", "v1.40-plain",
     [{"command": "list", "code": 6, "err": index(), "out": [r"^" + FIRST, ""]}], "modes/readonly: missing, and not a word of it"),
    ("a file too many", "v1.40-plain", [{"command": "export", "code": 6, "err": ENDED, "tree": [["write", "more", ""]]}],
     "export: exit 6: more: is not in the image: not a word of it"),
    ("no last words", "v1.40-plain", [{"command": "export", "code": 6, "err": "bcm: /: EIO\n"}], "export: exit 6: no last words"),
    ("saved from a good image", "v1.40-plain", [SAVED_ONE], "rescue: exit 0: 1 files saved from an image that is not said"),
    ("saved without a word", "v1.40-plain", [dict(SAVED_ONE, code=6, err=ENDED)], "x.incomplete: saved without a word"),
    ("saved under a real name", "v1.40-plain",
     [{"command": "rescue", "code": 6, "tree": [["mkdir", "modes"], ["write", "modes/readonly", "x"]]}],
     "rescue: exit 6: modes/readonly: "),
    ("a write to the image", "v1.40-plain", [{"command": "subvolumes", "write": 1}],
     ": subvolumes: v1.40-plain.img"),
]
# What is no failure: the lies, and what is said of them
OLDER_LIES = [{"command": "list", "out": [r"^f[^\n]*\n", ""]}, {"command": "cat", "out": [r"\A.*\Z", ""]},
              {"command": "export", "tree": [["unlink unseen", "d0/f00000"]]}]
OLDER_WORDS = {"code": 6, "more": "bcm: %s\n" % check.OLDER_STATE.decode()}
CUT_SHORT = "bcm: %s\n" % check.UNSAFE.decode()
REPLAYED = "journal read done, replaying entries 3-%d (unflushed 5-8)\n"
ONE_BACK = REPLAYED % 4 + CUT_SHORT  # the tests say that 4 is the flush before the newest
HOSTILE_TRUTHS = [
    ("all is refused", "v1.40-plain", [{"command": c, "code": 4, "err": "x", "out": [r"\A.*\Z", ""]} for c in (
        "show-super", "list", "subvolumes", "cat", "export", "rescue")], "of memory: refused 1"),
    ("a file is missing and named", "v1.40-plain", [dict(GONE, code=6, more="bcm: not read: /modes/readonly: a: b\n")],
     "of memory: damage said 1"),
    ("its folder is named", "v1.40-plain", [dict(GONE, code=6, more="bcm: not read: /modes: x\n")], "of memory: damage said 1"),
    ("a file is missing, and files may be", "v1.40-plain",
     [dict(GONE, code=6, err=ENDED + index(missing=True), list=PARTS % "extents, inodes")],
     "not decided: %s: 1 times in 1 variants, first in: v1.40-plain, image 0" % hostile.UNNAMED),
    ("a file has another name, and the list says so", "v1.40-plain",
     [dict(OTHER_NAME, list="other name: /modes/readonly -> modes/readonly (2)\n")], "of memory: right 1"),
    ("wrong data in a file not checked", "v1.40-plain", [DOUBTED], "not decided: %s: 1 times" % hostile.UNCHECKED),
    ("a listing of a damaged index", "v1.40-plain",
     [{"command": "list", "code": 6, "err": index(3), "out": ["-> nowhere", "-> x"]}], "not decided: " + hostile.LISTED),
    ("an entry is missing in a listing of a damaged index", "v1.40-plain",
     [{"command": "list", "code": 6, "err": index(missing=True), "out": [r"^" + FIRST, ""]}],
     "not decided: %s: 1 times in 1 variants" % hostile.UNLISTED),
    ("not found, and files may be missing", "v1.40-plain", [{"command": "cat", "code": 5, "err": index(missing=True)}],
     "not decided: %s: 2 times" % hostile.NOT_FOUND),
    ("a missing entry of a listing is named", "v1.40-plain",
     [{"command": "list", "code": 6, "err": "bcm: not read: /modes: x\n", "out": [r"^" + FIRST, ""]}], "of memory: damage said 1"),
    ("a size past the limit", "v1.40-plain", [dict(TOO_LARGE_CAT, bytes="\0" * 4096)],
     "not decided: %s: 2 times" % hostile.LIMITED),
    ("a file is too large for the target", "v1.40-plain", [dict(UNWRITTEN, more=UNWRITTEN_LINE + TOO_LARGE)],
     "not decided: %s: 1 times" % hostile.LIMITED),
]


def run(*args, program=check):
    """(exit code, output) of check.py, or of another @program, with @args."""
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        code = program.main(list(args))
    return code, out.getvalue()


class Test(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        check.keep_out_of_tmp()
        cls.dir = tempfile.mkdtemp(prefix="test-check.")
        cls.addClassCleanup(shutil.rmtree, cls.dir)
        cls.state, cls.build, cls.bundle = [os.path.join(cls.dir, n) for n in ("state", "build", "bundle")]
        os.makedirs(os.path.join(cls.state, "blobs"))
        cls.program = os.path.join(cls.dir, "bcm")
        with open(os.path.join(HERE, "fake_bcm.py"), encoding="utf-8") as f:
            text = f.read().replace("#!/usr/bin/env python3", "#!%s -IS" % sys.executable, 1)
        cls.write(cls.program, text, 0o755)
        cls.upstream = os.path.join(cls.dir, "bcachefs")
        cls.write(cls.upstream, UPSTREAM, 0o755)
        env = mock.patch.dict(os.environ, {"FAKE_BCM": cls.state})
        env.start()
        cls.addClassCleanup(env.stop)
        os.environ.pop("GITHUB_ACTIONS", None)
        cls.make_build()
        cls.lie()
        # As bundle.sh does it, but for the building itself: a stand-in generator copies what make_build made.
        cls.bti = os.path.join(cls.dir, "bti")
        cls.write(cls.bti, "import json, os, shutil, sys\nsys.path.insert(0, %r)\n"
                           "from bti.cli import main\nargs = sys.argv[1:]\n"
                           "if args[0] == 'build':\n"
                           "    json.dump(args, open(%r, 'w'))\n"
                           "    shutil.copytree(%r, args[args.index('--out') + 1])\n"
                           "else:\n    sys.exit(main())\n"
                  % (os.path.join(check.GENERATOR, "lib"), os.path.join(cls.dir, "args.json"), cls.build))
        with mock.patch.object(check, "BTI", cls.bti):
            cls.made = run("bundle", cls.bundle, cls.program, cls.upstream, "--profile", "windi-bundle", "--add-row",
                           "symlinks", "--fixture-bin", "/fixture", "--export", "--limit", LIMIT)
        # The same with one cat for each row: enough, and quick, where cat tells the truth.
        cls.quick = os.path.join(cls.dir, "quick")
        shutil.copytree(cls.bundle, cls.quick)
        with mock.patch.object(check, "CATS", 1), contextlib.redirect_stdout(io.StringIO()):
            check.check(types.SimpleNamespace(command="bundle", bundle=cls.quick, bcm=cls.program, limit=int(LIMIT),
                                              export=True), cls.upstream)

    @staticmethod
    def write(path, text, mode=0o644):
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)
        os.chmod(path, mode)

    @classmethod
    def lie(cls, *lies):
        cls.write(os.path.join(cls.state, "lies.json"), json.dumps(lies))

    @classmethod
    def make_build(cls):
        """What `bti build` leaves, with image files of a few bytes, and what the stand-in for bcm answers."""
        index = {"schema": build.SCHEMA, "rows": {}}
        truths = {}
        for name in ROWS:
            d, base = os.path.join(cls.build, name), rows.base_of(name)
            os.makedirs(d)
            entry = index["rows"][name] = dict(build.row_entry(name, None, True), status="built")
            if name in rows.ROWS:
                tree, truths[name] = rows.generate(name, d)
                for path, e in manifest.manifest(tree).items():
                    if e["kind"] == "f":
                        shutil.copyfile(os.path.join(os.fsencode(tree), path), os.path.join(cls.state, "blobs", e["sha256"]))
                shutil.rmtree(tree)
                entry["manifest"] = name + "/manifest.tsv"
            if name in rows.INODE_NODES:
                cls.write(os.path.join(d, "damaged.tsv"), rows.node_text(name, [p.encode() for p in NODE]))
                entry["damaged"] = name + "/damaged.tsv"
            secret = rows.passphrase(name)
            if secret:
                with open(os.path.join(d, "passphrase"), "wb") as f:
                    f.write(secret)
                entry["passphrase"] = name + "/passphrase"
            if os.path.exists(os.path.join(d, "ops.txt")):
                entry["ops"] = name + "/ops.txt"
            images = build.images_of(name, d)
            for image in images:
                cls.write(image, "stand-in for %s\n" % os.path.basename(image))
            entry["images"] = build.image_entries(images)
            cls.write_answers(name, truths[base or name], entry, secret, len(images))
        with open(os.path.join(cls.state, "blobs", check.hashlib.sha256(b"").hexdigest()), "wb"):
            pass
        build.write_index(cls.build, index)

    @classmethod
    def write_answers(cls, name, truth, entry, secret, images):
        entries = [LOST] + [
            {"path": manifest.esc(p), "kind": e["kind"], "perm": e["perm"], "size": e["size"], "sha256": e["sha256"],
             "mtime": "2.000000000" if e["mtime"] == "-" else e["mtime"], "target": manifest.esc(e["target"] or b"")}
            for p, e in sorted(truth.items())]
        if name == "unclean":  # the format was killed: only the first files, and one of them cut short
            files = [e for e in entries if e["kind"] == "f"][:1000]
            files[-1] = dict(files[-1], size=0, sha256=check.hashlib.sha256(b"").hexdigest())
            entries = sorted([e for e in entries if e["kind"] == "d"] + files, key=lambda e: e["path"])
        planned = cls.planned(name, entries) if name in check.PLANNED else {}
        entries = planned.pop("entries", entries)
        damaged = name in check.DAMAGED or name in check.PLANNED
        refusal = check.REFUSED.get(name)
        cls.write(os.path.join(cls.state, name + ".json"), json.dumps(dict({
            "entries": entries, "images": images, "super": SUPER, "secret": secret.decode(),
            "code": check.READ if damaged else 0,
            "says": GHOST if damaged else check.ACCEPTED[name].decode() + "\n" if name in check.ACCEPTED else "",
            "refusal": refusal and [refusal[0], refusal[1].decode()],
            "casefold": name == "casefold",
            "details": "", "says_cat": "",
            "subvolumes": SUBVOLUMES.get(name, "1 - 0 0 /\n"),
            "cats": {}, "export": None, "rescue": [], "says_export": "", "says_list": "",
            "saved": "  %d good files left out\n" % sum(e["kind"] in "fl" for e in entries),
            "listing": "".join("%s %04o %d %s %s%s\n" % (e["kind"], e["perm"], e["size"], e["mtime"], e["path"],
                                                         " -> " + e["target"] if e["kind"] == "l" else "") for e in entries),
        }, **planned)))

    @classmethod
    def planned(cls, name, entries):
        """The answers for a row made from trust, whose listing would have these @entries without the damage."""
        by = {e["path"]: e for e in entries}

        def saved(names):
            """The entries of (new name, the file with its data) @names, and the directories they need."""
            heads = sorted({n[:i] for n, _ in names for i, c in enumerate(n) if c == "/"})
            return [dict(LOST, path=h) for h in heads] + [dict(by[of], path=n) for n, of in names]

        def lines(names, what, why="damaged", part=None):
            return "".join("bcm: %s: /%s: %s%s\n" % (what, n, why, "; the rest is in " + os.path.basename(part[n])
                                                     if part and n in part else "") for n in names)

        def last(**counts):
            """The last words, in the order of ending.rs."""
            return "".join("  %d %s\n" % (counts[k], text.replace("*", "" if counts[k] == 1 else "s"))
                           for k, text in LAST_WORDS.items() if counts.get(k))

        def good(left):
            return sum(e["kind"] in "fl" for e in left)

        if name == "wrong-entries":
            left = [e for e in entries if e["path"] not in UNREAD + ["links/b/lost"]]
            left += [dict(by["names/good.txt"], path="names/to-file")]
            left += [dict(LOST, path=p) for p in UNSURE_FOLDERS[1:]]
            by.update({e["path"]: e for e in left})
            folders = lines(UNSURE_FOLDERS, "folder not checked")
            cats = {p: by[p]["sha256"] for p in UNSURE if by[p]["kind"] == "f"}
            cats.update({"names/to-folder/inside.txt": by["names/folder/inside.txt"]["sha256"],
                         "names/to-subvolume/empty": check.hashlib.sha256(b"").hexdigest()})
            return {"entries": left, "says": lines(UNREAD, "not read"), "says_list": index(len(UNSURE)), "says_cat": index(1),
                    "export": [dict(e, perm=0o700) if e["path"] == UNSURE_FOLDERS[0] else e for e in left],
                    "says_export": lines(UNSURE, "not checked") + folders + last(skipped=2) + index(6, "copied"),
                    "saved": lines(UNREAD, "not read") + lines(UNSURE, "not checked") + folders
                             + last(skipped=2, left_out=good(left) - len(UNSURE)) + index(6),
                    "cats": dict({p: [6, sha] for p, sha in cats.items()}, **{"links/b/lost": [5, None]})}
        if name == "damaged-inodes":
            by["many/d07"]["perm"] = 0o754
            files = [p for p in NODE if by[p]["kind"] == "f"]
            folders = lines([p for p in NODE if p not in files], "folder not checked")
            return {"says_list": index(len(files), missing=True), "says_cat": index(1, missing=True), "says": "",
                    "details": "Damaged parts of the index: btrees: inodes\n",
                    "says_export": folders + lines(files, "not checked") + index(len(files), "copied", True),
                    "saved": folders + lines(files, "not checked") + last(left_out=good(entries) - len(files))
                             + index(len(files), missing=True),
                    "cats": {p: [6, by[p]["sha256"]] for p in files}}
        blobs = os.path.join(cls.state, "blobs")
        with open(os.path.join(blobs, by[TRUNCATED]["sha256"]), "rb") as f:
            data = f.read(TRUNCATED_TO)
        sha = check.hashlib.sha256(data).hexdigest()
        with open(os.path.join(blobs, sha), "wb") as f:
            f.write(data)
        by[TRUNCATED].update(size=TRUNCATED_TO, sha256=sha)
        left = [e for e in entries if e["path"] not in CUT]
        part = {p: p + ".incomplete" for p in CUT}
        return {"entries": left, "says": lines(CUT, "not read"), "rescue": saved([(n, p) for p, n in part.items()]),
                "says_export": last(skipped=2),
                "saved": lines(CUT, "not read", part=part) + last(parts=2, left_out=good(left)),
                "cats": {p: [6, by[p]["sha256"]] for p in CUT}}

    def setUp(self):
        self.lie()

    def check(self, *args):
        return run("check-bundle", self.bundle, self.program, "--limit", LIMIT, *args)

    def check_quickly(self, *args):
        with mock.patch.object(check, "CATS", 1):
            return run("check-bundle", self.quick, self.program, "--limit", LIMIT, *args)

    def assert_fails(self, text, result):
        code, out = result
        self.assertEqual(code, 1, out)
        self.assertIn(text, "\n".join(line for line in out.splitlines() if line.startswith("FAIL: ")))

    def copy(self):
        path = os.path.join(self.dir, "copy")
        self.addCleanup(shutil.rmtree, path)
        shutil.copytree(self.bundle, path)
        return path

    def edit(self, path, change):
        with open(path, encoding="utf-8") as f:
            data = json.load(f)
        change(data)
        self.write(path, json.dumps(data))

    def test_bundle(self):
        code, out = self.made
        self.assertEqual(code, 0, out)
        self.assertIn("bundle: ok: %d rows" % len(ROWS), out)
        self.assertNotIn("NOT CHECKED", out)
        self.assertFalse(os.path.exists(self.bundle + ".build"))
        with open(os.path.join(self.dir, "args.json"), encoding="utf-8") as f:
            self.assertEqual(json.load(f), ["build", "--out", self.bundle + ".build", "--bcachefs-bin", self.upstream,
                                            "--fixture-bin", "/fixture", "--profile", "windi-bundle", "--row", "symlinks"])

    def test_truth_passes(self):
        code, out = self.check()
        self.assertEqual(code, 0, out)
        self.assertIn("EXPORT WAS NOT CHECKED", out)
        code, out = self.check("--export")
        self.assertEqual(code, 0, out)
        self.assertNotIn("EXPORT WAS NOT CHECKED", out)

    def test_each_lie_is_found(self):
        for what, row, lie, failure in LIES:
            with self.subTest(what):
                self.lie(lie)
                self.assert_fails(failure, (self.check if lie["command"] == "cat" else self.check_quickly)("--row", row))

    def test_each_wrong_export_is_found(self):
        for what, row, lie, failure in EXPORT_LIES:
            with self.subTest(what):
                self.lie(dict(lie, command="export"))
                self.assert_fails(failure, self.check_quickly("--row", row, "--export"))
                self.assertEqual(self.check_quickly("--row", row)[0], 0, "export ran without --export")

    def test_each_wrong_second_export_is_found(self):
        for what, row, lie, failure in AGAIN_LIES:
            with self.subTest(what):
                self.lie(dict(lie, command="export again"))
                self.assert_fails(failure, self.check_quickly("--row", row, "--export"))

    def test_each_wrong_rescue_is_found(self):
        for what, row, lie, failure in RESCUE_LIES:
            with self.subTest(what):
                self.lie(dict(lie, command="rescue"))
                self.assert_fails(failure, self.check_quickly("--row", row, "--export"))

    def test_hang(self):
        self.lie({"command": "subvolumes", "hang": 1})
        self.assert_fails("hang: v1.40-plain: subvolumes: subvolumes",
                          run("check-bundle", self.bundle, self.program, "--row", "v1.40-plain", "--limit", "2"))

    def test_memory(self):
        """Too much for a moment, and as long as it runs."""
        with mock.patch.object(check.Reader.__init__, "__defaults__", (200 << 20,)):
            for lie in ({}, {"hang": 1}):
                self.lie(dict(lie, command="subvolumes", memory=300))
                self.assert_fails("memory: v1.40-plain: subvolumes: subvolumes", self.check_quickly("--row", "v1.40-plain"))

    def attack(self, *args, no_checksum=False, numbers=(2, 4, 7), named=(7,)):
        """hostile.py; the images of the tests have no superblock to tell where the journal is, or whether it has a
        checksum. All of the first block is a journal, whose flushes have these @numbers; the entries @named name a file."""
        written = [(n, True, b"f00000" if n in named else b"") for n in numbers]
        with mock.patch.object(hostile, "entries", return_value=written), \
                mock.patch.object(hostile, "journal", return_value=[(0, check.BLOCK)]), \
                mock.patch.object(hostile, "no_checksum", return_value=no_checksum), \
                mock.patch.object(hostile, "superblock_of", return_value=[(0, check.BLOCK)]):
            return run(self.bundle, self.program, "--limit", LIMIT, *args, program=hostile)

    def attack_once(self, row, *args, **how):
        return self.attack("--row", row, "--variant", "flip-00-block0", *args, **how)

    def test_hostile_truth_passes(self):
        code, out = self.attack("--row", "v1.40-plain", "--jobs", "2")
        self.assertEqual(code, 0, out)
        self.assertIn("hostile: ok: 32 variants of 1 rows, 224 runs of bcm", out)
        self.assertIn("of memory: right 32", out)
        code, out = self.attack("--wide", "--variant", "flip-00-block0", "--seeds", "2", "--jobs", "3")
        self.assertEqual(code, 0, out)
        self.assertIn("ok: 26 variants of 12 rows", out)  # two images in multi-2dev

    def test_each_hostile_lie_is_found(self):
        for what, row, lies, failure in HOSTILE_LIES:
            with self.subTest(what):
                self.lie(*lies)
                code, out = self.attack_once(row)
                self.assert_fails(failure, (code, out))
                self.assertIn("recipes: ", out)

    def test_what_is_no_failure(self):
        for what, row, lies, text in HOSTILE_TRUTHS:
            with self.subTest(what):
                self.lie(*lies)
                code, out = self.attack_once(row)
                self.assertEqual(code, 0, out)
                self.assertIn(text, out)
                recipe = any("not decided: " + what in out for what in hostile.RECIPES)
                self.assertEqual("recipes: " in out, recipe, out)
                if text.startswith("of memory"):
                    self.assertNotIn("not decided", out)

    def test_an_older_state(self):
        """Right only where the journal is damaged, if bcm says so and ends with an error, and not with a file that never
        was."""
        self.lie(*[dict(lie, **OLDER_WORDS) for lie in OLDER_LIES])
        code, out = self.attack_once("unclean")
        self.assertEqual(code, 0, out)
        self.assertRegex(out, "not decided: %s: [1-9]" % hostile.OLDER_SAID)
        self.assertIn("damage said 1", out)
        for unnamed in (hostile.UNNAMED, hostile.UNLISTED, hostile.LISTED):
            self.assertNotIn(unnamed, out)
        self.lie({"command": "export", "code": 6, "more": "x\n", "tree": [["append", "d0/f00000", "x"]]})
        self.assert_fails("export: exit 6: d0/f00000: size, mtime, sha256: not a word of it", self.attack_once("unclean"))
        newer = {"command": "export", "code": 6, "err": ENDED, "tree": [["touch", "d0", [9, 9]]]}
        self.lie(newer)
        self.assert_fails("export: exit 6: d0: mtime: not a word of it", self.attack_once("unclean"))
        self.lie(dict(newer, err=ENDED + index(), list="folder not checked: /d0: x\n"))
        self.assertEqual(self.attack_once("unclean")[0], 0)
        self.lie(dict(OLDER_WORDS, command="export", tree=[["chmod", "d0/f00000", 0o600]]))
        self.assert_fails("export: exit 6: d0/f00000: perm: not a word of it", self.attack_once("unclean"))

    def test_the_state_one_flush_back(self):
        """With exit code 0 only that, by its number in the journal, and only with the words on what was cut off."""
        lies = [dict(lie, more=ONE_BACK) for lie in OLDER_LIES]
        self.lie(*lies)
        code, out = self.attack_once("unclean")
        self.assertEqual(code, 0, out)
        self.assertIn("not decided: %s: " % hostile.OLDER, out)
        self.assertIn("undecided 1", out)
        self.assertIn("\nunclean\t0\t", out)
        with mock.patch.object(hostile, "touches", return_value=False):
            self.assert_fails("1 entries are not right", self.attack_once("unclean"))
        self.assert_fails("1 entries are not right", self.attack_once("unclean", numbers=(7,)))
        for named in ((), (2,), (4,), (4, 7)):  # it was there before the newest flush
            self.assert_fails("1 entries are not right", self.attack_once("unclean", named=named))
        for lie, failure in zip(OLDER_LIES, ("list: exit 0: 1 entries are not right", "cat: exit 0: ",
                                             "export: exit 0: d0/f00000: missing without a word")):
            for more in ("", CUT_SHORT, REPLAYED % 4, REPLAYED % 2 + CUT_SHORT, REPLAYED % 7 + CUT_SHORT, ONE_BACK + OLDER_WORDS["more"]):
                with self.subTest(lie["command"], more=more):
                    self.lie(dict(lie, more=more))
                    self.assert_fails(failure, self.attack_once("unclean"))
        gone = {"command": "cat", "code": 5, "err": "x\n", "out": [r"\A.*\Z", ""]}
        self.lie(gone)
        self.assert_fails(": cat: exit 5: d0/f00000: it is in the image", self.attack_once("unclean"))
        self.lie(dict(gone, args="d0/f00000", more=ONE_BACK))
        code, out = self.attack_once("unclean")
        self.assertEqual(code, 0, out)
        self.assertIn(": cat: d0/f00000 is missing", out)
        for never in ([r"\Z", "f 0644 1 1.000000000 more\n"], [r"0644 \d+(?= \S+ d0/f00000$)", "0644 %d" % 2**60],
                      [r"0644(?= \d+ \S+ d0/f00000$)", "0000"], [r"\S+(?= d0/f00000$)", "9999999999.000000000"]):
            with self.subTest(never):
                self.lie({"command": "list", "out": never, "more": ONE_BACK})
                self.assert_fails("1 entries are not right", self.attack_once("unclean"))
        path = os.path.join(self.dir, "tree")
        self.addCleanup(shutil.rmtree, path)
        with open(os.path.join(os.fsencode(rows.generate("unclean", path)[0]), b"d0/f00000"), "rb") as f:
            start = f.read(8).decode("latin-1")
        for text, right in ((start, True), (start[:-1] + chr(ord(start[-1]) ^ 1), False)):
            self.lie({"command": "cat", "args": "d0/f00000", "out": [r"\A.*\Z", ""], "bytes": text, "more": ONE_BACK})
            code, out = self.attack_once("unclean")
            self.assertEqual(code, 0 if right else 1, out)
            self.assertIn("not decided: " + hostile.OLDER if right else "d0/f00000: other content, 8 bytes", out)
        self.lie({"command": "export", "tree": [["chmod", "d0/f00000", 0o600]], "more": ONE_BACK})
        self.assert_fails("export: exit 0: d0/f00000: perm: not a word of it", self.attack_once("unclean"))

    def test_the_entries_of_a_journal(self):
        """By the magic made from the superblock's internal UUID, and only whole ones."""
        self.assertEqual(hostile.crc32c(b"123456789"), 0xe3069283)
        path = os.path.join(self.dir, "journal")
        magic = int.from_bytes(b"12345678", "little") ^ hostile.JSET_MAGIC

        def entry(seq, flags=hostile.CRC32C, last_seq=1, magic=magic):
            text = hostile.HEADER.pack(magic, seq, 0, flags, 1, 0, last_seq) + b"contents"
            return hostile.crc32c(text).to_bytes(16, "little") + text

        with open(path, "wb") as f:
            for at, what in ((4096 + 40, b"12345678"), (8192, entry(3)), (8704, entry(5)), (9216, entry(6, last_seq=0)),
                             (9728, entry(7, hostile.CRC32C | hostile.NO_FLUSH)), (10240, entry(8)[:-1] + b"x"),
                             (10752, entry(9, magic=1)), (11264 + 8, entry(10)), (20480, entry(11))):
                f.seek(at)
                f.write(what)
            f.truncate(24576)
        found = list(hostile.entries(path, [(8192, 16384)]))
        self.assertEqual([e[:2] for e in found], [(3, True), (5, True), (6, False), (7, False)])
        self.assertTrue(all(e[2].endswith(b"contents") for e in found))

    def test_a_killed_writer_leaves_an_older_state(self):
        """check.py takes that for right in the row `unclean`, if the exit code says it too."""
        every = [dict(OLDER_WORDS, command=c, args=r"\A(?!.*/no such)") for c in (
            "list", "subvolumes", "cat", "export", "export again")]
        self.lie(*every)
        code, out = self.check_quickly("--row", "unclean", "--export")
        self.assertEqual(code, 0, out)
        self.assertIn("unclean: bcm reads an older state, and says so: ", out)
        self.assertEqual(self.check_quickly("--row", "v1.40-plain", "--export")[0], 1)
        for lie in every[:-1]:  # the second export only has to end as the first
            self.lie(dict(lie, code=0))
            self.assert_fails("unclean: %s: " % lie["command"], self.check_quickly("--row", "unclean", "--export"))

    def test_what_a_killed_format_leaves(self):
        path = os.path.join(self.dir, "whole")
        with open(path, "wb") as f:
            f.write(b"12345")
        sha = lambda data: check.hashlib.sha256(data).hexdigest()
        file = {"kind": "f", "perm": 0o4644, "size": 5, "mtime": "7.5", "sha256": sha(b"12345"), "target": None}
        link = dict(file, kind="l", perm=0o777, sha256="-", target=b"to")
        for whole, change, possible in (
                (file, {}, True), (file, {"sha256": "-"}, True), (file, {"size": 4, "sha256": sha(b"1234")}, True),
                (file, {"size": 0, "sha256": sha(b"")}, True), (file, {"size": 4, "sha256": sha(b"1235")}, False),
                (file, {"perm": 0o644, "mtime": "100.0"}, True), (file, {"mtime": "160.9"}, True),
                (file, {"sha256": "b"}, False), (file, {"size": 6, "sha256": "-"}, False), (file, {"perm": 0}, False),
                (file, {"mtime": "99.9"}, False), (file, {"mtime": "161.0"}, False), (file, {"kind": "d"}, False),
                (dict(file, mtime="-"), {"mtime": "9.0"}, True),
                (link, {}, True), (link, {"size": 0}, True), (link, {"target": b"else"}, False)):
            with self.subTest(change, kind=whole["kind"]):
                self.assertEqual(hostile.could_be(whole, dict(whole, **change), 100, path), possible)
        self.assertFalse(hostile.could_be(None, file, 100, path))

    def test_a_superblock_without_a_checksum(self):
        """Another field is no failure only in a row that NO_CHECKSUM names, without a checksum, and for a bit in there."""
        row, = hostile.NO_CHECKSUM
        lie = {"command": "show-super", "out": ["Field 7: value", "Field 7: x"]}
        self.lie(lie)
        code, out = self.attack_once(row, no_checksum=True)
        self.assertEqual(code, 0, out)
        self.assertIn("not decided: %s: 1 times in 1 variants" % hostile.FIELD, out)
        self.assertIn("undecided 1", out)
        self.assert_fails("not the superblock: line 8", self.attack_once(row))
        self.assert_fails("not the superblock: line 8", self.attack_once("v1.40-plain", no_checksum=True))
        with mock.patch.object(hostile, "touches", return_value=False):
            self.assert_fails("not the superblock: line 8", self.attack_once(row, no_checksum=True))
        self.lie(dict(lie, code=6))
        self.assert_fails("no message", self.attack_once(row, no_checksum=True))
        self.lie({"command": "subvolumes", "out": [r"\Z", "2 - 0 0 /x\n"]})
        self.assert_fails("subvolumes: exit 0: not right", self.attack_once(row, no_checksum=True))

    def test_hostile_limits(self):
        self.lie({"command": "list", "hang": 1})
        code, out = self.attack("--row", "v1.40-plain", "--limit", "1")
        self.assert_fails("hang: v1.40-plain, image 0, seed ", (code, out))
        self.assert_fails("not all was asked: 3 variants hung", (code, out))
        for lie in ({}, {"hang": 1}):
            self.lie(dict(lie, command="list", memory=300))
            self.assert_fails("memory: v1.40-plain, image 0, seed ", self.attack_once("v1.40-plain", "--memory", "200"))

    def test_a_recipe_is_enough(self):
        self.lie({"command": "list", "crash": 1})
        out = self.attack_once("v1.40-plain", "--seed", "a seed")[1]
        recipe = out.partition("recipes: ")[2].splitlines()[1].split("\t")
        self.assertEqual(recipe[:5], ["v1.40-plain", "0", "a seed", "flip-00-block0", "flip"])
        again = self.attack("--row", recipe[0], "--seed", recipe[2], "--variant", recipe[3])[1]
        self.assertEqual(again.partition("recipes: ")[2].splitlines()[1].split("\t"), recipe)
        self.assert_fails("no such variant", self.attack("--row", "v1.40-plain", "--variant", "x"))
        self.assert_fails("no right answer to compare with", self.attack("--row", "cut-off"))

    def test_damaged_copies(self):
        """As bcachefs-test-images makes them; and any other byte is noticed."""
        image, theirs, ours = [os.path.join(self.dir, n) for n in ("big", "theirs", "ours")]
        with open(image, "wb") as f:
            for at in (0, 5000, check.BLOCK - 1, 2 * check.BLOCK + 7):
                f.seek(at)
                f.write(b"some bytes")
            f.truncate(3 * check.BLOCK + 512)
        for name, how in hostile.hostile.listing(image, "x"):
            with self.subTest(name):
                hostile.hostile.mutate(image, theirs, how)
                hostile.write(ours, hostile.blocks(image, how))
                self.assertEqual(check.file_sha(theirs), check.file_sha(ours))
                self.assertTrue(hostile.holds(theirs, hostile.blocks(image, how)))
                with open(ours, "ab") as f:
                    f.write(b"x")
                self.assertFalse(hostile.holds(ours, hostile.blocks(image, how)))
        self.assertFalse(hostile.holds(image, hostile.blocks(image, ("flip", [8 * check.BLOCK]))))

    def test_where_the_journal_is(self):
        """The runs of journal_v2 and the buckets of the older field, by a superblock made here; and its checksum."""
        sb, pack_into = hostile.superblock, hostile.struct.pack_into
        for field, want in ((9, [(10 * 4096, 12 * 4096)]), (0, [(10 * 4096, 11 * 4096), (2 * 4096, 3 * 4096)])):
            data = bytearray(3 * 4096)
            pack_into("<I", data, sb.SB_OFFSET + sb.SB_U64S, 3 + 8)
            at = sb.SB_OFFSET + sb.SB_FIELDS
            pack_into("<IIQQ", data, at, 3, field, 10, 2)
            pack_into("<IIH", data, at + 24, 8, 11, 32)
            pack_into("<H", data, at + 24 + 16 + 26, 8)
            path = os.path.join(self.dir, "superblock")
            with open(path, "wb") as f:
                f.write(data)
            self.assertEqual(hostile.journal(path), want)
            self.assertTrue(hostile.no_checksum(path))
            data[sb.SB_OFFSET + sb.SB_FLAGS0] = sb.CSUM_CRC32C_NONZERO << 2 | 3
            with open(path, "wb") as f:
                f.write(data)
            self.assertFalse(hostile.no_checksum(path))
        self.assertTrue(hostile.touches(("truncate", 5), [(0, 6)]))
        self.assertFalse(hostile.touches(("truncate", 6), [(0, 6)]))
        self.assertTrue(hostile.touches(("flip", [99, 47]), [(5, 6)]))
        self.assertFalse(hostile.touches(("flip", [48]), [(5, 6)]))

    def test_no_bundle_with_a_wrong_answer(self):
        out = os.path.join(self.dir, "bad")
        self.addCleanup(shutil.rmtree, out)
        self.lie({"command": "cat", "args": "modes/readonly", "out": ["ro", "rw"]})
        with mock.patch.object(check, "BTI", self.bti):
            self.assert_fails("modes/readonly", run("bundle", out, self.program, self.upstream, "--profile", "x"))
        self.assertFalse(os.path.exists(os.path.join(out, check.ANSWERS)))
        self.assert_fails("answers.json", run("check-bundle", out, self.program))

    def test_failed_build(self):
        with mock.patch.object(check, "BTI", os.path.join(self.dir, "none")), contextlib.redirect_stderr(io.StringIO()):
            self.assert_fails("bti build: exit code", run("bundle", os.path.join(self.dir, "new"), self.program,
                                                          self.upstream, "--profile", "x"))

    def test_where_a_bundle_goes(self):
        for out, failure in ((self.bundle, "is there already"), ("/var/tmp/elsewhere", "is not below")):
            self.assert_fails(failure, run("bundle", out, self.program, self.upstream, "--profile", "x"))

    def test_bad_bundles(self):
        def swap(path):
            shutil.copyfile(os.path.join(path, "names.img.gz"), os.path.join(path, "v1.40-plain.img.gz"))

        def cut(path):
            os.truncate(os.path.join(path, "v1.40-plain.img.gz"), 30)

        def other_truth(path):
            shutil.copyfile(os.path.join(path, "names.tsv"), os.path.join(path, "v1.40-plain.tsv"))

        def no_rows(path):
            self.edit(os.path.join(path, "index.json"), lambda d: d.update(rows={}))

        def other_schema(path):
            self.edit(os.path.join(path, check.ANSWERS), lambda d: d.update(schema=0))

        def no_answer(path):
            self.edit(os.path.join(path, check.ANSWERS), lambda d: d["rows"]["v1.40-plain"].pop("list"))

        for damage, failure in ((swap, "is not the image"), (cut, "BadBundle"), (other_truth, "is not the manifest"),
                                (no_rows, "names no rows"), (other_schema, "schema 0"), (no_answer, "no recorded answer")):
            with self.subTest(damage.__name__):
                path = self.copy()
                damage(path)
                self.assert_fails(failure, run("check-bundle", path, self.program, *(
                    [] if damage in (no_rows, other_schema) else ["--row", "v1.40-plain"])))
                self.doCleanups()
        self.assert_fails("no such row", self.check("--row", "nothing"))

    def test_a_mac(self):
        """What a Mac's volume does not take (expected.tsv), on a stand-in that gives it another name."""
        new = {r"bad-utf8-\xff\xfe": "bad-utf8-__", r"trunc-\xe2\x82": "trunc-__", "Readme": "Readme (2)"}
        names = "".join("other name: /n/%s -> n/%s\n" % pair for pair in new.items())
        count = "  3 files have another name here than on the disk\n"
        renamed = {"command": "export", "more": count, "list": names,
                   "tree": [["rename unseen", "n/" + name, to] for name, to in new.items()]}
        row = ("--row", "names", "--export")
        volume = [key[2] for key in check.read_expected(os.path.join(HERE, "expected.tsv"), "macos") if key[0] == "*"]
        self.assertEqual(len(volume), 4)
        again = {"command": "export again", "more": count, "list": names}
        self.lie(renamed, again)
        self.assert_fails("export: other name: n/Readme -> n/Readme\\x20(2)", self.check_quickly(*row))
        with mock.patch.object(check, "SYSTEM", "macos"):
            with mock.patch.object(check, "volume", return_value=volume):
                code, out = self.check_quickly(*row)
                self.assertEqual(code, 0, out)
                for line in volume:
                    self.assertIn("the volume exported to: " + line, out)
                self.lie()
                self.assert_fails("names: export: did not occur", self.check_quickly(*row))
                readme = "other name: /n/Readme -> n/Readme (2)\n"
                for lie, second, failure in (
                    (dict(renamed, tree=renamed["tree"] + [["unlink unseen", "n/Readme (2)"]]), again, "missing n/Readme"),
                    (dict(renamed, tree=renamed["tree"] + [["append", "n/Readme (2)", "x"]]), again, "n/Readme: size image"),
                    (dict(renamed, list=names.replace(readme, "")), again, "missing without a word: n/Readme"),
                    (dict(renamed, list=names.replace("Readme (2)", "Readme (3)")), again, "only in bcm: n/Readme\\x20(2)"),
                    (dict(renamed, list=names + "other name: /n/plain.txt -> n/x\n"), again, "4 lines on other names in the list, and 3"),
                    (dict(renamed, more=""), again, "files with another name: 0 in the last words, not 3"),
                    (dict(renamed, code=7), again, "export: exit 7 instead of 0"),
                    (renamed, dict(again, list=""), "again: its list has not the same other names"),
                    (renamed, dict(again, more=""), "files with another name: 0 in the last words, not 3"),
                    (renamed, dict(again, tree=[["write", "n/Readme (3)", ""]]), "again: changed n/Readme\\x20(3)"),
                ):
                    with self.subTest(failure):
                        self.lie(lie, second)
                        self.assert_fails(failure, self.check_quickly(*row))
            self.lie(renamed, again)
            for line in volume:  # each guess about the volume, when it is wrong
                other = line.partition(": ")[0] + ": something else"
                with mock.patch.object(check, "volume", return_value=[other if v == line else v for v in volume]):
                    self.assert_fails("wrong answer: *: volume: " + other, self.check_quickly(*row))
                with mock.patch.object(check, "volume", return_value=[v for v in volume if v != line]):
                    self.assert_fails("expectation: *: volume: did not occur", self.check_quickly(*row))
            self.assertEqual(self.check_quickly("--row", "names")[0], 0, "the volume was tried without --export")

    def test_own_names(self):
        """Which file of an export is which of the image."""
        entries = {p: p for p in (b"a (2)", b"d (2)", b"d (2)/x", b"d (2)/y (2)", b"b -> c_", b"e")}
        lists = b"".join(b"other name: /%s\n" % line for line in (
            b"a -> a (2)", b"d -> d (2)", b"d/y -> d (2)/y (2)", rb"b -> c\xff -> b -> c_", b"f -> g", b"e -> e"))
        got, other = check.own_names(entries, lists)
        self.assertEqual(got, {b"a": b"a (2)", b"d": b"d (2)", b"d/x": b"d (2)/x", b"d/y": b"d (2)/y (2)",
                               b"b -> c\xff": b"b -> c_", b"e": b"e"})
        self.assertEqual(len(other), 4)

    def test_volume(self):
        """What is found out about a volume, on stand-ins for the system calls."""
        self.assertEqual(check.volume(self.dir), [])
        make, there = open, os.path.lexists

        def refuses_bytes(path, *args, **kwargs):
            if b"\xff" in os.fsencode(path):
                raise OSError(check.errno.EILSEQ, "")
            return make(path, *args, **kwargs)

        with mock.patch("builtins.open", refuses_bytes):
            self.assertEqual(check.volume(self.dir), ["a name that is not UTF-8: refused with EILSEQ"])
        with mock.patch.object(check.os, "symlink", side_effect=OSError(check.errno.ENAMETOOLONG, "")):
            self.assertEqual(check.volume(self.dir), ["a link target of 4095 bytes: refused with ENAMETOOLONG"])
        with mock.patch.object(check.os.path, "lexists", lambda p: there(p) or b"Readme" in os.fsencode(p)):
            self.assertEqual(check.volume(self.dir), ["README and Readme: one name"])
        listed = os.listdir
        with mock.patch.object(check.os, "listdir", lambda d: [
                n.replace(check.COMPOSED, check.DECOMPOSED) if isinstance(n, bytes) else n for n in listed(d)]):
            self.assertEqual(check.volume(self.dir), ["a composed name: comes back as e\\xcc\\x81"])

    def test_nothing_is_left_out(self):
        """A check that is not made here, but was when the bundle was made."""
        with mock.patch.object(check, "CATS", 3):
            self.assert_fails("runs: cat: 4 runs of bcm, on Linux", self.check("--row", "v1.40-plain"))
        with mock.patch.object(check.Row, "locked", lambda row: None):
            self.assert_fails("runs: passphrase: 0 runs of bcm, on Linux 2", self.check("--row", "encrypted"))

    def test_spread(self):
        for n in (0, 1, 39, 40, 41, 79, 1000):
            got = check.spread(list(range(n)), 40)
            self.assertEqual(len(set(got)), min(n, 40))
            self.assertEqual(got, sorted(got))

    def test_a_link_has_the_mode_of_the_host(self):
        entry = {"kind": "l", "perm": 0o755, "size": 1, "mtime": "1.0", "sha256": "-", "target": b"x"}
        with mock.patch.object(check.manifest, "manifest", return_value={b"l": entry}):
            self.assertEqual(check.exported(self.dir)[0][b"l"]["perm"], 0o777)

    def test_a_mounted_tree(self):
        """The generator's tree stands in for the mount."""
        row, d = "v1.40-plain", os.path.join(self.dir, "mounted")
        os.makedirs(d)
        tree, _ = rows.generate(row, d)
        with open(os.path.join(self.state, row + ".json"), encoding="utf-8") as f:
            text = json.load(f)["listing"]
        text = "".join(line for line in text.splitlines(True) if not line.endswith(" lost+found\n"))

        def ask(*args):
            stdin = types.SimpleNamespace(buffer=io.BytesIO(text.encode()))
            with mock.patch.object(check.sys, "stdin", stdin):
                return run("mounted", self.bundle, row, tree, *args)

        for args in ((), ("--copy",)):
            self.assertEqual(ask(*args)[0], 0, ask(*args)[1])
        os.chmod(os.path.join(tree, "modes/readonly"), 0o644)
        self.assert_fails("v1.40-plain: modes/readonly: perm bcm 0444, folder 0644", ask())
        self.assertEqual(ask("--copy")[0], 0)
        self.write(os.path.join(tree, "modes/readonly"), "rw\n", 0o444)
        self.assert_fails("modes/readonly: sha256 bcm", ask("--copy"))
        real = check.file_sha

        def sha(path):
            if path.endswith(b"readonly"):
                raise OSError(check.errno.EIO, "damaged")
            return real(path)

        with mock.patch.object(check, "file_sha", sha):
            self.assert_fails("modes/readonly: EIO, not readable", ask())

    def test_a_mounted_link_that_macos_would_cut(self):
        """Only the error passes, and only for that link; Linux gives the whole target."""
        row, d, real = "symlinks", os.path.join(self.dir, "mounted-links"), os.readlink
        os.makedirs(d)
        tree, _ = rows.generate(row, d)
        with open(os.path.join(self.state, row + ".json"), encoding="utf-8") as f:
            listing = json.load(f)["listing"]
        listing = "".join(line for line in listing.splitlines(True) if not line.endswith(" lost+found\n"))

        def ask(answer, text=listing):
            stdin = types.SimpleNamespace(buffer=io.BytesIO(text.encode()))
            with mock.patch.object(check.sys, "stdin", stdin), mock.patch.object(check.os, "readlink", answer):
                return run("mounted", self.bundle, row, tree)

        def refuses(path, code=check.errno.ENAMETOOLONG, name=b"/long-target"):
            if os.fsencode(path).endswith(name):
                raise OSError(code, "refused")
            return real(path)

        code, out = ask(refuses)
        self.assertEqual(code, 0, out)
        for answer in (real, lambda path: real(path)[:1023]):
            self.assert_fails("symlinks/long-target: no error, not ENAMETOOLONG", ask(answer))
        self.assert_fails("symlinks/long-target: EIO, not ENAMETOOLONG", ask(lambda p: refuses(p, check.errno.EIO)))
        self.assert_fails("symlinks/dangling: ENAMETOOLONG, not readable", ask(
            lambda p: refuses(refuses(p) and p, name=b"/dangling")))
        unlisted = "".join(line for line in listing.splitlines(True) if " symlinks/long-target -> " not in line)
        self.assert_fails("symlinks/long-target: bcm does not list it", ask(refuses, unlisted))

    def test_a_mounted_damaged_entry(self):
        """Only a file that shows nothing of the damaged one and cannot be read passes; a file of this disk plays it."""
        row, d, real = "damaged-dirent", os.path.join(self.dir, "mounted-damaged"), check.file_sha
        os.makedirs(d)
        tree, _ = rows.generate(rows.base_of(row), d)
        ghost = os.path.join(tree, "mixed/ghost")
        before = os.stat(os.path.dirname(ghost)).st_mtime_ns
        with open(os.path.join(self.state, row + ".json"), encoding="utf-8") as f:
            listing = json.load(f)["listing"]
        listing = "".join(line for line in listing.splitlines(True) if not line.endswith(" lost+found\n"))

        def stand_in(text="?", mode=0, mtime=0):
            if os.path.exists(ghost):
                os.remove(ghost)
            self.write(ghost, text)
            os.utime(ghost, (0, mtime))
            os.chmod(ghost, mode)
            os.utime(os.path.dirname(ghost), ns=(0, before))

        def ask(code=check.errno.EIO):
            def sha(path):
                if path.endswith(b"/ghost") and code:
                    raise OSError(code, "refused")
                return "-" if path.endswith(b"/ghost") else real(path)

            stdin = types.SimpleNamespace(buffer=io.BytesIO(listing.encode()))
            with mock.patch.object(check.sys, "stdin", stdin), mock.patch.object(check, "file_sha", sha):
                return run("mounted", self.bundle, row, tree)

        self.assert_fails("mixed/ghost: no error, not EIO", ask())  # it vanished
        stand_in()
        code, out = ask()
        self.assertEqual(code, 0, out)
        self.assert_fails("mixed/ghost: EACCES, not EIO", ask(check.errno.EACCES))
        self.assert_fails("mixed/ghost: not a stand-in: it cannot be looked at, or can be read", ask(None))
        for wrong in ({"text": ""}, {"mode": 0o600}, {"mtime": 5}):
            stand_in(**wrong)
            self.assert_fails("mixed/ghost: not a stand-in: {", ask())
        os.remove(ghost)
        os.mkdir(ghost)
        self.assert_fails("mixed/ghost: not a stand-in", ask())

    def test_folders_full_of_subvolumes(self):
        image, ops = os.path.join(self.dir, "crowded.img"), os.path.join(self.dir, "crowded.txt")
        self.write(image, "stand-in")
        self.write(ops, "mkdir /s\nsnapshot / /s/2 ro\nsnapshot / /s/10 ro\nmkdir /v\nsubvol /v/1\n")
        line = "d 0755 0 1.000000000 %s\n"
        self.write(os.path.join(self.state, "crowded.json"), json.dumps({
            "refusal": None, "images": 1, "secret": "", "code": 0, "says": "",
            "folders": {"/s": line % "10" + line % "2", "/v": line % "1"}}))

        def ask(*args):
            return run("crowded", image, ops, self.program, "--limit", LIMIT, *args)

        code, out = ask()
        self.assertEqual(code, 0, out)
        self.assertIn("crowded: ok: 2 in /s, 1 in /v", out)
        for lie, failure in (
                ({"command": "list", "args": "/s", "out": [r"^[^\n]* 10\n", ""]}, "list /s: not those that were made: line 1"),
                ({"command": "list", "args": "/s", "out": [r"\A([^\n]*\n)", r"\1\1"]}, "list /s: not those that were made: line 2"),
                ({"command": "list", "args": "/v", "code": 6}, "list /v: exit 6 instead of 0"),
                ({"command": "list", "args": "/v", "crash": 1}, "exit code -6"),
                ({"command": "list", "write": 1}, "image changed: crowded.img")):
            with self.subTest(failure):
                self.lie(lie)
                self.assert_fails(failure, ask())
        self.lie({"command": "list", "args": "/s", "hang": 1})
        self.assert_fails("no end within 1 s", ask("--limit", "1"))
        self.lie()
        self.write(ops, "mkdir /s\n")
        self.assert_fails("makes no subvolume", ask())

    def test_output_has_a_limit(self):
        self.lie({"command": "subvolumes", "out": [r"\Z", "x" * 4096]})
        with mock.patch.object(check, "MAX_FILE", 1024):
            self.assert_fails("crash: snapshots: subvolumes", self.check("--row", "snapshots"))


if __name__ == "__main__":
    unittest.main()
