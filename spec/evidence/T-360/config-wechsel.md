# Wechsel der Konfiguration zwischen C und Rust auf dem JHEF405PRO, 2026-12-29
Jeweils ohne vollständiges Löschen geflasht, Werte über die CLI gelesen.

| Geschrieben von | Werte `failsafe_delay` / `small_angle` | Gelesen von | Ergebnis |
|---|---|---|---|
| C-Original | 23 / 30 | Rust | 23 / 30 |
| Rust | 31 / 42 | C-Original | 31 / 42 |

`config reset: VERSION 177` im C-Original stammt vom Wechsel weg von 4.5.1; der Grund wird mitgespeichert.
Abbild nach dem Speichern in Rust: `config-rust-31-42.bin`.
