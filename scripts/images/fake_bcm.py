#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
"""A stand-in for bcm in test_check.py: answers from the folder $FAKE_BCM/ROW.json that the test wrote, not from
the image. $FAKE_BCM/lies.json holds the wrong answers to give."""

import json
import os
import re
import shutil
import signal
import sys
import time

STATE = os.environ["FAKE_BCM"]
REFUSED = 4
FINISHED = "bcm: Export finished.\n"


def load(name):
    with open(os.path.join(STATE, name), encoding="utf-8") as f:
        return json.load(f)


def unescape(text):
    return re.sub(rb"\\x([0-9a-f]{2})", lambda m: bytes([int(m[1], 16)]), text.encode())


def export(entries, out):
    """The @entries made in @out; a pipe is only named and counted."""
    pipes, dirs = [], []
    files, links = (sum(e["kind"] == kind for e in entries) for kind in "fl")
    for e in [{"path": "", "kind": "d", "perm": 0o755, "mtime": "1.0"}] + entries:
        path = os.path.join(os.fsencode(out), unescape(e["path"]))
        if e["kind"] == "d":
            os.makedirs(path)
            dirs.append((path, e))
        elif e["kind"] == "f":
            shutil.copyfile(os.path.join(STATE, "blobs", e["sha256"]), path)
        elif e["kind"] == "l":
            os.symlink(unescape(e["target"]), path)
        else:
            pipes.append(e["path"])
            continue
        if e["kind"] != "d":
            stamp(path, e)
    for path, e in reversed(dirs):
        stamp(path, e)
    said = "".join("bcm: not supported: /%s: a special file\n" % p for p in pipes) + FINISHED
    for n, what in ((files, "file%s copied"), (links, "link%s copied"), (len(pipes), "special file%s left out")):
        said += "  %d %s\n" % (n, what % ("" if n == 1 else "s")) if n else ""
    return said


def export_again(out):
    """What an export says into the folder @out of the one before."""
    names = [os.path.join(at, name) for at, dirs, files in os.walk(os.fsencode(out)) for name in dirs + files]
    there = sum(os.path.islink(p) or os.path.isfile(p) for p in names if b"/bcm-skipped" not in p)
    said = "  %d %s there already and %s left\n" % (there, *(("file was", "was") if there == 1 else ("files were", "were")))
    return FINISHED + said * bool(there)


def write_list(out, text, details, name="bcm-skipped.txt"):
    """The list of what is not there or not checked: all @text names, without `bcm: `, after the @details of the index."""
    lines = [details] * bool(details) + [
        line[5:] for line in text.splitlines(True) if re.match("bcm: (folder )?not (read|checked|supported): /", line)]
    if lines:
        with open(os.path.join(out, name), "w", encoding="utf-8") as f:
            f.writelines(lines)


def in_short(text):
    """@text with no more than 100 lines about files of one kind, and none about what only the list names."""
    seen, out = {}, []
    for line in text.splitlines(True):
        if re.match("bcm: (folder )?not (checked|supported): ", line):
            continue
        what = line[:12]
        seen[what] = seen.get(what, 0) + (line[:9] == "bcm: not ")
        if seen[what] <= 100:
            out.append(line)
    return "".join(out)


def stamp(path, e):
    if e["kind"] != "l":
        os.chmod(path, e["perm"] & 0o777)
    sec, nsec = e["mtime"].split(".")
    os.utime(path, ns=(0, int(sec) * 10**9 + int(nsec)), follow_symlinks=False)


def answer(command, args, secret):
    """(exit code, output, messages), all right for the row."""
    if command == "version":
        return 0, b"fake 1\n", ""
    images = args.pop(0).split(":")
    row = load(re.sub(r"(-\d+)?\.img$", "", os.path.basename(images[0])) + ".json")
    if command == "show-super":
        return 0, (row["super"] * len(images)).encode(), ""
    if row["refusal"]:
        return row["refusal"][0], b"", row["refusal"][1]
    if len(images) != row["images"]:
        return REFUSED, b"", "a member is missing"
    if row["secret"] and secret != row["secret"].encode():
        return REFUSED, b"", "wrong passphrase"
    code, says = row["code"], row["says"]
    if command == "list" and args:
        return 0, row["folders"][args[0]].encode(), ""
    if command == "list":
        return code, row["listing"].encode(), in_short(says + row["says_list"])
    if command == "subvolumes":
        return code, row["subvolumes"].encode(), says
    if command == "export":
        text = says + row["says_export"] + export(row["export"] or row["entries"], args[0])
        write_list(args[0], text, row["details"])
        return code, b"", in_short(text)
    if command == "export again":
        text = re.sub(r"(files? )(was|were) copied that", r"\1that \2 there already", says + row["says_export"])
        write_list(args[0], text, row["details"], "bcm-skipped-2.txt")
        return code, b"", in_short(text) + export_again(args[0])
    if command == "rescue":
        export(row["rescue"], args[0])
        write_list(args[0], row["saved"], row["details"])
        return code, b"", in_short(row["saved"]) + FINISHED
    if args[0] in row["cats"]:
        code, sha = row["cats"][args[0]]
        says = row["says_cat"] or says if code == 6 else "not found"
        if not sha:
            return code, b"", says
        with open(os.path.join(STATE, "blobs", sha), "rb") as f:
            return code, f.read(), says
    if row["code"] and args[0] in says:
        return code, b"", says
    for e in row["entries"]:
        if e["kind"] == "f" and (e["path"] == args[0] or row["casefold"] and
                                 unescape(e["path"]).decode().casefold() == unescape(args[0]).decode().casefold()):
            with open(os.path.join(STATE, "blobs", e["sha256"]), "rb") as f:
                return 0, f.read(), says
    return 5, b"", "not found"


def cut(pattern, text):
    """@text without its lines that hold @pattern; of one that begins with `;` only the match goes."""
    if pattern and pattern.startswith(";"):
        return re.sub(pattern, "", text)
    return "".join(line for line in text.splitlines(True) if not pattern or not re.search(pattern, line))


def write(path, text, mode="w"):
    with open(path, mode, encoding="utf-8") as f:
        f.write(text)


def append_to_all(folder, text):
    for name in os.listdir(folder):
        write(os.path.join(folder, name), text, "a")


def rename(path, name):
    os.replace(path, os.path.join(os.path.dirname(path), name.encode()))


def unseen(change):
    """@change, but that the folder keeps its time."""
    def step(path, *args):
        folder = os.path.dirname(path)
        time_ns = os.stat(folder).st_mtime_ns
        change(path, *args)
        os.utime(folder, ns=(time_ns, time_ns))
    return step


# What a lie can do to the exported tree: [step, path in the tree ("" is the tree), and what the function takes]
STEPS = {
    "append": lambda path, text: write(path, text, "a"),
    "append to all": append_to_all,
    "chmod": os.chmod,
    "mkdir": os.mkdir,
    "mkfifo": os.mkfifo,
    "rename": rename,
    "rename unseen": unseen(rename),
    "symlink": lambda path, target: os.symlink(target, path),
    "touch": lambda path, times=None: os.utime(path, times and tuple(times)),
    "unlink": os.unlink,
    "unlink unseen": unseen(os.unlink),
    "write": write,
}


def main():
    command, args = sys.argv[1], [a for a in sys.argv[2:] if a not in ("-R", "--rescue")]
    if "--rescue" in sys.argv:
        command = "rescue"
    if command == "export" and os.path.isdir(args[-1]):
        command = "export again"
    first, last = args[0] if args else "", args[-1] if args else ""
    code, out, err = answer(command, list(args), sys.stdin.buffer.read())
    for lie in load("lies.json"):
        if lie["command"] != command or not re.search(lie.get("args", ""), " ".join(args)):
            continue
        code = lie.get("code", code)
        if "out" in lie:
            out = re.sub(lie["out"][0].encode(), lie["out"][1].encode(), out, count=1, flags=re.S | re.M)
            out += lie.get("bytes", "").encode("latin-1")
        err = lie.get("err", err)
        err = cut(lie.get("unsaid"), err) + lie.get("more", "")
        if "unlisted" in lie:
            path = os.path.join(last, "bcm-skipped.txt")
            with open(path, encoding="utf-8") as f:
                text = cut(lie["unlisted"], f.read())
            with open(path, "w", encoding="utf-8") as f:
                f.write(text)
        if "list" in lie:
            os.makedirs(last, exist_ok=True)
            write(os.path.join(last, "bcm-skipped.txt"), lie["list"], "a")
        for step, path, *rest in lie.get("tree", []):
            STEPS[step](os.path.join(os.fsencode(last), unescape(path)).rstrip(b"/"), *rest)
        if "write" in lie:
            with open(first, "ab") as f:
                f.write(b"!")
        held = bytearray(b"x") * (lie.get("memory", 0) << 20)
        if "hang" in lie:
            time.sleep(600)
        if "crash" in lie:
            os.kill(os.getpid(), signal.SIGABRT)
        del held
    sys.stderr.write(err)
    sys.stdout.buffer.write(out)
    sys.stdout.flush()
    sys.exit(code)


main()
