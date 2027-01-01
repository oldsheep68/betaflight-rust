# Umsetzung mit einem lokalen Modell

Ausgelegt auf 32k Token Kontext: höchstens 20k Eingabe, mindestens 8k für Antwort und Nachdenken.

## Umgebung
Muse Glimmer 1.5 (ISTA 2.75) auf einem eigenen Rechner im privaten Netz, 48 GB, OpenAI-kompatibler Server auf Port 8000. Agent: pi, gestartet im Projektordner.
Einmalig einrichten: Schlüssel in `~/.config/macbook-llm.key` (Rechte 600), dann `python3 spec/tools/setup_pi.py --url http://<rechner>:8000/v1`.
Aufruf: `pi --provider macbook --model <id> -nc --no-session @/tmp/prompt.md "Setze diese Aufgabe um."`

## Automatischer Lauf
`python3 spec/tools/run_tasks.py` arbeitet alle Aufgaben ab, die nur am PC getestet werden: frische pi-Sitzung je Aufgabe, eigene Prüfung, höchstens drei Versuche, Commit je bestandener Aufgabe. Gescheiterte Versuche liegen in `.runs/<Aufgabe>/`.
Blockierte Aufgabe wiederholen: in der Aufgabendatei `status = "todo"` setzen, committen, Skript neu starten.
**Probe:** Nach bestandenen Tests baut `mutate.py` bis zu 40 kleine Fehler in Kopien unter `~/.cache/betaflight-probe/` ein, das Projekt bleibt unberührt. Bleiben mehr als 25 % (und mindestens 3 Stellen) unbemerkt, muss das Modell die Tests nachbessern, das zählt als Versuch. Ergebnis: `.runs/<Aufgabe>/<n>.probe.txt` und Commit-Text. Von Hand: `python3 spec/tools/mutate.py T-110`, abschalten: `--no-probe`.
**Grenze:** Die Probe zeigt, ob Tests den vorhandenen Code absichern, nicht ob etwas fehlt oder falsch verstanden wurde. Nicht geprüft: erzeugte Dateien, `firmware/`, `hil/`, `bf-sitl`. Nur berichtet: `bf-hal-stm32`, `bf-fw-stm32/src/run.rs`, `xtask`. Zeilen unter `#[cfg(feature = "stm32…")]` zählt die Probe getrennt: Sie laufen nur auf dem Chip.

## Ablauf je Aufgabe von Hand
1. Nächste Aufgabe wählen:
   `python3 ~/.claude/skills/embedded-fw-spec/scripts/speccheck.py spec --ready`
2. Prompt erzeugen, er enthält Regeln, Aufgabe und genau die nötigen C-Ausschnitte:
   `python3 spec/tools/context.py T-100 > /tmp/prompt.md`
3. Neue Sitzung öffnen, Prompt übergeben. **Pro Aufgabe eine frische Sitzung.**
4. Tests der Aufgabe selbst ausführen, nicht dem Bericht glauben.
5. Fehlgeschlagen: nur die Fehlermeldung (höchstens 60 Zeilen) zurückgeben. Nach drei Versuchen abbrechen, Ursache notieren, Aufgabe teilen oder an ein stärkeres Modell geben.
6. Bestanden: Commit mit Aufgaben-ID, `status = "done"` setzen.

## Einstellungen
**Ausgabelimit:** Ohne Angabe nimmt pi 16384 Token je Antwort an, das Nachdenken zählt mit. Bei "reached its output token limit" in `~/.pi/agent/models.json` beim Modell `contextWindow` (Kontext, den der Server wirklich anbietet) und `maxTokens` setzen. `maxTokens` höchstens halb so gross wie `contextWindow`. Das Skript zählt eine abgeschnittene Antwort als Versuch und bittet um kleinere Schritte.

Temperatur 0,2 oder niedriger. Kontextgrenze auf 32768 stellen und prüfen, dass die Umgebung den Prompt nicht still kürzt: Das Modell muss den letzten Satz des Prompts ("ENDE DER AUFGABE …") wiedergeben können.

## Pilotauswertung
Die ersten fünf Aufgaben (T-100, T-110, T-120, T-130, T-240) sind gleichartig genug zum Vergleichen. Je Aufgabe festhalten: Versuche bis bestanden, Eingabe-Token, Eingriffe von Hand, Art der Fehler.

| Ergebnis | Folge für die übrigen Einheiten |
|---|---|
| mindestens 4 von 5 im ersten oder zweiten Versuch | Einheiten mit 400 Zeilen beibehalten |
| 2 bis 3 von 5 | Einheiten auf 200 Zeilen teilen, mehr Beispiele |
| höchstens 1 von 5 | anderes Modell oder Grössenvorgabe grundsätzlich ändern |

## Was nicht ans lokale Modell geht
Architekturentscheide, Änderungen an `contracts/`, Abnahme von Hardwaretests, Freigaben für Motoren oder Akku.

## Zweites Modell: Mistral Vibe
Vibe arbeitet nur in der Kopie `betaflight-vibe`, Zweig `vibe`, damit es dem lokalen Modell nicht in die Quere kommt. Modell `mistral-5-0-nano`, läuft in der Cloud von Mistral.
```bash
cd ../betaflight-vibe
python3 spec/tools/run_tasks.py --vibe --budget 2 --task-budget 0.5 T-660 T-663
```
Prüfungen und Probe sind dieselben. Vibe meldet für dieses Modell 0 Dollar, darum rechnet das Skript selbst mit Token und Listenpreisen (`--price-in`, `--price-cached`, `--price-out`; Stand Dezember 2026, bei Preisänderung anpassen) und setzt vor jedem Versuch eine Tokengrenze. Verbrauch je Versuch: `.runs/kosten.tsv`. Ein Versuch kann die Grenze um höchstens einen Modellaufruf überschreiten.
