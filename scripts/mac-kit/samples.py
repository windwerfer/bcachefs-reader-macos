# SPDX-License-Identifier: GPL-2.0-only
"""On Linux: the samples of the kit for a Mac, from a bundle of `scripts/images/bundle.sh kit`: each image, and what
scripts/mac-kit/check.sh must find in it. The trees come from the generator's manifests, the texts of `list -R` and
`show-super` from the bundle's answers, which check.py has compared with the manifests and with upstream's program.
usage: python3 -I scripts/mac-kit/samples.py BUNDLE OUT
"""
import os
import shutil
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "scripts", "images"))
import check  # noqa: E402
from bti.manifest import esc, unesc  # noqa: E402  check.py has set the path

ROWS = {"sound": "smoke-mixed", "names": "names", "damaged": "damaged-dirent"}  # the sample -> its row
OTHER_NAME = "other name: "  # what a line of expected.tsv and one of bcm's list begin with
CATS = 8  # files of a sample that are read with `cat`


def tree(entries, unreadable=()):
    """@entries as the function tree() of check.sh prints them."""
    lines = []
    for path, e in entries.items():
        shown = b"./" + path.replace(b"\n", b"\\n")
        if e["kind"] == "f":
            lines.append(b"f %s %s" % (e["sha256"].encode(), shown))
        elif e["kind"] == "l":
            lines.append(b"l %s -> %s" % (shown, e["target"]))
        elif e["kind"] == "d":
            lines.append(b"d %s" % shown)
        else:
            raise check.BadBundle("a sample has files, folders and links only: %s" % esc(path))
    lines += [b"f unreadable ./" + path for path in unreadable]
    return b"".join(line + b"\n" for line in sorted(lines))


def listed(other):
    """The lines of bcm's list on the @other names, sorted."""
    def shown(path):
        """As esc() gives it, but for a space. Of a backslash and of letters beyond ASCII that is not so."""
        letters = path.decode("utf-8", "ignore")
        if "\\" in letters or not letters.isascii():
            raise check.BadBundle("this does not know how bcm shows %s" % esc(path))
        return esc(path).replace("\\x20", " ")
    lines = ["%s/%s -> %s\n" % (OTHER_NAME, shown(old), shown(new)) for old, new in other.items()]
    return "".join(sorted(lines)).encode()


def same_name(path, paths):
    """Whether another of @paths is @path for a disk that ignores case."""
    def folded(p):
        return p.decode("utf-8", "surrogateescape").casefold()
    return any(p != path and folded(p) == folded(path) for p in paths)


def sample(bundle, row, out):
    entry, answers, truth = bundle.rows[row], bundle.answers[row], bundle.truth(row)
    damaged = [check.DAMAGED[row]] if row in check.DAMAGED else []
    # Where a Mac's disk differs from Linux's
    expected = check.read_expected(os.path.join(ROOT, "scripts", "images", "expected.tsv"), "macos")
    differs = [d for r, command, d in expected if (r, command) == (row, "export")]
    other = dict(map(unesc, d[len(OTHER_NAME):].split(" -> ")) for d in differs if d.startswith(OTHER_NAME))
    if len(other) != len(differs) or not {p for p in other if truth.get(p, {}).get("kind") == "f"} == set(other):
        raise check.BadBundle("expected.tsv has a line for %s that this does not know: %s" % (row, differs))
    list_code = mount_code = check.READ if damaged else check.OK
    heeds_case = {p: new for p, new in other.items() if not same_name(p, truth)}

    files = sorted(p for p, e in truth.items() if e["kind"] == "f")
    (image,) = entry["images"]
    shutil.copyfile(os.path.join(bundle.path, image["file"]), out + ".img.gz")
    os.mkdir(out)
    texts = {
        "sha256": image["sha256"].encode() + b"\n",
        "codes": b"%d %d %d\n" % (list_code, list_code, mount_code),
        "show-super": answers["show-super"].encode(),
        "list": answers["list"].encode("latin-1"),
        "cat": b"".join(b"%s /%s\n" % (truth[p]["sha256"].encode(), esc(p).encode()) for p in check.spread(files, CATS)),
        "refused": b"".join(b"/%s\n" % esc(p).encode() for p in damaged),
        "export": tree({other.get(p, p): e for p, e in truth.items()}),
        "export-case": tree({heeds_case.get(p, p): e for p, e in truth.items()}),
        "names": listed(other),
        "names-case": listed(heeds_case),
        "mount": tree(truth, damaged),
    }
    for name, text in texts.items():
        with open(os.path.join(out, name), "wb") as f:
            f.write(text)


def main(argv):
    if len(argv) != 2:
        sys.exit(__doc__)
    bundle = check.Bundle(argv[0], False)
    os.mkdir(argv[1])
    for name, row in ROWS.items():
        sample(bundle, row, os.path.join(argv[1], name))


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except check.BadBundle as e:
        sys.exit("samples.py: %s" % e)
