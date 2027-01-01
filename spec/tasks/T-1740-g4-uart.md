+++
id = "T-1740"
title = "STM32G474: serielle Schnittstellen"
status = "done"
layer = "driver"
depends = ["T-680", "T-682", "T-1440"]
requirements = ["REQ-UART-001"]
targets = []
paths = ["crates/bf-hal-g4/src/uart.rs", "crates/bf-hal-g4/src/lib.rs", "crates/bf-hal-g4/src/regs.rs", "crates/bf-hal-g4/tests/uart.rs", "crates/bf-hal-stm32/src/uart.rs", "crates/bf-hal-stm32/src/uart_ring.rs", "crates/bf-hal-stm32/src/lib.rs"]
context = [
  "crates/bf-hal-stm32/src/uart.rs:90-280",
  "crates/bf-hal-g4/src/gpio.rs:pub",
  "crates/bf-hal-g4/tests/common/mod.rs:pub",
  "ref/betaflight/src/platform/STM32/serial_uart_ll.c:67-118",
  "ref/betaflight/src/platform/STM32/serial_uart_ll.c:182-375",
  "ref/betaflight/src/platform/STM32/serial_uart_ll.c:440-527",
]

[[test]]
id = "T-1740-1"
level = "host"
command = 'cargo test -p bf-hal-g4 --test uart && cargo test -p bf-hal-stm32 --test uart && cargo test -p bf-fw-stm32 --test uart'
measure = 'Register, Teiler, Pins, Puffer, Überlauf, Fehlermerker, Zeitstempel, Eindraht und Umkehrung am Registermodell; F405 unverändert'
expect = 'alle bestanden'
verifies = ["REQ-UART-001"]

[[test]]
id = "T-1740-2"
level = "host"
command = 'cargo clippy -p bf-hal-g4 -p bf-hal-stm32 --all-targets -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p fw-g474 --bins --examples --release --target thumbv7em-none-eabihf -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo build -q --release -p fw-f405 --target thumbv7em-none-eabihf'
measure = 'Meldungen und Übersetzen für beide Chips'
expect = 'keine'
+++

# STM32G474: serielle Schnittstellen

## Ziel
USART1 bis USART3, UART4 und UART5 des STM32G473/G474 mit derselben Bedienung wie auf dem F405, für Empfänger, Videosender und MSP. Zusätzlich kann dieser Chip die Pegel umkehren (SBUS) und RX mit TX vertauschen.

## Kontext
`crates/bf-hal-stm32/src/uart.rs` ist die fertige, am Board geprüfte Fassung für den F405; Aufbau, Regeln und Namen übernehmen. Der USART des G4 hat andere Register: getrennte ISR, ICR, RDR und TDR, und Fehler löscht nur ein Schreibzugriff auf ICR. Lagen und Bits aus `~/.cargo/registry/src/*/stm32-metapac-21.0.0` ablesen (Chip `stm32g473ce`, Modul `usart`, Fassung in `src/chips/stm32g473ce/pac.rs`), nicht aus dem Gedächtnis; im Bericht die Datei nennen. Pins und Alternativfunktionen stehen in `ref/betaflight/src/platform/STM32/serial_uart_stm32g4xx.c` ab Zeile 78 (selbst lesen).

## Schnittstelle
Empfangspuffer mit Zeitstempel aus dem F405-Treiber nach `bf_hal_stm32::uart_ring::RxRing` verschieben (`pub`, sonst unverändert) und von beiden benutzen.
```rust
pub const UARTS: usize = 5;
pub struct Info { pub base: u32, pub apb2: bool, /* Taktbit */ }
pub const fn info(id: u8) -> Option<Info>;                      // 1..=5
/// Alternativfunktion, wenn `pin` TX (`tx`) oder RX der Schnittstelle sein kann; bei `swap` darf es der andere sein
pub fn pin_af(id: u8, pin: Pin, tx: bool) -> Option<u8>;
pub struct Settings { pub baud: u32, pub rx: bool, pub tx: bool, pub two_stop_bits: bool, pub even_parity: bool,
                      pub half_duplex: bool, pub invert: bool, pub swap: bool }
pub struct Uart<M> { /* … */ }
impl<M: Mmio> Uart<M> {
    // gleiche Namen und Bedeutung wie im F405-Treiber:
    // new, start, enable_transmitter, queue, kick, tx_free, tx_empty, tx_complete, available, read, lost, on_irq
}
```

## Vorgaben
- Teiler 16-fach abgetastet, gerundet wie `divider` des F405 (diese Funktion benutzen). Der Takt der Schnittstelle ist PCLK (CCIPR-Auswahl 0); `start` setzt die Auswahl der eigenen Schnittstelle auf 0 und ändert die übrigen Bits nicht.
- Reihenfolge in `start`: Takt ein, UE aus, Umkehrung und Tausch, Stoppbits, Teiler, Merker löschen, dann einschalten. Umkehrung, Tausch, Eindraht und Teiler nimmt der Chip nur bei UE = 0 an; der Test prüft das am Protokoll der Schreibzugriffe.
- Mit gerader Parität hat das Wort 9 Bits (M0). Das empfangene Byte ohne Paritätsbit weitergeben.
- FIFO bleibt aus, wie in C (prüfen).
- `on_irq`: alle anstehenden Bytes lesen; ORE, FE, NE und PE über ICR löschen, sonst feuert der Interrupt endlos. ORE zählt als verlorenes Byte. Ein Byte mit Rahmen- oder Paritätsfehler behandeln wie das C-Original (nachsehen, im Kommentar mit Zeile belegen).
- TXE-Interrupt nur an, solange Bytes warten. Pins ändert der Treiber nicht.
- no_std, kein `unwrap`, kein `unsafe`, Register nur über `Mmio`.

## Tests
Registermodell aus `tests/common`, mit Hook als kleiner USART: RDR lesen löscht RXNE, TDR schreiben löscht TXE, ICR löscht die Fehlermerker.
- jede Schnittstelle: Basis, Taktbit, Pins gegen eine im Test von Hand aus der C-Datei abgeschriebene Liste
- `start` für 420000 8N1, 100000 8E2 umgekehrt, 115200 Eindraht, 1870000: alle Register mit erwarteten Zahlen
- Schreibreihenfolge: nichts Geschütztes nach UE
- 300 Bytes ohne Lesen: 256 im Puffer, 44 verloren; Reihenfolge und Zeitstempel richtig, auch über den Überlauf der Uhr
- ORE allein ohne RXNE: Merker gelöscht, ein Verlust gezählt, kein endloser Interrupt
- Senden von 100 Bytes: richtige Folge in TDR, danach TXE-Interrupt aus
- unmögliche Baudrate: `false`, Schnittstelle bleibt aus

## Nicht im Umfang
- DMA, LPUART1, NVIC, Einbau in die Firmware, Zuordnung der Funktionen

## Fertig wenn
- Beide Tests bestanden, `cargo fmt` gelaufen
