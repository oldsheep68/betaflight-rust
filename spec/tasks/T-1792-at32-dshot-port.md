+++
id = "T-1792"
title = "AT32F435: DShot über GPIO-Ports, Ausgabe und Antwort des Reglers"
status = "done"
layer = "driver"
depends = ["T-1686", "T-1780"]
requirements = ["REQ-DSHOT-001"]
targets = []
paths = ["crates/bf-hal-at32/src/dshot_port.rs", "crates/bf-hal-at32/src/lib.rs", "crates/bf-hal-at32/src/regs.rs", "crates/bf-hal-at32/tests/dshot_port.rs"]
context = [
  "crates/bf-hal-stm32/src/dshot_port.rs:pub",
  "crates/bf-hal-stm32/src/motor.rs:84-180",
  "crates/bf-hal-at32/tests/common/mod.rs:pub",
  "ref/betaflight/src/platform/AT32/dshot_bitbang_stdperiph.c:50-114",
  "ref/betaflight/src/platform/AT32/dshot_bitbang_stdperiph.c:135-285",
]

[[test]]
id = "T-1792-1"
level = "host"
command = 'cargo test -p bf-hal-at32 --test dshot_port'
measure = 'Register am Modell nach jedem Schritt, geschriebene Pegel gegen eine unabhängig berechnete Bitfolge, Antwort, Fehler und Zeitgrenzen'
expect = 'alle bestanden'
verifies = ["REQ-DSHOT-001"]

[[test]]
id = "T-1792-2"
level = "host"
command = 'cargo clippy -p bf-hal-at32 --all-targets -- -D warnings && CARGO_TARGET_DIR=$PWD/target/fw cargo clippy -q -p fw-at32f435 --bins --examples --release --target thumbv7em-none-eabihf -- -D warnings && cargo xtask check-gpio'
measure = 'Meldungen, auch für den Chip'
expect = 'keine'
+++

# AT32F435: DShot über GPIO-Ports, Ausgabe und Antwort des Reglers

## Ziel
Ein DMA-Kanal je GPIO-Port schreibt die Pegel aller Motoren dieses Ports nach BSRR, getaktet von TIM1 oder TIM8. Mit Telemetrie tastet derselbe Kanal danach den Port ab.

## Kontext
`crates/bf-hal-stm32/src/dshot_port.rs` ist die fertige Fassung für den F405, gegen das C-Original und an der Black Pill gemessen. Lies sie ganz, dazu `crates/bf-hal-stm32/src/timer.rs` und die geteilten Funktionen in `ref/betaflight/src/platform/AT32/dshot_bitbang.c` (Zeilen 249–320, 374–397, 475–525, 586–737). Übernimm Ablauf, Zeitgrenzen und Fehlerbehandlung samt ihrer Marken `C-FIX`; ersetze nur, was am Chip anders ist. Wie DMA-Kanäle und DMAMUX am AT32 aussehen, zeigen `crates/bf-hal-at32/src/adc.rs` und `src/spi_dma.rs`.

## Schnittstelle
```rust
pub use bf_hal_stm32::motor::{Protocol, MAX_MOTORS, MAX_PORTS};
/// DMA-Kanal: `controller` 1 oder 2, `channel` 1 bis 7
pub struct DmaChannel { pub controller: u8, pub channel: u8 }
/// Taktgeber eines Ports: `tim` 1 oder 8, `channel` 0 bis 3 für CH1 bis CH4
pub struct Pacer { pub port: u8, pub tim: u8, pub channel: u8, pub clock_hz: u32, pub dma: DmaChannel }
pub struct Setup { pub pins: [Option<Pin>; MAX_MOTORS], pub protocol: Protocol, pub bidirectional: bool, pub pacers: [Option<Pacer>; MAX_PORTS] }
```
`Buffers` und `DshotPort` mit `hold_low`, `new`, `ready`, `reply`, `write`, `on_interrupt(dma: DmaChannel)`, `failures`: Namen, Bedeutung und Rückgaben wie auf dem F405. Eine Funktion `dmamux_request(tim, channel) -> Option<u8>` nennt die Anforderung.

## Vorgaben
- Registerlagen und Bits aus `ref/betaflight/lib/main/AT32F43x/drivers/inc/at32f435_437_tmr.h`, `…_gpio.h`, `…_dma.h` und `…_crm.h` ablesen, nicht aus dem Gedächtnis und nicht vom F405 übernehmen; Datei und Zeile im Kommentar nennen. Achtung: Jeder DMA hat seinen eigenen DMAMUX mit eigenem Einschaltbit und 7 Kanäle. Es gibt kein FIFO, und DTCNT, PADDR und MADDR lassen sich nur bei CHEN = 0 schreiben. Die Bitfelder von GPIO (`cfgr`, `omode`, `odrvr`, `pull`, `scr`) und Timer (`c1dt`, `pr`, `cval`, `iden`) weichen vom STM32 ab.
- Ausgabe: 32 Bit nach SCR, Eingabe: 16 Bit von IDT, beide mit höchstem Vorrang (`dshot_bitbang_stdperiph.c:213-248`). Beim Umschalten auf Empfang den Zähler auf 0 setzen. C schaltet nur den Interrupt für das Ende ein; der Rust-Treiber schaltet auch den für Übertragungsfehler ein, damit die Fehlerbehandlung des F405 greift.
- Takt für GPIO-Port, Timer, DMA und DMAMUX einschalten. Pin-Zustände nur für die Motorpins ändern, Betriebsart, Treiberstärke, Ausgangsart und Widerstand der übrigen Pins bleiben gleich. PA11, PA12 (USB), PA13, PA14 (SWD) sind nie erlaubt: `new` liefert `None`, `hold_low` fasst sie nicht an.
- Zwei Ports mit demselben DMA-Kanal oder demselben Timerkanal: `None`. Der AT32F435 hat kein CCM, jeder Puffer im SRAM ist brauchbar.
- Zwei Ports dürfen am selben Timer hängen: Zeitbasis dann nur einmal einrichten, und das Umschalten auf Empfang beeinflusst die Periode des anderen Ports; so machen, wie C und F405 es machen, und im Kommentar beschreiben.
- Ein Kanal, der nicht anhält: nichts umschreiben, zählen, nächster Aufruf versucht es wieder, wie auf dem F405.
- no_std, kein `unwrap`, kein `panic`, kein Heap. Register nur über `Mmio`. Keine neue Abhängigkeit; `bf-drivers` ist bereits eingetragen.

## Tests
Registermodell mit einem DMA-Hook, der CHEN, DTCNT und die Merker wie der Chip behandelt; Schreibzugriffe auf DTCNT, PADDR oder MADDR bei CHEN = 1 lassen den Test scheitern.
- DShot150/300/600, je ein bis vier Ports: Wörter im Puffer gegen eine im Test unabhängig aus dem Paket berechnete Folge (je Bit drei Abschnitte: setzen, abhängig vom Bit löschen, löschen; mit Telemetrie umgekehrt)
- alle Register nach `new` mit von Hand aus dem Header berechneten Zahlen für PC6, PC7, PC8 und PC9: je Port CTRL, DTCNT, DMAMUX, dazu alle geschriebenen Register des Timers
- alle acht Kombinationen von `dmamux_request` gegen Zahlen aus dem Header
- Empfang: Umschalten, Abtastwerte eines erfundenen Reglers mit `bf_drivers::dshot_bitbang::Decoder` lesen, danach wieder senden
- Übertragungsfehler (TEIF), nie fertige Übertragung, nicht anhaltender Kanal, ausbleibende Antwort: Verhalten wie auf dem F405, danach geht es normal weiter
- fremde Pins: alle übrigen Bits der GPIO-Register unverändert, auch wenn sie vorher zufällig gesetzt waren
- verbotene Pins und doppelte Kanäle: `None`, und kein Register wurde geschrieben

## Nicht im Umfang
- DShot über Timerkanäle, Zuordnung aus der Konfiguration, NVIC, Einbau in die Firmware

## Fertig wenn
- Beide Tests bestanden, `cargo fmt` gelaufen
