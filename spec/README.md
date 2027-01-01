# Betaflight 2026.12.2 in Rust: Spezifikation

| Datei | Zweck |
|---|---|
| `system.md` | Zweck, Umfang, Annahmen, offene Fragen |
| `requirements.toml` | Anforderungen der Pilotphase (M1) und des Flugkerns (M2, Teil PC), mit Tests verknüpft |
| `requirements-backlog.toml` | Anforderungen der späteren Meilensteine |
| `architecture.md` | Crates, Nebenläufigkeit, Zustände, Speicher, Entscheidungen |
| `porting-rules.md` | verbindliche C-nach-Rust-Regeln, liest jeder Implementierer |
| `c-findings.md` | **Fehler im C-Original**, mit Beleg und Vorgabe für Rust |
| `local-model.md` | Ablauf mit Qwen4 35B oder Muse Glimmer 1.5 |
| `targets/`, `bench.toml` | Pilot-Hardware und Testaufbau |
| `tasks/` | ausgearbeitete Aufgaben: Pilotphase T-005…T-650, Flugkern auf dem PC T-700…T-990, Barometer und Kompass T-1010…T-1095, Flash-Speicher und OSD-Baustein T-1100…T-1130, Telemetrie, Videosender und Flugschreiber T-1200…T-1285, Pieper T-1210, Videosender T-1235, T-1236, GPS T-1240…T-1248, Höhe und Kompass T-1290…T-1295, Servos und Verstellung im Flug T-1300…T-1305, F405-Hardware T-1400…T-1445 |
| `plan/` | Gesamtplan: `roadmap.md`, alle Portierungseinheiten, MCUs, Boards |
| `contracts/` | maschinell aus dem Original gelesene Schnittstellen und Referenzdaten |
| `oracle-fc.md` | Anleitung: Vergleich mit dem vollständigen C-Flugcode |
| `oracle/` | Treiber, der den C-Scheduler isoliert ausführt |
| `tools/` | Generatoren und Prüfwerkzeuge |

Quellstand: `ref/betaflight`, Tag 2026.12.2, Commit `f2dcc029b`. Zeilenangaben gelten nur für diesen Stand.

Aufgaben automatisch abarbeiten: `python3 spec/tools/run_tasks.py`, siehe `local-model.md`.

Prüfen, vom Projektordner aus:
```bash
python3 ~/.claude/skills/embedded-fw-spec/scripts/speccheck.py spec
python3 spec/tools/context.py --check
```
