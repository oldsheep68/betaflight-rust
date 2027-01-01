+++
id = "T-1621"
title = "Videosender vom Spektrum-Sender aus einstellen"
status = "done"
layer = "core"
depends = []
requirements = ["REQ-VTX-010"]
targets = []
paths = ["crates/bf-io/src/vtx/spektrum.rs", "crates/bf-io/tests/vtx_spektrum.rs"]
context = [
  "ref/betaflight/src/main/io/spektrum_vtx_control.c:49-55",
  "ref/betaflight/src/main/io/spektrum_vtx_control.c:103-135",
  "ref/betaflight/src/main/io/spektrum_vtx_control.c:154-235",
  "ref/betaflight/src/main/io/spektrum_vtx_control.h:22-41",
  "crates/bf-io/src/vtx/mod.rs:29-55",
  "crates/bf-io/src/vtx/table.rs:9-18",
  "crates/bf-io/src/vtx/table.rs:37-49",
  "crates/bf-config/src/gen_pg.rs:1671-1682",
  "crates/bf-io/tests/common/srxl.rs:1-60",
  "crates/bf-io/tests/common/srxl.rs:110-145",
]

[[test]]
id = "T-1621-1"
level = "host"
command = 'cargo test -p bf-io --test vtx_spektrum'
measure = 'Einstellungen und Pit-Modus gegen das C-Original für alle Steuerworte mit gültigem Band und Kanal'
expect = 'gleich'
verifies = ["REQ-VTX-010"]
+++

# Videosender vom Spektrum-Sender aus einstellen

## Ziel
Das Steuerwort eines Spektrum-Senders in Band, Kanal, Leistung und Pit-Modus umsetzen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
#[derive(Default)]
pub struct SpektrumVtx { … }
impl SpektrumVtx {
    /// `word`: vom Empfänger gemeldetes Steuerwort, jedes nur einmal. `true`: `settings` hat sich geändert,
    /// der Aufrufer speichert. C: spektrumVtxControl
    pub fn process(&mut self, word: Option<u32>, dev: Option<&mut dyn VtxDevice>, table: &VtxTable,
        settings: &mut VtxSettingsConfig) -> bool;
}
```

## Vorgaben
- Ein Wort ohne Kennung (`word & 0xf000_f000 != 0xe000_e000`) wird ignoriert, ebenso dasselbe Wort noch einmal. Anfangswert des Vergleichs ist 0. Das Wort gilt auch als gesehen, wenn kein Videosender da ist.
- Band: Spektrum 0 bis 4 → 4, 5, 3, 2, 1. Die Frequenz kommt aus `table.frequency`.
- `C-FIX(F-106)`: Band über 4 oder Kanal über 7 lässt Band, Kanal und Frequenz unverändert; Leistung und Pit gelten weiter.
- Leistung nach Gerät (`dev.kind()`), Index ist der Spektrum-Wert 0 bis 7: 1 RTC6705 `[1,1,1,1,2,2,2,2]`, 3 SmartAudio `[1,1,1,1,2,3,4,2]`, 4 Tramp `[1,1,1,2,3,4,5,3]`.
- `C-FIX(F-107)`: bei jedem anderen Gerät bleibt die Leistung unverändert.
- Pit nur setzen, wenn `dev.status()` einen Wert liefert und Bit 0 davon abweicht. no_std, kein `unwrap`, kein `panic`, kein Heap; `DEBUG_SET` entfällt.

## Tests
C: `CSrxl::new(SRXL, 4, …)` und `(SRXL, 3, …)`; Wort mit `fc.func::<extern "C" fn(u32)>("spektrumHandleVtxControl")(word)` übergeben, dann `fc.call("spektrumVtxControl")`. Einstellungen lesen mit `fc.pg(pgn)`, wobei `pgn` = `VtxSettingsConfig::PGN` (so wie andere Tests die Gruppe lesen; sonst `fc.field("vtxSettingsConfig.band")` und so weiter). Pit in C: `"vtx_tramp.c:trampConfPitMode"`. In Rust ein Testgerät, das `VtxDevice` erfüllt und den Pit-Modus merkt.
- Tramp und SmartAudio: alle 5 Bänder, 8 Kanäle, 8 Leistungen, Pit und Region 0 und 1 in zufälliger Reihenfolge; Einstellungen und Rückgabe (hat sich etwas geändert) gleich. Bei SmartAudio in C keinen Zustand setzen (Status fehlt)
- Dasselbe Wort zweimal, Wort ohne Kennung, `None`, 0
- Ohne C: Band 5 bis 7, Kanal 8 bis 15, Gerät MSP mit Leistung 3 bleibt bei 3, kein Gerät

## Nicht im Umfang
- Erkennen des Worts im Empfänger (T-1623)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-io --all-targets -- -D warnings` ohne Meldung
