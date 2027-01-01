# T-370: Update mit der Betaflight App, JHEF405PRO, 2026-12-29
Durchgeführt vom Nutzer, Board direkt am PC, ohne Akku. Werte vom Nutzer gemeldet ("hat alles so geklappt"), keine Bildschirmfotos.

- Rust: `betaflight_2026.12.2_STM32F405.hex`, SHA-256 5bbfb6a09f451dffba14906207bc7948347293e0e112d54b9dedbd52a7c85ee9
- C: `c_JHEF405PRO.hex`, SHA-256 1e05f7bb81b77107f536bc8fd73e1beb843746edea7c8b8c222ca436d2f4225d

Start: C-Original mit `failsafe_delay` = 17 (`diff_vorher.txt`).

| | Schritt | Vollständiges Löschen | `failsafe_delay` |
|---|---|---|---|
| 1 | Rust flashen | aus | 17 |
| 2 | Wert ändern, `save`, neu verbinden | – | 23 |
| 3 | C-Original flashen | aus | 23 |
| 4 | Rust flashen | ein | 15 |

Abweichung vom Ablauf: Nach Schritt 3 wurde der Wert verglichen, nicht das ganze `diff all`. Den Vergleich aller Gruppen beim Wechsel zwischen C und Rust deckt T-360-H4 ab.

Erster Durchlauf: Nach Schritt 3 stand 15 statt 23, siehe `befund-pg-missing.md`. Vermutlich war beim ersten Flashen das vollständige Löschen eingeschaltet.

Danach: Sicherung mit 4.5.1 zurückgespielt, ganzer Flash gleich gelesen (`restore.log`), `diff all` bytegleich mit `T-005/diff_all.txt`.
