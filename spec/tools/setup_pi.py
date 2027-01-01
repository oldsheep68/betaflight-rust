#!/usr/bin/env python3
"""Trägt den Modellserver auf dem MacBook als Anbieter 'macbook' in pi ein und misst ihn.

Voraussetzung: API-Schlüssel in ~/.config/macbook-llm.key (Dateirechte 600).
Adresse des Servers über --url oder die Umgebungsvariable LAN_LLM_URL.
  setup_pi.py            Modelle abfragen, ~/.pi/agent/models.json ergänzen, Tempo und Werkzeugaufruf testen
  setup_pi.py --context 32768   Kontextgrenze, die der Server wirklich anbietet
"""
import argparse
import json
import os
import shutil
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

a = argparse.ArgumentParser()
a.add_argument("--url", default=os.environ.get("LAN_LLM_URL", "http://localhost:8000/v1"))
a.add_argument("--key-file", type=Path, default=Path.home() / ".config/macbook-llm.key")
a.add_argument("--context", type=int, default=32768)
a.add_argument("--agent-dir", type=Path, default=Path.home() / ".pi/agent")
a = a.parse_args()

if not a.key_file.is_file():
    sys.exit(f"Schlüsseldatei fehlt: {a.key_file}")
if a.key_file.stat().st_mode & 0o077:
    sys.exit(f"Datei ist für andere lesbar. Bitte: chmod 600 {a.key_file}")
key = a.key_file.read_text().strip()


def call(path, body=None):
    r = urllib.request.Request(a.url + path, json.dumps(body).encode() if body else None,
                               {"Authorization": f"Bearer {key}", "Content-Type": "application/json"})
    try:
        return json.load(urllib.request.urlopen(r, timeout=600))
    except urllib.error.HTTPError as e:
        sys.exit(f"{path}: HTTP {e.code} {e.read()[:300].decode(errors='replace')}")
    except OSError as e:
        sys.exit(f"{path}: {e}")


models = [m["id"] for m in call("/models")["data"]]
print("Modelle:", ", ".join(models) or "keine")
if not models:
    sys.exit(1)
f = a.agent_dir / "models.json"
cfg = json.loads(f.read_text()) if f.exists() else {}
if f.exists():
    shutil.copy(f, f.with_suffix(".json.bak"))
cfg.setdefault("providers", {})["macbook"] = {
    "baseUrl": a.url, "api": "openai-completions", "apiKey": f"!cat '{a.key_file}'",
    "models": [{"id": m, "contextWindow": a.context, "maxTokens": 8192} for m in models]}
f.write_text(json.dumps(cfg, indent=2) + "\n")
os.chmod(f, 0o600)
print("eingetragen in", f)

code = (Path(__file__).resolve().parents[2] / "ref/betaflight/src/main/common/crc.c").read_text()
for m in models:
    t = time.time()
    r = call("/chat/completions", {"model": m, "max_tokens": 1, "messages": [{"role": "user", "content": code}]})
    n_in, t_in = r.get("usage", {}).get("prompt_tokens", 0), time.time() - t
    t = time.time()
    r = call("/chat/completions", {"model": m, "max_tokens": 400, "messages": [
        {"role": "user", "content": "Schreibe CRC-16/CCITT in Rust, no_std, mit Kommentaren."}]})
    n_out, t_out = r.get("usage", {}).get("completion_tokens", 0), time.time() - t
    r = call("/chat/completions", {"model": m, "max_tokens": 1500, "messages": [
        {"role": "user", "content": "Lies die Datei Cargo.toml mit dem Werkzeug."}], "tools": [{"type": "function", "function": {
            "name": "read", "description": "Datei lesen", "parameters": {
                "type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}}}]})
    tc = r["choices"][0]["message"].get("tool_calls") or []
    ok = bool(tc) and "Cargo.toml" in tc[0]["function"]["arguments"]
    print(f"{m}: Einlesen {n_in / t_in:.0f} Token/s ({n_in} Token, erster Aufruf evtl. mit Laden), "
          f"Schreiben {n_out / t_out:.1f} Token/s, Werkzeugaufruf {'ok' if ok else 'FEHLT'}")
