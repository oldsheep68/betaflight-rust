# T-470: Update mit der unveränderten Betaflight App, 2026-12-29

App 2026.12.2 (9ed9a74) in Chrome unter Linux. Board direkt am PC (ausser beim Hänger unten).

| Datei | SHA-256 |
|---|---|
| `dist/betaflight_2026.12.2_STM32F411.hex` | `77d0af21ab6c84a02e325bf101808d473c59ef5b829d737da28966b9559718d4` |
| `dist/c_BLACKPILLF411.hex` | `ec58d333110527508c0741b2d0c68c4d4d43d411eb4707d6016d7adc070e3181` |

| Schritt | Ergebnis | Beleg |
|---|---|---|
| 1 Verbinden | Version 2026.12.2, `BLACKPILLF411` | Log der App, Bildschirmfoto nur lokal |
| 2 `failsafe_delay = 17`, `save` | 17 nach Neustart | per CLI am Board gelesen |
| 3 Update ohne Löschen | geflasht, Rust meldet sich 08:12:20; `failsafe_delay` danach weiterhin 17 | Kernel-Log; 17 vom Nutzer in der App gelesen |
| 4 C-Original mit Löschen | C meldet sich 08:14:41 (bcdDevice 2.00) | Kernel-Log |
| 5 Rust mit Löschen | Rust meldet sich 08:15:15, `failsafe_delay = 15`, ohne `uptime_ms`, also Release-Hex | per CLI am Board gelesen |

Vor Schritt 3 stand das Board ab 08:08:21 schon einmal im Bootloader; der Nutzer hatte versehentlich zuerst `dist/betaflight_2026.12.2_STM32F405.hex` geflasht. Das Board meldete sich danach nicht mehr. Um 08:12:05 stand es wieder im Bootloader und bekam das F411-Hex, die Einstellung 17 blieb auch dabei erhalten. Die App verhindert ein lokales Hex für den falschen Chip nicht.

## Hänger am USB-Verteiler (058f:6254)
Erster Versuch mit der Black Pill am Verteiler: Nach `save` bekam die App 10 s lang keine Antwort, das Flashen blieb bei "Initiating reboot to bootloader" stehen.
RAM und USB-Register über ST-Link gelesen: 6 × `MSP_API_VERSION` empfangen, 6 Antworten erzeugt, die erste lag sendebereit im Endpunkt 2 (`DIEPCTL2 = 0x80888040`, `DIEPTSIZ2 = 0x00080000`), der PC holte sie nicht ab.
Gegentest direkt am PC: 25 Neustarts mit sofortigem Verbinden, 0 Fehler. Am Verteiler nicht wiederholt.
