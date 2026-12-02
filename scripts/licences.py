#!/usr/bin/env python3
"""Writes the licence notices of every library built into the release
binaries, for shipping alongside them.

    scripts/licences.py <output file> [cargo feature ...]

Asks `cargo tree` which crates are compiled into posthu-sgx and
posthu-tool on this platform (not build tools, macros or test-only
crates), and copies each one's licence files, each distinct text once.
SDL3, compiled in by the bundled-sdl feature, comes from a build-time
crate, so its licence is added explicitly. Licence files a crate's
package leaves out are kept in scripts/licences/. Standard library only.
"""

import hashlib
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
EXTRA = ROOT / "scripts" / "licences"
PREFIXES = ("license", "licence", "copying", "notice", "unlicense")


def run(cmd):
    return subprocess.run(cmd, capture_output=True, text=True, check=True, cwd=ROOT).stdout


def licence_files(name, directory):
    found = []
    for p in sorted(directory.iterdir()):
        if not p.name.lower().startswith(PREFIXES):
            continue
        if p.is_file():
            found.append(p)
        elif p.is_dir():  # e.g. LICENSES/MIT.txt
            found += sorted(q for q in p.iterdir() if q.is_file())
    found += sorted(EXTRA.glob(f"{name}-*"))
    return found


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    out = pathlib.Path(sys.argv[1]).resolve()
    features = [a for f in sys.argv[2:] for a in ("--features", f)]

    tree = run(
        ["cargo", "tree", "--locked", "-e", "normal,no-proc-macro", "-p", "posthu-sgx",
         "-p", "posthu-tools", "--prefix", "none", "--format", "{p}"] + features
    )
    shipped = set()
    for line in tree.splitlines():
        parts = line.split()
        if len(parts) >= 2 and "(/" not in line and "(\\" not in line and ":\\" not in line:
            shipped.add((parts[0], parts[1].lstrip("v")))

    meta = json.loads(run(["cargo", "metadata", "--format-version", "1", "--locked"] + features))
    packages = {(p["name"], p["version"]): p for p in meta["packages"]}

    sections = []
    for key in sorted(shipped):
        p = packages[key]
        root = pathlib.Path(p["manifest_path"]).parent
        sections.append((f"{key[0]} {key[1]}", p.get("license") or "?", licence_files(key[0], root)))
        if key[0] == "sdl3-sys":
            src = next((q for q in meta["packages"] if q["name"] == "sdl3-src"), None)
            if src:
                sdl = pathlib.Path(src["manifest_path"]).parent
                files = [f for f in sdl.rglob("LICENSE.txt") if f.parent.name == "SDL"]
                sections.append((f"SDL {src['version']}", "Zlib", files))

    missing = [name for name, _, files in sections if not files]
    if missing:
        sys.exit(f"no licence file for: {', '.join(missing)} (add one to scripts/licences/)")

    seen = {}
    with out.open("w", encoding="utf-8", newline="\n") as w:
        w.write("Licence notices for the libraries built into PostHu-SGX\n")
        w.write("=" * 56 + "\n\n")
        w.write("PostHu-SGX itself is under the BSD 3-Clause licence (LICENSE.txt),\n")
        w.write("and THIRD_PARTY.md lists the other material it contains. The Rust\n")
        w.write("standard library is under MIT OR Apache-2.0.\n\n")
        for name, licence, files in sections:
            w.write("-" * 72 + f"\n{name}  ({licence})\n" + "-" * 72 + "\n\n")
            for f in files:
                text = f.read_text(encoding="utf-8", errors="replace").strip()
                digest = hashlib.sha256(text.encode()).hexdigest()
                if digest in seen:
                    w.write(f"{f.name}: the same text as {seen[digest]} above.\n\n")
                else:
                    seen[digest] = f"{name}'s {f.name}"
                    w.write(f"{f.name}:\n\n{text}\n\n")
    print(f"{out}: {len(sections)} libraries")


if __name__ == "__main__":
    main()
