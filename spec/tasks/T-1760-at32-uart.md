+++
id = "T-1760"
title = "AT32F435: serielle Schnittstellen"
status = "done"
layer = "driver"
depends = ["T-1740", "T-658", "T-660"]
requirements = ["REQ-UART-001"]
targets = []
paths = ["crates/bf-hal-at32/src/uart.rs", "crates/bf-hal-at32/src/lib.rs", "crates/bf-hal-at32/src/regs.rs", "crates/bf-hal-at32/tests/uart.rs", "crates/bf-hal-at32/Cargo.toml", "Cargo.lock"]
context = [
  "crates/bf-hal-g4/src/uart.rs:90-294",
  "crates/bf-hal-at32/src/gpio.rs:pub",
  "ref/betaflight/src/platform/AT32/serial_uart_at32bsp.c:53-158",
  "ref/betaflight/src/platform/AT32/serial_uart_at32bsp.c:271-314",
  "ref/betaflight/src/platform/AT32/serial_uart_at32f43x.c:85-140",
]

[[test]]
id = "T-1760-1"
level = "host"
command = 'cargo test -p bf-hal-at32 --test uart'
measure = 'Register, Teiler, Pins, Puffer, Überlauf, Fehlermerker, Zeitstempel, Eindraht und Tausch am Registermodell'
expect = 'alle bestanden'
verifies = ["REQ-UART-001"]

[[test]]
id = "T-1760-2"
level = "host"
command = 'cargo clippy -p bf-hal-at32 --all-targets -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p fw-at32f435 --bins --examples --release --target thumbv7em-none-eabihf -- -D warnings && cargo xtask check-gpio'
measure = 'Meldungen, Pin-Zugriffe nur in gpio.rs'
expect = 'keine'
+++

# AT32F435: serielle Schnittstellen

## Ziel
USART1 bis USART3, UART4, UART5, USART6, UART7 und UART8 des AT32F435 mit derselben Bedienung wie auf G474 und F405, für Empfänger, Videosender und MSP.

## Kontext
Der Treiber für den G474 (`crates/bf-hal-g4/src/uart.rs`) ist die Vorlage für Aufbau und Namen, der F405-Treiber (`crates/bf-hal-stm32/src/uart.rs`) für die Register: Der AT32 hat wie der F4 ein gemeinsames STS und DT, aber zusätzliche Bits (Umkehrung des Pins fehlt, Tausch von TX und RX ist da) und eine andere Kodierung der Datenbits. Lagen und Bits aus `ref/betaflight/lib/main/AT32F43x/Drivers/AT32F43x_StdPeriph_Driver/inc/at32f435_437_usart.h` und `…/src/at32f435_437_usart.c` ablesen, nicht aus dem Gedächtnis; Datei und Zeile im Kommentar nennen. Pins und Multiplexer-Werte stehen in `serial_uart_at32f43x.c` ab Zeile 85 (ganz lesen).

## Schnittstelle
Wie `bf_hal_g4::uart`: `UARTS` (8), `Info`, `info(id)`, `pin_mux(id, pin, tx) -> Option<u8>`, `Settings`, `Uart` mit `new, start, enable_transmitter, queue, kick, tx_free, tx_empty, tx_complete, available, read, lost, on_irq`. `Pin` und `Mmio` aus diesem Crate benutzen. `RxRing`, `Ring` und `divider` aus `bf_hal_stm32` benutzen; fehlt die Abhängigkeit in `crates/bf-hal-at32/Cargo.toml`, dort wie in `bf-hal-g4` ergänzen.

## Vorgaben
- `Settings::invert`: Kann der Chip es nicht, liefert `start` `false`, und die Schnittstelle bleibt aus. Zuerst im Bibliotheks-Header nachsehen und die Fundstelle nennen.
- Teiler gerundet wie `divider` des F405. Prüfen, ob C (`usart_init`) gleich rundet; weicht C ab, die genauere Rundung nehmen und im Kommentar begründen.
- Mit gerader Parität hat das Wort 9 Bits. Das Byte ohne Paritätsbit weitergeben.
- Fehlermerker so löschen, wie es das Handbuch dieses Chips verlangt (STS lesen, dann DT lesen); ein Überlauf ohne neues Byte darf den Interrupt nicht endlos auslösen. ORE zählt als verlorenes Byte.
- TX-Interrupt nur an, solange Bytes warten. Pins ändert der Treiber nicht.
- no_std, kein `unwrap`, kein neues `unsafe`, Register nur über `Mmio`.

## Tests
Registermodell mit Hook als kleiner USART (DT lesen löscht RDBF und, nach STS, die Fehlermerker; DT schreiben löscht TDBE).
- jede Schnittstelle: Basis, Takt-Register, Taktbit und Pins gegen eine von Hand aus der C-Datei abgeschriebene Liste
- `start` für 420000 8N1, 100000 8E2, 115200 Eindraht, 1870000 bei 144 MHz: alle Register mit erwarteten Zahlen
- UE ist aus, solange Teiler, Stoppbits, Tausch und Eindraht geschrieben werden
- 300 Bytes ohne Lesen: 256 im Puffer, 44 verloren; Zeitstempel auch über den Überlauf der Uhr
- ORE allein: Merker gelöscht, ein Verlust gezählt
- Senden von 100 Bytes: richtige Folge, danach TX-Interrupt aus
- unmögliche Baudrate und `invert`: `false`, Schnittstelle bleibt aus

## Nicht im Umfang
- DMA, NVIC, Einbau in die Firmware, Zuordnung der Funktionen

## Fertig wenn
- Beide Tests bestanden, `cargo fmt` gelaufen
