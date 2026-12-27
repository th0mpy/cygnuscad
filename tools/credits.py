#!/usr/bin/env python3
"""Writes resources/Credits.txt: who made OpenSCAD, and the parts this program is built from.

Run it again after the dependencies have changed:
    python3 tools/credits.py <folder with the source of the original OpenSCAD>
"""
import html, json, pathlib, re, subprocess, sys

root = pathlib.Path(__file__).resolve().parent.parent
page = (pathlib.Path(sys.argv[1]) / "resources/html/AboutDialog.html").read_text(encoding="utf-8")


def section(title):
    """The words of one part of the original's page."""
    part = re.search(r"<h2>" + re.escape(title) + r"</h2>(.*?)(?=<h2>|</body>)", page, re.S).group(1)
    part = re.sub(r"<img[^>]*>|<br\s*/?>", " ", part)
    # A few names are not followed by a comma.
    part = re.sub(r"</a>\s*<a", "</a>, <a", part)
    part = re.sub(r"</(p|li|ul|h3)>", ", ", part)
    words = html.unescape(re.sub(r"<[^>]*>", "", part))
    words = re.sub(r"\s+", " ", words)
    words = re.sub(r"\s*,(\s*,)*\s*", ", ", words)
    return re.sub(r"\.,", ".", words).strip(" ,.")


def packages():
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--offline", "--filter-platform", "aarch64-apple-darwin"],
        cwd=root, capture_output=True, check=True, text=True,
    ).stdout
    meta = json.loads(out)
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    known = {p["id"]: p for p in meta["packages"]}
    todo, seen = [i for i in nodes if known[i]["name"] in ("cygnus-app", "cygnus-cli")], set()
    while todo:
        i = todo.pop()
        if i not in seen:
            seen.add(i)
            todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return sorted((known[i] for i in seen if known[i]["source"]), key=lambda p: (p["name"], p["version"]))


def wrap(text, width=92):
    lines = [""]
    for word in text.split():
        if len(lines[-1]) + len(word) >= width:
            lines.append("")
        lines[-1] += (" " if lines[-1] else "") + word
    return "\n".join(lines)


out = ["THE PEOPLE WHO MADE OPENSCAD", ""]
out += [wrap("This program does what OpenSCAD does, and could not exist without it. "
             "OpenSCAD is copyright (C) 2009 and later by the OpenSCAD Developers."), ""]
for title, name in [
    ("OpenSCAD Maintainer", "Maintainer"),
    ("OpenSCAD GitHub Project members (public)", "Members of the project"),
    ("Patches (alphabetically by GitHub account)", "Patches"),
    ("Translation", "Translations"),
    ("Mailing list, bug reports, testing, contribs, help, etc.", "Mailing list, bug reports, testing and help"),
]:
    out += [name, wrap(section(title)), ""]
out += ["Sound when rendering is complete", "Gabriel Araujo, freesound.org, CC0 1.0 Universal", ""]
out += ["Examples", "In the public domain (CC0 1.0 Universal)", ""]
out += ["Fonts", "Liberation Fonts 2, SIL Open Font License 1.1. The text is beside the fonts.", ""]

all_packages, texts = packages(), {}
out += ["", "PARTS THIS PROGRAM IS BUILT FROM", ""]
for p in all_packages:
    out.append(f"{p['name']} {p['version']}   {p['license']}")
    folder = pathlib.Path(p["manifest_path"]).parent
    for f in sorted(folder.iterdir()):
        if f.is_file() and re.match(r"(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT)", f.name, re.I):
            text = f.read_text(encoding="utf-8", errors="replace").replace("\r", "").strip()
            # The same text is there once, whatever its line ends look like.
            texts.setdefault(re.sub(r"\s+", " ", text), (text, []))[1].append(p["name"])
out += ["", "", "THEIR LICENSES"]
for text, names in texts.values():
    out += ["", "-" * 80, wrap(", ".join(dict.fromkeys(names))), "-" * 80, "", text]
(root / "resources/Credits.txt").write_text("\n".join(out) + "\n", encoding="utf-8")
missing = [p["name"] for p in all_packages if not any(p["name"] in n for _, n in texts.values())]
print(len(all_packages), "parts,", len(texts), "texts; without a text of their own:", ", ".join(missing))
