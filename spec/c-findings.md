# Fehler im C-Original

Funde in Betaflight 2026.12.2 (Commit `f2dcc029b`), die bei der Analyse aufgefallen sind. Die Liste wächst während des Ports: Jeder Implementierer meldet Funde, der Koordinator trägt sie hier ein.

**Vorgabe:** beheben, ausser ein Werkzeug, ein Protokoll oder das Flugverhalten hängt davon ab. Dann exakt nachbilden und im Rust-Code mit `// C-COMPAT(F-nnn)` markieren.

**Beleg:** *Laufzeit* = mit UBSan/ASan in einer SITL-Variante ausgelöst. *Quelltext* = durch Lesen gefunden, nicht ausgelöst.

| ID | Ort | Schwere | Beleg | Rust-Vorgabe |
|---|---|---|---|---|
| F-001 | `msp/msp.c:4214` | mittel | Laufzeit | beheben |
| F-002 | `scheduler/scheduler.c:617` | mittel für Rust | Laufzeit | beheben |
| F-003 | `STM32/startup/system_stm32f4xx.c:469` | mittel | Quelltext | beheben |
| F-004 | `SIMULATOR/sitl.c:549`, `lib/main/dyad` | nur SITL | Laufzeit | entfällt durch neue Umsetzung |
| F-005 | `flight/pid_init.c:64` | gering | Laufzeit | beheben |
| F-006 | `flight/pid_init.c:569` | gering | Laufzeit | nachbilden, unschädlich |
| F-007 | `cli/cli.c:718-790` | gering | Quelltext | nachbilden |
| F-008 | `common/typeconversion.c:157` | gering | Quelltext | beheben |
| F-009 | `common/bitarray.c:29`, `common/streambuf.c:123` | gering | Laufzeit | entfällt in Rust |
| F-010 | `SIMULATOR/sitl.c:805` | nur SITL | Laufzeit | beheben |
| F-012 | `scheduler/scheduler.c:602` | gering | Laufzeit | beheben |
| F-013 | `STM32/startup/system_stm32f4xx.c:809` | mittel | Quelltext | beheben |
| F-014 | `STM32/startup/system_stm32f4xx.c:726` | gering | Quelltext | beheben |
| F-015 | `common/stm32/bus_spi_hw.c:166` | mittel, nur F411 | Quelltext | beheben |
| F-016 | `drivers/dshot_command.c` (`dshotCommandWrite`) | gering | Quelltext | nachbilden |
| F-017 | `fc/rc.c` (`applyQuickRates`) | gering, Folge schwer | Laufzeit | beheben |
| F-018 | `flight/mixer.c:590` | keine Wirkung gefunden | Quelltext | nachbilden |
| F-019 | `cli/cli.c` (`printTimerDmaopt`) | mittel | Quelltext | beheben |
| F-020 | `cli/cli.c` (`cliResource`, `cliDmaopt`) | gering | Quelltext | beheben |
| F-021 | `rx/ghst.c:285` | hoch | Laufzeit | beheben |
| F-022 | `config/config.c:449` | gering | Laufzeit | nachbilden |
| F-023 | `AT32/startup/at32f435_437_clock.c:71` | mittel | Quelltext | beheben |
| F-024 | `STM32/startup/system_stm32g4xx.c:201` | mittel | Quelltext | beheben |
| F-025 | `STM32/startup/system_stm32g4xx.c:298` | gering | Quelltext | beheben |
| F-026 | `STM32/link/stm32_flash_g474.ld:17` | mittel | Quelltext | beheben |
| F-027 | `common/stm32/config_flash.c:606` | hoch | Quelltext | beheben |
| F-028 | `STM32/startup/system_stm32g4xx.c:473` | gering | Quelltext | beheben |
| F-029 | `common/stm32/bus_spi_hw.c:217` | gering | Quelltext | beheben |
| F-030 | `STM32/system_stm32g4xx.c:127` | gering | Quelltext | beheben |
| F-031 | `STM32/bus_spi_ll.c:79` | gering | Quelltext | beheben |
| F-032 | `STM32/bus_spi_ll.c:826` | gering | Quelltext | beheben |
| F-033 | `lib/main/STM32G4`, `PCD_EP_ISR_Handler` | offen | Quelltext | beheben |
| F-034 | `drivers/barometer/barometer_bmp388.c:389` | hoch | Laufzeit | beheben |
| F-035 | `drivers/barometer/barometer_lps22df.c:375` | mittel | Laufzeit | beheben |
| F-036 | `drivers/barometer/barometer_lps.c:252` | mittel | Quelltext | beheben |
| F-037 | `drivers/barometer/barometer_qmp6988.c:190` | mittel | Quelltext | beheben |
| F-038 | `drivers/barometer/barometer_qmp6988.c:359` | gering | Quelltext | beheben |
| F-039 | `drivers/barometer/barometer_2smpb_02b.c:146` | mittel | Quelltext | beheben |
| F-040 | `drivers/barometer/barometer_dps310.c:410` | gering | Quelltext | beheben |
| F-041 | `drivers/compass/compass_ist8310.c:164` | gering | Laufzeit | nachbilden |
| F-042 | `drivers/compass/compass_ak8975.c:82` | gering | Quelltext | beheben |
| F-043 | `telemetry/ghst.c:349` | gering | Quelltext | beheben |
| F-044 | `telemetry/ghst.c:177` | gering | Quelltext | nachbilden |
| F-045 | `telemetry/hott.c:184` | hoch | Laufzeit | beheben |
| F-046 | `telemetry/frsky_hub.c:184` | gering | Laufzeit | beheben |
| F-047 | `telemetry/frsky_hub.c:405` | mittel | Laufzeit | beheben |
| F-048 | `telemetry/smartport.c:560` | gering | Quelltext | beheben |
| F-049 | `STM32/bus_i2c_stm32f4xx.c:336` | mittel | Quelltext | beheben |
| F-050 | `STM32/bus_i2c_stm32f4xx.c:447` | hoch | Quelltext | beheben |
| F-051 | `STM32/bus_i2c_stm32f4xx.c:372` | mittel | Modell | beheben |
| F-052 | `drivers/barometer/barometer_bmp085.c:361` | gering | Laufzeit | beheben |
| F-053 | `drivers/barometer/barometer_bmp085.c:229` | gering | Laufzeit | beheben |
| F-054 | `drivers/barometer/barometer_lps.c:235` | gering | Quelltext | beheben |
| F-055 | `drivers/compass/compass_qmc5883.c:306` | gering | Quelltext | beheben |
| F-056 | `drivers/compass/compass_lis3mdl.c:135` | gering | Quelltext | nachbilden |
| F-057 | `drivers/flash/flash_m25p16.c:254` | mittel | Quelltext | beheben |
| F-058 | `drivers/flash/flash.c:543` | mittel | Laufzeit | beheben |
| F-059 | `drivers/flash/flash_w25m.c:198` | hoch | Laufzeit | beheben |
| F-060 | `drivers/max7456.c:440` | mittel | Quelltext | beheben |
| F-061 | `fc/rc_adjustments.c:698` | mittel | Quelltext | beheben |
| F-062 | `fc/rc_adjustments.c:606` | gering | Quelltext | beheben |
| F-063 | `cli/cli.c:8563` | gering | Laufzeit | nachbilden |
| F-064 | `io/gps.c:1949` | mittel | Laufzeit | beheben |
| F-065 | `io/gps.c:2771` | mittel | Laufzeit | beheben |
| F-066 | `io/gps.c:1827` | gering | Quelltext | beheben |
| F-067 | `io/gps.c:2043` | gering | Quelltext | beheben |
| F-068 | `io/gps.c:3047` | gering | Quelltext | nachbilden |
| F-069 | `io/gps.c:1012` | mittel | Laufzeit | beheben |
| F-070 | `io/gps.c:1039` | hoch | Laufzeit | beheben |
| F-071 | `io/vtx_control.c:80` | gering | Laufzeit | beheben |
| F-072 | `telemetry/ibus_shared.c:494` | gering | Quelltext | beheben |
| F-073 | `drivers/max7456.c:695` | mittel | Laufzeit | beheben |
| F-011 | `config/config_eeprom.c:339` | gering | Quelltext | beheben |

## F-001: Überlauf bei der Geschwindigkeit in MSP2_SENSOR_GPS
**Was:** `sqrtf((north * north) + (east * east))` rechnet in `int32_t`. Ab 46341 cm/s je Achse, oder bei Summen über 2^31, läuft die Rechnung über. Eine negative Summe ergibt NaN, die Umwandlung nach `uint16_t` ist dann undefiniert.
**Auslöser:** Eine MSP-Nachricht mit grossen Geschwindigkeiten. Im Fuzz-Test mit zufälligem Inhalt eingetreten, im normalen Flug nicht zu erwarten.
**Wirkung:** Beliebiger Wert in `gpsSol.groundSpeed`, der in Navigation und Failsafe-Rettung eingeht.
**Rust:** In `f32` rechnen, Ergebnis auf `0..=65535` begrenzen. Für gültige Eingaben identisch.

## F-002: Division durch null in der Scheduler-Statistik
**Was:** `lateTaskPercentage = 1000 * lateTaskCount / taskCount;` ohne Prüfung auf `taskCount == 0`. `schedulerInit()` setzt `nextTimingCycles` auf den Startzeitpunkt, die Auswertung kann daher schon im ersten Gyro-Durchlauf eintreten, bevor ein Task gezählt wurde.
**Beleg:** Der unveränderte `scheduler.c`, mit `USE_LATE_TASK_STATISTICS` und simulierter Zeit auf dem PC ausgeführt, bricht mit Division durch null ab (`spec/oracle/scheduler/`). Der Schalter ist auf den STM32-Zielen gesetzt, in SITL nicht. Darum fiel der Fehler dort nie auf.
**Wirkung in C:** Undefiniert. Cortex-M liefert ohne gesetztes `DIV_0_TRP` den Wert 0 und läuft weiter; im Quelltext wird das Bit nirgends gesetzt. RISC-V liefert lauter Einsen.
**Wirkung in Rust:** Ganzzahldivision durch null löst einen **Panic** aus, hier im Echtzeitpfad.
**Rust:** `checked_div(...).unwrap_or(0)`. Entspricht dem beobachteten Verhalten auf Cortex-M.

## F-003: Ungültige PLL-Einstellung bei unbekannter Übertaktungsstufe
**Was:** `SystemInitPLLParameters()` kehrt bei `currentOverclockLevel >= ARRAYLEN(overclockLevels)` ohne Zuweisung zurück. `pll_n`, `pll_p` und `pll_q` bleiben 0. `SetSysClock()` bildet daraus `((pll_p >> 1) - 1) << 16`, also `0xFFFF0000`, und schreibt es in `RCC->PLLCFGR`.
**Auslöser:** Ungültiger Wert im Backup-Register bei gültiger Magic-Zahl nach einem Software-Reset, etwa wenn vorher eine andere Firmware lief. **Für den Wechsel zwischen C- und Rust-Firmware relevant.**
**Wirkung:** Warten auf `PLLRDY` ohne Zeitgrenze, das Board startet nicht. Ein Stromausfall ohne Backup-Batterie heilt es.
**Rust:** Ungültige Stufe wie Stufe 0 behandeln.

## F-004: Wettlauf beim Öffnen von TCP-Ports in SITL
**Was:** `tcpThread` ruft `dyad_update()` auf und gibt dabei geschlossene Streams frei. Gleichzeitig legt der Hauptthread mit `dyad_listenEx()` neue Streams in derselben Liste an. Es gibt keine Sperre.
**Beleg:** AddressSanitizer, `heap-use-after-free` in `dyad.c:502`, freigegeben in Thread T1.
**Rust:** Eigene Umsetzung mit klarem Besitz: Ein Thread besitzt die Sockets.

## F-005: PID-Frequenz unendlich während des Starts
**Was:** `activateConfig()` ruft `pidInit()` auf, bevor die Gyro-Zykluszeit feststeht. `pidSetTargetLooptime(0)` rechnet `1.0f / 0`.
**Wirkung:** `pidFrequency` ist vorübergehend unendlich, abgeleitete Filterwerte sind ungültig. `initPhase3()` ruft `pidInit()` später mit gültigem Wert erneut auf.
**Rust:** `pid_init` vor bekannter Zykluszeit überspringen. Der Endzustand nach dem Start ist gleich.

## F-006: Division durch null bei tpa_breakpoint = 1000
**Was:** `tpaLowBreakpoint` wird erst auf mindestens 0,01 begrenzt, dann aber mit `MIN(…, tpaBreakpoint)` wieder auf 0 gesetzt. `tpaLowMultiplier` wird unendlich oder NaN. Der Wert 1000 ist in der CLI zulässig.
**Wirkung:** Keine. `pid.c:445` nimmt bei `tpaLowBreakpoint <= 0.01f` den anderen Zweig, der Faktor wird nie benutzt.
**Rust:** Rechnung übernehmen; Fliesskomma-Division löst in Rust keinen Panic aus. Die Bedingung in `pid.c:445` muss erhalten bleiben. Test mit `tpa_breakpoint = 1000` vorsehen.

## F-007: Falsche Untergrenze in der Ausgabe für 32-Bit-Werte mit Vorzeichen
**Was:** `printValuePointer()` gibt bei `VAR_INT32` und `full` den Text ` 0 <max>` aus. Gültig ist der Bereich `-max` bis `max`, wie `cliPrintVarRange()` richtig anzeigt.
**Betroffen:** Im F405-Build hat derzeit kein CLI-Parameter diesen Typ.
**Rust:** Nachbilden, weil es Ausgabetext der CLI ist. Markieren mit `C-COMPAT(F-007)`.

## F-008: Ausgabe sehr grosser Fliesskommazahlen
**Was:** `ftoa()` wandelt `x * 1000.0f` ohne Bereichsprüfung in `int32_t`. Ab Betrag 2147483 sowie bei NaN ist das undefiniert, ebenso `abs(INT32_MIN)`.
**Rust:** `as i32` sättigt, danach `unsigned_abs()`. Für `|x| < 2147483` identische Ausgabe.

## F-009: Verschiebung ins Vorzeichenbit
**Was:** `1 << 31` und `uint8_t << 24` werden in `int` gerechnet, formal undefiniert.
**Wirkung:** Mit GCC keine.
**Rust:** `1u32 << n` und `u32::from_le_bytes` haben das Problem nicht.

## F-010: Motorwert ausserhalb von int16_t in SITL
**Was:** `motorsPwm[index] = value - idlePulse` läuft bei grossen Werten über, ausgelöst durch MSP-Fuzzing.
**Rust:** Auf den Bereich begrenzen.

## F-012: Überlauf in der Streuung der Gyro-Zykluszeit
**Was:** `devSquared += deviationCycles * deviationCycles;` rechnet in `int32_t` und läuft ab 46341 Takten Abweichung über (276 µs bei 168 MHz, 97 µs bei 480 MHz). In der ersten Sekunde nach dem Start ist der Mittelwert noch 0, die Abweichung also ein voller Gyro-Zyklus.
**Beleg:** UBSan bei 1 kHz Gyro-Rate und 168 MHz: `168011 * 168011 cannot be represented`. Folge ist ein ungültiger Wert auch in `clockCyclesTo100thMicros`.
**Wirkung:** Falsche Anzeige in `DEBUG_TIMING_ACCURACY[7]` und `DEBUG_SCHEDULER_DETERMINISM[7]`. Kein Einfluss auf die Regelung.
**Rust:** `let d = deviation as f32; dev_squared += d * d;`

## F-011: Lesen knapp hinter dem Konfigurationsbereich
**Was:** `isEEPROMStructureValid()` prüft nur, dass ein Datensatz vor `__config_end` endet. Das folgende Längenfeld, der Abschluss (2 Byte) und die CRC (2 Byte) werden ungeprüft gelesen, bei einem beschädigten Abbild bis zu 3 Byte hinter dem Ende.
**Wirkung:** Auf dem F405 keine, dahinter liegt Programmcode. In Rust wäre es ein Panic beim Slice-Zugriff.
**Rust:** Jede Leseposition mit `get(..)` prüfen, sonst Abbild ungültig.

## F-013: Zu wenige Flash-Wartezyklen auf dem STM32F411
**Was:** `SetSysClock` stellt auf dem F411 `FLASH_ACR_LATENCY_2WS` ein und schaltet dann auf 96 MHz (Stufe 0), 108 oder 120 MHz.
**Beleg:** Die Tabelle in der mitgelieferten ST-Bibliothek (`stm32f4xx_flash.c`, "For STM32F410xx/STM32F411xE devices") erlaubt bei 2,7 bis 3,6 V mit 2 Wartezyklen höchstens 90 MHz; 90 bis 100 MHz verlangen 3. Das betrifft schon den Normalbetrieb.
**Wirkung:** Betrieb ausserhalb der Spezifikation. In der Praxis meist unauffällig; möglich sind falsch gelesene Befehle bei Wärme oder niedriger Spannung.
**Rust:** 3 Wartezyklen auf allen Stufen. Der Programmspeicher-Cache gleicht das weitgehend aus; die Rechenzeit wird in M2 gemessen. Die Stufen 1 und 2 liegen wie im Original über den erlaubten 100 MHz.

## F-014: Zu kurze Wartezeit auf den Quarz beim STM32F4
**Was:** `StartHSx(RCC_CR_HSEON, RCC_CR_HSERDY, 5000)` zählt Schleifendurchläufe. Bei 16 MHz sind das rund 2,5 ms.
**Auslöser:** Ein Quarz, der langsamer anschwingt. Das Datenblatt nennt typisch 2 ms und keinen Höchstwert (Wert aus dem Gedächtnis, am Datenblatt zu bestätigen); die Dauer hängt von Quarz, Temperatur und Spannung ab.
**Wirkung:** `SetSysClock` kehrt zurück, der Chip bleibt auf 16 MHz ohne 48-MHz-Takt: kein USB, falsche Zeiten. Nur durch Neustart zu beheben.
**Beleg:** Quelltext. Die mitgelieferte ST-Bibliothek wartet `HSE_STARTUP_TIMEOUT` = `0x05000` (`stm32f4xx.h:151`), also 20480 Durchläufe; möglicherweise ging hier das `0x` verloren. Dauer aus den Taktzyklen der gleichen Schleife im Rust-Build geschätzt, nicht gemessen.
**Rust:** 200 000 Durchläufe, rund 100 ms. Ein gesunder Quarz startet dadurch nicht langsamer.

## F-015: Doppelter SPI-Takt auf dem STM32F411
**Was:** `spiCalculateDivider()` rechnet für alle STM32F4 mit `SystemCoreClock / 2` als Bustakt. Auf dem F411 läuft APB2 aber ungeteilt (`RCC_CFGR_PPRE2_DIV1`, `system_stm32f4xx.c:766`).
**Auslöser:** Jedes Gerät an SPI1, SPI4 oder SPI5 eines F411-Boards, meist das Gyro.
**Wirkung:** Der Takt ist doppelt so hoch wie verlangt. Ein ICM-42688P (höchstens 24 MHz) wird mit 96 / 2 = 48 MHz gelesen, ein MPU-6000 (höchstens 20 MHz) mit 24 MHz. Möglich sind falsche Messwerte, abhängig von Leitungslänge und Temperatur.
**Beleg:** Quelltext und Rechnung, nicht gemessen.
**Rust:** Teiler aus dem wirklichen Bustakt. Eine Gyro-Messung dauert dadurch auf dem F411 rund 5 statt 2,5 µs; das ist unkritisch.

## F-016: Pause nach DShot-Pieptönen geht verloren
**Was:** `dshotCommandWrite()` berechnet für die Pieptöne 1..5 `delayAfterCommandUs = 100 ms`, trägt in die Warteschlange aber fest `DSHOT_COMMAND_DELAY_US` (1 ms) ein. Der berechnete Wert wirkt nur bei blockierenden Befehlen.
**Wirkung:** Nach einem Piepton folgen die normalen Rahmen schon nach 1 ms. Scharfschalten ist getrennt gesperrt (`DSHOT_BEACON_GUARD_DELAY_US`).
**Beleg:** Quelltext.
**Rust:** Nachbilden, `C-COMPAT(F-016)`. Eine Pause von 100 ms ohne Signal könnte manche Regler abschalten lassen; das müsste zuerst an echten Reglern gemessen werden.

## F-017: Quick Rates mit rc_rate 0 ergeben „keine Zahl" an allen Motoren
**Was:** `applyQuickRates()` teilt durch `rcRates[axis] * 2`. Bei 0 entsteht `inf / inf` oder `0 / 0`, also NaN. `constrainf()` lässt NaN durch.
**Auslöser:** `rates_type = QUICK` und `rc_rate = 0` auf einer Achse. CLI und MSP lassen nur Werte ab 1 zu; `validateAndFixConfig()` lässt 0 stehen. Es braucht also eine beschädigte oder fremde Konfiguration.
**Wirkung:** Sollrate NaN, danach alle vier Motorwerte NaN bei scharfem Kopter.
**Beleg:** Laufzeit, mit `bf-oracle-fc` ausgelöst: Motoren `[NaN, NaN, NaN, NaN]`.
**Rust:** Bei `rcRate == 0` Sollrate 0. `C-FIX(F-017)`.

## F-018: Kleinste positive statt kleinster Zahl
**Was:** `applyMixerAdjustmentEzLand()` startet die Suche nach dem grössten Motorwert mit `FLT_MIN` (rund 1e-38, positiv) statt `-FLT_MAX`.
**Wirkung:** Das Ergebnis ist nie negativ. Ein Unterschied entsteht nur, wenn alle Motorwerte negativ sind.
**Beleg:** Quelltext.
**Rust:** Nachbilden mit `f32::MIN_POSITIVE`, `C-COMPAT(F-018)`.

## F-019: `diff` kann die DMA-Zuordnung eines Pins löschen
**Was:** `printTimerDmaopt()` sucht den Pin in den Standardwerten (Schleife über `i`), merkt sich den Treffer aber unter `tagsInUse[index]`, der Nummer in der aktuellen Liste. `printDmaopt()` liest `tagsInUse` danach mit der Nummer der Standardliste.
**Auslöser:** Die Reihenfolge der Timerliste weicht vom Standard ab, zum Beispiel nach `timer B00 none`, `timer B01 none`, `timer B01 AF2`.
**Wirkung:** `diff` hängt für einen noch benutzten Pin `dma pin B01 NONE` an. Beim Zurückspielen verliert der Motorausgang seine DMA-Option. Andere wirklich weggefallene Pins fehlen.
**Beleg:** Quelltext. `printTimer()` macht es mit `[i]` richtig.
**Rust:** `[i]`. `C-FIX(F-019)`.

## F-020: Nullzeiger in zwei CLI-Befehlen
**Was:** `resource show` ohne zweites Wort ruft `strcasecmp(NULL, "all")` auf. `dma pin <Pin> …` für einen Pin ohne eingerichteten Timer liest `timer->tim` über einen Nullzeiger.
**Wirkung:** Auf dem STM32 liegt an Adresse 0 der Programmspeicher, darum meist folgenlos. Bei anderen Prozessoren ein Absturz.
**Beleg:** Quelltext.
**Rust:** Fehlendes Wort zulassen; Pin ohne Timer ergibt `INVALID PIN`. `C-FIX(F-020)`.

## F-021: GHST zeigt volle Funkstärke, wenn das Signal fast weg ist
**Was:** `uint16_t rssiPercentScaled = scaleRange(-rssi, -117, -60, 0, 1023)`. Unter −117 dBm ist das Ergebnis negativ, wird durch `uint16_t` sehr gross und danach auf 1023 begrenzt.
**Auslöser:** Empfänger mit GHST-Protokoll, Signal schwächer als −117 dBm.
**Wirkung:** RSSI springt von 0 % auf 100 %. Anzeige im OSD und RSSI-Warnung sind genau an der Reichweitengrenze falsch. dBm-Wert und Verbindungsqualität bleiben richtig.
**Beleg:** Laufzeit, mit `bf-oracle-fc` ausgelöst: −116 dBm ergibt 17, −117 dBm ergibt 0, −118 dBm ergibt 1023.
**Rust:** Unter −117 dBm 0. `C-FIX(F-021)`.

## F-022: Beim Löschen verknüpfter Schalter wird ein Eintrag übersprungen
**Was:** `validateAndFixConfig()` läuft mit `i` über die Schalterliste und ruft `removeModeActivationCondition()` auf. Das Löschen schiebt die restlichen Einträge nach vorn, die Schleife geht trotzdem zum nächsten `i`. Der nachgerückte Eintrag bleibt ungeprüft.
**Auslöser:** Zwei ungültig verknüpfte Schalter direkt hintereinander, etwa beide mit sich selbst verknüpft.
**Wirkung:** Der zweite bleibt bis zum nächsten Speichern oder Neustart stehen.
**Beleg:** Laufzeit, mit `bf-oracle-fc` gegen den Port verglichen (300 Konfigurationen).
**Rust:** Nachbilden, damit `diff` und App dieselbe Liste zeigen. `C-COMPAT(F-022)`.

## F-023: AT32 bleibt ohne Quarz beim Start hängen
**Was:** `system_clock_config` wartet ohne Zeitgrenze auf Quarz, HICK, PLL und das Umschalten; ebenso `crm_reset`.
**Auslöser:** Quarz defekt, schlecht gelötet oder mit anderer Frequenz bestückt.
**Wirkung:** Das Board startet nicht und meldet sich nicht am USB. Nur die Boot-Taste hilft.
**Beleg:** Quelltext, nicht auf Hardware nachgestellt.
**Rust:** Jedes Warten hat eine Grenze, danach Betrieb mit 8 MHz aus HICK. `C-FIX(F-023)`.

## F-024: STM32G4 bleibt ohne Quarz beim Start hängen
**Was:** `SystemClock_Config` ruft bei jedem Fehler `Error_Handler()`, eine Endlosschleife. Das gilt auch, wenn nur der Quarz nicht anschwingt.
**Auslöser:** `SYSTEM_HSE_MHZ` gesetzt, Quarz aber defekt oder nicht bestückt.
**Wirkung:** Das Board startet nicht und meldet sich nicht am USB. Nur die Boot-Taste hilft.
**Beleg:** Quelltext, nicht auf Hardware nachgestellt.
**Rust:** Jedes Warten hat eine Grenze, danach 168 MHz aus HSI; USB läuft ohnehin aus HSI48. `C-FIX(F-024)`.

## F-025: Übertaktungsstufe wird auf dem STM32G4 nicht geprüft
**Was:** `systemClock_PLLConfig()` liest `sysclkSeries8[overclockLevel]` ohne Grenze; die Stufe kommt aus einem Backup-Register. Bei unbekanntem Quarz bleiben `pll_m` und `pll_n` 0, der Rückgabewert wird in `SystemClock_Config` nicht beachtet.
**Auslöser:** Wie F-003: gültige Magic-Zahl, aber fremder Wert im Register, etwa nach einem Firmwarewechsel.
**Wirkung:** Zufälliger Takt oder Endlosschleife beim Start.
**Beleg:** Quelltext.
**Rust:** Unbekannte Stufe wie Stufe 0, unbekannter Quarz wie kein Quarz. `C-FIX(F-025)`.

## F-026: Linkerskript des STM32G474 reicht über das Flash hinaus
**Was:** `FLASH1` beginnt bei 0x08006000 und ist 496 KiB lang, endet also bei 0x08082000. Der Chip hat 512 KiB, das Ende ist 0x08080000.
**Auslöser:** Ein Build, der mehr als 488 KiB in `FLASH1` belegt.
**Wirkung:** Der Linker meldet nichts, erst das Flashen scheitert oder schreibt die letzten 8 KiB nicht.
**Beleg:** Rechnung aus dem Linkerskript.
**Rust:** 488 KiB, geprüft durch `check-layout`.

## F-027: Speichern löscht Programmcode, wenn der G474 mit einer Bank eingestellt ist
**Was:** `getFLASHSectorForEEPROM()` rechnet die Seitennummer immer mit 2 KiB. Ist im Option Byte `DBANK` = 0, sind die Seiten 4 KiB gross. Aus Seite 8 (0x08004000) wird dann 0x08008000.
**Auslöser:** `DBANK` = 0. Ab Werk ist das Bit gesetzt (am BETAFPVG473 bestätigt); umgestellt wird es nur mit Werkzeugen wie STM32CubeProgrammer oder durch fremde Firmware.
**Wirkung:** Beim Speichern werden 0x08008000 bis 0x0800BFFF gelöscht, also Programmcode. Das Board startet nicht mehr und muss neu geflasht werden.
**Beleg:** Quelltext und Rechnung, nicht auf Hardware nachgestellt.
**Rust:** Seitengrösse aus `FLASH_OPTR`. `C-FIX(F-027)`.

## F-028: Falscher Startwert für den USB-Takt des STM32G4
**Was:** `HSI48CalibrationValue = 32` war die Mitte eines 6 Bit breiten Felds. Beim G4 hat TRIM 7 Bit (`CRS_CR_TRIM_Msk` 0x7F), die Mitte ist 64 (`LL_CRS_HSI48CALIBRATION_DEFAULT` 0x40).
**Wirkung:** HSI48 startet deutlich zu langsam. Die Nachregelung auf den USB-Rahmentakt gleicht das aus, aber erst nach einigen Rahmen. Möglich sind Fehlversuche beim Anmelden am PC.
**Beleg:** Quelltext und Herstellerdateien, nicht gemessen.
**Rust:** TRIM bleibt auf dem Wert nach dem Reset. `C-FIX(F-028)`.

## F-029: SPI-Takt des STM32G4 wird halbiert angezeigt
**Was:** `spiCalculateDivider()` rechnet auf dem G4 mit `SystemCoreClock`, `spiCalculateClock()` mit der Hälfte.
**Wirkung:** `DEBUG_MAX7456_SPICLOCK` zeigt den halben Takt. Sonst benutzt es niemand.
**Beleg:** Quelltext.
**Rust:** Beide mit dem wirklichen Bustakt. `C-FIX(F-029)`.

## F-030: SYSCFG ohne Takt beim Sprung in den Bootloader des STM32G4
**Was:** `systemJumpToBootloader()` schreibt `SYSCFG_MEMRMP`, ohne vorher den Takt von SYSCFG einzuschalten. Der Schreibzugriff bleibt ohne Wirkung.
**Auslöser:** Jeder Sprung in den Bootloader.
**Wirkung:** Adresse 0 zeigt weiter auf das Flash. Der Sprung geht direkt an 0x1FFF0000 und klappt trotzdem; eine Störung ist nicht bekannt.
**Beleg:** Quelltext.
**Rust:** Takt einschalten, dann umschalten.

## F-031: CCM-Prüfung des STM32G4 sieht nur den Pufferanfang
**Was:** `IS_CCM()` prüft nur die Startadresse. Ein Puffer, der vor 0x20018000 beginnt und hineinragt, gilt als DMA-fähig.
**Auslöser:** Ein Puffer genau über dieser Grenze. Das Linkerskript trennt RAM und CCM, mit festen Puffern kommt das nicht vor.
**Wirkung:** Der DMA meldet einen Fehler oder liefert falsche Daten.
**Beleg:** Quelltext.
**Rust:** Der ganze Puffer wird geprüft.

## F-032: Abbruch einer SPI-Übertragung wartet ohne Grenze
**Was:** `spiInternalAbortDMA()` wartet in `while`-Schleifen auf `BSY` und `RXNE`.
**Auslöser:** Ein hängender SPI-Block beim Abbruch.
**Wirkung:** Der Prozessor bleibt stehen.
**Beleg:** Quelltext, nicht nachgestellt.
**Rust:** Höchstens 10000 und 4 Abfragen.

## F-033: USB des STM32G4 liest die Paketlänge vielleicht zu früh
**Was:** Der Chip meldet ein Paket (`CTR_RX`), bevor dessen Länge im Endpunktspeicher steht. `PCD_EP_ISR_Handler()` liest `PCD_GET_EP_RX_CNT` ohne Wartezeit.
**Auslöser:** Ein kurzes Paket direkt nach einem vollen, wenn der Interrupt gerade schnell läuft.
**Wirkung:** Die Länge des vorigen Pakets gilt, es kommen bis zu 63 alte Bytes dazu. Mit unserer Rust-Firmware am BETAFPVG473 gemessen: 6 von 15 Läufen zu 400 000 Byte fehlerhaft, jedes Mal genau 64 minus Restlänge zu viel. Mit Wartezeit 14 von 14 fehlerfrei.
**Beleg:** Für die Rust-Bibliothek `stm32-usbd` Laufzeit. Für das C-Original nur Quelltext; es braucht länger bis zum Lesen und ist möglicherweise nicht betroffen.
**Rust:** `RX_COUNT_DELAY` in `bf-hal-g4/src/usb.rs`. `C-FIX(F-033)`.

## F-034: BMP388 und BMP390: unter 0 °C völlig falscher Luftdruck
**Was:** `uncomp_temperature - (256 * bmp388_cal.T1)` rechnet in `uint32_t`. Ist der Rohwert kleiner, also unter 0 °C, läuft die Differenz über und geht als rund 4,3 Milliarden in 64 Bit weiter.
**Auslöser:** Sensortemperatur unter 0 °C, etwa ein kaltes Board im Winter vor dem Warmlaufen.
**Wirkung:** Mit der Kalibrierung aus dem Unittest des Originals ausgeführt: bei 0,00 °C 90025 Pa, einen Rohwertschritt unter null 3597 Pa und 9016 °C. Die Höhe springt um Kilometer. Betrifft Höhenhaltung, GPS Rescue und die Anzeige.
**Rust:** Differenz in `i64` bilden. Für Rohwerte ab `256 * T1` identisch. `C-FIX(F-034)`.

## F-035: LPS22DF: Temperatur unter 0 °C ohne Vorzeichen
**Was:** Der 16-Bit-Rohwert wird ohne Vorzeichen übernommen.
**Auslöser:** Sensortemperatur unter 0 °C.
**Wirkung:** Ausgeführt: Rohwert 0xFFF0 ergibt 65520 (655 °C) statt -16. Mit `baro_temp_drift_cm_per_10c` ungleich 0 springt die Höhe, Telemetrie zeigt den falschen Wert.
**Rust:** Rohwert als `i16` lesen. `C-FIX(F-035)`.

## F-036: LPS25/22/33/35: Temperatur unter 42,5 °C ohne Vorzeichen
**Was:** `rawT` ist `uint16_t`, der Baustein liefert eine Zahl mit Vorzeichen. Null entspricht 42,5 °C.
**Auslöser:** Jede Sensortemperatur unter 42,5 °C, also der Normalfall.
**Wirkung:** Rund 136 °C zu viel. Beim Erwärmen über 42,5 °C springt der Wert und damit bei eingestellter Temperaturkorrektur die Höhe. Ob der Massstab (480 Schritte je °C, wie beim LPS25) auch für LPS22, LPS33 und LPS35 gilt, ist nicht geprüft; er bleibt wie in C.
**Rust:** `rawT` als `i16` deuten. `C-FIX(F-036)`.

## F-037: QMP6988: Kalibrierwerte ohne Vorzeichen
**Was:** Die 16-Bit-Kalibrierwerte landen über `uint16_t` in `int`; negative Werte werden zu 32768 bis 65535. Nur die beiden 20-Bit-Werte werden richtig erweitert.
**Auslöser:** Ein Baustein mit negativen Kalibrierwerten.
**Wirkung:** Falscher Druck und falsche Temperatur, Grösse je nach Baustein. Der Treiber von ESPHome liest dieselben Felder als `int16_t`; am Baustein nicht geprüft.
**Rust:** Als `i16` lesen. `C-FIX(F-037)`.

## F-038: QMP6988: Temperatur in ganzen Grad
**Was:** `(int32_t)tr/256` liefert °C, alle anderen Treiber und Abnehmer (CRSF, FrSky, Temperaturkorrektur) rechnen mit 0,01 °C.
**Auslöser:** Immer.
**Wirkung:** Anzeige um Faktor 100 zu klein, Temperaturkorrektur wirkungslos.
**Rust:** `(tr * 100.0 / 256.0) as i32`. `C-FIX(F-038)`.

## F-039: 2SMPB-02B: Koeffizient bp ganzzahlig gerechnet
**Was:** `(10 * readSignedRegister(…)) / 32767` ist eine Ganzzahldivision; die übrigen acht Koeffizienten rechnen in `float`.
**Auslöser:** Immer.
**Wirkung:** `bp` (um 30) verliert bis zu 1,0. Der Druck weicht um bis zu 3 % ab, damit auch jede Höhendifferenz.
**Rust:** `10.0` als `f32`. `C-FIX(F-039)`.

## F-040: DPS310: Adresse bleibt nach Fehlschlag stehen
**Was:** Schlägt die Einrichtung fehl, wird die selbst gesetzte I2C-Adresse nicht auf 0 zurückgesetzt, anders als bei fehlgeschlagener Suche.
**Auslöser:** DPS310 oder SPL07 antwortet, wird aber nicht bereit.
**Wirkung:** Alle danach gesuchten Barometer werden nur noch unter dieser Adresse gesucht.
**Rust:** Adresse auch hier zurücksetzen. `C-FIX(F-040)`.

## F-041: IST8310: alter Messwert als neu gemeldet
**Was:** Nach 15 erfolglosen Abfragen stösst der Treiber die Messung neu an und meldet dabei `true`, obwohl nichts gelesen wurde.
**Auslöser:** Baustein wird nicht fertig.
**Wirkung:** Der letzte Messwert zählt noch einmal. Unschädlich, solange der Baustein sich erholt.
**Rust:** Verhalten wie in C, im Muster `mag/ist8310.rs`. `C-COMPAT(F-041)`. Dasselbe gilt für LIS2MDL, LIS3MDL, HMC5883L und 2SMPB-02B.

## F-042: AK8975: Abgleichwerte ungeprüft
**Was:** `asa[3]` ist nicht vorbelegt, das Ergebnis des Lesens wird nicht geprüft.
**Auslöser:** Busfehler während der Einrichtung.
**Wirkung:** Zufällige Verstärkung bis zum Neustart.
**Rust:** Schlägt das Lesen fehl, liefert `init` `false`. `C-FIX(F-042)`.

## F-043: Ghost-Telemetrie: Teilung durch 0 ohne Messwerte
**Was:** `GHST_CYCLETIME_US / ghstScheduleCount` und `% ghstScheduleCount` ohne Prüfung auf 0. CRSF prüft an derselben Stelle.
**Auslöser:** Alle Messwerte abgeschaltet oder kein Sensor vorhanden, der einen Eintrag im Sendeplan erzeugt.
**Wirkung:** Der Cortex-M liefert bei der Teilung 0. Der Index läuft dann bis 255 und liest hinter dem vier Byte langen Sendeplan; es gehen zufällige Rahmen hinaus.
**Rust:** Leerer Sendeplan: nichts senden. `C-FIX(F-043)`.

## F-044: Ghost-Telemetrie: Steigrate wird nie gesendet
**Was:** `sensors(SENSOR_VARIO)` fragt die Sensorliste mit einer Konstante aus der Telemetrie ab (`1 << 11`). So einen Sensor gibt es nicht.
**Auslöser:** Immer.
**Wirkung:** Steigrate und ihre Kennung bleiben 0. Das Feld hat nur ein Byte, die Einheit ist nicht belegt.
**Rust:** Feld bleibt 0. `C-COMPAT(F-044)`.

## F-045: HoTT: falsche Position auf Süd- und Westhalbkugel
**Was:** Grad und Minuten werden aus der Zahl mit Vorzeichen gerechnet, dazu wird die Kennung Süd oder West gesetzt. Der negative Wert landet in `uint16_t`.
**Auslöser:** Breite unter 0 oder Länge unter 0.
**Wirkung:** Ausgeführt: 33,5° Süd ergibt 62206 statt 3330. Der Sender zeigt eine unbrauchbare Position, gerade beim Suchen eines verlorenen Modells.
**Rust:** Mit dem Betrag rechnen. Für Nord und Ost identisch. `C-FIX(F-045)`.

## F-046: FrSky Hub: Beschleunigung nur in ganzen g
**Was:** `(int16_t)(acc * acc_1G_rec) * 1000` schneidet vor dem Multiplizieren ab.
**Auslöser:** Immer.
**Wirkung:** Ausgeführt: 0,5 g ergibt 0, 1,46 g ergibt 1000 statt 1464.
**Rust:** Zuerst mal 1000, dann nach `i16`. `C-FIX(F-046)`.

## F-047: FrSky Hub: Spannung 4,5 % zu tief
**Was:** `voltage *= 110 / 21` ist eine Ganzzahldivision: Faktor 5 statt 5,238.
**Auslöser:** `frsky_vfas_precision = 0`, die Voreinstellung.
**Wirkung:** Ausgeführt: 16,8 V werden als 8,4 gesendet; mit 21/11 zurückgerechnet sind das 16,0 V. Spannungswarnungen im Sender kommen zu früh.
**Rust:** `voltage * 110 / 21` in `u32`. `C-FIX(F-047)`.

## F-048: SmartPort: leere Liste der Messwerte
**Was:** Ist die Liste leer, wächst der Index über das Ende: Nach dem ersten Schritt ist er 1, der Vergleich mit der Grösse 0 trifft erst nach 256 Schritten wieder zu.
**Auslöser:** Alle Messwerte abgeschaltet.
**Wirkung:** Liest hinter der Tabelle und sendet zufällige Kennungen.
**Rust:** Leere Liste: nichts senden. `C-FIX(F-048)`.

## F-049: I2C am STM32F4: falsches Register nach einem Fehler
**Was:** `subaddress_sent` wird nur am Ende eines gelungenen Auftrags gelöscht, weder im Fehler-Interrupt noch beim Start des nächsten Auftrags.
**Auslöser:** Fehler oder Zeitüberschreitung zwischen erneuter Startbedingung und letztem Byte eines Lesevorgangs.
**Wirkung:** Der nächste Lesevorgang sendet die Registernummer nicht. Er liest ab der Stelle, an der der Baustein gerade steht, und meldet Erfolg: ein falscher Messwert ohne Fehlermeldung.
**Rust:** Beim Start jedes Auftrags zurücksetzen. `C-FIX(F-049)`.

## F-050: I2C am STM32F4: keine Erholung nach Zeitüberschreitung
**Was:** `i2cHandleHardwareFailure()` ruft `i2cInit()` auf, um die Einheit neu einzurichten und den Bus freizutakten. `i2cInit()` kehrt sofort zurück, sobald SCL oder SDA einen Besitzer haben. Den hat es beim ersten Aufruf selbst eingetragen.
**Auslöser:** Jede Zeitüberschreitung von 10 ms, etwa durch eine Störung auf der Leitung oder F-051.
**Wirkung:** `state->busy` bleibt 1, solange kein Interrupt mehr kommt. Alle weiteren Aufträge werden abgelehnt: Barometer und Kompass fallen bis zum Neustart aus. Die Datei für CH32 (`bus_i2c_ch32h41x.c:498`) unterscheidet den eigenen Besitz und ist nicht betroffen.
**Rust:** Einheit zurücksetzen, Bus freitakten, neu einrichten; Zeitgrenze auch bei Aufträgen im Hintergrund. `C-FIX(F-050)`.

## F-051: I2C am STM32F4: Hänger bei verspätetem Interrupt
**Was:** `i2c_ev_handler()` prüft `BTF` vor `RXNE` und `TXE` und schliesst daraus auf das Ende des Auftrags, ohne die Zahl der offenen Bytes anzusehen.
**Auslöser:** Der Interrupt wird später als eine Bytezeit bedient, bei 800 kHz rund 11 µs. Der Gyro-Interrupt hat dieselbe Priorität und kann ihn aufhalten.
**Wirkung:** Stoppbedingung mitten im Auftrag, das Datenbyte eines Schreibvorgangs wird nie gesendet, der Auftrag endet nicht. Wegen F-050 bleibt der Bus danach tot.
**Beleg:** Der Ablauf aus C, in Rust nachgebaut, blieb am Modell der Einheit hängen (`crates/bf-hal-stm32/tests/i2c.rs`): Schreiben sowie Lesen ab 4 Byte. Am Board nicht beobachtet.
**Rust:** Offene Bytes zählen. `C-FIX(F-051)`.

## F-052: BMP085 und 2SMPB-02B: Kalibrierung ungeprüft
**Was:** Beide Treiber lesen die Kalibrierwerte in einen nicht vorbelegten Puffer und beachten den Fehler des Busses nicht (`barometer_bmp085.c:361`, `barometer_2smpb_02b.c:102`).
**Auslöser:** Busfehler beim Einschalten.
**Wirkung:** Rechnet mit zufälligem Stapelinhalt; der C-Treiber des BMP085 brach im Vergleichstest mit Division durch null ab.
**Rust:** Puffer mit Nullen vorbelegt, Division abgesichert. `C-FIX(F-052)`.

## F-053: BMP085: Division durch null
**Was:** `x1 + md` und `b4` sind Teiler und können null werden.
**Auslöser:** Einzelne Rohwerte; mit der Kalibrierung aus dem Datenblatt bei `ut = 20285`.
**Wirkung:** Am PC Abbruch. Der Cortex-M liefert 0, also ein einzelner falscher Messwert.
**Rust:** `checked_div`, Ersatzwert 0.

## F-054: LPS: Messpuffer ungeprüft
**Was:** `lpsRead()` wertet `temp[5]` auch aus, wenn das Lesen fehlschlug. Der Puffer ist nicht vorbelegt.
**Auslöser:** Fehler am SPI, praktisch kaum.
**Wirkung:** Zufälliger Druck.
**Rust:** Mit Nullen vorbelegt; Druck 0 wird übergangen.

## F-055: QMC5883L: Erkennung trotz Lesefehler
**Was:** Die Kennung `0xFF` ist auch der Ruhewert des Busses, darum prüft C zusätzlich die Betriebsart. Schlägt diese Prüfung fehl, gilt der Baustein trotzdem als erkannt (`ack && …`).
**Auslöser:** Fehler beim zweiten Lesen, etwa bei wackligem GPS-Kabel.
**Wirkung:** Ein nicht vorhandener oder gestörter Kompass gilt als gefunden, die Suche nach anderen endet.
**Rust:** Auch bei einem Lesefehler ablehnen. `C-FIX(F-055)`.

## F-056: LIS3MDL: Einrichtung meldet immer Erfolg
**Was:** `lis3mdlInit()` beachtet keinen Schreibfehler.
**Auslöser:** Busfehler beim Einschalten.
**Wirkung:** Kompass gilt als bereit, liefert aber keine Werte.
**Rust:** Wie in C.

## F-057: NOR-Flash: Warten ohne Ende
**Was:** `m25p16_waitForReady()` und die Statusabfrage in den Segmentlisten haben keine Frist. `timeoutAt` bleibt bei diesem Treiber immer 0, darum greift auch `flashIsReadyOrFail()` nicht.
**Auslöser:** Der Speicherbaustein antwortet dauernd „beschäftigt", etwa bei einem Defekt oder wenn die Datenleitung auf 1 liegt.
**Wirkung:** Die Hauptschleife bleibt stehen; geschieht es beim Schreiben im Flug, fällt die Regelung aus.
**Rust:** Jedes Warten endet nach 5 s mit einem Fehler, der Vorgang entfällt. Im Flug fragt das Dateisystem nur ab und wartet nicht. `C-FIX(F-057)`.

## F-058: Flash: verlorene Meldung beim Löschen oder Lesen
**Was:** `flashEraseSector()`, `flashEraseCompletely()` und `flashReadBytes()` setzen `flashDevice.callback = NULL`, bevor ein laufendes Schreiben beendet ist. Dessen Meldung geht damit verloren.
**Auslöser:** `flashfsEraseCompletely()` innerhalb von rund 100 µs nach dem letzten Schreiben des Flugschreibers.
**Wirkung:** `dataWritten` bleibt `false`: Bis zum Neustart zeichnet der Flugschreiber nichts mehr auf, und `flashfsFlushSync()` wartet ohne Ende.
**Rust:** Der Treiber hebt die Meldung auf, `written()` liefert sie danach. `C-FIX(F-058)`.

## F-059: Gestapelter Flash (W25M512, W25M02G): Flugschreiber bleibt stehen
**Was:** Der Treiber verteilt die Aufrufe auf zwei Bausteine mit eigenem Zustand (`dieDevice[]`). Vier Stellen passen nicht dazu:
1. `dev->callbackArg` zeigt auf das äussere Gerät (`flash.c:351`). Der Rückruf nach dem Schreiben sucht dort den Empfänger, eingetragen ist er aber beim inneren Baustein: Die Meldung kommt nie an.
2. Aus demselben Grund merkt sich nur das äussere Gerät, dass der Baustein arbeitet; `w25m_isReady()` fragt die inneren und meldet zu früh „bereit".
3. `flashPageProgramContinue()` begrenzt auf die Seite mit `flashDevice.currentWriteAddress`. Dieser Wert bleibt hier 0, darum laufen Schreibvorgänge über das Seitenende und überschreiben den Seitenanfang.
4. `flush` fehlt in der Funktionstabelle: Beim W25M02G geht die letzte angefangene Seite verloren.
**Auslöser:** Jede Aufzeichnung auf einem Board mit W25M512 oder W25M02G und DMA am SPI.
**Wirkung:** Nach dem ersten Block bleibt `dataWritten` auf `false`, der Flugschreiber schreibt nichts mehr; `flashfsFlushSync()` wartet ohne Ende.
**Nachweis:** `crates/bf-oracle-fc/tests/spi.rs`, C-Code am simulierten Baustein. Nicht an echter Hardware geprüft.
**Rust:** Meldung, Zustand, Seitengrenze und `flush` gelten je Baustein. `C-FIX(F-059)`.

## F-060: MAX7456: Warten ohne Ende, Lesen hinter dem Puffer
**Was:** Das Warten auf das Ende von Reset (`max7456.c:440`) und Zeichenspeicher (`max7456.c:777`) hat keine Frist. `max7456DrawScreen()` liest beim letzten Zeichen `buffer[pos + 1]` und `shadowBuffer[pos + 1]` hinter dem Ende.
**Auslöser:** OSD-Baustein ohne Versorgung oder defekt, wenn die Datenleitung auf 1 liegt; das letzte Zeichen unten rechts ändert sich.
**Wirkung:** Das Board startet nicht oder bleibt beim Laden der Schrift stehen. Das Lesen entscheidet nur, wie das letzte Zeichen gesendet wird.
**Rust:** Frist 100 ms, danach gilt der Baustein als nicht gefunden oder der Aufruf meldet einen Fehler. Hinter dem letzten Zeichen gibt es keine Änderung mehr. `C-FIX(F-060)`.

## Neuen Fund eintragen
Nächste freie Nummer `F-nnn`, Zeile in der Tabelle, dann die Punkte **Was**, **Auslöser**, **Wirkung**, **Beleg** (Laufzeit oder Quelltext), **Rust**. Nummern nie neu vergeben.

## Geprüft und kein Fehler
- Der MSP-Empfangspuffer (`msp_serial.c:183`) begrenzt die Länge in allen drei Rahmenformaten korrekt auf 192 Byte.
- `pgLoad()` verwirft Array-Gruppen mit abweichender Grösse absichtlich.
- Port G fehlt beim STM32G4 in `ioPortDefs[]` (`STM32/io_stm32.c:69`). Das Ziel gibt Port G auch nicht frei (`TARGET_IO_PORTG` fehlt in `STM32G474/target.h`), `IOGetByTag()` liefert dafür keinen Pin.

## Grenzen dieser Prüfung
Geprüft wurden rund 1800 zufällige MSP-Nachrichten und einzelne CLI-Befehle in SITL, dazu die für den Piloten gelesenen Dateien. Plattformtreiber laufen in SITL nicht und sind damit weitgehend ungeprüft. Die statische Analyse von GCC lieferte hier auch für bekannte Fehler keine Meldung und zählt deshalb nicht als Prüfung.

## F-061: Verstellung im Flug: Lesen vor der Tabelle
**Was:** `calcActiveAdjustmentRanges()` übernimmt jede Zeile, die nicht ganz aus Nullen besteht. Bei Funktion 0 („keine") rechnet der Code mit `defaultAdjustmentConfigs[-1]`.
**Auslöser:** Eine Zeile `adjrange` mit gesetztem Kanal oder Bereich, aber Funktion 0. CLI und MSP lassen das zu.
**Wirkung:** Funktion und Art der Verstellung stammen aus fremdem Speicher. Je nach Aufbau der Firmware geschieht nichts, oder ein Schalter verstellt einen zufälligen Wert.
**Rust:** Zeilen mit unbekannter Funktion werden übergangen. `C-FIX(F-061)`.

## F-062: Verstellung im Flug: falsche Zahl der Töne
**Was:** Bei `ADJUSTMENT_HORIZON_STRENGTH` ist die Zahl der Töne `(neu - alt) / 8 + 1`, abgelegt in `uint8_t`. Beim Verkleinern wird sie negativ und läuft über.
**Auslöser:** Drehregler für die Horizont-Stärke nach unten drehen, um 16 oder mehr.
**Wirkung:** Rund 7 s Pieptöne; bei 8 bis 15 bleibt der Pieper stumm.
**Rust:** Betrag des Unterschieds. `C-FIX(F-062)`.

## F-063: CLI: `diff` ohne `mmix reset` und `smix reset`
**Was:** `printConfig()` prüft mit `customMotorMixer(0)` und `customServoMixers(0)`, ob es eigene Mischer gibt. Zu diesem Zeitpunkt stehen dort aber die Standardwerte, die eigenen liegen in der Kopie. Beide Zeilen fehlen in `diff` immer.
**Auslöser:** `diff` (ohne `all`) auf einem Gerät einspielen, das schon andere Mischerregeln hat.
**Wirkung:** Alte Regeln mit höherer Nummer bleiben stehen. Bei `diff all` steht `defaults nosave` davor, dort stört es nicht.
**Nachweis:** `crates/bf-cli/tests/full_dump.rs` gegen den C-Code.
**Rust:** Wie in C, damit der Text gleich bleibt. `C-COMPAT(F-063)`.

## F-064: NMEA: Schreiben vor dem Satellitenfeld
**Was:** Im Satz GSV ist die Satellitennummer `Platz + 4 * (Meldungsnummer - 1)`. Bei Meldungsnummer 0 und Platz 4 ergibt das 0, der Code schreibt nach `GPS_svinfo[-1]`. Die Werte werden eingetragen, bevor die Prüfsumme geprüft ist.
**Auslöser:** Übertragungsfehler auf der GPS-Leitung in der Meldungsnummer oder ein Empfänger, der ab 0 zählt.
**Wirkung:** Drei Bytes einer fremden Variablen werden überschrieben. Welche, hängt vom Aufbau der Firmware ab.
**Nachweis:** Am C-Code: Die vier Bytes vor dem Feld ändern sich.
**Rust:** Nummer 0 wird übergangen. `C-FIX(F-064)`.

## F-065: UBX: Stapel überschrieben durch CFG-GNSS
**Was:** `UBLOX_parse_gps()` begrenzt zwar das Kopieren, die Schleife läuft aber bis `numConfigBlocks` (bis 255). `tx_buffer` fasst 16 Blöcke. Danach sendet `ubloxSendConfigMessage()` mit der unbegrenzten Länge.
**Auslöser:** Meldung CFG-GNSS mit mehr als 16 Blöcken und gültiger Prüfsumme, also ein fehlerhafter oder manipulierter Empfänger. Übliche Empfänger senden höchstens 7.
**Wirkung:** Rücksprungadresse überschrieben, Absturz; sonst gehen fremde Speicherinhalte an den Empfänger.
**Nachweis:** Am C-Code: „stack smashing detected" bei 48 Blöcken.
**Rust:** Höchstens 16 Blöcke. `C-FIX(F-065)`.

## F-066: NMEA: Schreiben hinter dem Textpuffer
**Was:** `grab_fields()` kürzt die Nachkommastellen mit `src[i + mult] = 0`. Der Puffer hat 16 Bytes, `i` geht bis 15.
**Auslöser:** Zahlenfeld mit dem Dezimalpunkt an 14. oder 15. Stelle, etwa nach einem Übertragungsfehler.
**Wirkung:** Eine Null in einer benachbarten Variablen.
**Rust:** Ausserhalb wird nicht geschrieben. `C-FIX(F-066)`.

## F-067: NMEA: falsche Hundertstel beim Stellen der Uhr
**Was:** `temp_time.millis = (data->time & 100) * 10` verknüpft die Bits, gemeint ist `% 100`.
**Auslöser:** Jeder NMEA-Empfänger beim ersten gültigen RMC-Satz.
**Wirkung:** Die Uhr geht um bis zu rund 1 s falsch.
**Rust:** `% 100`. `C-FIX(F-067)`.

## F-068: GPS: Entfernung und Richtung am 180. Längengrad
**Was:** `GPS_distance_cm_bearing()` beachtet den Sprung von +180 auf −180 Grad nicht; der Quelltext vermerkt es als offen.
**Auslöser:** Startpunkt und Position beiderseits der Datumsgrenze, etwa auf Fidschi.
**Wirkung:** Entfernung und Richtung zum Startpunkt unbrauchbar.
**Rust:** Wie in C, weil Anzeige und Rettung denselben Wert erwarten. `C-COMPAT(F-068)`.

## F-069: NMEA: nur der erste eigene Befehl wird gesendet
**Was:** `gpsConfigureNmea()` merkt sich zwar die Stelle des nächsten Befehls, wechselt aber nach dem ersten bedingungslos nach `GPS_STATE_RECEIVING_DATA`.
**Auslöser:** Mehrere Befehle in `gps_nmea_custom_commands`, wie es die Einstellung vorsieht.
**Wirkung:** Der Empfänger bekommt nur den ersten Befehl. Der zweite folgt erst, wenn die Verbindung einmal abgebrochen ist.
**Nachweis:** Am C-Code mit drei Befehlen: nach 1,0 s der erste, nach dem Verbindungsverlust bei 5,0 s der zweite.
**Rust:** Alle Befehle im Abstand von 500 ms. `C-FIX(F-069)`.

## F-070: UBX: kein Wiederfinden nach Neustart des Empfängers
**Was:** `platformVersion` und `ubloxUsingFlightModel` werden bei Verbindungsverlust nicht gelöscht. In `GPS_STATE_DETECT_BAUD` gilt die Baudrate darum sofort als bestätigt.
**Auslöser:** Der Empfänger startet kurz neu, etwa durch einen Spannungseinbruch, und beginnt wieder mit seiner eigenen Baudrate.
**Wirkung:** Kein GPS mehr bis zum Neustart des Flugcontrollers, im Flug also auch keine GPS-Rettung. Stimmt die Baudrate zufällig, fehlt danach das eingestellte Flugmodell.
**Nachweis:** Am C-Code: Empfänger nach 15 s mit 9600 Baud neu gestartet; der Flugcontroller bleibt bis zum Ende der Messung (40 s) auf 57600.
**Rust:** Beide Werte bei `LOST_COMMUNICATION` löschen. `C-FIX(F-070)`.

## F-071: Videosender: Knüppelbefehl ohne Grenze
**Was:** `vtxUpdateBandAndChannel()` zählt Band und Kanal ohne Prüfung der Tabelle hoch und herunter.
**Auslöser:** Knüppelbefehl am obersten oder untersten Band oder Kanal.
**Wirkung:** Aus Band 5 von 5 wird 6, aus 0 wird 255. Der Sender bleibt auf dem alten Kanal, die Einstellung stimmt nicht mehr, und bis zur Korrektur gilt jede Übertragung als offen.
**Nachweis:** Am C-Code, siehe `vtx_stick_command_has_no_limit` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Werte bleiben zwischen 1 und der Zahl in der Tabelle. `C-FIX(F-071)`.

## F-072: IBUS-Telemetrie: Prüfsumme liest hinter den Puffer
**Was:** `calculateChecksum()` nimmt die Länge ungeprüft aus dem ersten Byte des Rahmens. Der Empfangspuffer der Telemetrie hat 4 Bytes, gelesen werden bis zu 255.
**Auslöser:** Jedes verschobene Empfangsfenster, also schon der Normalbetrieb, bis vier zusammengehörende Bytes im Puffer liegen.
**Wirkung:** Lesen in benachbarten Variablen. Sehr selten passt die Prüfsumme zufällig, dann antwortet der Flugcontroller auf eine Anfrage, die es nicht gab.
**Rust:** Fenster mit einer Länge über dem Puffer sind ungültig. `C-FIX(F-072)`.

## F-073: MAX7456: Sendepuffer läuft über
**Was:** `max7456DrawScreen()` beginnt ein Zeichen, solange weniger als 246 der 250 Bytes belegt sind. Ein neuer Adressblock mit Zeichen braucht 8 Bytes, der Abschluss 4.
**Auslöser:** DMA am SPI und passende Muster, etwa zwanzigmal zwei geänderte Zeichen und ein gleiches. Der Prozessor muss das in 20 µs schaffen.
**Wirkung:** Zwei Bytes hinter `spiBuf` werden überschrieben.
**Nachweis:** Am C-Code: Übertragung mit 252 Bytes, siehe `f073_full_buffer_ends_auto_increment` in `crates/bf-drivers/tests/max7456.rs`.
**Rust:** Passt ein Zeichen samt Abschluss nicht mehr hinein, folgt es im nächsten Durchgang. `C-FIX(F-073)`.

## F-074: LED-Regenbogen: Versatz läuft über
**Was:** `applyRainbowLayer()` zählt `offset` (`int`) 60-mal je Sekunde um `ledstrip_rainbow_freq` hoch und setzt ihn nie zurück.
**Auslöser:** Regenbogen eingeschaltet, mit der höchsten Frequenz (2000) nach 5 Stunden, mit der Voreinstellung (120) nach 83 Stunden.
**Wirkung:** Der Farbton wird negativ und damit ungültig. `hsvToRgb24()` ändert ihr Ergebnis dann nicht, die LED zeigen die zuletzt berechnete Farbe.
**Nachweis:** Am C-Code, siehe `led_rainbow_offset_overflows` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Der Versatz läuft modulo 360 mal 60, die Farben bleiben gleich. `C-FIX(F-074)`.

## F-075: Jeti-Telemetrie ohne Messwerte liest hinter eine Tabelle
**Was:** Ist kein Messwert eingeschaltet, liefert `getNextActiveSensor()` die Nummer 0. Das ist die Gerätebezeichnung mit der Datenart 255. `createExTelemetryValueMessage()` holt damit `exDataTypeLen[255]`; die Tabelle hat 10 Einträge.
**Auslöser:** Jeti-Empfänger, kein Spannungs- und Stromsensor eingestellt, kein GPS, Beschleunigungssensor abgeschaltet, kein Barometer.
**Wirkung:** Der Zufallswert bestimmt, wie viele Bytes in den Rahmen geschrieben werden. Bei Werten über etwa 110 überschreibt das benachbarte Variablen.
**Nachweis:** Am C-Code, siehe `jeti_without_sensors_reads_past_table` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Ohne Messwerte sendet der Flugcontroller weiter nur die Bezeichnungen. `C-FIX(F-075)`.

## F-076: OSD: Reglertemperaturen bei acht Motoren laufen über den Textpuffer
**Was:** `osdElementEscTemperature()` schreibt mit DShot-Telemetrie 2 Zeichen und je Motor 4 in `elementBuff[32]`. Bei acht Motoren sind das 34 Zeichen und die 0.
**Auslöser:** Octocopter mit bidirektionalem DShot, Element `ESC_TMP` eingeschaltet, keine Reglertelemetrie über Draht.
**Wirkung:** Drei Bytes hinter dem Puffer werden bei jedem Zeichnen überschrieben.
**Nachweis:** Am C-Code, siehe `osd_esc_temperature_overflows` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Der Text endet nach 31 Zeichen. `C-FIX(F-076)`.

## F-077: OSD: Zeitalarm über 71 Minuten schlägt zu früh an
**Was:** `OSD_TIMER_ALARM(timer) * 60000000` rechnet in 32 Bit. Ab 72 Minuten läuft das Produkt über.
**Auslöser:** `osd_tim1` oder `osd_tim2` mit einem Alarm von 72 bis 255 Minuten.
**Wirkung:** Bei 72 Minuten blinkt die Zeit schon nach 26 Sekunden.
**Nachweis:** Am C-Code, siehe `osd_timer_alarm_wraps` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Vergleich in 64 Bit. Die Zeit selbst läuft nach 71,6 Minuten über, solche Alarme lösen deshalb nie aus. `C-FIX(F-077)`.

## F-078: OSD-Statistik: grösste Entfernung sinkt über 32,7 km wieder
**Was:** `stats.max_distance` ist `int16_t`, `GPS_distanceToHome` ist `uint16_t`. Ab 32768 m wird der gespeicherte Wert negativ und jeder folgende gilt als grösser.
**Auslöser:** Flug weiter als 32,7 km vom Startpunkt.
**Wirkung:** Die Statistik zeigt eine falsche, negative Entfernung; danach die zuletzt gemessene statt der grössten.
**Nachweis:** Am C-Code, siehe `osd_max_distance_shrinks` in `crates/bf-io/tests/c_side.rs`.
**Rust:** `u16`. `C-FIX(F-078)`.

## F-079: NMEA-Datum mit ungültigem Monat liest hinter den Kalender
**Was:** Beim ersten RMC-Satz stellt `writeGpsSolutionNmea()` die Uhr mit dem Datum aus dem Satz. `dateTimeToRtcTime()` greift ohne Prüfung auf `days[year % 4][month]` zu.
**Auslöser:** Datum mit Monat 0 oder über 12, solange die Uhr nicht steht.
**Wirkung:** Auf dem Flugcontroller ein falsches Datum, auf dem PC ein Absturz.
**Nachweis:** Am C-Code mit zufälligen Sätzen, siehe `matches_c` in `crates/bf-io/tests/gps_nmea.rs`.
**Rust:** Ungültige Daten stellen die Uhr nicht. `C-FIX(F-079)`.

## F-080: Datum in der Statistik hängt vom zuletzt gezeichneten Element ab
**Was:** `osdFormatRtcDateTime()` wählt das Format nach `activeElement.type`. Die Statistik nach dem Flug ruft es ausserhalb eines Elements auf; dort steht noch die Darstellung des zuletzt gezeichneten Elements.
**Auslöser:** Statistikzeile „Datum und Uhrzeit“ eingeschaltet, letztes sichtbares Element in Darstellung 2 oder 3.
**Wirkung:** Das Datum erscheint verkürzt oder fehlt, es steht nur die Uhrzeit da.
**Nachweis:** `osd_statistics` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Statistik und Startbild zeigen immer Datum und Uhrzeit. `C-FIX(F-080)`.

## F-081: Höchster Strom über 327,67 A fehlt in der Statistik
**Was:** `osdUpdateStats()` legt `getAmperage()` (32 Bit, 0,01 A) in einer `int16_t` ab. Darüber wird der Wert negativ und gilt nicht als neuer Höchstwert.
**Auslöser:** Strom über 327,67 A, bei grossen Koptern möglich.
**Wirkung:** Die Statistik zeigt einen zu kleinen Höchststrom.
**Nachweis:** `osd_statistics` in `crates/bf-io/tests/c_side.rs`.
**Rust:** `i32`. `C-FIX(F-081)`.

## F-082: AUX-Wert im OSD bleibt nach 71 Minuten stehen
**Was:** `osdProcessStats1()` vergleicht `currentTimeUs > osdAuxRefreshTimeUs` ohne Rücksicht auf den Überlauf der 32-Bit-Uhr. Liegt der nächste Termin knapp vor dem Überlauf und das nächste Bild danach, kommt der Termin erst in 71 Minuten.
**Auslöser:** Element `AUX_VALUE` sichtbar, Überlauf im Abstand zwischen Termin und nächstem Bild. Bei 12 Bildern je Sekunde etwa jeder zwölfte Überlauf.
**Wirkung:** Das OSD zeigt bis zu 71 Minuten lang einen alten Wert. Dieselbe Rechnung steht bei `osdStatsRefreshTimeUs`; dort dauert die Anzeige nur 60 Sekunden, die Statistik wird dann nicht mehr aufgefrischt.
**Nachweis:** `osd_aux_value_freezes` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Vergleich über die Differenz mit Vorzeichen. `C-FIX(F-082)`.

## F-083: Mittleres Gas im 3D-Betrieb falsch
**Was:** `rcStatsUpdate()` addiert das Gas in Prozent, im 3D-Betrieb auch negativ, zu einer `uint32_t`. Ist die Summe negativ, wird sie riesig, und der Mittelwert passt nicht mehr in `int8_t`.
**Auslöser:** 3D-Betrieb, überwiegend rückwärts drehende Motoren.
**Wirkung:** Die Statistik zeigt eine beliebige Zahl als mittleres Gas.
**Nachweis:** `osd_statistics` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Summe mit Vorzeichen. `C-FIX(F-083)`.

## F-084: Flugschreiber ohne Motoren schreibt einen Wert zu viel
**Was:** `writeIntraframe()` schreibt `motor[0]`, sobald die Feldgruppe Motoren eingeschaltet ist, ohne die Motorzahl zu prüfen. In den Kopfzeilen steht das Feld nur ab einem Motor.
**Auslöser:** Mischer ohne Motoren (`GIMBAL`, `PPM_TO_SERVO`) mit eingeschaltetem Flugschreiber.
**Wirkung:** Jeder I-Rahmen ist ein bis fünf Bytes länger als angekündigt. Das Leseprogramm deutet das nächste Feld falsch oder verwirft den Rahmen.
**Nachweis:** `blackbox_without_motors` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Motorwerte nur ab einem Motor. `C-FIX(F-084)`.

## F-085: JHEF435 steuert die Status-LED verkehrt herum
**Was:** Die Boardkonfiguration `JHEF435/config.h` setzt `LED0_INVERTED`, also „leuchtet bei high“. Auf dem Board leuchtet die blaue LED an PC13 bei low.
**Auslöser:** Immer, geprüft an einem Exemplar. Andere Ausführungen des Boards können abweichen.
**Wirkung:** Ein und Aus sind vertauscht: scharf ist die LED dunkel, scharfschaltbar leuchtet sie. Beim Blinken fällt es nicht auf.
**Nachweis:** 30.12.2026, `spec/evidence/T-678-H2/ergebnis.md`.
**Rust:** Die Boardkonfiguration bleibt wie im Original, die Firmware wertet `led_inversion` gleich aus. Abhilfe für den Benutzer: `set led_inversion = 0`. `C-COMPAT(F-085)`.

## F-086: Zeitzonen zwischen -1 und -59 Minuten verlieren das Vorzeichen
**Was:** `dateTimeFormat()` leitet das Vorzeichen aus den ganzen Stunden ab. Bei -30 Minuten sind das 0 Stunden, also `+`.
**Auslöser:** `timezone_offset_minutes` von -59 bis -1. Keine heutige Zeitzone liegt dort.
**Wirkung:** CLI und Kopfzeile des Flugschreibers melden `+00:30` statt `-00:30`; die Uhrzeit selbst stimmt.
**Nachweis:** `time_zone_sign` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Vorzeichen aus den Minuten. `C-FIX(F-086)`.

## F-087: Reglertelemetrie bleibt beim Überlauf der Uhr stehen
**Was:** `escSensorProcess()` teilt die 32-Bit-Mikrosekunden durch 1000 und vergleicht die Millisekunden als Zahl (`jetzt < Anfrage + 100`). Nach 71,6 Minuten beginnt die Uhr bei 0, der Vergleich bleibt dann bis zum nächsten Überlauf wahr.
**Auslöser:** Beim Überlauf ist eine Anfrage offen, und dieser Regler antwortet nicht, etwa weil die Leitung unterbrochen ist oder ein Rahmen verloren ging.
**Wirkung:** Bis zu 71 Minuten lang wird kein Regler mehr abgefragt. Das Alter der Daten zählt nicht weiter, die letzten Werte gelten als frisch: Akkuspannung, Strom und Drehzahl aus der Telemetrie stehen still, eine Akkuwarnung daraus bleibt aus.
**Nachweis:** `esc_sensor_hangs_when_the_clock_wraps` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Verstrichene Zeit mit `wrapping_sub` auf Mikrosekunden. `C-FIX(F-087)`.

## F-088: Ältere RunCam-Split-Kameras werden nie erkannt
**Was:** Bleibt die Anfrage nach Protokoll 1.0 ohne Antwort, stellt `runcamDeviceParseV2DeviceInfo()` die Anfrage für alte Kameras (Firmware bis 1.1.0) in die Warteschlange. Diese fasst einen einzigen Eintrag (`MAX_WAITING_RESPONSES` 1), und die abgelaufene Anfrage wird erst nach dem Aufruf entfernt. Das Einreihen misslingt, sein Ergebnis wird nicht geprüft.
**Wirkung:** Die alte Kamera wird genau einmal gefragt, ohne Wiederholung, und ihre Antwort wertet niemand aus: `isReady` und die Fähigkeiten bleiben 0. Die Kameratasten gehen nur, wenn der Benutzer `camera_control`-Fähigkeiten von Hand einträgt.
**Nachweis:** `old_cameras_are_never_ready` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Die abgelaufene Anfrage wird vor der Auswertung entfernt; danach folgt die Suche nach der alten Kamera mit den eingestellten Wiederholungen. `C-FIX(F-088)`.

## F-089: Antwort der Kamera mit falscher Prüfsumme schreibt über den Puffer hinaus
**Was:** Nach einer Antwort mit falscher Prüfsumme bleibt `recvRespLen` in `rcdeviceReceive()` stehen und zählt mit jedem weiteren Byte hoch. Geschrieben wird nach `recvBuf[recvRespLen]`, der Puffer hat 64 Byte, eine Grenze fehlt.
**Auslöser:** Störung auf der Leitung oder ein anderes Gerät an diesem Anschluss, das bis zur nächsten Wiederholung (Vorgabe 1 s) mehr als 64 Byte sendet.
**Wirkung:** Bis zu 192 Byte fremder Speicher werden überschrieben, das Verhalten danach ist offen, auch im Flug.
**Nachweis:** `camera_answer_overruns_the_buffer` in `crates/bf-io/tests/c_side.rs`.
**Rust:** Nach einer falschen Prüfsumme beginnt der Empfang neu, die Anfrage wartet weiter auf Antwort oder Wiederholung. `C-FIX(F-089)`.

## F-090: Nach einem unbekannten Befehl der Kamera bleibt die Lageanfrage tot
**Was:** `rcdeviceReceive()` setzt den Zustand nach einem unbekannten Befehl auf `RCDEVICE_PROTOCOL_HEADER` (0xCC, ein Bytewert) statt auf `RCDEVICE_STATE_WAITING_HEADER`. Diesen Zustand behandelt niemand. Nach 200 ms Pause springt der Zustand auf `WAITING_COMMAND` statt, wie der Kommentar sagt, auf das Warten nach dem Kopfbyte. Das nächste Kopfbyte gilt dann als unbekannter Befehl, und alles beginnt von vorn.
**Wirkung:** Ein einziger unbekannter Befehl oder ein gestörtes Byte genügt, und die Kamera erhält bis zum Neustart keine Lagedaten mehr.
**Nachweis:** `camera_requests_stop_after_an_unknown_command` in `crates/bf-io/tests/c_side.rs`.
**Rust:** In beiden Fällen wartet der Empfänger wieder auf das Kopfbyte. `C-FIX(F-090)`.

## F-091: Schreiben ohne verbundenen Regler meldet Erfolg
**Was:** `esc4wayProcess()` behandelt beim Befehl `cmd_DeviceWrite` nur bekannte Betriebsarten; der `default`-Zweig fehlt, anders als beim Lesen. Vor der ersten Verbindung ist die Betriebsart 0.
**Wirkung:** Der Rechner erhält `ACK_OK`, obwohl kein Byte zum Regler ging. Die üblichen Programme verbinden immer zuerst und sind nicht betroffen.
**Nachweis:** `writing_without_a_connection_reports_success` in `crates/bf-oracle-fc/tests/esc4way.rs`.
**Rust:** `ACK_I_INVALID_CMD` wie beim Lesen. `C-FIX(F-091)`.

## F-092: Lange Antwort des SimonK-Bootloaders schreibt über den Puffer hinaus
**Was:** `StkRcvPacket()` übernimmt die Länge aus der Antwort (bis 511) und schreibt so viele Bytes, ohne die Puffergrösse zu kennen: 256 Bytes beim Lesen, sonst 16 (`StkInBuf`).
**Auslöser:** Störung auf der Leitung oder ein Bootloader mit längeren Antworten. STK500v2 hängt beim Lesen einen zweiten Status an, dann genügen volle 256 Bytes.
**Wirkung:** Bis zu 253 Bytes Stapel oder 493 Bytes statischer Speicher werden überschrieben, während der Regler im Bootloader steht.
**Nachweis:** `long_simonk_answers_overrun_the_buffer` in `crates/bf-oracle-fc/tests/esc4way.rs`.
**Rust:** Überzählige Bytes zählen für die Prüfsumme und werden sonst verworfen. `C-FIX(F-092)`.

## F-093: Beim Überlauf der Mikrosekunden misslingt die Übertragung zum Regler
**Was:** `suart_getc_()` und `suart_putc_()` warten mit `while (micros() < btime)`. Läuft `btime` alle 71,6 Minuten über, endet das Warten sofort, und die Bits dauern wenige statt 52 µs. `ReadBit()` in `serial_4way_stk500v2.c` bricht mit `micros() > timeout_timer` ebenso zu früh ab; `suart_getc_()` vergleicht auch die Millisekunden so (nach 49,7 Tagen).
**Wirkung:** Eine einzelne Übertragung misslingt. Beim Flashen eines Reglers bricht der Vorgang ab, der Regler bleibt bis zum nächsten Versuch ohne Firmware.
**Nachweis:** `bits_shrink_when_the_clock_wraps` in `crates/bf-oracle-fc/tests/esc4way.rs`.
**Rust:** Vergleich der Differenz mit Vorzeichen. `C-FIX(F-093)`.

## F-094: Zenit-Anzeige im OSD zeigt ein beliebiges Zeichen
**Was:** `osdElementUpDownReference()` übergibt `symbol[direction]`, einen Zeiger auf "U" oder "D", an `%c`. Gedruckt wird das unterste Byte der Adresse.
**Wirkung:** Statt U oder D erscheint ein Zeichen, das vom Bau abhängt. Ist das Byte 0, fehlt die Anzeige ganz.
**Nachweis:** `compare_up_down` in `crates/bf-io/tests/osd_attitude.rs`.
**Rust:** Druckt U oder D. `C-FIX(F-094)`.

## F-095: Datum im OSD ab 2038 falsch
**Was:** `dateTimeToRtcTime()` und `rtcTimeToDateTime()` rechnen in `int32_t`. Ab Januar 2038 läuft die Sekundenzahl über, das Ergebnis liegt vor 2000. Betroffen ist jede Umrechnung in die Ortszeit und die lange Darstellung im OSD.
**Nachweis:** `clock_fixed_times` in `crates/bf-io/tests/osd_labels.rs`.
**Rust:** Das OSD druckt die übergebene Ortszeit ohne zweite Umrechnung. `C-FIX(F-095)`.

## F-096: GPS Rescue: Notabstieg nach dem Entschärfen
**Was:** `performSanityChecks()` (`src/main/flight/gps_rescue_multirotor.c:293`) entschärft bei erkanntem Absturz mit `rescueDisarmNow()`, kehrt aber nicht zurück. Steht schon ein Fehler an und ist die Höhe gültig, setzt `rescueEmergDescent()` die Phase von IDLE gleich wieder auf EMERG_DESCENT. Der Kopter ist entschärft, die Motoren stehen; die Phase stimmt nicht mehr, bis die Betriebsart endet.
**Nachweis:** `rescue_in_c_can_disarm` in `crates/bf-nav/tests/input.rs`.
**Rust:** Gleich wie C, weil es das Flugverhalten nicht ändert. `C-COMPAT(F-096)`.

## F-097: Lange Texte im OSD-Menü laufen nicht, Texte vor Untermenüs fehlen
**Was:** `runtimeEntryFlags[]` in `src/main/cms/cms.c` und der Parameter `flags` von `cmsDrawMenuEntry()` sind `uint8_t`, die Marken sind seit der Erweiterung 16 Bit breit. `SCROLLING_TICKER` (0x0400) und `OPTSTRING` (0x0100) gehen verloren.
**Wirkung:** Auswahltexte, die nicht in die Zeile passen, bleiben abgeschnitten stehen. Zusatztexte vor dem `>` eines Untermenüs, etwa die Frequenz im Menü des Videosenders, erscheinen nie.
**Rust:** Beides wirkt. `C-FIX(F-097)`. Das Vergleichsprogramm enthält dieselbe Berichtigung.
**Nebenbefund:** `rowIsSkippable()` prüft `row->flags == DYNAMIC`. Darin steckt auch die Art der Zeile, die Bedingung trifft nie zu; der Zeiger hält auf Zeilen, die nur anzeigen. Rust gleich, weil sich sonst die Bedienung der Kanalanzeige änderte. `C-COMPAT(F-097)`.

## F-098: Werte im OSD-Menü springen über die Grenze
**Was:** `cmsHandleKey()` prüft nur, ob der Wert vor dem Schritt kleiner als die Grenze ist, und addiert dann den ganzen Schritt.
**Auslöser:** MAX RPM (0 bis 65535, Schritt 100): Nach 65500 folgt 64. BEACON PERIOD, IBAT SCALE und alle Werte mit Schritt über 1, die nicht auf dem Raster stehen, überschreiten die Grenze; Zahlen ohne Vorzeichen laufen unten über.
**Wirkung:** Ein Tastendruck zu viel setzt die Drehzahlgrenze auf 64 U/min, nach dem Speichern dreht kein Motor mehr richtig.
**Rust:** Bleibt an der Grenze stehen. `C-FIX(F-098)`.

## F-099: OSD-Menü nach 71 Minuten träge
**Was:** `cmsUpdate()` rechnet `currentTimeMs = currentTimeUs / 1000`. Der Wert springt alle 71,6 Minuten auf 0, `lastCalledMs = millis()` nicht. Die Differenz ist danach falsch, ebenso `currentTimeUs > lastPolledUs + CMS_POLL_INTERVAL_US` in `cmsDrawMenu()` und der Vergleich für `displayHeartbeat()`.
**Wirkung:** Ab 71,6 Minuten nach dem Einschalten wirken Tasten sofort oder sehr spät; laufende Werte und der Heartbeat externer Anzeigen stehen bis zu 71 Minuten.
**Rust:** `millis` überall und Differenzen mit Überlauf. `C-FIX(F-099)`.

## F-100: Änderungen in MISC PP wirken erst nach dem nächsten Einrichten
**Was:** `cmsx_profileOtherOnExit()` ruft `pidInitConfig(currentPidProfile)` auf, bevor es die neuen Werte in das Profil schreibt.
**Wirkung:** Feedforward, TPA, D_MAX und die übrigen Werte des Menüs fliegen erst nach einem Profilwechsel oder Neustart mit.
**Rust:** Das Menü schreibt die Werte und fordert das Einrichten an; der Aufrufer führt es danach aus. `C-FIX(F-100)`.

## F-101: Pfeile für weitere Seiten fehlen auf langsamen Anzeigen
**Was:** `cmsDrawMenu()` merkt sich nur für einen Durchlauf, dass der Bildschirm gelöscht wurde. Reicht der Ausgabepuffer nicht für alle Zeilen, kehrt die Funktion vorher zurück, und die Pfeile werden nie gezeichnet.
**Wirkung:** Über MSP oder CRSF sieht man nicht, dass das Menü weitergeht.
**Rust:** Die Pfeile folgen, sobald alle Zeilen gezeichnet sind. `C-FIX(F-101)`.

## F-102: Hintergrund im OSD-Menü falsch angezeigt
**Was:** `cmsx_menuOsdOnEnter()` lädt `cms_background_type` nur innerhalb von `#ifdef USE_MAX7456`.
**Wirkung:** Auf Boards ohne MAX7456 steht dort immer der erste Wert, bis man ihn ändert.
**Rust:** Wird immer geladen. `C-FIX(F-102)`.

## F-103: Menü GPS RESCUE fehlt in jedem Bau
**Was:** `src/main/target/common_post.h:848` entfernt `USE_CMS_GPS_RESCUE_MENU`, wenn `USE_GPS_RESCUE` fehlt. `USE_GPS_RESCUE` wird aber erst in Zeile 926 aus `USE_GPS` abgeleitet, und danach setzt niemand das Menü wieder.
**Wirkung:** `cms_menu_gps_rescue_multirotor.c` ist toter Code, ausser jemand baut mit `USE_GPS_RESCUE`. Die Einstellungen sind nur über CLI und App erreichbar.
**Rust:** Das Menü ist da. `C-FIX(F-103)`.

## F-104: Speichergrösse im Blackbox-Menü schreibt über den Puffer hinaus
**Was:** `cmsx_BlackboxDeviceStorageUsed` und `…Free` haben 8 Bytes. `"%ld%s"` braucht für `131072KB` (Flash ab 100 MB) oder `124000MB` (Karte ab 100 GB) 9 Bytes.
**Wirkung:** Eine 0 landet im Nachbarpuffer; die Anzeige des belegten Speichers kann leer sein.
**Rust:** Puffer reicht. `C-FIX(F-104)`.

## F-105: Spektrum-Telemetrie zeigt falsche Längengrade und Höhen
**Was:** `srxlFrameGpsLoc()` (`src/main/telemetry/srxl.c`) setzt die Kennung "über 99 Grad" nur für `lon / GPS_DEGREES_DIVIDER > 99`, also nie für westliche Längen. `dec2bcd(altitudeLo % 100000)` nimmt `uint16_t`: Ab 6553,6 m stimmen die unteren Stellen nicht mehr. `srxlFrameGpsStat()` wandelt negative Kilometer in `uint16_t`.
**Wirkung:** 122° W erscheint im Sender als 22° W; Höhen von 6553,6 bis 9999,9 m sind falsch.
**Rust:** Betrag für Kennung und Höhe, vier untere Stellen (`% 10000`). `C-FIX(F-105)`.

## F-106: Spektrum-Sender kann ungültiges Videoband wählen
**Was:** `spektrumVtxControl()` (`src/main/io/spektrum_vtx_control.c`) liest `spek2commonBand[vtx.band]` mit 3 Bit Band (0 bis 7), die Tabelle hat 5 Einträge. Kanäle haben 4 Bit (0 bis 15), erlaubt sind 8; die Suche liefert dann Frequenz 0.
**Wirkung:** Bei reservierten Werten liest C hinter der Tabelle und speichert ein beliebiges Band, bei Kanal 9 bis 16 die Frequenz 0.
**Rust:** Befehle mit Band über 4 oder Kanal über 7 ändern Band und Kanal nicht. `C-FIX(F-106)`.

## F-107: Spektrum-Sender setzt bei MSP-Videosendern die Leistung auf 0
**Was:** `convertSpektrumVtxPowerIndex()` kennt nur RTC6705, SmartAudio und Tramp und liefert sonst 0. `spektrumVtxControl()` speichert diese 0 als neue Leistung.
**Wirkung:** Wer mit Walksnail, HDZero oder DJI über MSP den Kanal am Sender wechselt, verliert die eingestellte Leistungsstufe.
**Rust:** Ohne passende Tabelle bleibt die Leistung unverändert. `C-FIX(F-107)`.

## F-108: MAVLink-Position mit falschem Zeitstempel
**Was:** `mavlinkSendGpsGlobalPosition()` (`src/main/telemetry/mavlink.c`) schreibt `micros()` in das Feld `time_boot_ms`.
**Wirkung:** Die Bodenstation sieht Zeiten, die tausendmal zu schnell laufen und alle 71,6 Minuten auf 0 springen.
**Rust:** `millis`. `C-FIX(F-108)`.

## F-109: MAVLink-Nachrichtenintervalle
**Was:** `setMessageUpdateInterval()` ändert nur das Intervall, nicht den nächsten Zeitpunkt. `getMessageUpdateInterval()` rechnet `updateIntervalMs * 1000` in 32 Bit. `handleSetMessageInterval()` wandelt `param2 / 1000` ungeprüft in `uint32_t`; unendliche oder sehr grosse Werte sind undefiniert. `processMAVLinkTelemetry()` vergleicht Zeitpunkte mit `>=`, was nach 49,7 Tagen versagt.
**Wirkung:** Ein kürzeres Intervall wirkt erst nach Ablauf des alten; wer eine Nachricht im 10-Minuten-Takt auf 1 s stellt, wartet bis zu 10 Minuten. Intervalle über 71,6 Minuten werden falsch gemeldet.
**Rust:** Der nächste Zeitpunkt liegt höchstens ein neues Intervall voraus, 64-Bit-Rechnung, `param2` ohne endlichen Wert wird abgelehnt, Zeitvergleich über die Differenz. `C-FIX(F-109)`.

## F-110: MAVLink-Empfänger meldet bei sehr schwachem Signal volle Feldstärke
**Was:** `mavlinkParseRxStats()` (`src/main/rx/mavlink.c`) rechnet `scaleRange(-remrssi, -130, 0, 0, 1023)` in `uint16_t`. Für `remrssi` über 130 ist das Ergebnis negativ und läuft über.
**Wirkung:** Unter -130 dBm springt RSSI auf den Höchstwert, die Warnung für schwachen Empfang bleibt aus.
**Rust:** Auf 0 begrenzt. `C-FIX(F-110)`.

## F-111: Löschen einer leeren Logdatei zerstört die Dateitabelle der Speicherkarte
**Was:** `afatfs_ftruncate()` (`src/main/io/asyncfatfs/asyncfatfs.c`) nimmt auch Dateien ohne Cluster an, `startCluster` ist dann 0. Bei einer fortlaufenden Datei (Modus `as`, also jede Logdatei) schreibt `afatfs_FATFillWithPattern()` die FAT ab Eintrag 0 bis zum Anfang von `FREESPAC.E` als eine einzige Kette. Bei einer gewöhnlichen leeren Datei wird Eintrag 0 gelöscht.
**Wirkung:** Alle Dateien vor `FREESPAC.E` sind verloren. Im Flug passiert es, wenn die Aufzeichnung endet, bevor das erste Byte geschrieben ist: `BLACKBOX_STATE_SEND_HEADER` wartet nach dem Anlegen der Datei 100 ms, und ohne aufgezeichnete Daten löscht `blackboxDeviceEndLog(false)` die Datei. Nachweis mit dem unveränderten C: `crates/bf-oracle-fc/tests/fat_c.rs`, `unlink_of_an_empty_file`.
**Rust:** Ohne Cluster bleibt die FAT unverändert. `C-FIX(F-111)`.

## F-112: Suche nach freiem Platz auf fast voller Karte meldet belegte Cluster als frei
**Was:** `afatfs_findClusterWithCondition()` überspringt den freien Bereich `FREESPAC.E` in `*cluster`, rechnet aber `fatSectorIndex` und `fatSectorEntryIndex` nicht neu aus. Muss der nächste Sektor der FAT erst gelesen werden, fällt es nicht auf, weil die Suche dann neu beginnt. Liegt er im Zwischenspeicher, passen Cluster und Eintrag nicht mehr zusammen.
**Wirkung:** Selten, nur wenn vor `FREESPAC.E` alles belegt ist: Ein belegter Cluster wird überschrieben. Nachweis: `search_behind_the_free_file` in derselben Datei.
**Rust:** Stelle nach dem Überspringen neu berechnen. `C-FIX(F-112)`.

## F-113: Antwort der Speicherkarte ist nach einem Abbruch zufällig
**Was:** `sdcard_sendCommand()` (`src/main/drivers/sdcard_spi.c`) bricht die Übertragung ab, wenn die Karte nicht bereit wird, und liest dann `cmdResponse` ohne Wert. Bei `CMD0` gibt es diesen Wert zurück; der Kommentar davor verspricht, dass der Befehl trotzdem gesendet wird.
**Wirkung:** Eine Karte, die nach einem Fehler noch beschäftigt ist, kann zufällig als zurückgesetzt gelten. Der nächste Schritt scheitert dann, nach 8 Versuchen gilt die Karte als nicht vorhanden.
**Rust:** Abbruch heisst keine Antwort (0xFF). `C-FIX(F-113)`.

## F-114: Springen ab dem Zeiger springt zu weit
**Was:** `afatfs_fseek()` (`src/main/io/asyncfatfs/asyncfatfs.c:2133`) rechnet bei `AFATFS_SEEK_CUR` und positivem Abstand die Stelle ab Dateianfang aus, `afatfs_fseekInternal()` erwartet aber den Abstand ab dem Zeiger.
**Wirkung:** Keine in der Firmware, dort springt nichts ab dem Zeiger vorwärts. Wer die Funktion benutzt, landet um die alte Stelle zu weit hinten.
**Rust:** Abstand ab dem Zeiger. `C-FIX(F-114)`.

## F-115: Anzeigeseite für den Flugschreiber zeigt ab Datei 128 "Not ready yet"
**Was:** `blackboxGetLogFileNo()` (`src/main/blackbox/blackbox_io.c`) gibt die Nummer der Logdatei als `int8_t` zurück, die Nummern gehen bis 99999. OSD und Menü benutzen `blackboxGetLogNumber()` und sind richtig.
**Wirkung:** `showBBPage()` in `src/main/io/dashboard.c` zeigt für die Hälfte aller Nummern "Not ready yet" oder eine falsche Zahl.
**Rust:** Nummer als `i32`. `C-FIX(F-115)`.

## F-116: ExpressLRS am SPI überschreibt einen Rahmen, der noch gesendet wird
**Was:** `bufferMspResponse()` (`src/main/rx/expresslrs_telemetry.c`) schreibt die MSP-Antwort in `tlmBuffer`. Aus demselben Puffer sendet `getCurrentTelemetryPayload()` gerade Stück für Stück einen anderen Rahmen. Folgt auf die Antwort zuerst eine Gerätebeschreibung, überschreibt diese die wartende Antwort.
**Wirkung:** Der laufende Rahmen kommt gemischt an und fällt durch seine Prüfsumme; die MSP-Antwort geht verloren, wenn gleichzeitig nach dem Gerät gefragt wird.
**Rust:** Der Sender hat eine eigene Kopie, MSP-Antworten einen eigenen Speicher. `C-FIX(F-116)`.

## F-117: ExpressLRS am SPI bleibt bei langen MSP-Antworten stehen
**Was:** `processMspPacket()` ruft `handleCrsfMspFrameBuffer()` nur beim Eintreffen einer Anfrage auf. Eine Antwort über 58 Bytes braucht mehrere Aufrufe. Jede weitere Anfrage holt nur das nächste Stück der alten Antwort und bleibt selbst im Puffer liegen.
**Wirkung:** Skripte auf dem Sender, die mehr als 58 Bytes lesen (VTX-Tabelle, OSD-Belegung), bekommen verschobene oder keine Antworten.
**Rust:** Das nächste Stück folgt, sobald das vorige bestätigt ist. `C-FIX(F-117)`.

## F-118: ExpressLRS mit 1000 Hz und Telemetrie 1:2 überträgt nur halb so viele Daten
**Was:** `updateTelemetryBurst()` (`src/main/rx/expresslrs.c`) speichert `512 * 1000 / 2 / 1000 = 256` in `uint8_t telemetryBurstMax`, es bleibt 0, danach 1.
**Wirkung:** Jedes zweite Telemetriepaket enthält nur Verbindungswerte statt eines von 256. MSP und Telemetrie laufen mit halber Rate.
**Rust:** Rechnung in 32 Bit, höchstens 255. `C-FIX(F-118)`.

## F-119: Bitbang ohne Telemetrie zieht die Motorleitungen beim Start auf high
**Was:** `bbMotorConfig()` und `bbSetupDma()` (`src/platform/STM32/dshot_bitbang.c`) legen den Ruhepegel in `motorDevInit()` nach der Einstellung für die Antwort des Reglers fest. Ohne Telemetrie wird der Pin trotzdem auf high gesetzt, erst `bbPostInit()` stellt auf low um. Dazwischen liegt der ganze Start mit Sensoren und OSD (`src/main/fc/init.c`, Aufruf bei 569 und 1059).
**Wirkung:** Der Regler sieht beim Einschalten für Sekunden high und kann im Bootloader stehen bleiben. Mit Telemetrie ist die Leitung low. Nachweis: `bitbang_starts_high` in `crates/bf-oracle-hw/tests/bench.rs`.
**Rust:** Ruhepegel low in beiden Fällen, bis die Ausgabe bereit ist. `C-FIX(F-119)`.

## F-120: Timer-DShot mit Telemetrie schreibt in den laufenden Empfang
**Was:** `motorWriteAll()` beachtet das `false` von `pwmTelemetryDecode()` nicht. Es kommt, solange die Antwort des Reglers noch läuft (`dshotDMAHandlerCycleCounters`, Totzeit 35 µs und 16 Bits).
**Wirkung:** Ist die Schleife kürzer als Paket, Pause und Antwort (DShot150 mit 8 kHz: 142 µs gegen 125 µs), ändert der Treiber NDTR eines laufenden DMA-Stroms, und jedes zweite Paket fällt aus. `validateAndFixGyroConfig()` verhindert die Kombination nur im gewöhnlichen Fall. Nachweis im Prüfstand `crates/bf-oracle-hw`.
**Rust:** Während der Totzeit nichts schreiben, das nächste Paket folgt im nächsten Takt. `C-FIX(F-120)`.

## F-121: Ruhepegel der Bitbang-Ausgabe wird nur zur Hälfte geschrieben
**Was:** `bbSwitchToOutput()` schreibt `port->gpioIdleBSRR` mit `WRITE_REG(port->gpio->BSRRL, ...)`. BSRRL ist 16 Bit breit, die obere Hälfte (Pins auf low) geht verloren.
**Wirkung:** Ohne Telemetrie bleibt der Pin nach dem Umschalten beim alten Wert. Praktisch harmlos, weil er dort schon low ist.
**Rust:** Ganzes Wort nach BSRR. `C-FIX(F-121)`.

## F-122: GPS Rescue: Phase "nichts tun" ist unerreichbar
**Was:** `gpsRescueUpdate()` (`src/main/flight/gps_rescue_multirotor.c:603`) wechselt beim Start näher als 30 cm und unter der Landehöhe nach `RESCUE_DO_NOTHING`. Im selben Durchlauf entschärft `performSanityChecks()` aber schon unter 500 cm bei gleicher Höhenbedingung.
**Wirkung:** Der Zweig wird nie ausgeführt. Eine Rettung direkt am Startpunkt schaltet die Motoren sofort ab.
**Rust:** Gleiches Verhalten, der Zweig bleibt wie in C stehen. `C-COMPAT(F-122)`.

## F-123: Ungültige Zahlen erreichen die Motoren
**Was:** Weder `gyroUpdate()` noch `mixTable()` prüfen auf NaN oder unendlich. Ein NaN im Gyro bleibt in den Filtern stehen und erreicht jeden Motorwert. Ein NaN in `rcData` wird in `rcLookupThrottle()` (`src/main/fc/rc.c`) zum Index einer Tabelle.
**Wirkung:** Gering, weil Gyro und Kanäle als ganze Zahlen ankommen; nur ein Rechenfehler könnte NaN erzeugen. Dann wäre die Ausgabe undefiniert, und die Filter erholen sich nicht.
**Rust:** Ungültige Gyrowerte ergeben für diesen Takt den Ruhewert, ungültige Motorwerte schalten ab. `C-FIX(F-123)`.

## F-124: SmartPort: letztes Stück einer MSP-Antwort enthält alte Bytes vom Stapel
**Was:** `smartPortSendMspResponse()` legt `payload` ohne Vorbelegung an und kopiert nur `dataSize` Bytes. Ist das letzte Stück kürzer als 6 Bytes, gehen die übrigen Bytes unbestimmt auf die Leitung.
**Wirkung:** Gering: Der Empfänger kennt die Länge der Antwort und überliest den Rest.
**Rust:** Mit 0 aufgefüllt. `C-FIX(F-124)`.

## F-125: Schreiben im letzten Sektor einer Datei zerstört die folgenden Bytes
**Was:** `afatfs_fileLockCursorSectorForWrite()` (`src/main/io/asyncfatfs/asyncfatfs.c:1920`) liest einen Sektor vor dem Schreiben nur, wenn der Zeiger mitten im Sektor steht oder die Datei hinter dem Sektor weitergeht (`offsetOfEndOfSector < logicalSize`). Beginnt das Schreiben an der Sektorgrenze und endet die Datei in diesem Sektor, fehlt das Lesen.
**Wirkung:** Alles hinter den geschriebenen Bytes bis zum Dateiende wird mit altem Pufferinhalt überschrieben. Die Aufzeichnung ist nicht betroffen, weil sie nur anhängt.
**Rust:** Verglichen wird der Anfang des Sektors. `C-FIX(F-125)`. Nachweis: `boundary_write_keeps_tail` in `crates/bf-fat/tests/cursor.rs`.

## F-126: Automatisches Entschärfen rechnet beim Überlauf der Uhr falsch
**Was:** `processRxModes()` (`src/main/fc/core.c:1048`) prüft `currentTimeUs > disarmAt`. Die Uhr läuft nach 71 min über; `disarmAt = currentTimeUs + autoDisarmDelayUs` kann vorher schon klein sein.
**Wirkung:** In den letzten Sekunden vor dem Überlauf schalten die Motoren bei Gas unten sofort ab statt nach `auto_disarm_delay`. Betroffen ist nur Scharfschalten über die Knüppel mit MOTOR_STOP und ohne Airmode.
**Rust:** Vergleich über die Differenz. `C-FIX(F-126)`.

## F-127: Überschriften im OSD-Menü mit falschem Profil
**Was:** Das Menü LAUNCH CONTROL (`src/main/cms/cms_menu_imu.c`) zeigt `pidProfileIndexString`, setzt den Text beim Öffnen aber nie; das macht nur das PID-Menü.
**Wirkung:** Hinter der Überschrift steht nichts oder ein früher gewähltes Profil. Eingestellt wird das richtige Profil.
**Rust:** Überschrift ohne Profil. `C-FIX(F-127)`.

## F-128: FF AVERAGING lässt sich auf einen Wert ohne Namen stellen
**Was:** Der Eintrag in `src/main/cms/cms_menu_imu.c` erlaubt den Index 4, `lookupTableFeedforwardAveraging` hat aber nur vier Namen (0 bis 3).
**Wirkung:** Das Menü zeigt Text aus der Nachbartabelle und speichert den Wert 4, den die Befehlszeile nicht kennt.
**Rust:** Der Wert bleibt erreichbar, damit die Bedienung gleich ist; ohne fremden Speicher zu lesen. `C-COMPAT(F-128)`.

## F-129: Alarm RSSI DBM geht im OSD-Menü bis +20
**Was:** `src/main/cms/cms_menu_osd.c:262` benutzt `CRSF_SNR_MAX` statt `CRSF_RSSI_MAX` als Obergrenze; die Befehlszeile erlaubt höchstens 0.
**Wirkung:** Werte über 0 sind einstellbar und lösen den Alarm immer aus.
**Rust:** Gleiches Verhalten. `C-COMPAT(F-129)`.

## F-130: PID-Frequenz im Blackbox-Menü schreibt ab 10 kHz über den Puffer
**Was:** `cmsx_pidFreq` hat 8 Bytes, `"%1d.%02dKHZ"` braucht ab 10 kHz neun (`src/main/cms/cms_menu_blackbox.c:233`).
**Wirkung:** Eine 0 landet in der Nachbarvariable.
**Rust:** Puffer reicht. `C-FIX(F-130)`.

## F-131: Bedingung für Schalter ab Kanal 19 schreibt ausserhalb von rcData
**Was:** `rxInit()` (`src/main/rx/rx.c:373`) benutzt `auxChannelIndex + 4` ungeprüft als Index von `rcData[18]`.
**Wirkung:** Nur mit beschädigter oder von Hand gesetzter Konfiguration (ARM auf AUX 15 oder höher).
**Rust:** Index wird geprüft. `C-FIX(F-131)`.

## F-132: Kurzer VTX-Rahmen über SRXL2 stellt den Videosender mit alten Daten
**Was:** `srxl2ProcessControlData()` (`src/main/rx/srxl2.c:216`) liest die Bytes 5 bis 11 ohne Prüfung der Rahmenlänge.
**Wirkung:** Ein zu kurzer, aber gültig gesicherter Rahmen setzt Band, Kanal und Leistung aus dem vorigen Rahmen. Kommt mit echten Empfängern nicht vor.
**Rust:** Gleiches Verhalten innerhalb des Puffers. `C-COMPAT(F-132)`.

## F-133: Videosender-Tabelle mit 0 Kanälen führt zur Division durch 0
**Was:** `SA_DEVICE_CHVAL_TO_BAND` (`src/main/io/vtx_smartaudio.c:96`) teilt durch `vtxTableChannelCount`, MSP erlaubt 0.
**Wirkung:** Der Cortex-M liefert 0, es entsteht Band 1 Kanal 1; auf anderen Kernen ein Absturz.
**Rust:** Ergebnis wie auf dem Cortex-M. `C-FIX(F-133)`.

## F-134: AT32: Mit gerader Parität wird ein zu kurzer Rahmen gesendet
**Was:** `uartReconfigure()` (`src/platform/AT32/serial_uart_at32bsp.c:66`) stellt immer `USART_DATA_8BITS` ein und schaltet die Parität danach dazu. Beim AT32F435 ersetzt das Paritätsbit dann das höchste Datenbit; nötig wären 9 Bits. Der STM32-Treiber macht es richtig.
**Wirkung:** Gesendete Bytes mit 8E1 oder 8E2 haben einen zu kurzen Rahmen ohne Bit 7. Empfangen klappt trotzdem: Mit der Einstellung des Originals kamen am JHEF435 alle 32 Testbytes richtig an, SBUS-Empfang ist also nicht betroffen. Gemessen mit dem Rust-Treiber in der Einstellung des Originals, nicht mit der Originalfirmware.
**Rust:** 9 Bits bei Parität, das Byte ohne Paritätsbit. Am JHEF435 gemessen: Senden und Empfangen mit 8E1 und 8E2 fehlerfrei. `C-FIX(F-134)`.

## F-135: Komprimiertes Auslesen der Aufzeichnung kann endlos laufen
**Was:** `serializeDataflashReadReply()` (`src/main/msp/msp.c:646`) liest in einer Schleife weiter, bis die Antwort voll oder der Speicher zu Ende ist. Liefert der Flash-Treiber 0 Bytes (Zeitüberschreitung, zum Beispiel `flash_w25n.c:868`), rückt die Adresse nicht vor.
**Wirkung:** Antwortet der Flash-Chip beim Herunterladen dauerhaft nicht mehr, hängt die Firmware in dieser Schleife.
**Rust:** Bricht ab und meldet die bis dahin gelesenen Bytes. `C-FIX(F-135)`.

## F-136: `gyroRateDps()` liefert Rohschritte statt °/s
**Was:** `gyroRateDps()` (`src/main/sensors/gyro_init.c:836`) teilt den Wert in °/s durch `scale` (°/s je Rohschritt). Heraus kommen Rohschritte des Sensors, nicht °/s wie der Name sagt. Einziger Aufrufer ist `MSP_RAW_IMU` (`src/main/msp/msp.c:1259`).
**Wirkung:** Kein Fehler im Betrieb, solange die Gegenseite Rohschritte erwartet; der Name führt in die Irre.
**Rust:** Gleiche Werte, weil Konfigurationswerkzeuge dieses Protokoll lesen. `C-COMPAT(F-136)`.

## F-137: AT32: iBUS-Telemetrie beantwortet nur jede zweite Anfrage
**Was:** `handleIbusTelemetry()` (`src/main/telemetry/ibus.c:111`) überliest nach jeder Antwort so viele Bytes, wie gesendet wurden, weil der Chip im Eindrahtbetrieb sein eigenes Echo empfange. Der AT32F435 empfängt es nicht (am JHEF435 gemessen: 256 Bytes gesendet, 0 empfangen, Empfang von aussen fehlerfrei).
**Wirkung:** Auf AT32-Boards geht nach jeder Antwort die nächste Anfrage des Empfängers verloren. Aus Code und Chipmessung abgeleitet, mit einem echten Empfänger nicht geprüft. Der iBUS-Empfänger mit geteiltem Anschluss ist kaum betroffen, er setzt den Zähler bei einer Pause zurück (`src/main/rx/ibus.c:97`).
**Rust:** `Ibus::without_echo()` für AT32 überliest nichts. `C-FIX(F-137)`.

## F-138: Meldung eines HD-VTX startet die Steuerung auch im Flug neu
**Was:** `MSP_SET_OSD_CANVAS` (`src/main/msp/msp.c:5036`) stellt beim ersten HD-VTX auf HD um, speichert und ruft `systemReset()` auf (Zeile 5050). Ob scharfgeschaltet ist, wird nicht geprüft.
**Wirkung:** Ist die Anzeige nicht schon auf HD eingestellt und trifft die Meldung erst nach dem Scharfschalten ein (z. B. VTX über einen Schalter eingeschaltet), startet die Steuerung im Flug neu und die Motoren stehen still. Aus dem Code abgeleitet, nicht geflogen.
**Rust:** Im scharfen Zustand wird die Meldung bestätigt, aber nicht übernommen. `C-FIX(F-138)`.

## F-139: `sensor_hardware mag` und `sensor_hardware pitot` mit überzähligem Komma
**Was:** `cliSensorHardware()` (`src/main/cli/cli.c:5703`) gibt bei einer einzelnen Sensorart alle Plätze der Namensliste aus. Ohne DroneCAN ist je einer leer (`NULL`). Die Ausgabe aller Sensorarten ohne Argument überspringt leere Plätze.
**Wirkung:** Nur Darstellung: `QMC5883P,,BMM350` und `MS4525,`. Mit dem laufenden C bestätigt.
**Rust:** Leere Plätze entfallen auch hier. `C-FIX(F-139)`.

## F-140: STM32F4 startet ohne Ende neu, wenn der höhere Takt nicht anläuft
**Was:** `OverclockRebootIfNecessary()` (`src/platform/STM32/startup/system_stm32f4xx.c:480`) vergleicht den laufenden Takt mit dem verlangten und startet bei einem Unterschied neu. Laufen Quarz oder PLL nicht an, bleibt der Takt bei 16 MHz, der Vergleich schlägt bei jedem Start fehl.
**Wirkung:** Das Board startet endlos neu und meldet sich nie am PC; nur der DFU-Taster hilft. Betrifft den F411 schon mit der Vorgabe (108 MHz). Aus dem Code abgeleitet, nicht am Board ausgelöst.
**Rust:** Verglichen wird die gespeicherte Stufe, es gibt höchstens einen Neustart. `C-FIX(F-140)`.
