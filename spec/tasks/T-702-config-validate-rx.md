+++
id = "T-702"
title = "Konfiguration prüfen: Empfänger, Funktionen, Schalter, Ausgabegeräte"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-SET-001"]
targets = []
paths = ["crates/bf-config/src/validate_rx.rs", "crates/bf-config/tests/validate_rx.rs"]
context = [
  "spec/oracle-fc.md",
  "crates/bf-oracle-fc/src/lib.rs:175-235",
  "crates/bf-config/src/gen_pg.rs:1317-1355",
  "crates/bf-config/src/gen_pg.rs:1705-1707",
  "crates/bf-config/src/gen_pg.rs:654-661",
  "crates/bf-config/src/gen_pg.rs:2029-2034",
  "crates/bf-config/src/gen_pg.rs:1671-1682",
  "ref/betaflight/src/main/config/config.c:245-262",
  "ref/betaflight/src/main/config/config.c:330-342",
  "ref/betaflight/src/main/config/config.c:362-480",
  "ref/betaflight/src/main/config/config.c:484-520",
  "ref/betaflight/src/main/config/config.c:528-545",
  "ref/betaflight/src/main/config/config.c:565-592",
  "ref/betaflight/src/main/fc/rc_modes.c:219-254",
]

[[test]]
id = "T-702-1"
level = "host"
command = 'cargo test -p bf-config --test validate_rx'
measure = '300 Konfigurationen gegen C, Grenzwerte, zufällige Bytes'
expect = 'gleich, kein Panic'
verifies = ["REQ-SET-001"]
+++

# Konfiguration prüfen: Empfänger, Funktionen, Schalter, Ausgabegeräte

## Ziel
Der Teil von `validateAndFixConfig`, der Empfänger, Features, Schalterzuordnung, Pieper, OSD-Uhren und VTX berichtigt.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Features, die der F405-Build kennt (aus dem Maschinencode des Originals gelesen)
pub const FEATURES_F405: u32 = 0x1877_f7bd;
pub fn validate_rx(cfg: &mut Config);
pub fn validate_features(cfg: &mut Config, supported: u32);     // RX-Auswahl, 3D, GPS, ESC_SENSOR, Standard-Features
pub fn validate_modes(cfg: &mut Config);                        // verknüpfte Schalter, GPS Rescue, MSP-Übersteuerung
pub fn validate_outputs(cfg: &mut Config);                      // Pieper, OSD-Uhren, VTX, ADC-Freigaben
```

## Vorgaben
- Konstanten: `RX_MIN_CHECK_MAX` 1999, `RX_MIN_CHECK_DEFAULT` 1050, `RX_MAX_CHECK_DEFAULT` 1900, `RX_MIN_USEC` 885, `RX_MAX_USEC` 2115. Featurebits siehe `FEATURE_NAMES`: RX_PPM 0, RX_SERIAL 3, MOTOR_STOP 4, SOFTSERIAL 6, GPS 7, TELEMETRY 10, 3D 12, RX_PARALLEL_PWM 13, RX_MSP 14, RSSI_ADC 15, LED_STRIP 16, OSD 18, RX_SPI 25, ESC_SENSOR 27. `DEFAULT_RX_FEATURE` ist RX_SERIAL.
- `configurationState == 0` (nie eingerichtet): TELEMETRY, LED_STRIP und OSD einschalten, soweit in `supported`.
- Reihenfolge wie C. Der Aufrufer (T-710) ruft `validate_rx`, `validate_features`, `validate_modes`, `validate_outputs`.
- GPS ohne Anschluss (`gps_uart == -1`) und Anbieter, der einen braucht: Feature GPS aus. Anbieter ohne Anschluss: `GPS_PROVIDER_REQUIRES_NO_SERIAL_PORT`, also MSP (2), VIRTUAL (3) oder DRONECAN (4).
- `serialRemovePort` und die Prüfung doppelt belegter Schnittstellen kommen später: nur Kommentar.
- `linkedTo` ab 51: Zeile löschen; vom Vergleich ausgenommen.
- Pieper (in T-705 umgesetzt): erlaubt sind die Bits `BEEPER_ALLOWED_MODES` (alle Einträge von `BEEPER_TABLE` ausser ALL; Bit = `mode - 1`), Leuchtfeuer nur RX_LOST und RX_SET. Ton 1..5.
- OSD-Uhren: Quelle `t & 0x0F` unter 5, Genauigkeit `(t >> 4) & 0x0F` unter 3; sonst Standardwert aus `cfg.default_at::<OsdConfig>(0)`.
- ADC-Freigaben (`AdcConfig`): Spannung bei Quelle 1, Strom bei Quelle 1, RSSI bei Feature RSSI_ADC. Im Orakel ist `USE_ADC` aus: mit eigenen Fällen prüfen. Ebenso weichen `supported` und die Standard-Features dort ab: beide mit eigenen Fällen prüfen und beim Vergleich ausklammern.
- Gerechnet wird nur über `cfg.get_mut::<…>()`. Kein Panic bei beliebigen Bytes in der Konfiguration: Test mit 2000 zufällig gefüllten Gruppen (Funktion läuft durch, spätestens nach 25 Läufen ändert sich nichts mehr).
- F-022: Beim Löschen verknüpfter Schalter überspringt C den nachrückenden Eintrag, erst der nächste Lauf entfernt ihn. Nachbilden. Speichern (`writeUnmodifiedConfigToEEPROM`) und Laden (`readEEPROM`) prüfen je einmal, `initPhase3` speichert manchmal noch einmal: im Test diese Schritte einzeln aufrufen und nach jedem vergleichen.
- Pieper-Flags und Motorprotokoll erledigt `validate_gyro::validate_motor` (T-705). Hier nur: Bürstenmotoren schalten 3D aus, vor allen anderen Features.
- Test gegen C: zufällige Werte in genau den behandelten Feldern, gültig und ungültig gemischt, 300 Konfigurationen mit je neuem `Fc`; `fc.boot(&cfg)`, danach die behandelten Felder mit den Bytes von `fc.pg(…)` vergleichen. Die Funktion zum Lesen steht in `crates/bf-oracle-fc/src/lib.rs` (`pg`). Das Orakel ist mit `fc.boot` durch die **ganze** Prüfung gegangen; nur die Felder dieser Aufgabe zählen.

## Nicht im Umfang
- Schnittstellen, Softserial, Blackbox

## Fertig wenn
- Alle Tests bestanden
