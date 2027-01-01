# Boardvorgaben: Werte aus dem C-Original statt Makroregeln

Stand 1.1.2027. `gen-board` übersah viele Makros aus `config.h` (gefunden am BETAFPVF405: `DEFAULT_BARO_DEVICE`). Beispiele mit
Zahl der Boards: `GYRO_2_SPI_INSTANCE` 159 (alle Chips; F405 nur 11, F411 keines), `DEFAULT_PID_PROCESS_DENOM` 52, `DEFAULT_RX_FEATURE` 41, `RX_SPI_…` 28, `MAG_ALIGN` 18.

Statt die Makros nachzubauen, kommen die Werte jetzt aus der C-Firmware des jeweiligen Boards:

1. `spec/tools/c_defaults_boards.sh <python mit unicorn> <ziel> <BOARD>…` baut C und führt `pgResetAll` im Emulator aus
   (rund 25 s je Board).
2. `cargo xtask gen-board <BOARD> --from <ziel>/<BOARD>.txt` legt `contracts/defaults/boards/<BOARD>.txt` ab und erzeugt die
   Board-Datei.
3. `gen-board <BOARD> --dump` und `compare_defaults.py` vergleichen beide Seiten.

Nachweis: JHEF405PRO und BETAFPVF405 stimmen in allen Gruppen Byte für Byte mit C überein. Die Makroregeln liefern nur noch
Gruppen, die C auf dem Board nicht einbaut, und gelten mit Warnung für Boards ohne gespeicherte Werte.

**Alle 257 F405- und F411-Boards** sind so ausgelesen und verglichen (`--store` legt nur die Werte ab, ohne Rust-Datei): In jeder
Gruppe, die C und Port gleich lang führen, stimmt jedes Byte. 115 Boards stimmen ganz. Übrig bleiben Gruppen mit anderem Aufbau:

| Gruppe | Boards | Folge |
|---|---|---|
| `mixerConfig` C 6, Port 16 Bytes | 77 (F411) | nur das Ende fehlt, Anfang wird übernommen |
| `telemetryConfig` 52/56, `osdElementConfig` 176/178 | 77 (F411) | nur das Ende fehlt, wird beim Laden richtig gelesen |
| `osdConfig` 120/124 | 77 (F411) | zwei Bytes fehlen in der Mitte; beim Laden berücksichtigt (siehe unten) |
| 522 Kamerasteuerung | 63 | nicht portiert |
| `gyroDeviceConfig` zwei Einträge | 11 (F405) | siehe unten |
| 570, 571, `posHoldConfig`, `gpsRescueConfig` | 5 bis 6 | Flügelboards, siehe unten |
| 532 SDIO | 2 (DARWINF411, FLOWBOXV2) | nicht portiert |
| `serialPinConfig` 22/18 | 1 (MATEKF411WTE) | Original hat dort Softserial; Aufbau im Port zu kurz, Board so nicht freigeben |

**Umstieg vom Original ohne Löschen der Konfiguration:** Adresse, Kennung und Gruppenversionen sind gleich, der Port übernimmt
also die gespeicherte Konfiguration. Auf dem F411 rutschten dabei in `osdConfig` `arming_logo`, `osd_uart`, `osd_custom_text_uart`
und `osd_custom_text_baud` um zwei Bytes. Behoben in `bf-config/src/pg.rs`, Test `tests/f411_layout.rs`.
**Offen, Rückweg:** Der Port speichert die lange Fassung. Das Original liest danach auf dem F411 genau diese vier Werte falsch;
nach dem Zurückflashen dort also OSD-Werte neu setzen oder mit `diff all` sichern und zurückspielen.

**Offen: mehrere Gyros.** `gyroDeviceConfig` ist in C ein Feld mit einem Eintrag je möglichem Gyro (159 Boards aller Chips haben zwei: F405 11, F411 0, F745 12, H743 47, AT32F435G 1). Der
Port kennt einen; die Werte der übrigen stehen als Kommentar in `contracts/defaults/boards/<BOARD>.txt`. Vor der Freigabe
solcher Boards braucht es den längeren Aufbau, `gyro_enabled_bitmask` und die Mittelung mehrerer Gyros.
**Offen: Flügelboards** (`USE_WING`): `autopilotConfig`, `posHoldConfig`, `altHoldConfig`, `gpsRescueConfig` haben dort einen
anderen Aufbau und sind nicht portiert.
