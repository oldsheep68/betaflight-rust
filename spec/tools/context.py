#!/usr/bin/env python3
"""Baut den Prompt für eine Aufgabe und prüft das Token-Budget.

Aufruf (aus dem Projektordner):
  context.py T-100      Prompt nach stdout
  context.py --check    alle Aufgaben prüfen; Exitcode 1 bei Fehler oder Überschreitung.
                        Dateien, die eine offene Abhängigkeit erst schreibt, fehlen noch zu Recht.
Einträge in 'context': "pfad" oder "pfad:von-bis", relativ zum Projektordner; "pfad.rs:pub" zeigt nur die
öffentlichen Typen und Funktionsköpfe samt Kommentar.
"""
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SPEC = ROOT / "spec"
BUDGET = 20000
LANG = {".c": "c", ".h": "c", ".rs": "rust", ".toml": "toml", ".ld": "ld", ".py": "python"}


def tokens(text):
    return int(len(text) / 3.2)  # vorsichtige Schätzung für C-Code und Deutsch


def load(task_id):
    files = list((SPEC / "tasks").glob(f"{task_id}-*.md"))
    if len(files) != 1:
        raise ValueError(f"{task_id}: {len(files)} Dateien gefunden")
    _, head, body = files[0].read_text().split("+++", 2)
    return tomllib.loads(head), head, body


def public(lines):
    """Öffentliche Typen ganz, von Funktionen nur der Kopf, ohne Rumpf und private Teile"""
    out, doc, i = [], [], 0
    while i < len(lines):
        line = lines[i]
        t = line.strip()
        if t.startswith(("///", "#[derive", "#[repr")):
            doc.append(line)
            i += 1
            continue
        block = re.match(r"\s*(pub (struct|enum|trait|mod|const|static|type|use)\b|impl\b|pub fn\b|pub const fn\b)", line)
        if block:
            head = [line]
            while not re.search(r"[{;]\s*$|\}$|,$", lines[i]) and i + 1 < len(lines) or head[-1].rstrip().endswith(("(", ",")):
                i += 1
                head.append(lines[i])
            if "fn " in head[0]:
                out += doc + head[:-1] + [head[-1].rstrip().removesuffix("{").rstrip() + ";"]
            elif t.startswith("impl"):
                out += head
            else:
                indent = line[:len(line) - len(line.lstrip())]
                out += doc + head
                while head[-1].rstrip().endswith("{") and i + 1 < len(lines) and not lines[i].startswith((indent + "}", indent + "]")):
                    i += 1
                    out.append(lines[i])
        elif line.startswith("}") and out and not out[-1].startswith("}"):
            out.append(line)
        doc = []
        i += 1
    return out


def excerpt(ref):
    path, _, span = ref.partition(":")
    f = ROOT / path
    if not f.is_file():
        raise ValueError(f"Datei fehlt: {path}")
    lines = f.read_text(errors="replace").splitlines()
    a, b = 1, len(lines)
    if span == "pub":
        return f"### {path}, öffentliche Schnittstelle\n```rust\n" + "\n".join(public(lines)) + "\n```\n"
    if span:
        a, b = map(int, span.rstrip("~").split("-"))
        if span.endswith("~"):  # Datei entsteht erst: Ende ist eine Obergrenze
            b = min(b, len(lines))
        if not 1 <= a <= b <= len(lines):
            raise ValueError(f"Zeilen {span} gibt es nicht in {path} ({len(lines)} Zeilen)")
    return f"### {path}, Zeilen {a}-{b}\n```{LANG.get(f.suffix, '')}\n" + "\n".join(lines[a - 1:b]) + "\n```\n"


def pending(task_id, path, seen=None):
    """Offene Abhängigkeit (auch mittelbar), die path erst noch schreibt, sonst None."""
    seen = set() if seen is None else seen
    for d in load(task_id)[0]["depends"]:
        if d not in seen:
            seen.add(d)
            m = load(d)[0]
            if m["status"] != "done" and any(path == p or path.startswith(p.rstrip("/") + "/") for p in m["paths"]):
                return d
            if r := pending(d, path, seen):
                return r
    return None


def prompt(task_id, check=False):
    meta, head, body = load(task_id)
    parts = ["Du setzt genau eine Aufgabe um. Schreibe nur Dateien, die unter 'paths' stehen. "
             "Ändere keine Tests und keine Grenzwerte, um zu bestehen. Fehlt eine Angabe, melde sie statt zu raten.\n",
             (SPEC / "porting-rules.md").read_text(), f"# Aufgabe\n```toml{head}```\n{body}"]
    if meta.get("context"):
        parts.append("# Quelltext und Verträge\n")
        later = {r: d for r in meta["context"] if check and not (ROOT / r.partition(":")[0]).is_file()
                 and (d := pending(task_id, r.partition(":")[0]))}
        parts += [f"{later[r]} schreibt {r}\n" if r in later else excerpt(r) for r in meta["context"]]
    parts.append("# Bericht\nZum Schluss angeben: geänderte Dateien, ausgeführte Befehle mit Ergebnis, "
                 "C-Funde, offene Punkte.\n\nENDE DER AUFGABE " + task_id)
    return "\n".join(parts)


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    if sys.argv[1] != "--check":
        print(prompt(sys.argv[1]))
        return
    bad = 0
    for f in sorted((SPEC / "tasks").glob("T-*.md")):
        tid = "-".join(f.name.split("-")[:2])
        try:
            n = tokens(prompt(tid, check=True))
            note = "" if n <= BUDGET else "  ZU GROSS"
        except ValueError as e:
            n, note = 0, f"  FEHLER {e}"
        bad += bool(note)
        print(f"{tid}  {n:6d} Token{note}")
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
