"""Collects the licenses of the libraries that end up in the executable.

    python scripts/licenses.py           writes THIRD-PARTY-LICENSES.txt
    python scripts/licenses.py --check   fails if the file is out of date

To be run after every change of the dependencies.
"""

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-LICENSES.txt"
TARGET = "x86_64-pc-windows-msvc"

# Of the licenses a library offers, the first of these is taken.
WANTED = ["LICENSE-MIT", "LICENSE", "COPYING", "LICENSE-BSD", "LICENSE-APACHE"]

STD = """\
Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE."""


def cargo(*args):
    run = subprocess.run(
        ["cargo", *args], cwd=ROOT, check=True, capture_output=True, encoding="utf-8"
    )
    return run.stdout


def license_file(package):
    folder = Path(package["manifest_path"]).parent
    files = {f.name.upper(): f for f in folder.iterdir() if f.is_file()}
    for wanted in WANTED:
        for name, file in sorted(files.items()):
            if name.split(".")[0] == wanted:
                return file
    sys.exit(f"{package['name']} {package['version']} has no license file")


def collect():
    linked = set()
    tree = cargo(
        "tree", "--locked", "--target", TARGET, "-e", "normal,no-proc-macro",
        "--prefix", "none", "-f", "{p}",
    )
    for line in tree.splitlines():
        name, version = line.split()[:2]
        linked.add((name, version.lstrip("v")))
    packages = json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"]

    # Many libraries share one text.
    texts = {}
    for p in sorted(packages, key=lambda p: (p["name"], p["version"])):
        if (p["name"], p["version"]) in linked and p["source"]:
            lines = license_file(p).read_text(encoding="utf-8").strip().splitlines()
            text = "\n".join(line.rstrip() for line in lines)
            texts.setdefault(text, []).append(f"{p['name']} {p['version']} ({p['license']})")
    texts.setdefault(STD, []).append("The Rust standard library (MIT OR Apache-2.0)")

    line = "=" * 78
    out = ["OwlPicture contains the following libraries. Where a library offers a choice", "of licenses, the one below is used."]
    for text, names in texts.items():
        out += ["", line, *names, line, "", text]
    return "\n".join(out) + "\n"


text = collect()
if "--check" in sys.argv:
    if not OUT.exists() or OUT.read_text(encoding="utf-8") != text:
        sys.exit(f"{OUT.name} is out of date: run python scripts/licenses.py")
    print(f"{OUT.name} is up to date")
else:
    OUT.write_text(text, encoding="utf-8", newline="\n")
    print(f"{OUT.name}: {len(text)} characters")
