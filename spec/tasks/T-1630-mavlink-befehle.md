+++
id = "T-1630"
title = "MAVLink: Befehle der Bodenstation"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-TLM-030"]
targets = []
paths = ["crates/bf-io/src/telemetry/mavlink/commands.rs", "crates/bf-io/tests/telemetry_mavlink_commands.rs"]
context = [
  "crates/bf-io/src/telemetry/mavlink/mod.rs",
  "ref/betaflight/src/main/telemetry/mavlink.c:412-422",
  "ref/betaflight/src/main/telemetry/mavlink.c:523-711",
  "crates/bf-io/src/data.rs:48-63",
  "crates/bf-io/src/data.rs:30-34",
  "crates/bf-io/tests/common/mod.rs:61-76",
  "ref/betaflight/src/main/fc/rc_modes.c:79-94",
]

[[test]]
id = "T-1630-1"
level = "host"
command = 'cargo test -p bf-io --test telemetry_mavlink_commands'
measure = 'Antwort und Wirkung gegen das C-Original für alle Befehle mit Grenzwerten'
expect = 'gleich'
verifies = ["REQ-TLM-030"]
+++

# MAVLink: Befehle der Bodenstation

## Ziel
Befehle prüfen, die Antwort bestimmen und dem Aufrufer sagen, was zu tun ist. Diese Funktionen ändern selbst nichts.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
/// `None` bei NaN, unendlich, negativ oder über `max`. C: cmdParamToUint32
pub fn param_to_u32(value: f32, max: u32) -> Option<u32>;
/// Antwort aus [`mav_result`] und die Handlung für den Aufrufer. `home`: Breite, Länge (Grad mal 10^7), Höhe in cm.
/// C: mavlinkExecCommand
pub fn execute(command: u16, param1: f32, param2: f32, home: Option<(i32, i32, i32)>, d: &FlightData) -> (u8, Option<Action>);
```

## Vorgaben
- Nummern: 400 Bewaffnen, 176 Modus, 20 Rückkehr, 179 Startpunkt, 246 Neustart; alles andere `UNSUPPORTED` ohne Handlung.
- Bewaffnen über Funk ist wie im Release aus (`ENABLE_REMOTE_ARM` = 0): `param1` 1 ergibt `UNSUPPORTED`, 0 ergibt `Action::Disarm`.
- Modus: `param1` höchstens 255 mit Bit 0 (`MAV_MODE_FLAG_CUSTOM_MODE_ENABLED`), `param2` höchstens 7. Acro ergibt `Action::ClearMode`, Failsafe `DENIED`, die übrigen `Action::ForceMode(mode_box::…)`.
- Startpunkt: Breite auf ±900000000, Länge auf ±1800000000 begrenzen.
- Neustart: 1 und 3 (`bootloader: true`), 0 nimmt an und tut nichts, 2 `UNSUPPORTED`; bewaffnet immer `TEMPORARILY_REJECTED`, vor der Prüfung von `param1`.
- Vergleich der Grenze in `f64` wie in C, damit `u32::MAX` als `f32` richtig fällt. no_std, kein `unwrap`, kein `panic`, kein Heap; `DEBUG_SET` entfällt.

## Tests
C: `boot_telemetry(5, …)`, je Fall `apply(&fc, &d)`, dann `fc.func::<extern "C" fn(u16, f32, f32, bool, i32, i32, i32) -> u8>("mavlink.c:mavlinkExecCommand")`. Wirkung in C lesen und mit der Handlung vergleichen: `"rc_modes.c:rcModeExternalOverride"` (`u64`, Bit = Nummer aus `mode_box`), `"GPS_home_llh"` (`[i32; 3]`), `"stateFlags"`, `"mavlink.c:mavlinkRebootPending"` und `"mavlink.c:mavlinkRebootToBootloader"` (`bool`, danach zurücksetzen), Entwaffnen an `"armingFlags"`.
- Alle Befehle mit `param1` und `param2` aus {-1, -0.0, 0, 0.5, 1, 1.5, 2, 3, 4, 7, 8, 128, 129, 255, 256, NaN, ±unendlich, 1e10}, bewaffnet und nicht, mit und ohne Fix, mit und ohne Koordinaten, Koordinaten 0/0, Grenzen und darüber
- Befehle 0 bis 600: gleiche Antwort
- `param_to_u32` gegen `"mavlink.c:cmdParamToUint32"` (`f32, u32, *mut u32 -> bool`) mit 100000 zufälligen Bitmustern und den Grenzen 1, 255, `u32::MAX`

## Nicht im Umfang
- Zerlegen der Nachrichten und Antworten (T-1628), Ausführen der Handlung

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
