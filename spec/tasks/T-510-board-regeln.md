+++
id = "T-510"
title = "Boardvorgaben aus Makros ableiten"
status = "done"
layer = "infra"
depends = ["T-508"]
requirements = ["REQ-CFG-005"]
targets = []
paths = ["xtask/src/board_rules.rs", "xtask/src/main.rs"]
context = [
  "spec/contracts/defaults/board-macros.toml:1-26",
  "xtask/src/main.rs",
  "spec/contracts/golden/board-defaults.toml:1-20",
]

[[test]]
id = "T-510-T1"
level = "host"
command = 'cargo test -p xtask board_rules'
measure = 'je Art (kind) mindestens ein gültiger und ein ungültiger Wert; alle Sonderfälle einzeln'
expect = 'alle bestanden'

[[test]]
id = "T-510-T2"
level = "host"
command = 'cargo test -p xtask board_rules_golden'
measure = 'alle Gruppen der 5 Boards aus golden/board-defaults.toml, Vergleich jedes Bytes'
expect = '0 abweichende Bytes'
verifies = ["REQ-CFG-005"]
+++

# Boardvorgaben aus Makros ableiten

## Ziel
Aus den Makros eines Boards entstehen die Inhalte aller Gruppen. Fast alles beschreibt eine Tabelle, nur wenige Fälle brauchen eigenen Code.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// xtask/src/board_rules.rs
pub type Groups = BTreeMap<u16, Vec<u8>>;
/// Alle 98 Gruppen ohne Board: reset_bytes, Nullen (total_size) oder base.toml.
pub fn base_groups(root: &Path) -> Result<Groups, String>;
/// Wendet Tabelle und Sonderfälle auf eine Kopie an.
pub fn board_groups(base: &Groups, table: &toml::Value, d: &Defines) -> Result<Groups, String>;
```

## Vorgaben
- Quellen für `base_groups`: `spec/contracts/pg/[0-9]*.toml` (Felder `pgn`, `reset` = template/zero/function, `reset_bytes`, `total_size`) und `spec/contracts/defaults/base.toml`.
- Tabelle: `spec/contracts/defaults/board-macros.toml`, Bedeutung im Dateikopf (oben angefügt). Einträge **in Dateireihenfolge** anwenden; ein Makro darf mehrmals vorkommen. Die Datei enthält rund 200 Einträge nach diesem Muster, nicht abschreiben, sondern lesen.
- Versteht eine Regel den Wert nicht (unbekannter Pin, unbekannter Name): Fehler mit Makroname und Wert. `u8`/`i8` als leerer Text gelten als 1.
- Zahlen: dezimal oder `0x`, negatives Vorzeichen, angehängtes `U`/`u` entfernen.

**Sonderfälle nach der Tabelle, in dieser Reihenfolge** (Schreibweise: Gruppe[Offset]):
1. `TIMER_PIN_MAPPING`: jedes `TIMER_PIN_MAP(i, pin, vorkommen, dma)` → 534[3*i] = Pin (Regel `pin`), Vorkommen, dma als `i8`. `pin` darf der Name eines anderen Makros sein.
2. Gyro-Ausrichtung, nur wenn `GYRO_1_SPI_INSTANCE` vorhanden: `GYRO_1_ALIGN` (fehlt: `CW0_DEG`): `ALIGN_DEFAULT` 0, `CW0_DEG` 1, `CW90_DEG` 2, `CW180_DEG` 3, `CW270_DEG` 4, dieselben mit `_FLIP` 5 bis 8, `ALIGN_CUSTOM` 9 → 540[7]. 540[8..14] = drei `i16` little-endian (roll, pitch, yaw) in Zehntelgrad: mit n = Wert − 1: roll 0, pitch 1800 falls n & 4 sonst 0, yaw (n & 3) · 900. Ist eines von `GYRO_1_ALIGN_ROLL/_PITCH/_YAW` vorhanden: 540[7] = 9 und die drei Werte daraus, ganzzahlig auf 10 abgerundet (fehlende 0). Für `ALIGN_DEFAULT` ohne Winkel alle drei 0.
3. Barometer, 38[0..6]: Bausteine in der Reihenfolge DPS310, BMP388, BMP280, MS5611, QMP6988. Der erste, für den `USE_BARO_SPI_<X>` oder `USE_BARO_<X>` vorhanden ist, zählt; `USE_BARO_SPA06_003` zählt wie `USE_BARO_DPS310`. Mit `USE_BARO_SPI_<X>`: `[2, SPI-Nummer aus BARO_SPI_INSTANCE, Pin BARO_CS_PIN, 0, 0, 0]`; sonst `[1, 0, 0, Nummer aus BARO_I2C_INSTANCE oder 0, DEFAULT_BARO_I2C_ADDRESS oder 0, 0]`. Keiner: nichts ändern.
4. SD-Karte, wenn `USE_SDCARD_SPI` oder `SDCARD_SPI_INSTANCE` vorhanden: 511[0] = SPI-Nummer (sonst 0), 511[2] = Pin `SDCARD_SPI_CS_PIN` (sonst 0), 511[4] = 1, wenn beide ungleich 0, sonst 0.
5. MSP-Anschlüsse: Nummern (Regel `port`) von `MSP_UART`, dann `MSP_DISPLAYPORT_UART`, ohne `SERIAL_PORT_NONE`, ohne 20 und ohne Doppelte → ab 557[2] hintereinander.

- `board_rules_golden`: für jeden `[[board]]` der Prüfdatei `config` lesen, `board_groups` rechnen und **alle 98 Gruppen** vergleichen: genannte Gruppen mit dem Wert dort, alle anderen mit `base_groups`. Fehlermeldung mit Board, Gruppe, Offset, Soll, Ist.
- Zusätzlich ein Test, der alle 180 Boards mit `FC_TARGET_MCU` = `STM32F405` ohne Fehler durchrechnet.
- `mod board_rules;` in `main.rs`, `#[allow(dead_code)]` von T-508 auf dieses Modul verschieben.

## Nicht im Umfang
- Boards mit zweitem Gyro (`GYRO_2_…`): nur Gyro 1, der Rest folgt in M4
- `VTX_…_UART`, `DEFAULT_FEATURES`, `DEFAULT_RX_FEATURE`, `DEFAULT_PID_PROCESS_DENOM`, Magnetometer-Ausrichtung
- andere MCUs als STM32F405

## Fertig wenn
- Alle Tests bestanden
