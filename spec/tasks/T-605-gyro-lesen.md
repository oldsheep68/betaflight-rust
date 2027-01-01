+++
id = "T-605"
title = "Lesesteuerung zwischen Interrupt und Hauptschleife"
status = "done"
layer = "driver"
depends = ["T-580"]
requirements = ["REQ-GYRO-001", "REQ-GYRO-003"]
targets = []
paths = ["crates/bf-drivers/src/gyro_read.rs", "crates/bf-drivers/tests/gyro_read.rs"]
context = [
  "ref/betaflight/src/main/drivers/accgyro/accgyro_mpu.c:82-90",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_mpu.c:129-190",
  "ref/betaflight/src/main/drivers/accgyro/accgyro_mpu.c:293-370",
]

[[test]]
id = "T-605-T1"
level = "host"
command = 'cargo test -p bf-drivers --test gyro_read'
measure = 'Fälle nach der Liste unter Vorgaben, dazu 200000 zufällige Ereignisfolgen gegen ein einfaches Modell'
expect = 'alle bestanden, kein verlorener Zählerstand'
verifies = ["REQ-GYRO-001"]
+++

# Lesesteuerung zwischen Interrupt und Hauptschleife

## Ziel
Der Sensor meldet jede Messung per Interrupt, dieser startet den DMA-Lesevorgang. Diese Aufgabe enthält die Entscheidungen dazu, ohne Hardware.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)] #[repr(u8)] pub enum ReadMode { Init, IntDma, Int, NoInt }
/// Was die Hardware anbietet. Alle Methoden werden auch im Interrupt aufgerufen.
pub trait DmaRead { fn is_busy(&self) -> bool; fn start(&self); fn abort(&self); }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadStats { pub exti: u32, pub done: u32, pub aborted: u32, pub min_period: u32, pub max_period: u32, pub max_dma: u32 }   // Zeiten in CPU-Zyklen
pub struct GyroReader { /* nur Atomics */ }
impl GyroReader {
    pub const fn new() -> Self;
    pub fn on_exti(&self, now_cycles: u32, short_period_cycles: u32, dma: &impl DmaRead);
    pub fn on_dma_done(&self, now_cycles: u32);
    pub fn decide_mode(&self, has_dma: bool) -> ReadMode;     // erster Aufruf von mpuGyroReadSPI
    pub fn mode(&self) -> ReadMode;
    pub fn take_data_ready(&self) -> bool;                    // gyroSyncCheckUpdate
    pub fn begin_copy(&self, dma: &impl DmaRead) -> Option<u32>;  pub fn end_copy(&self, token: u32) -> bool;
    pub fn sync_cycles(&self) -> u32;                          // gyroSyncEXTI
    pub fn stats(&self) -> ReadStats;  pub fn reset_period_stats(&self);
}
```

## Vorgaben
- `GyroReader` liegt in einem `static`, alle Methoden nehmen `&self`. Nur `AtomicU32`/`AtomicU8`/`AtomicBool`, `Ordering::Relaxed` für Zähler, `Release`/`Acquire` für `data_ready`. Auf Cortex-M4 gibt es keine 64-Bit-Atomics.
- `on_exti` wie `mpuIntExtiHandler`: Abstand zur letzten Flanke; `gyroSyncEXTI` nur setzen, wenn `short_period` 0 ist oder der Abstand kleiner als `short_period`; in `IntDma` den DMA-Vorgang starten; Zähler erhöhen.
- Läuft beim Start noch ein Vorgang: dreimal hintereinander auslassen, beim vierten Mal abbrechen und neu starten (`GYRO_DMA_STALL_LIMIT` 4). Nach jedem Start beginnt die Zählung neu.
- `on_dma_done`: Dauer seit der letzten Flanke, Höchstwert merken (Anfangswert 5 bei `decide_mode`), `data_ready` setzen.
- `decide_mode`: mehr als 1000 Flanken und DMA → `IntDma`; mehr als 1000 ohne DMA → `Int`; sonst `NoInt`. Nur aus `Init` heraus, spätere Aufrufe ändern nichts.
- `begin_copy`/`end_copy` schützen das Kopieren des Puffers, was C nicht tut: `begin_copy` liefert die Anzahl begonnener Vorgänge, wenn gerade keiner läuft; `end_copy` ist wahr, wenn seither keiner begonnen hat. Der Aufrufer wiederholt höchstens dreimal und behält sonst den alten Wert.
- Zeitdifferenzen mit `wrapping_sub`. Die erste Flanke zählt nicht für `min_period`/`max_period`. Nach `reset_period_stats` beginnen beide neu, `min_period` ist ohne Messung 0.

**Testfälle**: 1000 und 1001 Flanken mit und ohne DMA; Steckenbleiben mit 1, 3, 4 und 8 ausgelassenen Flanken; Zählerumlauf bei `u32::MAX`; kurze und lange Abstände beim MPU-6000 (abwechselnd 79 und 171 µs bei `short_period` 82 µs): `sync_cycles` ändert sich nur bei den kurzen; Kopieren mit Beginn eines Vorgangs dazwischen; `take_data_ready` liefert je Abschluss genau einmal wahr.

## Nicht im Umfang
- Register, Puffer (T-625)

## Fertig wenn
- Alle Tests bestanden
