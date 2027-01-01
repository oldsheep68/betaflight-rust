+++
id = "T-050"
title = "Vergleichswerkzeug für MSP und CLI"
status = "done"
layer = "infra"
depends = []
requirements = []
targets = []
paths = ["spec/tools/compare.py", "spec/tools/test_compare.py"]
context = [
  "spec/tools/fcio.py",
  "spec/contracts/golden/sitl-msp.toml:1-30",
]

[[test]]
id = "T-050-T1"
level = "host"
command = 'python3 spec/tools/test_compare.py'
measure = 'gleiche, abweichende und fehlende Einträge in künstlichen Dateien'
expect = 'Exitcode 0; jede absichtlich eingebaute Abweichung wird gemeldet'
+++

# Vergleichswerkzeug für MSP und CLI

## Ziel
Antworten zweier Firmwares lassen sich mit einem Befehl vergleichen, C gegen Rust.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```
compare.py msp <soll.toml> <ist.toml> --ids 1,2,3 [--mask 5:0-18]
compare.py cli <soll.txt> <ist.txt> --pgs-ported <liste.txt>
```
Exitcode 0 = gleich, 1 = Abweichung, 3 = Datei unlesbar.

## Vorgaben
- `msp`: `status` und `hex` je ID vergleichen. `--mask id:von-bis` blendet Bytes aus (Ende eingeschlossen).
- Fehlt eine verlangte ID in einer Datei, ist das eine Abweichung.
- `cli`: nur Zeilen `set name = wert` vergleichen, deren Parameter laut `contracts/cli` zu einer Gruppe in der Liste gehört, Reihenfolge eingeschlossen. Parameter, die im Soll fehlen, weil SITL andere Funktionen enthält, getrennt zählen und ausgeben.
- Am Ende eine Zeile: `gleich N, abweichend N, nur im Ist N`. N gleich 0 bei "gleich" zählt als Fehler.
- Nur Python-Standardbibliothek.

## Nicht im Umfang
- Verbindungsaufbau, das macht fcio.py

## Fertig wenn
- Test bestanden
