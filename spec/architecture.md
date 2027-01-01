# Architektur

## Crates und Abhängigkeiten
Pfeilrichtung: oben hängt von unten ab.

| Crate | Pfad | Inhalt | std |
|---|---|---|---|
| `firmware` | `firmware/<mcu>/` | Startcode, Speicherlayout, Zusammenbau je MCU-Familie | nein |
| `bf-fw-stm32` | `crates/bf-fw-stm32` | Startablauf, Absturzzähler, Kennungsdaten für alle STM32 | nein |
| `bf-sitl` | `crates/bf-sitl` | Simulator mit TCP-Ports 5761 ff. | ja |
| `bf-hal-<familie>` | `crates/bf-hal-*` | Register, DMA, IRQ, USB | nein |
| `bf-core` | `crates/bf-core` | Scheduler, Tasks, Scharfschalten, Ablaufsteuerung | nein |
| `bf-cli`, `bf-msp`, `bf-io` | `crates/…` | Bedienung, OSD, Telemetrie, Blackbox | nein |
| `bf-flight`, `bf-sensors`, `bf-rx`, `bf-drivers` | `crates/…` | Regelung, Sensoren, Empfänger, Bausteintreiber | nein |
| `bf-config` | `crates/bf-config` | Parametergruppen, EEPROM, Features | nein |
| `bf-common` | `crates/bf-common` | CRC, Puffer, Filter, Mathematik | nein |
| `bf-hal-api` | `crates/bf-hal-api` | Traits zwischen Logik und Hardware | nein |
| `bf-oracle` | `crates/bf-oracle` | C-Original für Vergleichstests, nur `dev-dependency` | ja |
| `bf-oracle-fc` | `crates/bf-oracle-fc` | vollständiger C-Flugcode als Bibliothek je Testinstanz, siehe `oracle-fc.md`; nur `dev-dependency` | ja |
| `xtask` | `xtask/` | Build je Board, Hex/UF2/EXST, Codegenerierung | ja |

Alle Crates ausser `firmware`, `bf-hal-*` laufen und testen auf dem PC.

## Nebenläufigkeit
Modell: **der kooperative Betaflight-Scheduler, nach Rust portiert.** Kein Embassy, kein RTIC.

Begründung: Gyro-Kopplung, Prioritätsalterung und Task-Statistik sind Teil des sichtbaren Verhaltens (`tasks`, `status`, Blackbox-Debug) und des Flugverhaltens. Ein anderes Modell wäre eine Neuentwicklung.

| Ebene | Inhalt | Priorität (F4: 2 Bit Haupt-, 2 Bit Unterpriorität) |
|---|---|---|
| Interrupt | Gyro-EXTI | 0/0, höchste |
| Interrupt | UART, Timer, WS2811-DMA | 1/x |
| Interrupt | DShot-DMA | 2/1 |
| Interrupt | Empfänger-EXTI | 3/15 |
| Hauptschleife | GYRO, FILTER, PID mit Vorrang, danach Tasks nach dynamischer Priorität | - |

Quelle: `src/main/drivers/nvic.h`. Daten zwischen Interrupt und Hauptschleife nur über Atomics oder SPSC-Puffer.

## Zustand statt globaler Variablen
Das C-Original nutzt viele globale Variablen. In Rust:

```rust
pub struct Fc<H: Hal> {
    pub cfg: Config,      // alle Parametergruppen, erzeugt aus contracts/pg
    pub sh: Shared,       // gemeinsam gelesene Werte: Flags, rcCommand, Lage, Batterie
    pub hw: H,            // Hardware
    pub sched: Scheduler,
    // je Modul ein Zustand: pub pid: PidState, pub osd: OsdState, …
}
```

Modulfunktionen erhalten nur, was sie brauchen: `fn update(&mut self, cfg: &GyroConfig, sh: &mut Shared, now_us: u32)`. Tasks sind Funktionszeiger `fn(&mut Fc<H>, u32)`. Eine Instanz liegt in einem `static`-Speicherplatz, den `main` einmalig als `&'static mut` bezieht.

`Shared` wächst nur über eigene Aufgaben der Schicht `api`.

## Parametergruppen und EEPROM
- `xtask gen-pg` erzeugt aus `contracts/pg/*.toml` je Gruppe eine `#[repr(C)]`-Struktur mit ausdrücklichen Füllbytes `_pad…: [u8; n]` und prüft Grösse und Feldoffsets zur Übersetzungszeit.
- Enum-Felder werden als `u8`/`u16` gespeichert, dazu ein Rust-`enum` mit `try_from`. Ungültige Bytes aus dem Flash sind dadurch kein undefiniertes Verhalten.
- **Verlustfreie Übergangszeit:** Solange Gruppen noch nicht portiert sind, behält Rust deren Datensätze aus dem Flash unverändert und schreibt sie wieder zurück. So bleibt die Konfiguration beim Wechsel zwischen C und Rust erhalten.
- Die Verträge stammen vom generischen F405-Build (98 Gruppen, 699 CLI-Werte). `pg_ids.h` kennt 143 IDs; Gruppen, die dort nicht enthalten sind, werden vor ihrem Meilenstein mit `tools/extract_elf.py` aus einem passenden Build ergänzt.

- **Standardwerte aus Tabellen (D-13):** Die 49 C-Reset-Funktionen werden nicht einzeln portiert. Eine Grundtabelle mit den Bytes aller Gruppen stammt aus dem C-Original, dazu je Board eine Liste von Änderungen, die `xtask gen-board` aus `config.h` berechnet (`contracts/defaults/`). Fehlt beim Start eine Gruppe im Flash, kommen ihre Standardwerte aus diesen Tabellen; vorhandene Datensätze bleiben. Damit ist das Abbild immer vollständig, und das C-Original setzt beim Wechsel zurück nichts mehr zurück (`fc/init.c:422`). Laufzeitwerte wie erkannte Sensoren trägt später der jeweilige Treiber ein.

## Funktionsauswahl und Build
`cargo xtask build --board <BOARD> [--options "USE_GPS USE_OSD …"]`
1. liest `ref/betaflight/src/config/configs/<BOARD>/config.h`, bestimmt MCU, Pins, Treiber,
2. übersetzt `USE_…` in Cargo-Features gleichen Namens,
3. baut, prüft Belegung gegen `plan/mcus.toml`, schreibt `.hex`, `.uf2` oder EXST-Abbild.

Passt die Auswahl nicht, bricht der Build ab und nennt die Belegung je Bereich. Welche Optionen entfallen, entscheidet der Nutzer. Release-Profil: `opt-level = "s"`, `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`; Regelpfad einzeln auf `opt-level = 3`.

## Datenflüsse und Mechanismen (STM32F405)
| Fluss | Rate | Latenz max. | Mechanismus | Begründung | Phase |
|---|---|---|---|---|---|
| USB-CDC | bis 64 B je Paket | 10 ms | OTG_FS-Interrupt, Ringpuffer | wie Original | M1 |
| Konfiguration schreiben | selten | - | CPU, wortweise, Interrupts erlaubt | nur unscharf | M1 |
| Zeitbasis | 1 kHz | - | SysTick plus DWT-Zykluszähler | wie Original | M1 |
| Gyro lesen | bis 8 kHz | eine Gyro-Periode | EXTI, SPI mit DMA | Abtastung am Sensor ausgerichtet | M2 |
| DShot | bis 8 kHz | < 1 Regelzyklus | Timer plus DMA oder Bitbang auf GPIO | Bitzeit 1,67 µs bei DShot600 | M2 |
| DShot-Rückkanal | bis 8 kHz | - | DMA-Abtastung des Pins | Auswertung im nächsten Zyklus | M2 |
| Serieller Empfänger | bis 420 kBaud | 1 ms | UART, DMA oder RX-Interrupt je Port | wie Original | M2 |
| Batteriespannung, Strom | 50 bis 200 Hz | 20 ms | ADC mit DMA zirkulär | keine CPU-Last | M2 |
| OSD | 12 bis 60 Hz | 1 Bild | SPI mit DMA | grosse Blöcke | M3 |
| Blackbox | bis Regelrate | Pufferzeit | SPI-Flash oder SDIO mit DMA | darf Regelung nicht aufhalten | M3 |
| LED-Streifen | 10 bis 120 Hz | - | Timer plus DMA | festes Bitmuster | M3 |

Komparatoren benutzt Betaflight nicht. DMA- und Timerzuordnung ist pro Board verschieden und kommt aus dessen `config.h` samt `dma_reqmap_mcu.c`; sie wird in M2 je Board geprüft.

## Fähigkeiten je Familie
| Familie | Register | Programmierung | Meilenstein | Besonderheit |
|---|---|---|---|---|
| STM32F4/F7/G4/H5/H7/C5/N6 | `stm32-metapac` | reines Rust | M1 (F405), sonst M4 | F405: CCM nicht per DMA erreichbar; F7/H7/N6: Datencache; H730/H750: EXST-Abbild |
| AT32F435 | eigene Registerliste `bf-hal-at32/src/regs.rs` hinter `Mmio`; `at32f4xx-pac` nur für die Vektortabelle | reines Rust | M5, Grundlage ab T-655 | SPI, EXINT, USB-Puffer und Zeitbasis kommen aus `bf-hal-stm32` (gleiche Bits); RAM 128 KiB, User System Data bleibt unberührt |
| RP2350 | `rp235x-pac` | reines Rust | M5 | UF2, PIO für DShot |
| APM32, GD32, CH32H4, UM32, X32 | Hersteller-SDK | C per FFI | M6 | CH32H4 ist RISC-V, Startcode in Rust |
| ESP32, S3, C5, P4 | ESP-IDF | C per FFI | M7 | Xtensa braucht eigene Toolchain |

Welche Crates die Chips C5 und N6 vollständig abdecken, klärt je eine Untersuchungsaufgabe zu Beginn von M4.

## Budgets F405
- Flash: Code 992 KiB ab `0x08008000`; C-Original belegt 651 KB. Pilot höchstens 200 KiB.
- RAM: 128 KiB, dazu 64 KiB CCM für Stack und schnelle Daten. C-Original: 107 524 B RAM, 13 428 B CCM.
- Konfiguration: 4166 B Nutzdaten plus 6 B je Gruppe plus 6 B Rahmen = 4760 B von 16 KiB.

## Entscheidungen
| ID | Entscheidung | Alternativen | Grund |
|---|---|---|---|
| D-01 | Scheduler portieren | Embassy, RTIC | sichtbares und zeitliches Verhalten |
| D-02 | Vergleichstests gegen C-Code auf dem PC | nur eigene Testwerte | Vorversuch: 100 000 Filterschritte bitgleich |
| D-03 | Zustand in `Fc`, kein `static mut` | globale Zellen | prüfbar, auf dem PC mehrfach instanziierbar |
| D-04 | Verträge aus der ELF statt von Hand | Abschreiben aus Headern | ARM-Layout mit kurzen Enums, exakt |
| D-05 | USB mit `synopsys-usb-otg` und `usb-device` | Port der ST-Bibliothek | reines Rust, für F4/F7/H7 |
| D-06 | Nicht portierte Gruppen unverändert erhalten | mit Standardwerten überschreiben | kein Konfigurationsverlust |
| D-07 | Pilot auf STM32F405 | F446 | F446 nicht greifbar; F405 vorhanden, 180 Boards, Flash-Reserve |
| D-08 | SITL in Rust als erstes lauffähiges Programm | gleich auf Hardware | App und CLI ohne Risiko prüfbar |
| D-09 | `cortex-m-rt` mit `_stext = 0x08008000` | eigenes Linkerskript | Vorversuch: gleiche Flash-Bereiche wie das offizielle Hex |
| D-10 | Black Pill (STM32F411) als erste echte Hardware, danach der F405-Flugcontroller | direkt auf dem Flugcontroller | gleicher Flash-Controller, USB-Kern und Bootloader wie F405; kein Produkt, das kaputtgehen kann |
| D-11 | Gemeinsamer Startablauf in `bf-fw-stm32`, je MCU nur `main.rs`, `board.rs`, `memory.x` | Kopie je MCU | was auf der Black Pill geprüft ist, läuft unverändert auf dem F405 |
| D-12 | Black-Pill-Firmware benutzt die Parameterverträge des F405 | eigene F411-Verträge | F411 hat 85 statt 98 Gruppen, 5 weitere mit anderer Länge oder anderem Aufbau; eigene Verträge folgen mit M4. **Folge:** Konfigurationen von C und Rust sind auf der Black Pill nicht austauschbar, beim Wechsel vollständig löschen |
| D-13 | Standardwerte als Grundtabelle plus Änderungen je Board | 49 Reset-Funktionen einzeln portieren | am JHEF405PRO bis auf sieben Laufzeitbytes gleich dem C-Abbild; für alle 180 F405-Boards auswertbar |
| D-14 | SPI-DMA des Gyros auf dem F405 fest auf DMA2 Strom 2 und 3 | C-Vorgabe Strom 0 und 3 | Strom 0 gehört auf dem JHEF405PRO dem ADC |
| D-15 | Gyro-Rohdaten nur übernehmen, wenn während des Kopierens kein neuer Lesevorgang begann | ungeschützt kopieren wie C | keine gemischten Messwerte |
| D-16 | Der ganze C-Flugcode läuft als Bibliothek im Test, jede Instanz mit eigenem Zustand | einzelne C-Funktionen herauslösen | Vergleich über ganze Flüge, auch der C-`static`-Werte |
| D-17 | Flugteile teilen Werte nur über `Shared`; Konfiguration wird je Aufruf übergeben | globale Zellen | jede Funktion allein prüfbar |
| D-18 | Empfänger sind reine Decoder ohne Hardwarezugriff | Port samt UART | auf dem PC mit Zufallsbytes prüfbar |
| D-19 | NaN wird vor der Motorausgabe zum Ruhewert | wie C durchreichen | C kann NaN an alle Motoren geben (F-017) |
| D-20 | Der STM32G4 bekommt ein eigenes Crate `bf-hal-g4` hinter `Mmio`; `stm32-metapac` nur für Vektortabelle und Interruptnummern | Chip-Feature in `bf-hal-stm32` | fast alles am PC prüfbar, F405 bleibt unberührt | `Mmio` liegt in `bf-hal-stm32` |
| D-21 | USB des STM32G4 über `stm32-usbd` 0.8 (MIT) | eigener Treiber | anderer USB-Block als F405; `usb-device` und die Puffer bleiben gleich | neue Abhängigkeit, Beleg erst am Board |
| D-22 | Ein gemeinsames `bf-fw-stm32` für F4 und G4; die Chipunterschiede stehen in `hal.rs`, `adc_g4.rs`, `motor_setup_g4.rs`, `motor_hw_g4.rs` und `adc_hw_g4.rs` | eigenes Startcrate für den G4 | Hauptschleife, Gyro, UART und CLI gibt es nur einmal | F4 und G4 müssen bei Änderungen beide gebaut werden |
| D-23 | DShot auf dem G4 immer über die GPIO-Ports, auch bei `dshot_bitbang = OFF` | Ausgabe über die Timerkanäle wie C bei OFF | auf den Whoops liegen die Motoren so, dass der Portweg immer geht; ein Treiber statt zwei | analoge Protokolle und Proshot werden auf dem G4 abgelehnt |
| D-22 | Serielle Schnittstellen des F405 mit Interrupt je Byte, `dma UART_TX/RX` ohne Wirkung | DMA wahlweise wie C | die Vorgabe von C ist auch ohne DMA; bis 1,87 MBaud am Board geprüft |
