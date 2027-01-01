+++
id = "T-655"
title = "AT32F435: Systemtakt 288 MHz"
status = "done"
layer = "driver"
depends = ["T-310"]
requirements = ["REQ-CLK-002"]
targets = []
paths = ["crates/bf-hal-at32/src/clock.rs", "crates/bf-hal-at32/tests/clock.rs"]
context = [
  "crates/bf-hal-at32/src/mmio.rs",
  "crates/bf-hal-at32/tests/common/mod.rs",
  "crates/bf-hal-at32/src/regs.rs",
  "ref/betaflight/src/platform/AT32/startup/at32f435_437_clock.c:39-117",
  "ref/betaflight/lib/main/AT32F43x/drivers/src/at32f435_437_crm.c:47-76",
  "ref/betaflight/lib/main/AT32F43x/drivers/src/at32f435_437_crm.c:141-161",
  "ref/betaflight/lib/main/AT32F43x/drivers/src/at32f435_437_crm.c:646-660",
]

[[test]]
id = "T-655-T1"
level = "host"
command = 'cargo test -p bf-hal-at32 --test clock'
measure = 'Reihenfolge und Werte der Registerzugriffe, jede Zeitgrenze einzeln'
expect = '288/144/144 MHz aus HEXT; bei jedem Ausfall 8 MHz aus HICK, nie eine Endlosschleife'
verifies = ["REQ-CLK-002"]
+++

# AT32F435: Systemtakt 288 MHz

## Ziel
Der Chip läuft mit 288 MHz aus dem 8-MHz-Quarz. Fehlt der Quarz, läuft er mit 8 MHz weiter, statt wie C endlos zu warten.

## Kontext
Alle Registerzugriffe gehen über `Mmio`, nie über Zeiger oder das PAC. Adressen und Bits stehen in `regs.rs` und werden nicht neu definiert. Der Test nutzt `Model` aus `tests/common/mod.rs` (`mod common;`); ein Hook spielt die Hardware. Beide Dateien nicht ändern.

## Schnittstelle
```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum ClockSource { Hext, Hick }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clocks { pub sysclk_hz: u32, pub pclk1_hz: u32, pub pclk2_hz: u32, pub source: ClockSource }
pub const POLLS: u32 = 0x3000; // C: HEXT_STARTUP_TIMEOUT, hier für jedes Warten
pub fn init(m: &impl Mmio) -> Clocks;
```

## Vorgaben
Genau diese Reihenfolge, jedes Warten mit `m.wait(.., POLLS)`:
1. `CRM_APB1EN` Bit PWC setzen. `PWC_LDOOV` Bits 0–2 = 1 (1,3 V). `FLASH_DIVR` Bits 0–1 = 1 (Teiler 3).
2. `crm_reset`: `HICKEN` setzen, auf `HICKSTBL` warten, `CRM_CFG` Bits 0–1 = 0, auf Bits 2–3 = 0 warten, in `CRM_CTRL` die Bits `0x010D0000` löschen, dann schreiben: `CRM_CFG` = 0, `CRM_PLLCFG` = 0x00033002, `CRM_MISC1` = 0, `CRM_CLKINT` = 0x009F0000.
3. `HEXTEN` setzen, auf `HEXTSTBL` warten.
4. `CRM_PLLCFG`: ms = 1, ns = 72, fr = 1 (Teiler 2), Bit 22 = 1; übrige Bits bleiben. `PLLEN` setzen, auf `PLLSTBL` warten.
5. `CRM_CFG`: ahbdiv = 0, apb2div = 4, apb1div = 4 (je Teiler 2), übrige Bits bleiben.
6. `CRM_MISC2` Bits 4–5 = 3 (Auto-Step an). `CRM_CFG` Bits 0–1 = 2 (PLL). Auf Bits 2–3 = 2 warten. Bits 4–5 = 0.
7. USB-Takt 48 MHz: `CRM_MISC2` Bits 12–15 = 0xB, `CRM_MISC1` Bit `hick_to_usb` bleibt 0 (Schritt 2 hat das Register gelöscht, kein weiterer Zugriff).

- Zeitgrenze in 3, 4 oder 6: Systemtakt auf HICK (`CRM_CFG` = 0), Auto-Step aus, `PLLEN` und `HEXTEN` löschen, `Clocks` mit dreimal 8_000_000 und `Hick` liefern. Spannung und Flash-Teiler bleiben, sie sind auch für 8 MHz gültig.
- Zeitgrenze in Schritt 2: ohne weitere Schritte ebenfalls 8 MHz und `Hick` liefern.
- Der C-Code wartet in allen Fällen endlos. Diese Abweichung mit `C-FIX(F-023)` kennzeichnen.
- Tests: Hook setzt die Bereit-Bits. Je ein Fall: alles gut (vollständige Folge aus `writes()` vergleichen), kein HICK, kein HEXT, keine PLL, Umschalten bleibt aus. Dazu Startwerte ungleich 0 in jedem Register, damit fehlendes Löschen und falsche Masken auffallen.

## Nicht im Umfang
- andere Quarze als 8 MHz: C kennt für diesen Chip nur 8 MHz
- Übertakten, GPIO-Takte

## Fertig wenn
- Test bestanden
