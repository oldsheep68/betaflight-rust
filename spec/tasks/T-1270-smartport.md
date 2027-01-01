+++
id = "T-1270"
title = "Telemetrie FrSky SmartPort"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-TLM-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/smartport.rs", "crates/bf-io/tests/telemetry_smartport.rs"]
context = [
  "ref/betaflight/src/main/telemetry/smartport.c:87-172",
  "ref/betaflight/src/main/telemetry/smartport.c:215-315",
  "ref/betaflight/src/main/telemetry/smartport.c:320-452",
  "ref/betaflight/src/main/telemetry/smartport.c:523-900",
  "ref/betaflight/src/main/telemetry/smartport.h:36-61",
  "crates/bf-io/src/telemetry/mod.rs:18-50",
  "crates/bf-io/src/data.rs:9-172",
  "crates/bf-io/src/data.rs:196-308",
  "crates/bf-io/tests/common/mod.rs:1-130",
  "crates/bf-io/tests/c_side.rs:58-75",
]

[[test]]
id = "T-1270-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_smartport'
measure = 'Antworten gegen C bei zufälligem Flugzustand'
expect = 'bytegleich, ausser bei den genannten Funden'
verifies = ["REQ-TLM-002"]
+++

# Telemetrie FrSky SmartPort

## Ziel
Antwortet FrSky-Empfängern der X-Reihe; F.Port benutzt dieselben Teile.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Rahmen ohne Prüfsumme: Art, Kennung (2 Byte), Wert (4 Byte), je kleinstes Byte zuerst
pub type Payload = [u8; 7];
/// Einstellungen für `pidValuesAsTelemetry`
#[derive(Clone, Copy, Default)]
pub struct Tuning { pub p: [u8; 3], pub i: [u8; 3], pub d: [u8; 3], pub rates: [u8; 3] }
/// Zerlegt den Eingang. C: smartPortDataReceive
#[derive(Default)]
pub struct Receiver { … }
impl Receiver {
    /// Liefert (Sendeerlaubnis geändert auf, vollständiger Rahmen)
    pub fn push(&mut self, byte: u8, line_free: bool, checksum: bool) -> (Option<bool>, Option<Payload>);
}
pub struct SmartPort { … }
impl SmartPort {
    /// Legt die Liste der Messwerte fest. C: initSmartPortSensors
    pub fn new(d: &FlightData, cfg: &TelemetryConfig) -> Self;
    /// Nächster Messwert, wenn der Empfänger fragt. C: processSmartPortTelemetry
    pub fn next(&mut self, d: &FlightData, cfg: &TelemetryConfig, tuning: &Tuning) -> Option<Payload>;
    /// C: handleSmartPortTelemetry
    pub fn process(&mut self, d: &FlightData, cfg: &TelemetryConfig, tuning: &Tuning, port: &mut impl Serial);
}
/// Mit Maskierung und Prüfsumme, die bei `checksum` beginnt. C: smartPortWriteFrameSerial
pub fn write_frame(payload: &Payload, checksum: u16, port: &mut impl Serial);
```

## Vorgaben
- `ltm.rs` und `telemetry_ltm.rs` sind das Muster für Aufbau, Stil und Test.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- `#ifdef`-Zweige: Eingeschaltet sind GPS, MAG, BARO, ACC, VARIO, ESC_SENSOR_TELEMETRY, BATTERY_CONTINUE. `check…State`, `configure…Port`, `free…Port` und das Teilen der Schnittstelle entfallen, das macht der Aufrufer.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. Zeitdifferenzen mit `wrapping_sub`. `lrintf` ist `libm::rintf`.
- MSP über Telemetrie folgt in einer eigenen Aufgabe: solche Rahmen hier überlesen. Der C-Code muss sie im Test also auch nicht bekommen.
- C sucht bis zu 1 ms nach einem sendbaren Messwert. In Rust höchstens 64 Schritte, dann `None`; so hängt nichts von der Rechenzeit ab. `C-FIX(F-048)`: leere Liste sendet nichts.
- `USE_ADC_INTERNAL` ist aus, 0x0401 (T11) entfällt.
- Reglerwerte einzeln: `d.esc.motors[i]` nur für `i < motor_count` und bei `esc.enabled`, sonst nichts senden. Prozessorlast und Reihenfolge wie `smartPortIdCycleCnt`, `smartPortIdOffset`, `ESC_SENSOR_PERIOD`.
- `FSSP_DATAID_LATLONG`: gerade oder ungerade nach dem schon erhöhten Index.
- `frskyCheckSumStep` und `…Fini` (rx/frsky_crc.c): Bytes in `u16` aufsummieren; am Ende solange über 0xFF `(sum & 0xFF) + (sum >> 8)`, dann `0xFF - sum`. Der Empfang (`push`) faltet nur einmal, wie in C.
- `byteStuffing` bleibt wie in C über einen Rahmenanfang hinweg stehen.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- Eingang `7E 1B`, dann `handleSmartPortTelemetry`; je Lauf 2000 Abfragen, alle 10 ein neuer `random_data`
- 30 Läufe mit zufälligem `disabledSensors`, Bit 3 (MODE) immer eingeschaltet, `report_cell_voltage` und `pidValuesAsTelemetry` je 0 und 1; `features` und `sensors` beim Start festlegen und im Lauf beibehalten. Die Liste legt C beim Start fest: nach `apply` `fc.write("smartport.c:telemetryState", 0u8)`, `fc.call("initSmartPortTelemetry")`
- `Tuning` aus den Standardwerten der Profile in `cfg` (`PidProfiles`, `ControlRateProfiles`)
- zufälliger Eingang mit fremden Kennungen, 7D-Maskierung, Rahmen der Kennung 0x0D mit richtiger und falscher Prüfsumme; ein Byte hinter `1B` schon im Puffer: keine Antwort
- leere Liste: `new` mit `disabledSensors = !0`, ohne GPS: `next` liefert `None`

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
