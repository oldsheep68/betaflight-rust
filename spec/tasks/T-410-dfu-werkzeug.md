+++
id = "T-410"
title = "Flashwerkzeug: nur das richtige Board"
status = "done"
layer = "infra"
depends = ["T-300"]
requirements = ["REQ-SAFE-002"]
targets = []
paths = ["hil/dfu_flash.py", "hil/test_dfu_flash.py"]
context = ["hil/dfu_flash.py"]

[[test]]
id = "T-410-T1"
level = "host"
command = 'python3 -m unittest discover -s hil -p "test_dfu_flash.py"'
measure = 'Fälle nach der Tabelle unter Vorgaben, gegen ein nachgebildetes dfu-util'
expect = 'alle bestanden'
verifies = ["REQ-SAFE-002"]
+++

# Flashwerkzeug: nur das richtige Board

## Ziel
`dfu_flash.py` beschreibt nur das Board, das gemeint ist. Am PC hängen fremde STM32-Boards, die sich im DFU-Modus mit derselben Kennung `0483:df11` melden. Ein Irrtum würde deren Firmware löschen.

## Kontext
Das vorhandene Skript steht unter `context`. Es bleibt eine einzelne Datei ohne Abhängigkeiten ausser der Standardbibliothek.

## Schnittstelle
```
dfu_flash.py [--board STM32F405|STM32F411] <hex> [--dry-run] [--mass-erase] [--wait <s>]
dfu_flash.py [--board …] --read <adresse>:<länge> <datei> [--wait <s>]
dfu_flash.py [--board …] --leave [--wait <s>]
```
```python
class Refused(Exception): ...
def find_device(listing: str, layout: str) -> str   # liefert path, sonst Refused
```
Exitcode 0 fertig, 1 verweigert oder fehlgeschlagen, 3 kein DFU-Gerät gefunden.

## Vorgaben
- Ohne `--board` gilt `STM32F405`.

| Board | Speicherplan | Flash-Ende | Sicherung nötig |
|---|---|---|---|
| STM32F405 | `04*016Kg,01*064Kg,07*128Kg` | 0x08100000 | `spec/evidence/T-005/flash1.bin` |
| STM32F411 | `04*016Kg,01*064Kg,03*128Kg` | 0x08080000 | nein, Testboard |

- Ausgabe von `dfu-util -l`, je Gerät mehrere Zeilen (eine je `alt`):
```
Found DFU: [0483:df11] ver=2200, devnum=12, cfg=1, intf=0, path="1-2", alt=0, name="@Internal Flash  /0x08000000/04*016Kg,01*064Kg,03*128Kg", serial="123456789012"
```
- `find_device` betrachtet nur Zeilen mit `[0483:df11]`. Mehr als ein verschiedener `path`: `Refused`, auch wenn eines passt. Das eine Gerät muss bei `alt=0` einen Namen haben, der mit `@Internal Flash` beginnt; darin wird der Teil nach `/0x08000000/` **genau** mit dem Speicherplan verglichen. Leerzeichen am Rand zählen nicht. Fehlt die Zeile oder weicht sie ab: `Refused`, die Meldung nennt den gefundenen Plan.
- Vor **jedem** Schreiben, Lesen und Verlassen `find_device` aufrufen. Alle `dfu-util`-Aufrufe enthalten `-d 0483:df11 -p <path> -a 0`.
- `--wait <s>`: bis zu dieser Zeit alle 0,5 s neu suchen, solange **kein** Gerät da ist. Ein falsches oder zweites Gerät führt sofort zur Verweigerung.
- Prüfungen am Hex vor dem Suchen: Jeder Bereich liegt in 0x08000000 bis Flash-Ende und berührt 0x08004000-0x08007FFF nicht.
- `--mass-erase` nur bei Boards ohne Sicherungspflicht, sonst Verweigerung. Umsetzung: beim **ersten** Schreibaufruf `-s <adresse>:mass-erase:force`. Alle weiteren Aufrufe ohne diesen Zusatz.
- Reihenfolge wie bisher: Vektortabelle zuletzt, nur dieser Aufruf mit `:leave`.
- `--read`: `-s <adresse>:<länge> -U <datei>`. Eine vorhandene Zieldatei nie überschreiben, sondern verweigern. Lesen braucht keine Sicherung.
- `--leave`: 4 Byte lesen mit `-s 0x08000000:4:leave -U <temporäre datei>`.
- `--dry-run` sucht kein Gerät und ruft `dfu-util` nie auf.
- Kein `unprotect`, nirgends.

**Tests:** Jeder Fall startet das Skript als eigenen Prozess. `PATH` enthält nur einen temporären Ordner mit einem nachgebildeten `dfu-util` (Python-Skript, erste Zeile `#!` + `sys.executable`), das seine Argumente in eine Datei schreibt und bei `-l` einen vorgegebenen Text ausgibt. Echte Hardware wird so nie erreicht.

| Fall | Erwartung |
|---|---|
| ein F411, `--board STM32F411` | geschrieben, Vektortabelle zuletzt mit `:leave`, `-p` stimmt |
| STM32G431: `name="@Internal Flash   /0x08000000/64*02Kg"` | Exit 1, kein Schreibaufruf |
| F405-Plan bei `--board STM32F411` und umgekehrt | Exit 1, kein Schreibaufruf |
| F411 und G431 gleichzeitig, in beiden Reihenfolgen | Exit 1, kein Schreibaufruf |
| Plan, der nur gleich beginnt: `04*016Kg,01*064Kg,03*128Kg,01*016Kg` | Exit 1 |
| kein Gerät | Exit 3, kein Schreibaufruf |
| kein Gerät, nach dem zweiten Suchen da, `--wait 5` | geschrieben |
| Hex im Konfigurationssektor; Hex ab 0x08080000 bei F411 | Exit 1, `dfu-util` nie aufgerufen |
| F405 ohne Sicherung | Exit 1 |
| `--mass-erase` bei F411 | genau ein Aufruf mit `mass-erase:force`, der erste |
| `--mass-erase` bei F405 | Exit 1 |
| erster Schreibaufruf schlägt fehl | Exit 1, kein weiterer Aufruf, kein `:leave` |
| `--read` in vorhandene Datei | Exit 1, Datei unverändert |
| `--dry-run` | Bereiche gezeigt, `dfu-util` nie aufgerufen |

## Nicht im Umfang
- Flashen echter Hardware

## Fertig wenn
- Test bestanden
