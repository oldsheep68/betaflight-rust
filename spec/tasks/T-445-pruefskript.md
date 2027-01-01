+++
id = "T-445"
title = "PC-Seite: Prüfskript für die Pilotfirmware"
status = "done"
layer = "infra"
depends = ["T-350", "T-410", "T-425"]
requirements = ["REQ-MSP-002", "REQ-CLI-001"]
targets = []
paths = ["hil/fc_app.py", "hil/test_fc_app.py"]
context = [
  "spec/tools/fcio.py:17-90",
  "hil/fcport.py",
]

[[test]]
id = "T-445-T1"
level = "host"
command = 'cargo build -q -p bf-sitl && timeout 100 python3 -m unittest discover -s hil -p "test_fc_app.py"'
measure = 'Fälle nach der Tabelle unter Vorgaben, gegen bf-sitl und Attrappen'
expect = 'alle bestanden'
verifies = ["REQ-MSP-002", "REQ-CLI-001"]
+++

# PC-Seite: Prüfskript für die Pilotfirmware

## Ziel
Ein Skript prüft eine laufende Firmware über USB. Dasselbe Skript läuft auch gegen das C-Original auf demselben Board. Besteht das Original, ist das Skript in Ordnung.

## Kontext
`spec/tools/fcio.py` spricht MSP und CLI, `hil/fcport.py` findet die Schnittstelle, `hil/dfu_flash.py` hat `find_device`, `Refused` und `--leave`. Diese benutzen, nicht nachbauen und nicht ändern.

## Schnittstelle
```
fc_app.py <befehl> [--board STM32F411|STM32F405] [--target <host:port>] [--evidence <Test-ID>] [--firmware rust|c]
  ident                       Kennung und Einstellungen
  clock [--seconds 60] [--runs 5]
  config
  reboot [--count 100]
  bootloader [--count 10]
```
Exitcode 0 bestanden, 1 nicht bestanden, 3 Aufbau defekt (kein Gerät, falsches Gerät, keine Antwort beim Verbinden). Ohne `--target` wird die Schnittstelle mit `fcport.find` gesucht, bei `STM32F411` mit `product="BLACKPILLF411"`.

## Vorgaben
Verbinden: öffnen, dann MSP 1 (`API_VERSION`) bis zu 5 s lang versuchen. Jede Funktion bekommt die Verbindung über eine übergebene Funktion `connect()`, damit Tests Attrappen einsetzen können. Zeit nur mit `time.monotonic()`.

**`ident`**, je Zeile eine Prüfung, Ergebnis = Anzahl Abweichungen, 0 = bestanden:

| Anfrage | Erwartung |
|---|---|
| MSP 1 | `00 01 31` (Protokoll 0, API 1.49) |
| MSP 2 | `BTFL` |
| MSP 3 | beginnt mit `1a 0c 02` |
| MSP 4 | Byte 0-3 `F411` bzw. `F405`; Byte 4-6 null; Byte 7 Bit 0 gesetzt; danach drei Texte mit Längenbyte: `STM32F411`, `BLACKPILLF411`, `CUST`. Alles danach nicht prüfen. Bei `STM32F405` Byte 6 (OSD-Baustein) und die Texte nach dem ersten nicht prüfen, sie hängen vom Flugcontroller ab |
| MSP 160 | 12 Byte, nicht alle gleich |
| CLI `version` | enthält `# Betaflight / STM32F411 (F411) 2026.12.2` |
| CLI `get <name>`, je Name | Zeile `<name> = <wert>` aus der Liste |

Liste: `failsafe_delay 15`, `failsafe_landing_time 60`, `failsafe_throttle 1000`, `failsafe_switch_mode STAGE1`, `failsafe_throttle_low_delay 100`, `failsafe_procedure DROP`, `failsafe_recovery_delay 5`, `imu_dcm_kp 2500`, `imu_dcm_ki 0`, `small_angle 25`, `imu_process_denom 2`, `deadband 0`, `yaw_deadband 0`, `auto_disarm_delay 5`, `3d_deadband_low 1406`, `3d_deadband_high 1514`, `3d_neutral 1460`, `3d_limit_low 1000`, `3d_limit_high 2000`, `stats_total_flights 0`.
Mit `--target` (SITL) werden die Texte und Kennungen in MSP 4 und `version` nicht geprüft.

**`clock`:** Am Anfang und Ende je 10-mal `uptime_ms` abfragen, jeweils PC-Zeit unmittelbar vor dem Senden und nach dem Empfang der Antwortzeile. Benutzt wird die Abfrage mit der kürzesten Dauer, PC-Zeit = Mitte. Abweichung in % = (Firmware − PC) / PC × 100, `u32`-Überlauf mit `% 2**32` abfangen. Bestanden: Mittel der Läufe in ±0,05. Kennt die Firmware den Befehl nicht: Exit 3 mit Hinweis auf das Diagnose-Hex. `fcio.cli` wartet 0,4 s auf Ruhe und ist dafür zu ungenau; Zeile selbst lesen.

**`config`:** `get failsafe_delay` merken, `set failsafe_delay = 17`, `save`; neu verbinden; Wert muss 17 sein; alten Wert setzen, `save`, neu verbinden, prüfen. Der alte Wert wird auch nach einem Fehler wiederhergestellt, wenn noch eine Verbindung möglich ist.

**`reboot`:** je Runde CLI öffnen, `exit` senden, warten bis die Schnittstelle weg ist (höchstens 3 s), dann bis zu 10 s neu verbinden und MSP 2 abfragen. Zählt fehlgeschlagene Runden.

**`bootloader`:** abwechselnd CLI `bl` und MSP 68 mit Nutzlast `01`. Zeit bis `dfu-util -l` nach `find_device` das richtige Board zeigt, höchstens 10 s. Danach `dfu_flash.py --leave --board …` aufrufen und neu verbinden. Bestanden: grösste Zeit ≤ 5 s. Meldet `find_device` ein **falsches** Gerät: sofort Exit 3, nie `--leave`.

Bei `--evidence` Rohdaten und Ergebnis als JSON nach `spec/evidence/<Test-ID>/<befehl>-<firmware>.json`.

| Testfall | Erwartung |
|---|---|
| `ident` gegen frisch gestartetes `bf-sitl` auf freiem Port, eigene EEPROM-Datei | 0 Abweichungen |
| `ident`, vorher `set small_angle = 30` | 1 Abweichung |
| MSP-4-Prüfung mit richtigen Bytes für F411; mit `F405`; mit falschem Boardnamen; mit abgeschnittener Antwort | 0; ≥ 1; 1; ≥ 1, kein Absturz des Skripts |
| `config` gegen `bf-sitl` | bestanden, Wert danach 15 |
| `config`, Attrappe vergisst den Wert | nicht bestanden |
| `clock`, Attrappe läuft 0 %, +0,04 %, +0,06 %, −0,06 % falsch (nachgebildete Zeit, kein echtes Warten) | ja, ja, nein, nein |
| `clock`, Überlauf der Firmware-Zeit während der Messung | richtig |
| `reboot --count 3` mit Attrappe, eine Runde kommt nicht zurück | 1 Fehler |
| `bootloader` mit Attrappe: 4 s; 6 s; fremdes Gerät (G431) | ja; nein; Exit 3 und kein `--leave` |

`bf-sitl` immer beenden (`addClassCleanup`), Pfad `$CARGO_TARGET_DIR` oder `target`, darunter `debug/bf-sitl`.

## Nicht im Umfang
- Echte Schnittstellen öffnen

## Fertig wenn
- Test bestanden, Laufzeit unter 60 s
