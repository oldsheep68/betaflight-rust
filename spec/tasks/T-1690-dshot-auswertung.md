+++
id = "T-1690"
title = "Messplatz: DShot aus Aufnahmen des Logic Analyzers lesen"
status = "done"
layer = "infra"
depends = []
requirements = ["REQ-DSHOT-001"]
targets = []
paths = ["hil/dshot_check.py", "hil/test_dshot_check.py"]
context = ["hil/test_uart_check.py"]

[[test]]
id = "T-1690-1"
level = "host"
command = 'python3 hil/test_dshot_check.py'
measure = 'Künstliche Aufnahmen mit bekannten Zeiten und Fehlern'
expect = 'Zeiten auf eine Abtastung genau, jeder Fehler erkannt'
verifies = ["REQ-DSHOT-001"]
+++

# Messplatz: DShot aus Aufnahmen des Logic Analyzers lesen

## Ziel
Ein Skript nimmt DShot an vier Leitungen auf und prüft Bitlängen, Pakete und ob alle Motoren gleichzeitig senden.

## Kontext
Der Logic Analyzer liefert mit `capture(rate, windows)` aus `~/.claude/skills/embedded-fw-spec/scripts/fx2_capture.py` eine Liste von `bytes`: ein Byte je Abtastung, Bit n ist Kanal n. Ein Fenster hat bei 24 MHz rund 2,6 ms, Fenster hängen zeitlich nicht zusammen. Kanäle: D0 Motor 1, D1 Motor 2, D2 Motor 3, D3 Motor 4.
DShot: 16 Bits, höchstes zuerst, 11 Bit Wert, 1 Bit Telemetrie, 4 Bit Prüfsumme `(p ^ p >> 4 ^ p >> 8) & 15` über die oberen 12 Bits; umgekehrt (`--inverted`) ist die Leitung in Ruhe high und die Prüfsumme invertiert. Eine 1 ist länger high als eine 0. Bitdauer 6,667 µs (150), 3,333 µs (300), 1,667 µs (600).

## Schnittstelle
```python
def frames(buf, channel, rate_hz, bit_us, inverted=False): ...
    # Liste von Frame(start: int, bits: list[tuple[int, int]], value: int, telemetry: bool, ok: bool), Zeiten in Abtastungen;
    # bits: (Dauer des aktiven Pegels, Abstand zum nächsten Bit; beim letzten Bit 0)
def check(bufs, rate_hz, protocol, tolerance=0.02, inverted=False): ...
    # Liste von (Name, bestanden, Soll, Ist)
```
Aufruf: `python3 hil/dshot_check.py --protocol 600 [--inverted] [--high 0.35,0.70] [--windows 4] [--evidence <Test-ID>]`. Ausgabe je Prüfung eine Zeile `PASS`/`FAIL`, am Schluss JSON; Exitcode 0 bestanden, 1 nicht bestanden, 3 Aufbau defekt (`BenchError`). `--evidence` schreibt `spec/evidence/<ID>/dshot.json`.

## Vorgaben
- Pakete, die am Rand eines Fensters abgeschnitten sind, zählen nicht. Ein Paket beginnt nach mindestens 3 Bitdauern Ruhe.
- Prüfungen je Kanal: Bitdauer im Mittel ± `tolerance`, einzeln ± 1 Abtastung mehr; Anteil high für 0 und 1 (Vorgabe 0,35 und 0,70, bei Bitbang 0,333 und 0,667) ± 1 Abtastung und `tolerance`; alle Prüfsummen richtig; mindestens ein Paket je Fenster.
- Gleichzeitig: Abstand der Paketanfänge der vier Kanäle innerhalb eines Bits; der grösste Wert steht in der Ausgabe.
- Ein Kanal ohne Flanken ist `FAIL`, nie eine Ausnahme. Nur Standardbibliothek, keine Schreibzugriffe ausser `--evidence`. `fx2_capture` erst beim Messen laden, nicht beim Import.

## Tests
Mit `unittest` und einem Generator für Aufnahmen: drei Protokolle, normal und umgekehrt, Raten 12 und 24 MHz, beliebige Werte; dann je ein Fehler: Bitdauer 5 % falsch, Prüfsumme falsch, ein Kanal 3 Bits später, ein Kanal stumm, Paket am Rand abgeschnitten (zählt nicht), 15 statt 16 Bits. Jeder Fehler lässt genau die passende Prüfung scheitern.

## Nicht im Umfang
- Antwort des Reglers, Flashen, Messen an echter Hardware

## Fertig wenn
- Test bestanden
