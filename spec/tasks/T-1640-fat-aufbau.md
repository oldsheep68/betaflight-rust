+++
id = "T-1640"
title = "Dateisystem: Aufbau von FAT16 und FAT32"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-SD-001"]
targets = []
paths = ["crates/bf-fat/src/format.rs", "crates/bf-fat/tests/format.rs"]
context = [
  "crates/bf-fat/src/format.rs",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1020-1045",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1047-1098",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1103-1116",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1118-1125",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:533-542",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:598-601",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:904-907",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:1672-1675",
  "ref/betaflight/src/main/io/asyncfatfs/fat_standard.c:27-54",
  "ref/betaflight/src/main/io/asyncfatfs/fat_standard.c:69-94",
  "ref/betaflight/src/main/io/asyncfatfs/fat_standard.h:25-140",
  "crates/bf-oracle-fc/src/fat.rs:181-214",
]

[[test]]
id = "T-1640-1"
level = "host"
command = 'cargo test -p bf-fat --test format'
measure = 'Aufteilung, Stelle in der FAT und Dateinamen gegen das C-Original für 20000 zufällige Kopfsektoren'
expect = 'gleich'
verifies = ["REQ-SD-001"]
+++

# Dateisystem: Aufbau von FAT16 und FAT32

## Ziel
Kopfsektoren lesen und alle Rechnungen zum Aufbau bereitstellen. Die folgenden Aufgaben bauen darauf.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
In `format.rs` ergänzen; was schon dort steht, bleibt.
```rust
/// C: AFATFS_FILES_PER_DIRECTORY_SECTOR
pub const ENTRIES: i16 = 16;
/// Dateiattribute. C: FAT_FILE_ATTRIBUTE_…
pub mod attrib { pub const READ_ONLY: u8 = 1; pub const SYSTEM: u8 = 4; pub const VOLUME_ID: u8 = 8; pub const DIRECTORY: u8 = 0x10; pub const ARCHIVE: u8 = 0x20; }
/// Anfang der ersten FAT-Partition. C: afatfs_parseMBR
pub fn partition_start(sector: &[u8; 512]) -> Option<u32>;
/// C: roundUpTo
pub fn round_up(value: u32, rounding: u32) -> u32;
impl Volume {
    /// `None`: kein FAT16 oder FAT32. C: afatfs_parseVolumeID
    pub fn parse(sector: &[u8; 512], partition: u32) -> Option<Volume>;
    /// 256 bei FAT16, sonst 128. C: afatfs_fatEntriesPerSector
    pub fn entries_per_sector(&self) -> u32;
    pub fn cluster_bytes(&self) -> u32;
    /// C: afatfs_superClusterSize
    pub fn super_bytes(&self) -> u32;
    /// C: afatfs_byteIndexInCluster, afatfs_sectorIndexInCluster
    pub fn byte_in_cluster(&self, offset: u32) -> u32;
    pub fn sector_in_cluster(&self, offset: u32) -> u32;
    /// Sektor der FAT und Eintrag darin. C: afatfs_getFATPositionForCluster
    pub fn fat_position(&self, cluster: u32) -> (u32, u32);
    /// Sektor auf der Karte, erste FAT. C: afatfs_fatSectorToPhysical(0, …)
    pub fn fat_sector(&self, index: u32) -> u32;
    /// C: afatfs_fileClusterToPhysical
    pub fn cluster_sector(&self, cluster: u32, sector: u32) -> u32;
    /// Erster Sektor des Stammordners bei FAT16: fat_start + 2 * fat_sectors
    pub fn root_start(&self) -> u32;
    /// Einer hinter dem letzten Cluster: clusters + 2
    pub fn end(&self) -> u32;
    /// C: afatfs_FATIsEndOfChainMarker
    pub fn is_end(&self, cluster: u32) -> bool;
    /// Eintrag `index` eines Sektors der FAT, bei FAT32 ohne die oberen vier Bits
    pub fn entry(&self, sector: &[u8; 512], index: u32) -> u32;
    /// Schreibt alle 16 oder 32 Bits
    pub fn set_entry(&self, sector: &mut [u8; 512], index: u32, value: u32);
}
/// Ordnereinträge zu 32 Bytes; C: fatDirectoryEntry_t
pub fn short_name(name: &str) -> [u8; 11];               // C: fat_convertFilenameToFATStyle
pub fn new_entry(name: &[u8; 11], attrib: u8, stamp: (u16, u16)) -> [u8; 32];
pub fn is_terminator(entry: &[u8]) -> bool;
pub fn is_deleted(entry: &[u8]) -> bool;                 // C: fat_isDirectoryEntryEmpty
pub fn first_cluster(entry: &[u8]) -> u32;
pub fn set_first_cluster(entry: &mut [u8], cluster: u32);
pub fn size(entry: &[u8]) -> u32;
pub fn set_size(entry: &mut [u8], size: u32);
pub fn date(year: u16, month: u8, day: u8) -> u16;       // C: FAT_MAKE_DATE
pub fn time(hours: u8, minutes: u8, seconds: u8) -> u16; // C: FAT_MAKE_TIME
```

## Vorgaben
- Alle Zahlen auf der Karte sind little-endian; mit `from_le_bytes` an festen Stellen lesen. Kopfsektor: Bytes je Sektor 11, Sektoren je Cluster 13, reservierte Sektoren 14, FATs 16, Einträge im Stammordner 17, Sektoren (16 Bit) 19, FAT-Grösse (16 Bit) 22, Sektoren (32 Bit) 32, FAT32: FAT-Grösse 36, Stammcluster 44. Partitionen: ab 446 je 16 Bytes, Art an Stelle 4, Anfang an Stelle 8.
- Ordnereintrag: Name 0..11, Attribut 11, Erstellzeit 14, Erstelldatum 16, Cluster oben 20, Schreibzeit 22, Schreibdatum 24, Cluster unten 26, Länge 28. `new_entry` setzt Name, Attribut und beide Zeiten und Daten, der Rest ist 0.
- Rechnungen mit Werten von der Karte laufen in C über: `wrapping_add`, `wrapping_sub`, `wrapping_mul` benutzen, nirgends darf ein Kopfsektor zum Abbruch führen. `cluster_sector` mit Cluster 0 läuft ebenfalls über.
- Die FAT-Art folgt allein aus der Zahl der Cluster (4084, 65524).
- Zu kurze Slices bei den Ordnereinträgen: lesen ergibt 0, schreiben tut nichts (`get`, `get_mut`).
- Grossbuchstaben nur für ASCII. Ein Name mit mehr als 8 Zeichen ohne Punkt läuft wie in C in die Endung weiter. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
C: `let c = CFat::new(F32.disk(1));` dann `c.parse_mbr(&s)`, `c.parse_volume(&s)`, Ergebnis mit `c.get("partition", 0)`, `c.get("volume.kind", 0)` (Zahl wie `FatKind as u32`) und so weiter für alle Felder von `Volume`; `c.short_name("…")`. Zufallszahlen: `Rng::new(1)`, `next_u32()`. Oben in die Testdatei `mod common; use common::*;`.
- 20000 Kopfsektoren: aus `F32.volume()`, `F16.volume()` und `F32_BIG.volume()`, je 0 bis 3 zufällige Bytes geändert; `Option` gleich dem Rückgabewert von C, bei `Some` alle Felder gleich
- 5000 Partitionstabellen aus `mbr()` mit geänderten Bytes ab 446, auch die gesuchte Partition an zweiter bis vierter Stelle
- Für jede gelungene Aufteilung 20 zufällige Cluster: `fat_position`, `is_end`, `cluster_sector` gegen die Rechnung im Test (bei FAT16 `cluster / 256`, `cluster % 256`)
- `set_entry` dann `entry` für beide Arten; bei FAT32 fehlen die oberen vier Bits nur beim Lesen
- Namen: `log00012.bfl`, `FREESPAC.E`, `logs`, `a.b.c`, `abcdefghijk`, `abcdefghi.txt`, leer
- `new_entry` Byte für Byte mit einem im Test von Hand geschriebenen Feld; `date(2015, 12, 1) == 0x4781`, `time(23, 59, 58) == 0xBF7D`

## Nicht im Umfang
- Zugriff auf die Karte (T-1642)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-fat --all-targets -- -D warnings` ohne Meldung
