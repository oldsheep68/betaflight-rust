# C-Vergleich mit `bf-oracle-fc`

Der vollständige C-Flugcode als Bibliothek. Jedes `Fc` hat eigenen Zustand. Nur in `tests/*.rs` benutzen, nicht ändern.

```rust
use bf_oracle_fc::{flight::*, Fc};
use bf_config::gen_pg::PidProfiles;

#[test]
fn matches_c() {
    let mut cfg = test_config();                    // Config: JHEF405PRO, CRSF an UART1, AUX1 = ARM
    cfg.get_at_mut::<PidProfiles>(0).pid_0_P = 77;  // Gruppe mit Profilen: get_at(i); sonst cfg.get::<RxConfig>()
    let fc = Fc::new();
    fc.boot(&cfg);                                  // danach validierte Konfiguration und eingerichtete Module
    // Aufrufen: auch C-`static`. `float` = f32, `bool` = bool, `int` = i32, `timeUs_t` = u32, Enum = u8.
    let f = unsafe { fc.func::<extern "C" fn(i32, f32, f32) -> f32>("applyActualRates") };
    fc.write("rcCommand", [0.1f32, 0.0, 0.0, 0.5]); // globale oder modulinterne Variable, Typ exakt wie in C
    fc.call("updateRcCommands");                    // void f(void)
    assert_eq!(fc.read::<[f32; 4]>("rcCommand")[0].to_bits(), 0.1f32.to_bits());
    fc.set_field("gyro.gyroADCf[1]", 12.5);         // Felder von pidRuntime, mixerRuntime, gyro, acc, pidData, rMat
    let sum = fc.field("pidData[0].Sum") as f32;    // f64 trägt jeden f32 genau
    fc.set_time(2_000_000);                         // micros(); läuft sonst nicht weiter
}
```

- Zeiger auf Konfiguration: `fc.func::<extern "C" fn() -> *const u8>(…)` ist selten nötig. `currentPidProfile` ist eine Variable (`fc.read::<*mut c_void>("currentPidProfile")`).
- Name mehrfach vergeben: Datei voranstellen, `"sbus.c:sbusFrameStatus"`. `static` in einer Funktion: `"previousThrottle"`.
- `blackbox/blackbox.c` ist als einzige Datei ohne `UNIT_TEST` übersetzt: Dort sind alle Namen `static`, also `"blackbox.c:…"`.
- C liest `rcCommand`, `rcData`, `armingFlags` (u8), `flightModeFlags` (u16), `rcModeActivationMask` (u64) direkt aus Variablen.
- Zufall: `bf_oracle::Rng::new(1)` mit `f32_range(a, b)`, `next_u32()`.
- Vergleich: `to_bits()` gleich. Nur wo `sinf`, `powf`, `expf` oder `sqrtf`-Ketten von libm beteiligt sind, relativ 1e-5.
- `fc.boot` dauert rund 5 ms; für viele Konfigurationen je ein neues `Fc`, für viele Eingaben dasselbe.
- Prüft ein Test eine Folge von Schritten, muss er vor dem Vergleich zeigen, dass der geprüfte Zweig vorkommt (Zähler je Zweig > 0).
