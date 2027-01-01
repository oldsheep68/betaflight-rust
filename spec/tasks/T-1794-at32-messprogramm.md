+++
id = "T-1794"
title = "Messprogramm für den AT32F435: serielle Schnittstelle und Analogwandler"
status = "done"
layer = "board"
depends = ["T-1760", "T-1780"]
requirements = ["REQ-SAFE-001"]
targets = []
paths = ["firmware/at32f435/examples/io_test.rs", "firmware/at32f435/src/board.rs", "hil/io_check.py", "hil/test_io_check.py"]
context = [
  "firmware/at32f435/examples/usb_echo.rs",
  "firmware/at32f435/src/board.rs",
  "firmware/g474/examples/sensor_test.rs:40-140",
  "crates/bf-hal-at32/src/uart.rs:pub",
  "crates/bf-hal-at32/src/uart.rs:60-215",
  "crates/bf-hal-at32/src/adc.rs:pub",
  "crates/bf-hal-at32/src/adc.rs:75-165",
  "crates/bf-hal-at32/src/gpio.rs:pub",
]

[[test]]
id = "T-1794-1"
level = "host"
command = 'CARGO_TARGET_DIR=target/fw cargo clippy -p fw-at32f435 --examples --bins --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Meldungen'
expect = 'keine'

[[test]]
id = "T-1794-2"
level = "host"
command = 'python3 hil/test_io_check.py'
measure = 'Auswertung der Ausgabe: gute Zeilen, jede einzelne Grenzverletzung, fehlende und unvollständige Zeilen'
expect = 'nur die guten Zeilen bestehen'
+++

# Messprogramm für den AT32F435: serielle Schnittstelle und Analogwandler

## Ziel
Ein Programm für das Board JHEF435 prüft die Treiber aus T-1760 und T-1780 am echten Chip ohne zusätzliche Verdrahtung und meldet das Ergebnis über USB. Ein Skript am PC wertet es aus.

## Kontext
`usb_echo.rs` zeigt Start, USB und den Befehl `R` (zurück in den Bootloader); beides unverändert übernehmen. `firmware/g474/examples/sensor_test.rs` zeigt, wie ein Messprogramm am anderen Chip Analogwerte ausgibt.

Die serielle Schnittstelle läuft im Eindrahtbetrieb (`half_duplex`): Sie hört am TX-Pin sich selbst, darum braucht es keine Brücke.

## Schnittstelle
Einmal je Sekunde gibt das Programm genau diese Zeilen aus, jede mit `\n` beendet:

```
uart 8N1 baud=115200 sent=256 good=256 bad=0 lost=0
uart 8E1 baud=115200 sent=256 good=256 bad=0 lost=0
uart 8E2 baud=100000 sent=256 good=256 bad=0 lost=0
uart 8N1 baud=420000 sent=256 good=256 bad=0 lost=0
adc ok a0=12 a1=15 ts=1602 vref=1487 vdda=3302 over=0
end
```
`good` zählt Bytes, die am richtigen Platz mit dem richtigen Wert ankamen, `bad` die übrigen empfangenen. Scheitert `start`, steht `uart 8N1 baud=115200 start=fehler` oder `adc fehler`.
`vdda` in mV: `vrefint` der Werkswerte · 3300 / gemessener Referenzwert.

`hil/io_check.py <port|datei>` liest bis zu 10 s bis zum zweiten `end`, prüft den letzten vollständigen Block und endet mit 0 oder 1. Die Auswertung ist eine reine Funktion `check(text) -> list[str]` (Liste der Verstösse).

## Vorgaben
- UART3 mit TX an PB11; Interrupt von UART3 aufrufen und erst nach `start` freigeben, vor jedem neuen `start` sperren. Gesendet werden alle Werte 0 bis 255 der Reihe nach.
- Vor jedem Durchgang Empfangspuffer leeren. Jeder Durchgang endet spätestens nach 100 ms, USB bleibt währenddessen bedient.
- Analogwandler an PA0 (Batterie) und PA1 (Strom) mit DMA1-Kanal 1. Pins vorher auf Analog. Der Puffer ist ein `static`, Zugriff wie im G474-Beispiel.
- Nur diese Pins zusätzlich freigeben (PA0, PA1, PB11), und nur für dieses Programm: eine eigene Liste, nicht `ALLOWED_PINS`. **Motorpins PB6, PB7, PA3 und PA2 nie anfassen.**
- Keine Schreibzugriffe auf den Flash.
- kein `format!`, kein Heap, kein `unwrap`; jeder `unsafe`-Block mit Begründung
- Grenzen in `io_check.py`: `good` = 256, `bad` = 0, `lost` = 0 in allen vier Zeilen; `vdda` 3150 bis 3450; `vref` 1350 bis 1600; `ts` 1100 bis 1700; `over` = 0; `a0`, `a1` 0 bis 4095

## Nicht im Umfang
- Lauf am Board, das macht der Auftraggeber
- Änderungen an den Treibern; fällt dort etwas auf, im Bericht nennen

## Fertig wenn
- Beide Tests bestanden, `cargo fmt` gelaufen

## Nachtrag 1.1.2027
Der Chip empfängt sein eigenes Echo nicht. Ausgabe und Grenzen gelten deshalb wie in `hil/io_check.py` beschrieben, Messwerte in `spec/evidence/T-1794/bericht.md`.
