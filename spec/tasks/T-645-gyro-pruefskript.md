+++
id = "T-645"
title = "Prüfskript für die Gyro-Rate"
status = "done"
layer = "infra"
depends = ["T-635"]
requirements = ["REQ-GYRO-001"]
targets = []
paths = ["hil/gyro_rate.py", "hil/test_gyro_rate.py"]
context = [
  "hil/usb_echo.py",
  "hil/fcport.py:1-100",
  "hil/fc_app.py:361-392",
]

[[test]]
id = "T-645-T1"
level = "host"
command = 'python3 hil/test_gyro_rate.py'
measure = 'Auswertung und Ablauf mit nachgebildeter Verbindung, ohne serielle Schnittstelle'
expect = 'alle bestanden'
+++

# Prüfskript für die Gyro-Rate

## Ziel
Ein Befehl misst am Board, ob jede Messung des Sensors ankommt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
`python3 hil/gyro_rate.py --seconds 60 --rate 8000 [--product JHEF405PRO] [--wait 10] [--evidence <Test-ID>]`. Exitcode 0 bestanden, 1 nicht bestanden, 3 Aufbau unvollständig (kein Gerät, Befehl unbekannt).

## Vorgaben
- Ablauf: CLI mit `#` öffnen, `gyro_stats` lesen und warten, bis `mode` nicht mehr `INIT` ist (höchstens 5 s), `gyro_stats reset`, erster Stand, `--seconds` warten, zweiter Stand, CLI mit `exit noreboot` verlassen. Zeit nur mit `time.monotonic()`, Mitte zwischen Senden und Antwort. Zählerumlauf bei 2^32 beachten.
- Alle Zähler laufen seit dem Start, vor der Betriebsart `INT_DMA` zählt nur `exti`. Darum zählen ausschliesslich **Differenzen** zwischen erstem und zweitem Stand.
- Ein Stand besteht aus fünf Abfragen von `gyro_stats`. Trifft eine Abfrage mitten in einen Lesevorgang, ist `exti - done` um 1 zu hoch; massgebend ist die kleinste der fünf Differenzen. `verloren` = kleinste Differenz am Ende minus kleinste Differenz am Anfang. Für Rate und Zeit zählt jeweils die erste Abfrage.
- Bestanden, wenn **alles** gilt: `mode` = `INT_DMA`; Rate (`exti` je Sekunde) höchstens 2 % neben `--rate`; `verloren` genau 0; `aborted` im zweiten Stand gleich wie im ersten; `max_us` kleiner als das 1,5-Fache der Periode; Zuwachs von `frames` mindestens 99 % des Zuwachses von `done`.
- Ausgabe: eine Zeile je Bedingung mit Soll und Ist, danach `BESTANDEN` oder `NICHT BESTANDEN`. Mit `--evidence` alle Rohwerte nach `spec/evidence/<Test-ID>/gyro.json`.
- Auswertung als reine Funktion `judge(first, second, seconds, rate)` mit je einer Liste von fünf Abfragen, getrennt vom Ablauf. Tests: alles gut; jede Bedingung einzeln knapp verletzt und knapp eingehalten; Umlauf; unbekannter Befehl → 3; Antwort in Stücken.
- Im Test nie eine echte Schnittstelle öffnen: Verbindung als Parameter übergeben, Muster in `fc_app.py`.
- Nur Geräte über `fcport.find` wählen, keinen Port raten.

## Nicht im Umfang
- Flashen

## Fertig wenn
- Alle Tests bestanden
