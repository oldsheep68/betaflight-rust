# Regeln für C nach Rust

Gelten für jede Aufgabe. Bei Widerspruch gewinnt die Aufgabe.

## Vorgehen
1. Verhalten übernehmen, nicht Stil. Gleiche Eingabe, gleiche Ausgabe, gleiche Reihenfolge.
2. Namen: `pt1FilterApply` wird `pt1_filter_apply` oder Methode `Pt1Filter::apply`. Konstanten behalten ihren Namen.
3. Über jede Funktion: `/// C: src/main/common/filter.c:74`
4. Kommentare übernehmen, wenn sie ein Warum erklären.
5. Fällt ein C-Fehler auf: nicht still ändern. Im Bericht unter "C-Funde" melden. Bekannte Funde stehen in `spec/c-findings.md`.

## Übersetzungstabelle
| C | Rust |
|---|---|
| `static` Variable im Modul | Feld einer Struktur `XxxState`, die der Aufrufer besitzt |
| `static` Variable in Funktion | Feld derselben Struktur |
| `xxxConfig()->feld` | Parameter `cfg: &XxxConfig` |
| `#ifdef USE_X` | `#[cfg(feature = "USE_X")]`, Name unverändert |
| `NULL`-Zeiger | `Option` |
| Zeiger plus Länge | Slice |
| Funktionszeiger | `fn`-Zeiger oder Trait, kein `Box` |
| `union` | `enum`, bei Speicherabbildern Lesefunktionen auf `[u8]` |
| `uint8_t a; a += 1` mit Überlauf | `wrapping_add` |
| Zeitdifferenz `cmpTimeUs(a, b)` | `a.wrapping_sub(b) as i32` |
| `x / y` ganzzahlig, `y` kann 0 sein | `checked_div(y).unwrap_or(0)` |
| `(uint8_t)f` aus `float` | `f as u8` (sättigt; in C undefiniert) |
| `lrintf(x)` | `libm::rintf(x) as i32` |
| `constrain(a, lo, hi)` | `a.clamp(lo, hi)`, nur wenn `lo <= hi` sicher ist |
| `MIN`, `MAX` bei `float` | `if a < b { a } else { b }`, nicht `f32::min` (NaN-Verhalten) |
| `memcpy` in Struktur | `copy_from_slice`, Felder mit `from_le_bytes` |
| `ATOMIC_BLOCK(prio)` | `hal::with_basepri(prio, || …)` |
| `FAST_CODE` | `#[link_section = ".fast_code"]` nur, wo die Aufgabe es verlangt |

## Zahlen
- `f32` überall, wo C `float` benutzt. Nie `f64`.
- Reihenfolge und Klammerung der Rechenoperationen genau übernehmen, kein `mul_add`. Dann sind Ergebnisse auf dem PC bitgleich zum C-Vergleichscode.
- `sinf`, `expf` und ähnliche über `libm`. Dort gilt eine relative Abweichung bis 1e-5.

## Verboten
- `unwrap()`, `expect()`, `panic!`, `unreachable!` ausserhalb von Tests
- Indexzugriff `a[i]` mit Werten von aussen; stattdessen `get(i)`
- `unsafe` ausserhalb von `bf-hal-*`, `bf-fw-stm32`, `firmware` und `bf-oracle`; dort immer mit `// SAFETY:`
- `static mut`, Heap, `Box`, `Vec`, `String` in Firmware-Crates
- `format!`; Text geht über `core::fmt::Write`
- neue Abhängigkeiten, die nicht in der Aufgabe stehen
- `todo!()` oder unfertige Zweige

## Hardware am PC: nicht anfassen
Am PC hängen fremde Boards. Führe nie `st-flash`, `st-info`, `openocd`, `probe-rs`, `cargo flash`, `cargo embed` oder `dfu-util` aus und öffne kein `/dev/ttyACM*`. Skripte unter `hil/` nur mit `--dry-run`, `--help` oder über ihre Tests mit Attrappen starten. Hardwaretests führt der Nutzer aus.

## Kopf jeder Datei
```rust
// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/….c
```

## Prüfbefehle
```bash
cargo fmt --all -- --check
cargo clippy -p <crate> --all-targets -- -D warnings
cargo test -p <crate>
```

## Vergleichstest gegen C
`bf-oracle` übersetzt ausgewählte C-Dateien des Originals für den PC. Muster:
```rust
#[test]
fn matches_c() {
    let mut rng = bf_oracle::Rng::new(1);
    for _ in 0..100_000 {
        let x = rng.f32_range(-2000.0, 2000.0);
        assert_eq!(rust_fn(x).to_bits(), unsafe { bf_oracle::rustFn(x) }.to_bits());
    }
}
```
