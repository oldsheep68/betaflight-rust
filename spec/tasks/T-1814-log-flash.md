+++
id = "T-1814"
title = "Echten Flash-Chip als Datenspeicher anbieten"
status = "done"
layer = "app"
depends = ["T-1125", "T-1120", "T-1806"]
requirements = ["REQ-FLASH-001"]
targets = []
paths = [
  "crates/bf-core/src/log_flash.rs", "crates/bf-core/src/lib.rs", "crates/bf-core/Cargo.toml",
  "crates/bf-core/tests/log_flash.rs",
]
required = ["crates/bf-core/src/log_flash.rs", "crates/bf-core/tests/log_flash.rs"]
context = [
  "ref/betaflight/src/main/io/flashfs.c:705-756",
  "ref/betaflight/src/main/drivers/flash/flash.c:612-660",
  "ref/betaflight/src/main/drivers/flash/flash.c:737-779",
  "crates/bf-core/src/dataflash.rs:18-52",
  "crates/bf-drivers/src/flash/flashfs.rs:pub",
  "crates/bf-drivers/src/flash/mod.rs:10-80",
  "crates/bf-cli/src/flash.rs:pub",
  "crates/bf-drivers/tests/flashfs.rs:1-110",
]

[[test]]
id = "T-1814-1"
level = "host"
command = 'cargo test -p bf-core --test log_flash'
measure = 'Alle Methoden von DataFlash über einem Chip im RAM, dazu die Befehle über Port::process'
expect = 'bestanden'
verifies = ["REQ-FLASH-001"]

[[test]]
id = "T-1814-2"
level = "host"
command = 'cargo clippy -p bf-core --all-targets -- -D warnings && CARGO_TARGET_DIR=target/fw cargo clippy -p bf-fw-stm32 --features stm32f411 --target thumbv7em-none-eabihf -- -D warnings'
measure = 'Meldungen'
expect = 'keine'
+++

# Echten Flash-Chip als Datenspeicher anbieten

## Ziel
Ein erkannter Flash-Chip am SPI-Bus erfüllt `DataFlash`. Damit arbeiten Betaflight App und Befehlszeile mit dem echten Speicher.

## Kontext
Chiptreiber und Dateisystem gibt es (`bf_drivers::flash`, `FlashFs`), ebenso die Schnittstelle zur App (`bf_core::dataflash::DataFlash`). Es fehlt die Verbindung. Das Einsetzen in die Firmware macht eine spätere Aufgabe.

## Schnittstelle
`crates/bf-core/src/log_flash.rs`:
```rust
pub struct LogFlash<F: FlashChip, B: SpiDevice> { … }   // FlashFs<F> und Bus
impl<F: FlashChip, B: SpiDevice> LogFlash<F, B> {
    /// `chip` kommt aus `detect` und ist eingerichtet. C: `flashfsInit`
    pub fn new(chip: F, bus: B) -> Self;
    pub fn fs(&mut self) -> (&mut FlashFs<F>, &mut B);   // für die Aufzeichnung
}
impl<F: FlashChip, B: SpiDevice> DataFlash for LogFlash<F, B> { … }
```

## Vorgaben
- Grösse, Sektoren und die eine Partition `"FLASHFS  "` umfassen nur `usable_sectors()`; letzter Sektor ist inklusiv. Geometrie meldet dagegen alle Sektoren. `geometry` ist `None`, wenn `total_size` 0 ist. Weitere Partitionen gibt es auf unseren Boards nicht.
- Typname wie `flashTypeGetName`.
- `write`: `seek_abs`, `write(…, true)`, `flush_sync` in dieser Reihenfolge.
- `read`: wie `FlashFs::read_abs`. Bei NAND endet ein Lesen an der Seitengrenze; das bleibt so, die Aufrufer lesen weiter.
- `verify` wie `flashfsVerifyEntireFlash`: ganzen Speicher löschen, mit `%08x >> **0123456789ABCDEF**` je 32 Byte beschreiben, `close`, zurücklesen, vergleichen. Die LED entfällt. Wartezeiten über `SpiDevice::delay_ms`. Die Zeile ohne `format!` zusammensetzen.
- Warten in `verify` ist begrenzt: höchstens 400 s Löschen, danach `false`. C wartet dort endlos; als Kommentar festhalten.
- `no_std`, kein Heap, kein `unwrap`, kein `panic`, kein `unsafe`. `bf-drivers` nicht ändern.

## Tests
Chip im RAM nach dem Vorbild in `crates/bf-drivers/tests/flashfs.rs` (Bits lassen sich nur löschen, Schreiben läuft im Hintergrund, Löschen braucht mehrere Abfragen).
- Leerer, halb voller und voller Chip: `offset`, `size`, `sectors`, `ready` direkt nach `new`
- Schreiben über eine Seitengrenze, zurücklesen; Lesen über das Ende hinaus
- `erase_all`, dann `erase_step`, bis `ready`: Speicher ist 0xFF, `offset` 0
- `verify` mit gutem Chip: `true`, Inhalt der ersten und letzten Zeile genau; mit einem festsitzenden Bit: `false`; Chip, der nie fertig löscht: `false` und kein Hänger
- Chip mit weniger nutzbaren als vorhandenen Sektoren: Partition, Sektoren und Grösse
- `flash_info`, `flash_write 0 hallo`, `flash_read 0 5`, `flash_erase` als Befehle über `Port::process` mit diesem Speicher

## Nicht im Umfang
- `bf-fw-stm32`, `flash_test`, Aufzeichnung

## Fertig wenn
- Beide Tests bestanden
