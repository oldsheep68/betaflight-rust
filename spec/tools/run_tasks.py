#!/usr/bin/env python3
"""Arbeitet die Aufgaben nacheinander mit pi und dem lokalen Modell ab.

  run_tasks.py                 alle startbaren Aufgaben, die nur am PC getestet werden
  run_tasks.py T-020 T-100     nur diese
  run_tasks.py --max 1         nach einer Aufgabe anhalten
  run_tasks.py --dry-run       nur die nächste Aufgabe zeigen
  run_tasks.py --vibe --budget 2 --task-budget 0.5 T-655
                               mit Mistral Vibe (Cloud) und Kostengrenzen in Dollar

Je Aufgabe: frische pi-Sitzung, danach prüft dieses Skript selbst (Dateigrenzen, Tests, fmt, clippy).
Zuletzt baut mutate.py kleine Fehler in eine Kopie ein. Bemerken die Tests zu wenige davon, muss das
Modell die Tests nachbessern. Abschalten mit --no-probe.
Bestanden: Commit und status = "done". Dreimal gescheitert: Versuch als Patch in .runs/ sichern,
Dateien zurücksetzen, status = "blocked". Zwei gescheiterte Aufgaben in Folge beenden den Lauf.
Aufgaben mit Hardware- oder Handtests werden nie gestartet.

Kosten mit --vibe: Vibe meldet für dieses Modell 0 Dollar, sein --max-price greift darum nicht. Das Skript rechnet
selbst aus den gemeldeten Token und den Preisen (--price-…). Vor jedem Versuch wird die Tokengrenze so gesetzt, dass
der Rest des Budgets auch dann reicht, wenn alles zum teuersten Tokenpreis zählt. Alles steht in .runs/kosten.tsv.
"""
import argparse
import fnmatch
import json
import os
import re
import shlex
import signal
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
sys.dont_write_bytecode = True
import context  # noqa: E402
import mutate  # noqa: E402

ROOT = context.ROOT
RUNS = ROOT / ".runs"
VIBE_MODEL = "mistral-5-0-nano"
MIN_TOKENS = 300_000  # weniger reicht nicht für einen sinnvollen Versuch
MODEL = "ISTA-DASLab/Muse-Glimmer-1.5-30B-GSQ-RCO-GGUF:IQ3_XXS"
STUB = re.compile(r"Entsteht in Aufgabe T-|Platzhalter, eine Aufgabe ersetzt ihn")
BANNED = re.compile(r"#\[ignore|\btodo!\(|\bunimplemented!\(")


def sh(cmd, timeout=900, **kw):
    """Führt cmd in eigener Prozessgruppe aus, damit ein Abbruch auch Kindprozesse beendet."""
    p = subprocess.Popen(cmd, cwd=ROOT, text=True, errors="replace", stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, start_new_session=True, **kw)
    try:
        out = p.communicate(timeout=timeout)[0]
        return p.returncode, out
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        return 124, (p.communicate()[0] or "") + f"\nZeitgrenze {timeout} s überschritten"
    except KeyboardInterrupt:
        os.killpg(p.pid, signal.SIGKILL)
        raise


def git(*a):
    rc, out = sh(["git", *a])
    if rc:
        sys.exit(f"git {' '.join(a)}: {out}")
    return out


def tasks():
    return {t["id"]: t for f in sorted((ROOT / "spec/tasks").glob("T-*.md"))
            for t in [context.load("-".join(f.name.split("-")[:2]))[0]]}


def host_only(t):
    return all(x["level"] == "host" for x in t["test"])


def ready(t, all_):
    return t["status"] == "todo" and host_only(t) and all(all_[d]["status"] == "done" for d in t["depends"])


def set_status(tid, new):
    f = next((ROOT / "spec/tasks").glob(f"{tid}-*.md"))
    f.write_text(re.sub(r'^status = ".*"', f'status = "{new}"', f.read_text(), count=1, flags=re.M))


def changed():
    return [x[3:] for x in git("status", "--porcelain=v1", "-z", "-uall", "--no-renames").split("\0") if x]


def allowed(path, t):
    return path == "Cargo.lock" or any(
        fnmatch.fnmatch(path, p) or path.startswith(p.rstrip("/") + "/") for p in t["paths"])


def ref_state():
    return sh(["git", "-C", "ref/betaflight", "status", "--porcelain"])[1]


def verify(t, head, ref):
    """Liefert eine Fehlerbeschreibung oder None."""
    if git("rev-parse", "HEAD") != head:
        sys.exit("Abbruch: Der Agent hat selbst Commits angelegt. Bitte ansehen: git log")
    if ref_state() != ref:
        sys.exit("Abbruch: Das C-Original unter ref/betaflight wurde verändert. Bitte ansehen: git -C ref/betaflight status")
    files = changed()
    if not files:
        return "Es wurde keine Datei geändert. Schreibe die Dateien mit den Werkzeugen, nicht nur als Text."
    if bad := [f for f in files if not allowed(f, t)]:
        return "Diese Dateien gehören nicht zur Aufgabe, mache die Änderung rückgängig: " + ", ".join(bad[:20])
    for f in files:
        if f.endswith(".rs") and (ROOT / f).is_file() and (m := BANNED.search((ROOT / f).read_text(errors="replace"))):
            return f"{f}: {m.group(0)} ist nicht erlaubt."
    # Ein abgeschnittener Versuch kann einen Test hinterlassen, der ohne den eigentlichen Code besteht.
    for f in t["paths"]:
        if f.endswith(".rs") and "/src/" in f and (ROOT / f).is_file() and STUB.search((ROOT / f).read_text(errors="replace")):
            return f"{f} ist noch der leere Platzhalter. Schreibe das Modul und entferne den Hinweis auf den Platzhalter."
    sh(["cargo", "fmt", "--all"])  # reine Formfrage, dafür keinen Versuch verbrauchen
    for x in t["test"]:
        rc, out = sh(["bash", "-o", "pipefail", "-c", x["command"]])
        if rc:
            return f"Test {x['id']} nicht bestanden: {x['command']}\n" + "\n".join(out.splitlines()[-60:])
        if "cargo test" in x["command"] and not sum(map(int, re.findall(r"^running (\d+) test", out, re.M))):
            return f"Test {x['id']}: Es wurde kein einziger Test ausgeführt. Erwartet wird: {x['measure']}"
    crates = sorted({m[1] for f in files if (m := re.match(r"crates/([^/]+)/", f))} | ({"xtask"} if any(f.startswith("xtask/") for f in files) else set()))
    # Registerzugriffe übersetzt der PC-Build nicht, darum jede betroffene Firmware für den Chip prüfen.
    shared = {"bf-hal-stm32", "bf-fw-stm32"} & set(crates)
    fw = [d.name for d in sorted((ROOT / "firmware").iterdir()) if (d / "Cargo.toml").is_file()
          and (shared or any(f.startswith(f"firmware/{d.name}/") for f in files))]
    if "bf-hal-at32" in crates:
        fw = sorted(set(fw) | {d.name for d in (ROOT / "firmware").glob("at32*") if (d / "Cargo.toml").is_file()})
    if "bf-hal-g4" in crates and (ROOT / "firmware/g474/Cargo.toml").is_file():
        fw = sorted(set(fw) | {"g474"})
    checks = [["cargo", "clippy", "-p", f"fw-{n}", "--release", "--target", "thumbv7em-none-eabihf", "--", "-D", "warnings"] for n in fw]
    if "bf-hal-at32" in crates:
        checks.append(["cargo", "clippy", "-p", "bf-hal-at32", "--features", "at32f435", "--release", "--target", "thumbv7em-none-eabihf", "--", "-D", "warnings"])
    if "bf-hal-g4" in crates:
        checks.append(["cargo", "clippy", "-p", "bf-hal-g4", "--features", "stm32g474", "--release", "--target", "thumbv7em-none-eabihf", "--", "-D", "warnings"])
    checks += [["cargo", "clippy", "-p", c, "--all-targets", "--", "-D", "warnings"] for c in crates]
    checks += [["cargo", "test", "-q", "-p", c] for c in crates]  # auch Tests früherer Aufgaben und solche ausserhalb der Testbefehle
    for c in [["cargo", "fmt", "--all", "--", "--check"], *checks]:
        rc, out = sh(c)
        if rc:
            return " ".join(c) + "\n" + "\n".join(out.splitlines()[-60:])
    return None


def probe(t, n, d):
    """Baut Fehler ein. Liefert (Fehlerbeschreibung oder None, Kurzfassung)."""
    try:
        weak, report = mutate.check(t, changed(), seed=n)
    except Exception as e:  # ein Fehler der Probe darf fertige Arbeit nicht verwerfen
        weak, report = False, f"Probe nicht möglich, {type(e).__name__}: {e}"
    (d / f"{n}.probe.txt").write_text(report + "\n")
    short = report.splitlines()[0]
    if not weak:
        return None, short
    return (f"Tests zu schwach: {short}\n"
            "Der Code besteht alle Tests. In eine Kopie wurden einzelne Fehler eingebaut, die Tests blieben trotzdem grün.\n"
            "Ergänze Tests, die diese Fehler bemerken, vor allem Grenzwerte und Vergleiche mit dem C-Original oder den Verträgen.\n"
            "Ändere den Code nur, wenn ein neuer Test einen echten Fehler zeigt. Ändert eine Stelle das Ergebnis nie, lass sie weg.\n"
            "Datei:Zeile: eingebauter Fehler\n" + "\n".join(report.splitlines()[1:26])), short


CUT = re.compile(r"reached its output token limit")
LIMIT = ("Der Versuch endete an der Zeit- oder Tokengrenze, bevor die Aufgabe fertig war. Die nötigen Ausschnitte stehen oben. "
         "Untersuche nicht weiter: Schreibe zuerst alle Dateien unter 'paths', auch die Tests, dann prüfe und bessere nach.\n")
SMALL = ("Die letzte Antwort war zu lang und wurde abgeschnitten. Arbeite in kleinen Schritten: höchstens 150 Zeilen je "
         "Werkzeugaufruf, ändere vorhandene Dateien stellenweise, statt sie neu zu schreiben.\n")


class BudgetLeer(Exception):
    """Das Budget reicht nicht für einen weiteren Versuch."""


def vibe(a, tid, f, log):
    """Startet Vibe und bucht die Kosten."""
    rest = min(a.budget - a.spent, a.task_budget - a.task_spent)
    tokens = min(a.attempt_tokens, int(rest / max(a.price_in, a.price_out) * 1e6))
    if tokens < MIN_TOKENS:
        raise BudgetLeer(f"Rest {rest:.2f} Dollar")
    out_dir = log.with_suffix(".vibe")
    (out_dir / "export.json").unlink(missing_ok=True)  # nie die Zahlen eines früheren Laufs buchen
    env = {k: v for k, v in os.environ.items() if k != "LAN_LLM_API_KEY"}
    rc, out = sh(["vibe", "--workdir", str(ROOT), "--prompt-file", str(f), "--model", a.model, "--approval-policy", "smart-approve",
                  "--trust", "--max-price", f"{rest:.2f}", "--max-tokens", str(tokens), "--time-limit", str(a.minutes * 60),
                  "--output-dir", str(out_dir)], timeout=a.minutes * 60 + 60, env=env)
    log.write_text(out)
    try:
        e = json.loads((out_dir / "export.json").read_text())
        u = e["usage"]
        cached = u["cached_input_tokens"]
        cost = max(e.get("cost_usd") or 0, ((u["input_tokens"] - cached) * a.price_in + cached * a.price_cached + u["output_tokens"] * a.price_out) / 1e6)
        info = f"{u['total_tokens']} Token, davon {cached} aus dem Zwischenspeicher"
    except (OSError, ValueError, KeyError, TypeError):
        e, cost, info = {}, tokens * max(a.price_in, a.price_out) / 1e6, "kein Verbrauch gemeldet, volle Grenze gebucht"
    a.spent += cost
    a.task_spent += cost
    with (RUNS / "kosten.tsv").open("a") as k:
        k.write(f"{time.strftime('%F %T')}\t{tid}\t{log.stem}\t{a.model}\t{cost:.4f}\t{info}\n")
    print(f"{tid} Kosten: {cost:.3f} Dollar ({info}), Lauf bisher {a.spent:.3f} von {a.budget:.2f}", flush=True)
    if rc not in (0, 3, 124):  # 3 = Zeit- oder Tokengrenze
        sys.exit(f"Abbruch: vibe endete mit {rc} ({e.get('error')}).\n" + "\n".join(out.splitlines()[-8:]))
    if rc == 3:
        print(f"{tid}: Zeit- oder Tokengrenze erreicht ({tokens} Token)", flush=True)
    return LIMIT if rc == 3 else ""


def attempt(a, tid, prompt, log):
    """Startet den Agenten. Liefert einen Hinweis für den nächsten Versuch, wenn dieser abgeschnitten wurde."""
    f = log.with_suffix(".prompt.md")
    f.write_text(prompt + ("\n\nSetze diese Aufgabe um.\n" if a.vibe else ""))
    if a.vibe:
        return vibe(a, tid, f, log)
    cmd = shlex.split(a.agent) if a.agent else ["pi", "--provider", a.provider, "--model", a.model]
    rc, out = sh([*cmd, "-nc", "--no-session", "-p", f"@{f}", "Setze diese Aufgabe um."], timeout=a.minutes * 60)
    log.write_text(out)
    if CUT.search(out[-400:]):
        return SMALL
    if rc and rc != 124:
        sys.exit(f"Abbruch: pi endete mit {rc}. Modellserver und Schlüssel prüfen.\n" + "\n".join(out.splitlines()[-8:]))
    return ""


def discard(d):
    """Sichert den Stand als Patch und stellt den Baum zurück."""
    git("add", "-A")
    (d / "versuch.patch").write_text(git("diff", "--cached", "--binary"))
    git("reset", "-q", "--hard")  # Baum war beim Start sauber, alles stammt vom Agenten und liegt im Patch


def run(a, t):
    tid, d = t["id"], RUNS / t["id"]
    d.mkdir(parents=True, exist_ok=True)
    head, ref, base, err = git("rev-parse", "HEAD"), ref_state(), context.prompt(t["id"]), None
    a.task_spent = 0.0
    for n in range(1, a.tries + 1):
        t0 = time.time()
        prompt = base if err is None else (
            base + "\n\n# Vorheriger Versuch\nDie Dateien liegen schon im Projekt. Lies sie und behebe nur diesen Fehler. "
            "Ändere keine Grenzwerte und schwäche keine Tests ab.\n```\n" + (err if len(err) < 6000 else err[:500] + "\n…\n" + err[-5400:]) + "\n```\n")
        print(f"{tid} Versuch {n}/{a.tries} …", flush=True)
        try:
            cut = attempt(a, tid, prompt, d / f"{n}.log")
        except BudgetLeer as e:
            if n == 1 or a.budget - a.spent < a.task_budget - a.task_spent:
                discard(d)  # Laufbudget leer: Aufgabe bleibt offen
                raise
            print(f"{tid}: Budget der Aufgabe verbraucht ({e})", flush=True)
            break
        err, short = verify(t, head, ref), ""
        if err is None and not a.no_probe:
            err, short = probe(t, n, d)
            print(f"{tid} Probe: {short}", flush=True)
        print(f"{tid} Versuch {n}: {'bestanden' if err is None else err.splitlines()[0]} ({(time.time() - t0) / 60:.0f} min)", flush=True)
        if err is None:
            set_status(tid, "done")
            git("add", "-A")
            git("commit", "-q", "-m", f"{tid}: {t['title']}\n\n{'Vibe, ' + a.model if a.vibe else 'Lokales Modell'}, Versuch {n} von {a.tries}" + (f"\n{short}" if short else ""))
            return True
        if cut:
            err = cut + err
            print(f"{tid} Versuch {n}: abgeschnitten", flush=True)
        (d / f"{n}.fehler.txt").write_text(err)
    discard(d)
    set_status(tid, "blocked")
    git("commit", "-q", "-am", f"{tid}: blockiert nach {n} Versuchen")
    return False


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("ids", nargs="*")
    p.add_argument("--max", type=int, default=99)
    p.add_argument("--tries", type=int, default=3)
    p.add_argument("--minutes", type=int, default=60, help="Zeitgrenze je Versuch")
    p.add_argument("--provider", default="macbook")
    p.add_argument("--model")
    p.add_argument("--vibe", action="store_true", help=f"Mistral Vibe statt pi, Modell {VIBE_MODEL}")
    p.add_argument("--budget", type=float, default=2.0, help="Vibe: Dollar für den ganzen Lauf")
    p.add_argument("--task-budget", type=float, default=0.75, help="Vibe: Dollar je Aufgabe, alle Versuche zusammen")
    p.add_argument("--attempt-tokens", type=int, default=2_500_000, help="Vibe: Token je Versuch, zwischengespeicherte zählen mit")
    p.add_argument("--price-in", type=float, default=0.105, help="Vibe: Dollar je Million Eingabetoken")
    p.add_argument("--price-cached", type=float, default=0.0125)
    p.add_argument("--price-out", type=float, default=0.30)
    p.add_argument("--agent", help="anderer Agentenbefehl, für Tests")
    p.add_argument("--no-probe", action="store_true", help="ohne Probe mit eingebauten Fehlern")
    p.add_argument("--dry-run", action="store_true")
    a = p.parse_args()
    a.model = a.model or (VIBE_MODEL if a.vibe else MODEL)
    a.spent = a.task_spent = 0.0
    if a.vibe and a.agent:
        sys.exit("--vibe und --agent schliessen sich aus.")
    if unknown := set(a.ids) - set(tasks()):
        sys.exit(f"unbekannt: {', '.join(sorted(unknown))}")
    if not a.dry_run:
        if sh(["git", "rev-parse", "HEAD"])[0]:
            sys.exit("Noch kein Commit. Zuerst: git add . && git commit -m 'Start'")
        if changed():
            sys.exit("Es gibt nicht gesicherte Änderungen. Zuerst committen: git status")
        if not a.agent and not a.vibe and not os.environ.get("LAN_LLM_API_KEY"):
            sys.exit("LAN_LLM_API_KEY ist in diesem Terminal nicht gesetzt.")
    fails = done = 0
    while done < a.max:
        all_ = tasks()
        nxt = next((t for t in all_.values() if ready(t, all_) and (not a.ids or t["id"] in a.ids)), None)
        if nxt is None:
            print("Keine weitere startbare Aufgabe.")
            break
        if a.dry_run:
            print("Nächste:", nxt["id"], nxt["title"])
            return
        try:
            ok = run(a, nxt)
        except BudgetLeer as e:
            print(f"Kostengrenze des Laufs erreicht ({e}), {nxt['id']} bleibt offen.")
            break
        done, fails = done + 1, 0 if ok else fails + 1
        if fails == 2:
            print("Zwei Aufgaben in Folge gescheitert, Lauf beendet.")
            break
    all_ = tasks()
    for s in ("done", "blocked"):
        print(f"{s}:", ", ".join(t["id"] for t in all_.values() if t["status"] == s) or "-")
    print("wartet auf dich (Hardware oder Handarbeit):", ", ".join(t["id"] for t in all_.values() if not host_only(t) and t["status"] != "done"))
    sys.exit(any(t["status"] == "blocked" for t in all_.values()))


if __name__ == "__main__":
    main()
