+++
id = "T-020"
title = "C-Original als Vergleichsbibliothek"
status = "done"
layer = "infra"
depends = ["T-010"]
requirements = []
targets = []
paths = ["crates/bf-oracle/build.rs", "crates/bf-oracle/src", "crates/bf-oracle/c"]
context = [
  "ref/betaflight/src/main/common/crc.h",
  "ref/betaflight/src/main/common/streambuf.h:22-57",
  "ref/betaflight/src/main/common/typeconversion.h",
  "ref/betaflight/src/main/common/filter.h",
]

[[test]]
id = "T-020-T1"
level = "host"
command = 'cargo test -p bf-oracle'
measure = 'CRC-16/CCITT über "123456789" mit Startwert 0 aus dem C-Code'
expect = '0x31C3; 0 Abweichungen bei 1000 pt1FilterApply-Schritten gegen im Test ausgeschriebene Formel'
+++

# C-Original als Vergleichsbibliothek

## Ziel
Rust-Tests können Funktionen des C-Originals aufrufen und Ergebnisse direkt vergleichen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
// crates/bf-oracle/src/lib.rs: extern "C"-Deklarationen, Strukturen als #[repr(C)]
unsafe extern "C" {
    pub fn crc16_ccitt_update(crc: u16, data: *const core::ffi::c_void, length: u32) -> u16;
    pub fn pt1FilterApply(filter: *mut Pt1Filter, input: f32) -> f32;
    // … alle öffentlichen Funktionen aus crc.h, streambuf.h, typeconversion.h, filter.h
}
/// Kleiner Zufallsgenerator (xorshift32), immer gleiche Folge je Startwert.
pub struct Rng(u32);
impl Rng {
    pub fn new(seed: u32) -> Self;            // seed 0 wird zu 1
    pub fn next_u32(&mut self) -> u32;
    pub fn f32_range(&mut self, lo: f32, hi: f32) -> f32;
    pub fn bytes(&mut self, buf: &mut [u8]);
}
```

## Vorgaben
- `build.rs` mit `cc`; geprüfte Einstellungen: Include-Pfade `src/test/unit`, `src/main`, `src/main/target`; `UNIT_TEST` definiert; `-std=gnu17 -O2 -ffp-contract=off`; Warnungen aus; danach `cargo::rustc-link-lib=m`.
- Quelldateien: `common/{crc,streambuf,filter,maths,typeconversion}.c`.
- Wurzel des Originals: Umgebungsvariable `BF_REF`, sonst `<workspace>/ref/betaflight`. Fehlt der Ordner, bricht der Build mit klarer Meldung ab.
- Typgrössen beachten: `size_t` ist auf dem PC 64 Bit; Signaturen genau aus den Headern nehmen.
- Das C-Original wird nie verändert.

## Nicht im Umfang
- Vergleichstests der einzelnen Module
- printf (variable Argumente), Scheduler (T-230 nutzt Referenzdateien)

## Fertig wenn
- Test bestanden
- Alle Funktionen der vier Header sind deklariert
