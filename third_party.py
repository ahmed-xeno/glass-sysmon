"""Reads `cargo metadata` and prints the licence texts of every library built into the program."""
import json
import pathlib
import re
import sys

meta = json.load(sys.stdin)
packages = {p["id"]: p for p in meta["packages"]}
deps = {n["id"]: n["deps"] for n in meta["resolve"]["nodes"]}
used, todo = set(), [meta["resolve"]["root"]]
while todo:
    here = todo.pop()
    if here not in used:
        used.add(here)
        todo += [d["pkg"] for d in deps[here] if any(k["kind"] is None for k in d["dep_kinds"])]
used.remove(meta["resolve"]["root"])

groups, bare = {}, []
for p in sorted((packages[i] for i in used), key=lambda p: (p["name"], p["version"])):
    label = f'{p["name"]} {p["version"]} ({p["license"]}) {p["repository"] or ""}'.strip()
    root = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(root.rglob("*")) if f.is_file() and re.match(r"(licen[cs]e|copying|notice|unlicense|ofl|ufl)", f.name, re.I) and f.suffix.lower() in ("", ".md", ".txt") or f.is_file() and re.match(r"licen[cs]e-", f.name, re.I) or f.parent.name == "fonts" and f.suffix == ".txt"]
    if not files:
        bare.append(label)
    for f in files:
        groups.setdefault(f.read_text(errors="replace").strip(), []).append(label)

print("Libraries built into Glass System Monitor and their licences.\n")
for text, labels in groups.items():
    print("=" * 78, *dict.fromkeys(labels), "-" * 78, text, "", sep="\n")
if bare:
    print("=" * 78, "These libraries ship no licence file; the licence they declare is in brackets.", "The Apache-2.0 text is included above:", *bare, sep="\n")
