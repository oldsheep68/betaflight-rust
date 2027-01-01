+++
id = "T-1672"
title = "ExpressLRS: Telemetrierahmen und MSP für den Funkkanal"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-ELRS-002"]
targets = []
paths = ["crates/bf-io/src/telemetry/elrs.rs", "crates/bf-io/tests/telemetry_elrs.rs"]
context = [
  "crates/bf-io/src/telemetry/mod.rs:20-84",
  "crates/bf-io/src/telemetry/msp.rs:66-79",
  "crates/bf-io/src/telemetry/msp.rs:137-139",
  "crates/bf-io/src/telemetry/msp.rs:228-256",
  "crates/bf-io/src/telemetry/msp.rs:444-447",
  "crates/bf-io/src/telemetry/crsf.rs:30-52",
  "crates/bf-io/src/telemetry/crsf.rs:129-130",
  "crates/bf-io/src/telemetry/crsf.rs:208-208",
  "crates/bf-io/src/telemetry/crsf.rs:218-222",
  "crates/bf-io/src/telemetry/crsf.rs:270-273",
  "ref/betaflight/src/main/rx/expresslrs_telemetry.c:51-67",
  "ref/betaflight/src/main/rx/expresslrs_telemetry.c:295-317",
  "ref/betaflight/src/main/rx/expresslrs_telemetry.c:334-361",
  "ref/betaflight/src/main/rx/expresslrs_telemetry.c:363-389",
  "crates/bf-oracle-fc/src/elrs.rs:400-414",
  "spec/c-findings.md:802-812",
]

[[test]]
id = "T-1672-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_elrs'
measure = 'Auswahl und Reihenfolge der Rahmen gegen das C-Original für alle Kombinationen, MSP über mehrere Stücke'
expect = 'gleich'
verifies = ["REQ-ELRS-002"]
+++

# ExpressLRS: Telemetrierahmen und MSP für den Funkkanal

## Ziel
Die Hauptschleife hält immer einen fertigen Rahmen für den Funkkanal bereit; der Interrupt nimmt ihn, wenn der vorige bestätigt ist.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// Was es zu melden gibt. C: tlmSensors in initTelemetry
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sources { pub gps: bool, pub battery: bool, pub attitude: bool, pub flight_mode: bool }
impl Sources {
    /// `voltage`, `current`: Messung eingerichtet (C: isBatteryVoltageConfigured, isAmperageConfigured); `acc`: vorhanden
    pub fn new(cfg: &TelemetryConfig, features: u32, acc: bool, voltage: bool, current: bool) -> Self;
}
/// Alles für die Rahmen selbst
pub struct Data<'a> {
    pub flight: &'a FlightData,
    pub config: &'a TelemetryConfig,
    /// wie bei crsf::flight_mode und crsf::device_info
    pub rescue_min_sats: Option<u8>,
    pub board: &'a [u8],
}
pub struct ElrsTelemetry { /* sources, nächste Art, ping, Antwort offen */ }
impl ElrsTelemetry {
    pub const fn new(sources: Sources) -> Self;
    /// Der Sender fragt nach dem Gerät (`Link::ping`)
    pub fn ping(&mut self);
    /// Teilrahmen einer MSP-Anfrage (`Link::request`). `true`: Die Anfrage ist vollständig, der Aufrufer
    /// beantwortet sie mit `tunnel.request()` und `tunnel.set_reply(…)` und ruft dann `reply_ready` auf.
    pub fn receive(&mut self, tunnel: &mut MspTunnel, frame: &[u8]) -> bool;
    pub fn reply_ready(&mut self);
    /// Eilt etwas? Dann ersetzt der Aufrufer einen schon bereitliegenden, noch nicht genommenen Rahmen.
    pub fn urgent(&self) -> bool;
    /// Nächster Rahmen mit Länge, `None`: nichts zu senden. C: getNextTelemetryPayload
    pub fn next(&mut self, data: &Data, tunnel: &mut MspTunnel) -> Option<([u8; 64], u8)>;
}
```

## Vorgaben
- Vorrang: Gerätebeschreibung, dann MSP-Antwort, dann der Reihe nach GPS, Akku, Lage, Flugmodus. C lässt für eine ausgeschaltete Art einen Sendeplatz aus; Rust geht gleich zur nächsten weiter, höchstens einmal rundum.
- `C-FIX(F-116)`, `C-FIX(F-117)`: Jeder Rahmen hat seinen eigenen Speicher. Nach einem Stück der Antwort ist sofort das nächste an der Reihe, bis `tunnel.send(58, …)` meldet, dass nichts mehr folgt.
- `tunnel.send(max, out)` liefert Länge und ob weitere Stücke folgen; `crsf_frame(0xEA, stück, out)` baut den Rahmen darum.
- `Received` mit Fehler (Version falsch, zu gross) hat die Antwort im Tunnel schon gesetzt: `receive` merkt sie zum Senden vor und gibt `false` zurück.
- `sensor_enabled(cfg, maske)` ist `telemetryIsSensorEnabled`. Masken und Bedingungen genau wie in `initTelemetry`; ohne Funktion TELEMETRY (Bit aus `bf_config::validate_rx`, dort nachsehen) ist alles aus. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
C: `let c = CElrs::new(false, false); c.start(Settings { uid: [0, 0, 1, 2, 3, 4], ..Default::default() }, true)`, `c.set_frame(&[0xC8, 4, 0, 1, 2, 3])`. Danach `c.c.write("tlmSensors", 0u8)`, die Eingänge `bf_features` (`u32`), `bf_sensors` (`u32`, Beschleunigung ist Bit 1), `bf_disabled_sensors` (`u32`, wie `telemetry_disabled_sensors`), `bf_voltage`, `bf_current` (`bool`) schreiben und `c.c.call("initTelemetry")`.
- 5000 zufällige Kombinationen: `Sources` gleich `tlmSensors` (Bit 0 GPS, 1 Akku, 2 Lage, 3 Flugmodus)
- Reihenfolge: `getNextTelemetryPayload(*mut u8, *mut *mut u8) -> bool` 40-mal in C, Arten aus `c.take_log().frames`; Rust liefert dieselbe Folge ohne die Aufrufe, bei denen C `false` meldet. Dazwischen `ping` (in C `c.c.write("deviceInfoReplyPending", 1u8)`)
- Inhalt: Für jede Art ist der Rahmen gleich dem aus `telemetry::crsf`
- MSP: Antwort mit 200 Bytes ergibt vier Rahmen hintereinander, wieder zusammengesetzt die Antwort; ein `ping` dazwischen kommt vor dem nächsten Stück und zerstört nichts
- Anfrage in drei Teilrahmen zu 8 Bytes; falsche Version ergibt eine Fehlerantwort

## Nicht im Umfang
- Ausführen der MSP-Befehle, Anbindung an den Empfänger

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
