+++
id = "T-1230"
title = "Videosender Tramp"
status = "done"
layer = "core"
depends = ["T-580"]
requirements = ["REQ-VTX-001"]
targets = []
paths = ["crates/bf-io/src/vtx/tramp.rs", "crates/bf-io/tests/vtx_tramp.rs"]
context = [
  "ref/betaflight/src/main/io/vtx_tramp.c:48-58",
  "ref/betaflight/src/main/io/vtx_tramp.c:77-645",
  "ref/betaflight/src/main/io/vtx_tramp.h:20-33",
  "crates/bf-io/src/vtx/mod.rs",
  "crates/bf-io/src/vtx/table.rs:1-90",
  "crates/bf-io/tests/common/mod.rs:14-47",
  "crates/bf-io/tests/common/mod.rs:262-330",
  "crates/bf-hal-api/src/serial.rs",
]

[[test]]
id = "T-1230-1"
level = "host"
command = 'cargo test -p bf-io --test vtx_tramp'
measure = 'Befehle und Gerätezustand gegen C'
expect = 'gleich'
verifies = ["REQ-VTX-001"]
+++

# Videosender Tramp

## Ziel
Steuert Videosender mit dem Protokoll IRC Tramp.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
pub struct Tramp { … }
impl Tramp {
    pub fn new() -> Self;
    /// °C. C: trampCurTemp
    pub fn temperature(&self) -> i16;
    /// mW. C: trampCurActPower
    pub fn actual_power(&self) -> u16;
}
impl VtxDevice for Tramp { … }
```

## Vorgaben
- Ganzzahlen laufen in C still über: `as` und `wrapping_…`, nie Panic.
- C-`static` Variablen werden Felder der Struktur, Startwerte wie in C.
- `DEBUG_SET` und CMS entfallen.
- `trampConfPitMode` und `trampCurPitMode` sind Bytes, keine `bool`: Der Vergleich gilt dem Wert.
- `trampSendCommand` prüft BOXVTXCONTROLDISABLE, `trampQuery` nicht. Der Zustand wechselt trotzdem.
- `power_index`: 0 bei unbekannter Leistung, `None`, wenn der Wert nicht in der Tabelle steht.
- Nach einer gültigen Antwort bleiben weitere Bytes für den nächsten Durchgang stehen.

## Tests
Testdatei beginnt mit `mod common;`. `crates/bf-io/tests/c_side.rs` zeigt, wie der C-Code dieses Moduls läuft; die Funktionen aus `common` benutzen, nicht nachbauen.
- Start mit `boot_vtx(4, …)`, ein Durchgang mit `vtx_process`; Rust mit denselben Zeiten und Bytes.
- Nachgebauter Videosender im Test: beantwortet `r`, `v`, `s` und übernimmt `F`, `P`, `I`; manchmal keine Antwort, falsche Prüfsumme, Störbytes, Frequenz 0, Sperre für Rennen (Bit 0 der Steuerung)
- 300 Abläufe mit je 200 Durchgängen im Abstand von 1 bis 400 ms, dazwischen zufällig Leistung, Pit-Modus und Frequenz setzen (`vtxTrampSet…` mit `vtx_device(&fc)`)
- nach jedem Durchgang gleich: gesendete Bytes, Zustand (`trampStatus`), Restversuche (`trampRetryCount`), alle Abfragen `vtxTrampGet…`
- BOXVTXCONTROLDISABLE: Bit 42 in `boxes` über `apply`

## Nicht im Umfang
- Änderungen an `data.rs`, `common/mod.rs` und an der Vergleichsbibliothek. Fehlt dort etwas, als Befund melden.

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
