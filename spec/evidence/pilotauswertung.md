# Pilotauswertung, 2026-12-29
Quelle: Commits des Laufskripts und `.runs/`. Modell: Muse Glimmer 1.5 (ISTA 2.75) auf dem MacBook. 38 Aufgaben gingen ans lokale Modell.

| Ergebnis | Anzahl | Aufgaben |
|---|---|---|
| 1. Versuch | 25 | T-020 bis T-050, T-100 bis T-150, T-170, T-180, T-190, T-240, T-310, T-320, T-325, T-400 bis T-425, T-440, T-445 |
| 2. Versuch | 5 | T-160, T-200, T-210, T-220, T-340 |
| 3. Versuch | 4 | T-300, T-345, T-350, T-430 |
| nicht selbst geschafft | 4 | T-185, T-205, T-230, T-435 |

Die fünf Vergleichsaufgaben (T-100, T-110, T-120, T-130, T-240) bestanden alle im ersten Versuch. Nach der Tabelle in `local-model.md` bleiben Einheiten mit 400 Zeilen.

## Grenzen dieser Zahlen
- Die Probe mit eingebauten Fehlern kam erst nach T-150 dazu. Die frühen Aufgaben hatten es leichter; ihre Testlücken wurden bei der Prüfung geschlossen.
- "Bestanden" hiess nicht fehlerfrei: Nach fast jeder Gruppe brauchte es Korrekturen, am meisten bei Port/SITL und der F405-Hardwareschicht.

## Woran es scheiterte
- Häufigster Grund: zu schwache Tests (T-160, T-185, T-200, T-205, T-210, T-220, T-230, T-345), vor allem bei Code mit Zustand.
- Formatierung und clippy (T-300, T-340, T-430): kosten Versuche, sagen nichts über den Port.
- Fremde Dateien geändert (T-230, T-345, T-435); bei T-435 widersprach sich die Aufgabe selbst.

## Folgen für M2
1. 400 Zeilen für reine Rechenmodule (Filter, PID, Mixer), 200 für Code mit Zustand (Empfänger, Scharfschalten, Failsafe).
2. `cargo fmt` lässt das Laufskript selbst laufen, statt dafür einen Versuch zu verbrauchen.
3. Aufgaben mit Zustand nennen die Testfälle einzeln.
4. Registercode wird immer gegen ein Hardwaremodell getestet.
5. Prüfung durch ein starkes Modell nach jeder Gruppe, vor jedem Hardwaretest.
6. Zuerst die 49 Reset-Funktionen (`T-370/befund-pg-missing.md`).
