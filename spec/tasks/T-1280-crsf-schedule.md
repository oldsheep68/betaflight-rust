+++
id = "T-1280"
title = "Telemetrie CRSF: Sendeplan"
status = "done"
layer = "core"
depends = ["T-1275"]
requirements = ["REQ-TLM-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/crsf_schedule.rs", "crates/bf-io/tests/telemetry_crsf_schedule.rs"]
context = [
  "ref/betaflight/src/main/telemetry/crsf.c:945-972",
  "ref/betaflight/src/main/telemetry/crsf.c:1004-1135",
  "ref/betaflight/src/main/telemetry/crsf.c:1194-1285",
  "ref/betaflight/src/main/telemetry/crsf.c:1337-1390",
  "ref/betaflight/src/main/telemetry/crsf.c:1436-1470",
  "crates/bf-io/src/telemetry/mod.rs:18-80",
  "crates/bf-io/src/data.rs",
  "crates/bf-io/tests/common/mod.rs:45-130",
  "crates/bf-io/tests/common/mod.rs:246-270",
  "crates/bf-io/tests/c_side.rs:8-24",
  "crates/bf-io/tests/c_side.rs:93-122",
]

[[test]]
id = "T-1280-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_crsf_schedule'
measure = 'Folge und Zeitpunkt aller Rahmen gegen C'
expect = 'gleich'
verifies = ["REQ-TLM-002"]
+++

# Telemetrie CRSF: Sendeplan

## Ziel
Entscheidet, welcher Rahmen wann gesendet wird.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Zustand der Funkverbindung bei einem Durchgang
#[derive(Clone, Copy, Debug)]
pub struct Link<'a> {
    /// Der letzte Rahmen ist noch nicht gesendet. C: !crsfRxIsTelemetryBufEmpty()
    pub busy: bool,
    /// Senden nur nach `offer_slot`. C: crsfRxIsEventDrivenTelemetry()
    pub event_driven: bool,
    /// C: isCrsfV3Running
    pub v3: bool,
    pub rescue_min_sats: Option<u8>,
    pub board: &'a [u8],
}
pub struct CrsfTelemetry { … }
impl CrsfTelemetry {
    /// C: initCrsfTelemetry
    pub fn new(d: &FlightData, cfg: &TelemetryConfig) -> Self;
    /// C: crsfScheduleDeviceInfoResponse
    pub fn request_device_info(&mut self);
    /// Der Empfänger bietet eine Sendegelegenheit an. C: crsfScheduleTelemetryResponse
    pub fn offer_slot(&mut self);
    /// Höchstens ein Rahmen je Durchgang. C: handleCrsfTelemetry
    pub fn process(&mut self, now_us: u32, d: &FlightData, cfg: &TelemetryConfig, link: &Link) -> Option<Frame>;
}
```

## Vorgaben
- `ltm.rs` und `telemetry_ltm.rs` sind das Muster für Aufbau, Stil und Test.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- `#ifdef`-Zweige: Eingeschaltet sind GPS, MAG, BARO, ACC, VARIO, ESC_SENSOR_TELEMETRY, BATTERY_CONTINUE. `check…State`, `configure…Port`, `free…Port` und das Teilen der Schnittstelle entfallen, das macht der Aufrufer.
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic. Zeitdifferenzen mit `wrapping_sub`. `lrintf` ist `libm::rintf`.
- MSP, Baudratenwechsel, Anzeige im Sender (Displayport) und schnelle Bewegungsdaten (`crsf_tlm_accgyro`) folgen später. Sie sind in den Tests aus.
- Zwei Fahrpläne: der umlaufende (`crsfSchedule`) und der nach neuen Daten (`crsfTimedSchedule`). Kein GPS-Rahmen im umlaufenden, da `USE_CRSF_V3` an ist.
- `lastGpsTimeFrameTime` beginnt bei -30000000. `cmpTimeUs` ist die Differenz als `i32`.
- `currentTimeUs < last + CYCLE / count` ist ein Vergleich ohne Vorzeichen: `now < last.wrapping_add(…)`.
- `crsfScheduleIndex` überlebt in C einen Neustart der Telemetrie; hier beginnt er bei 0.
- Geräteinfo hat Vorrang und geht auch dann hinaus, wenn `busy` gilt: C überschreibt den wartenden Rahmen.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- Start: `Fc::full()`, `boot(&test_config())`, `apply`, `initCrsfTelemetry`. Schalter setzen mit `fc.write("eventDrivenTelemetry", …)` und `fc.write("isCrsfV3Running", …)`; bei `busy` `crsf.c:telemetryBufLen` nicht leeren (C sendet dann mit `crsfRxSendTelemetryData` nicht, solange der Test keinen Empfangszeitpunkt meldet).
- 150 Läufe mit je 400 Durchgängen, Abstand 0 bis 40 ms, einige über den Überlauf der µs-Uhr; `sensors`, `features`, `disabledSensors` je Lauf zufällig und fest, übriger Flugzustand alle 20 Durchgänge neu
- `gps.time` ändert sich in jedem fünften Durchgang; Datum gültig und ungültig; 40 s Laufzeit in mindestens einem Lauf
- alle Messwerte abgeschaltet, keine Sensoren: Lebenszeichen 0x0B kommt
- nach jedem Durchgang derselbe Rahmen oder keiner

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
