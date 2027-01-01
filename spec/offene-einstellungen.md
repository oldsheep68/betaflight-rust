# Einstellungen, die der Port speichert, aber in der F405-Firmware noch nicht auswertet

Stand 1.1.2027, erzeugt mit `python3 spec/tools/unused_settings.py` (ursprünglich 31 von 92 Gruppen; dort stehen auch die Grenzen der Suche).
Anlass: `schedulerConfig` war portiert, aber nicht angeschlossen; auf dem F411 galt deshalb 25 statt 1.

**Zuerst, weil sie Hardware auf den vorhandenen Boards schalten:**
- angeschlossen am 1.1.2027 (`bf-core/src/signals.rs`, `bf-fw-stm32/src/signal_pins.rs`), Summer am BETAFPVF405 geprüft (40 Wechsel,
  0 Pegelfehler, still bei verbundener App), Schaltausgänge und Ruhepegel nur am PC:
  `beeperDevConfig`, `pinioConfig`, `pinioBoxConfig`, `pinPullupConfig`, `pinPulldownConfig`. Offen: Summer mit eigener
  Tonfrequenz (`beeper_frequency`, 8 der F4-Boards) bleiben stumm; Töne für Akku, GPS, ACC-Kalibrierung, Profilwechsel
  und Verstellung im Flug haben im Port noch keine Quelle; das DShot-Rufsignal wartet auf die Motorausgabe
- `serialUartConfig` (543): DMA der seriellen Schnittstellen
- `osdElementConfig`, `osdCustomTextConfig`, `displayPortProfileMax7456` (2045, 2044, 513): mit dem Anschluss des OSD

**Zu prüfen, ob sie an anderer Stelle schon wirken:** `boardConfig` (538), `modeActivationConfig` (553), `mspConfig` (557),
`usbDevConfig` (531).

**Mit ihrer Funktion:** `escSensorConfig`, `escSerialConfig`, `sdcardConfig`, `vtxIOConfig`, `rxSpiConfig`, `rxExpressLrsSpiConfig`,
`rxCc2500SpiConfig`, `flySkyConfig`, `spektrumConfig`, `ppmConfig`, `pwmConfig`, `tricopterMixerConfig`, `sonarConfig`,
`rangefinderConfig`, `dashboardConfig`, `transponderConfig`, `timeConfig`, `mcoConfig`
