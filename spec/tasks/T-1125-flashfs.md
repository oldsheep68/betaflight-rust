+++
id = "T-1125"
title = "Flash-Dateisystem des Flugschreibers"
status = "done"
layer = "driver"
depends = ["T-1100", "T-1105"]
requirements = ["REQ-FLASH-001"]
targets = []
paths = ["crates/bf-drivers/src/flash/flashfs.rs", "crates/bf-drivers/tests/flashfs.rs"]
context = [
  "ref/betaflight/src/main/io/flashfs.c:151-695",
  "ref/betaflight/src/main/io/flashfs.h:24-45",
  "crates/bf-hal-api/src/spi.rs",
  "crates/bf-drivers/src/flash/mod.rs",
  "crates/bf-drivers/tests/common_flash/mod.rs",
  "crates/bf-oracle-fc/tests/spi.rs:1-92",
]

[[test]]
id = "T-1125-1"
level = "host"
command = 'cargo test -p bf-drivers --test flashfs'
measure = 'CS-Phasen, Zeiger, Rückgaben und Speicherinhalt gegen flashfs.c am gleichen simulierten Baustein'
expect = 'alles gleich, ausser bei den genannten Funden'
verifies = ["REQ-FLASH-001"]
+++

# Flash-Dateisystem des Flugschreibers

## Ziel
Fortlaufendes Schreiben, Lesen und Löschen des Aufzeichnungsspeichers wie im C-Original.

## Kontext
**Code und Tests sind geschrieben und bestehen. Die Tests übersehen aber eingebaute Fehler.** Nur `tests/flashfs.rs` gezielt ergänzen, nichts neu schreiben. Mit `grep -n "fn "` die Hilfen (`FsPair`, `new_pair`, `compare_state`, Baustein-Attrappe ab Zeile 820) finden. Übersehen wurden in `flashfs.rs`:
- Zeile 161: `flush_async(bus, false)` mit `true`: weniger als eine halbe Pufferfüllung darf danach nicht geschrieben sein.
- Zeile 267 und 271: `sectors > 0 && size > 0` und die zweite Bedingung: Baustein ohne Sektoren, Partition der Grösse 0, `usable_sectors` kleiner als `sectors`. Welcher Löschbefehl geht hinaus?
- Zeile 294: `sector_size == 0`: Baustein mit Sektorgrösse 1 gegen 0.
- Zeile 439: `tail - BUFFER_SIZE`: Ringpuffer mit `tail` am oberen Rand.
- Zeile 461 und 468: Rückgabe 0, wenn der Baustein nichts annimmt.
- Zeile 465: `head > tail`: Puffer leer, `head == tail`.
- Zeile 487: `data_written = true`: nach der Meldung muss das nächste Schreiben möglich sein.
- Zeile 507: `address >= volume_size`: genau an der Grenze löschen.
Ändert eine Stelle das Ergebnis nie, vereinfache den Code dort.

Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// C: LED1_TOGGLE und LED1_OFF in flashfsEraseAsync
pub enum EraseLed { Unchanged, Toggle, Off }
pub struct FlashFs<F: FlashChip> { … }
impl<F: FlashChip> FlashFs<F> {
    pub fn new<B: SpiDevice>(chip: F, bus: &mut B) -> Self;                 // flashfsInit
    pub fn chip(&self) -> &F;
    pub fn size(&self) -> u32;                                              // flashfsGetSize
    pub fn is_supported(&self) -> bool;
    pub fn is_ready<B: SpiDevice>(&mut self, bus: &mut B) -> bool;
    pub fn is_eof(&self) -> bool;
    pub fn offset(&self) -> u32;                                            // flashfsGetOffset
    pub fn free_space_in_buffer(&self) -> u32;                              // flashfsGetWriteBufferFreeSpace
    pub fn write_byte<B: SpiDevice>(&mut self, bus: &mut B, byte: u8);
    pub fn write<B: SpiDevice>(&mut self, bus: &mut B, data: &[u8], sync: bool);
    pub fn flush_async<B: SpiDevice>(&mut self, bus: &mut B, force: bool) -> bool;
    pub fn flush_sync<B: SpiDevice>(&mut self, bus: &mut B);
    pub fn seek_abs<B: SpiDevice>(&mut self, bus: &mut B, offset: u32);
    pub fn read_abs<B: SpiDevice>(&mut self, bus: &mut B, address: u32, buf: &mut [u8]) -> usize;
    pub fn erase_all<B: SpiDevice>(&mut self, bus: &mut B);                 // flashfsEraseCompletely
    pub fn erase_range<B: SpiDevice>(&mut self, bus: &mut B, start: u32, end: u32);
    pub fn erase_async<B: SpiDevice>(&mut self, bus: &mut B) -> EraseLed;
    pub fn find_free_space<B: SpiDevice>(&mut self, bus: &mut B) -> u32;    // flashfsIdentifyStartOfFreeSpace
    pub fn close<B: SpiDevice>(&mut self, bus: &mut B);
    /// Übernimmt eine fertige Meldung des Treibers; ruft jede Funktion mit `bus` zuerst auf.
    pub fn poll<B: SpiDevice>(&mut self, bus: &mut B);
}
```

## Vorgaben
- Bus nur über `SpiDevice`: Eine C-Segmentliste mit `negateCS` nur am Ende ist ein `transfer`. Lesen: Befehl und bedeutungslose Bytes in `tx`, Daten in `rx`; gesendet wird dabei 0.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- Kein `unwrap`, kein Panic bei beliebigen Adressen und Längen, kein `Vec`, kein `unsafe`.
- QSPI-Zweige (`USE_QUADSPI`) und `UNUSED` entfallen.
- Grösse = `usable_sectors() * sector_size`; die Partition beginnt bei Sektor 0.
- In C ruft der DMA-Interrupt `flashfsWriteCallback`; hier erledigt das `poll` über `chip.written(bus)`. `dataWritten` wird ein Feld.
- Vor `chip.program` die zwei Stücke mit `limit_to_page` kürzen, wie `flashPageProgramContinue`.
- `erase_sector` heisst in C `flashEraseSector`: danach `chip.wait_ready`.
- `// C-FIX(F-058)`: `erase_all` und `erase_range` warten zuerst auf den laufenden Vorgang (`bus.wait()`, `poll`).
- `// C-FIX(F-057)`: Statt `while (!flashfsNewData())` und `while (!flashIsReady())` gilt `bus.wait()`, `poll`, `chip.wait_ready`. Liefert `wait_ready` `false`, endet der Aufruf ohne zu schreiben, die Daten bleiben im Puffer.
- Ganzer Speicher auf einmal löschen nur bei NOR, wenn `usable_sectors() == geometry().sectors`; sonst Sektor für Sektor in `erase_async`.
- Der Ringpuffer hat 128 Bytes; läuft er über, gilt dasselbe wie in C (`bufferHead` überholt `bufferTail`).
- `flashfsVerifyEntireFlash`, PRBS-Prüfung und `debug` entfallen.


## Tests
Ablauf wie in `crates/bf-oracle-fc/tests/spi.rs`: C über `CSpi::call` mit den Namen und Signaturen aus `io/flashfs.h` (`bool flashfsFlushAsync(bool)`, `void flashfsWrite(const uint8_t *, unsigned int, bool)`, `int flashfsReadAbs(uint32_t, uint8_t *, unsigned int)`, `uint32_t flashfsGetOffset(void)`, …). Protokolle mit `common_flash::same_log` vergleichen, wenn kein Vorgang läuft.
Mit DMA kopiert C die Daten nicht, sie liegen in seinem eigenen Puffer; das ist hier kein Problem. Vor jedem C-Aufruf, der wartet (`flush_sync`, `seek_abs`, `read_abs`, `close`, `write` mit `sync`, `erase_all`, `erase_range`), beide Seiten `complete()`, sonst wartet C ohne Ende.
- NOR (Speicher klein halten: `NorChip::new(0xEF4014, 16, 256)`) und NAND: 40 zufällige Folgen zu 300 Schritten aus allen Aufrufen, dazwischen `complete()` und 0 bis 3 ms Zeit auf beiden Seiten; nach jedem Schritt `offset`, `free_space_in_buffer`, `is_eof`, `is_ready` und Rückgaben vergleichen, am Ende den Speicher
- dieselbe Folge mit und ohne DMA
- Schreiben bis über das Speicherende hinaus: `is_eof`, nichts wird überschrieben
- `find_free_space` nach Aufzeichnungen verschiedener Länge (0, 1, 2047, 2048, 2049, voll) und bei Daten aus lauter 0xFF am Anfang
- `close`: `offset` danach auf 2048 gerundet, bei NAND zuerst auf die Seite
- `erase_all` mit offenem Vorgang ohne C-Vergleich: danach lässt sich normal weiterschreiben (F-058)
- `stuck = true` ohne C-Vergleich: jeder Aufruf endet


## Nicht im Umfang
- MSP- und CLI-Befehle zum Auslesen, Aufzeichnung selbst
- Änderungen an den Treibern, `common_flash`, `mod.rs` und `bf-oracle-fc`

## Fertig wenn
- Alle Tests bestanden
