#!/usr/bin/env python3
"""Probe mit eingebauten Fehlern: Merken die Tests einer Aufgabe, wenn der Code falsch ist?

  mutate.py T-110              Dateien der Aufgabe ganz prüfen (von Hand)
  run_tasks.py ruft check() nach bestandenen Tests auf, dort nur für neue Zeilen.

Ablauf: Kopien des Projekts unter ~/.cache/betaflight-probe/, je Kopie immer ein kleiner Fehler (+ statt -, < statt <=,
andere Konstante ...), dann die Testbefehle der Aufgabe. Bleiben sie grün, hat den Fehler niemand bemerkt.
Das Projekt selbst wird nie verändert.
"""
import atexit
import hashlib
import os
import random
import re
import shutil
import signal
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
sys.dont_write_bytecode = True
import context  # noqa: E402

ROOT = context.ROOT
# Ausserhalb des Projekts, sonst liest Cargo dessen .cargo/config.toml zusätzlich und der Firmware-Build scheitert.
WORK = Path.home() / ".cache/betaflight-probe" / hashlib.sha1(str(ROOT).encode()).hexdigest()[:8]
WORKERS = max(1, min(4, (os.cpu_count() or 4) // 3))
SAMPLE = 40        # eingebaute Fehler je Aufgabe
BUDGET = 240       # Sekunden, danach wird mit den vorhandenen Ergebnissen geurteilt
LIMIT = 0.25       # Anteil, der unbemerkt bleiben darf: bis 20 % ändern erfahrungsgemäss am Ergebnis nichts
MIN_MISSED = 3
MEM_KB = 6_000_000

# Erzeugt, nur mit Hardware oder über feste Netzwerkports prüfbar: keine Probe.
SKIP = ("crates/bf-config/src/gen_", "crates/bf-sitl/", "crates/bf-oracle/", "crates/bf-oracle-fc/", "crates/bf-config/src/view.rs", "firmware/", "hil/")
# Registerzugriffe und Fehlermeldungen der Generatoren sieht kein Test am PC: nur berichten.
REPORT_ONLY = ("crates/bf-hal-stm32/", "crates/bf-fw-stm32/src/run.rs", "xtask/")

OPS = [(r" \+ ", " - "), (r" - ", " + "), (r" \* ", " + "), (r" / ", " * "), (r" % ", " + "),
       (r" < ", " <= "), (r" > ", " >= "), (r" >= ", " > "), (r" <= ", " < "),
       (r" == ", " != "), (r" != ", " == "), (r" \+= ", " -= "), (r" -= ", " += "),
       (r" << ", " >> "), (r" >> ", " << "), (r" & ", " | "), (r" \| ", " & "), (r" \^ ", " | "),
       (r" && ", " || "), (r" \|\| ", " && "), (r"\btrue\b", "false"), (r"\bfalse\b", "true"),
       (r"\bTrue\b", "False"), (r"\bFalse\b", "True"), (r" and ", " or "), (r" or ", " and "),
       (r"(?<![\w.])(?<!; )\d+(?![\w.])", lambda m: str(int(m[0]) + 1)),
       (r"\b0x[0-9A-Fa-f]+\b", lambda m: hex(int(m[0], 16) ^ 1))]
_procs = set()


def _kill():
    for p in list(_procs):
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


atexit.register(_kill)


def _run(cmd, cwd, target, timeout):
    env = {**os.environ, "CARGO_TARGET_DIR": str(target), "CARGO_BUILD_JOBS": "3", "PYTHONDONTWRITEBYTECODE": "1"}
    p = subprocess.Popen(["bash", "-o", "pipefail", "-c", f"ulimit -v {MEM_KB}; {cmd}"], cwd=cwd, env=env, text=True,
                         errors="replace", stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         start_new_session=True)
    _procs.add(p)
    try:
        out = p.communicate(timeout=timeout)[0]
        return p.returncode, out
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        p.communicate()
        return 124, ""
    finally:
        _procs.discard(p)


def eligible(path):
    if path.startswith(SKIP):
        return False
    if path.endswith(".rs"):
        return "/src/" in path
    return path.endswith(".py") and not Path(path).name.startswith("test_")


def new_lines(path):
    """Zeilennummern, die gegenüber HEAD neu sind. None = alle."""
    if subprocess.run(["git", "cat-file", "-e", f"HEAD:{path}"], cwd=ROOT, capture_output=True).returncode:
        return None
    diff = subprocess.run(["git", "diff", "-U0", "HEAD", "--", path], cwd=ROOT, capture_output=True, text=True).stdout
    return {n for a, c in re.findall(r"^@@ -\S+ \+(\d+)(?:,(\d+))? @@", diff, re.M)
            for n in range(int(a), int(a) + int(c or 1))}


def _mask(line, py):
    """Ersetzt Texte und Kommentare durch gleich viele Füllzeichen."""
    line = re.sub(r'b?"(?:\\.|[^"\\])*"|b?\'(?:\\.|[^\'\\])\'' + (r"|'(?:\\.|[^'\\])*'" if py else ""),
                  lambda m: "~" * len(m[0]), line)
    c = line.find("#" if py else "//")
    return line if c < 0 else line[:c]


def hardware_only(path):
    """Zeilen unter #[cfg(feature = "stm32..." oder "at32...")] und #[cfg(target_os = "none")]: Am PC werden sie nicht übersetzt, kein Test kann sie erreichen."""
    out, indent, body = set(), None, False
    if not path.endswith(".rs"):
        return out
    for n, line in enumerate((ROOT / path).read_text().split("\n"), 1):
        text = line.strip()
        depth = len(line) - len(line.lstrip())
        if indent is None:
            if re.match(r'#\[cfg\((all\()?(feature = "(stm32|at32)|target_os = "none")', text):
                indent, body = depth, False
            continue
        out.add(n)
        if text.startswith(("#", "//")) and not body:
            continue
        # rustfmt: Der Eintrag endet auf seiner eigenen Einrückung mit "}" oder ";".
        if text and depth == indent and (text.endswith((";", "}")) or text.startswith("}")):
            indent = None
        body = True
    return out


def candidates(path, only):
    src, py, out, off, doc = (ROOT / path).read_text(), path.endswith(".py"), [], 0, False
    hw = hardware_only(path)
    for n, line in enumerate(src.split("\n"), 1):
        if not py and line.strip().startswith("#[cfg(test)]"):
            break
        start, off = off, off + len(line) + 1
        if py and line.count('"""') % 2:
            doc = not doc
            continue
        if not py and (doc or line.lstrip().startswith("/*")):  # Blockkommentar
            doc = "*/" not in line
            continue
        code = _mask(line, py)
        if doc or n in hw or (only is not None and n not in only) or re.match(
                r"\s*(#|use |import |from |impl|struct |enum |trait |assert|debug_assert|(pub(\(\w+\))? )?(unsafe )?(const )?(fn|struct|enum|use|mod|trait|type) )", code):
            continue
        for pat, new in OPS:
            for m in re.finditer(pat, code):
                r = new(m) if callable(new) else new
                out.append((path, n, start + m.start(), start + m.end(), r, line.strip()))
    return out


def _prepare(i):
    d = WORK / f"w{i}"
    if d.exists():
        shutil.rmtree(d)  # nur die eigene Kopie, ref darin ist ein Verweis und wird nicht verfolgt
    top = {"ref", "target", ".git", ".runs", "dist"}
    # copy statt copy2: neue Dateizeiten, sonst hält Cargo das Programm mit dem letzten eingebauten Fehler für aktuell.
    shutil.copytree(ROOT, d, symlinks=True, copy_function=shutil.copy, ignore=lambda p, names: top & set(names) if Path(p) == ROOT else {"__pycache__"})
    (d / "ref").symlink_to((ROOT / "ref").resolve())
    return d


def check(t, files=None, seed="", say=print):
    """Liefert (zu schwach?, Bericht). files: geänderte Dateien oder None für alle Dateien der Aufgabe."""
    whole = files is None
    files = [f for f in (t["paths"] if whole else files) if eligible(f) and (ROOT / f).is_file()]
    cand = [c for f in files for c in candidates(f, None if whole else new_lines(f))]
    if not cand and not whole:
        # Der Code stand schon als Entwurf im Projekt, neu sind nur die Tests: ganze Dateien der Aufgabe prüfen.
        whole = True
        files = [f for f in t["paths"] if eligible(f) and (ROOT / f).is_file()]
        cand = [c for f in files for c in candidates(f, None)]
    hw = sum(len(hardware_only(f)) for f in files)
    note = f"\n{hw} Zeilen laufen nur auf dem Chip und sind hier nicht geprüft; das zeigen erst die Hardwaretests" if hw else ""
    if not cand:
        return False, "keine Probe: kein am PC prüfbarer Code" + note
    rnd = random.Random(f"{t['id']}{seed}")
    rnd.shuffle(cand)
    todo, results = cand[:SAMPLE], []
    # Namensfilter hinter "--test datei" weglassen, sonst liefen nachgebesserte Tests mit neuem Namen nicht mit.
    cmds = list(dict.fromkeys(re.sub(r"(cargo test [^&|;]*?--test \w+) \w+", r"\1", x["command"])
                              for x in t["test"] if x["level"] == "host"))
    WORK.mkdir(parents=True, exist_ok=True)

    def worker(i):
        d, target = _prepare(i), WORK / f"t{i}"
        for c in cmds:
            rc, out = _run(c, d, target, 600)
            if rc:
                return f"unverändert nicht grün: {c}\n" + "\n".join(out.splitlines()[-15:])
        t0 = time.time()
        for c in cmds:
            _run(c, d, target, 600)
        limit = max(30, 5 * (time.time() - t0) + 20)
        end = time.time() + BUDGET  # erst jetzt: Kopieren und erstes Übersetzen dauern unter Last allein so lange
        while time.time() < end:
            try:
                m = todo.pop()
            except IndexError:
                break
            path, n, a, b, r, line = m
            src = (ROOT / path).read_text()
            (d / path).write_text(src[:a] + r + src[b:])
            state = "unbemerkt"
            for c in cmds:
                rc, out = _run(c, d, target, limit)
                if rc:
                    state = "ungültig" if re.search(r"could not compile|SyntaxError", out) else "bemerkt"
                    break
            (d / path).write_text(src)
            results.append((state, path, n, f"`{src[a:b].strip()}` → `{r.strip()}`", line))
        return None

    with ThreadPoolExecutor(WORKERS) as ex:
        errors = [e for e in ex.map(worker, range(WORKERS)) if e]
    if errors:
        return False, "Probe nicht möglich, " + errors[0]
    valid = [r for r in results if r[0] != "ungültig"]
    if not valid:
        return False, f"Probe nicht möglich, kein einziger gültiger Fehler in {BUDGET} s"
    missed = sorted(r[1:] for r in valid if r[0] == "unbemerkt")
    # Je Zeile einmal zählen: Eine Änderung ohne Wirkung trifft oft mehrere Zeichen derselben Zeile.
    judged = {m[:2] for m in missed if not m[0].startswith(REPORT_ONLY)}
    jvalid = [r for r in valid if not r[1].startswith(REPORT_ONLY)]
    weak = len(judged) >= MIN_MISSED and len(judged) > LIMIT * len(jvalid)
    head = f"{len(valid) - len(missed)} von {len(valid)} eingebauten Fehlern bemerkt"
    if len(valid) < 10:
        head += " (wenige Stichproben)"
    return weak, "\n".join([head, *(f"{p}:{n}: {what}   in: {line}" for p, n, what, line in missed)]) + note


def main():
    all_ = {"-".join(f.name.split("-")[:2]) for f in (ROOT / "spec/tasks").glob("T-*.md")}
    if len(sys.argv) != 2 or sys.argv[1] not in all_:
        sys.exit("Aufruf: mutate.py T-NNN")
    weak, report = check(context.load(sys.argv[1])[0])
    print(report)
    if report.startswith("Probe nicht möglich"):
        sys.exit(2)
    print("Urteil:", "Tests zu schwach" if weak else "in Ordnung")
    sys.exit(weak)


if __name__ == "__main__":
    main()
