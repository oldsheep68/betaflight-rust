# DShot an der Black Pill (STM32F411), 2026-12-31
Aufbau `bench-bp`, FX2 mit 24 MHz, je Betriebsart 3 Fenster zu 2,6 ms, 25 Prüfungen (`hil/dshot_modes.py`): Bitdauer, Anteil high, Prüfsummen, Gleichzeitigkeit.

| | 150 | 300 | 600 |
|---|---|---|---|
| Timer | bestanden | bestanden | bestanden |
| Timer, umgekehrt (Telemetrie) | bestanden | bestanden | bestanden |
| Burst | bestanden | bestanden | bestanden |
| Bitbang | bestanden | bestanden | bestanden |
| Bitbang, umgekehrt (Telemetrie) | bestanden | bestanden | bestanden |

Grösster Abstand der vier Paketanfänge: Timer 25, Burst 47, Bitbang 1 Abtastung zu 42 ns.

Erster Durchgang: PA9 (Motor 2) fiel mit Telemetrie nach jedem Paket auf low. Ursache: `synopsys-usb-otg` setzt GCCFG.VBUSBSEN, der Chip zieht PA9 dann auf Masse. C setzt nur NOVBUSSENS. Behoben in `crates/bf-hal-stm32/src/usb.rs`.

Nicht gemessen: Antwort eines Reglers, JHEF411, F405, Proshot.
