// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/pg/flash.c und src/main/pg/max7456.c (Anschluss)

//! Flash-Speicher am SPI: Anschluss aus der Konfiguration und ein Selbsttest für `flash_test`, ohne Hardwarezugriff.

use bf_config::pg::{find, Config};
use bf_drivers::flash::FlashChip;
use bf_hal_api::spi::SpiDevice;
use bf_hal_stm32::gpio::Pin;

use crate::baro::{BUS_TYPE_SPI, PGN_BAROMETER_CONFIG};
use crate::gyro_wiring::{tag_to_pin, PGN_SPI_PIN_CONFIG};
use crate::hal::Gpio;

const PGN_FLASH_CONFIG: u16 = 506;
const PGN_MAX7456_CONFIG: u16 = 524;

/// SPI2 oder SPI3 mit den Pins und den Bausteinen daran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpiWiring {
    /// 2 oder 3
    pub bus: u8,
    pub sck: Pin,
    pub sdi: Pin,
    pub sdo: Pin,
    pub flash_cs: Option<Pin>,
    pub osd_cs: Option<Pin>,
    pub baro_cs: Option<Pin>,
}

/// Der Bus, an dem der Flash-Speicher hängt; ohne Flash der des OSD-Bausteins.
fn flash_bus(cfg: &Config) -> Option<u8> {
    let &[flash_cs, flash, ..] = cfg.bytes(find(PGN_FLASH_CONFIG)?) else {
        return None;
    };
    let &[_, osd_cs, osd, ..] = cfg.bytes(find(PGN_MAX7456_CONFIG)?) else {
        return None;
    };
    if flash_cs != 0 {
        Some(flash)
    } else if osd_cs != 0 {
        Some(osd)
    } else {
        None
    }
}

/// Der Bus, an dem der OSD-Baustein hängt.
pub fn osd_bus(cfg: &Config) -> Option<u8> {
    match cfg.bytes(find(PGN_MAX7456_CONFIG)?) {
        &[_, cs, bus, ..] if cs != 0 => Some(bus),
        _ => None,
    }
}

/// Bus des Flash-Speichers mit allen Bausteinen daran, siehe [`spi_wiring`].
pub fn flash_wiring(cfg: &Config, gpio: &Gpio) -> Option<SpiWiring> {
    spi_wiring(cfg, gpio, flash_bus(cfg)?)
}

/// `None`: `bus` ist weder 2 noch 3, fehlt, liegt auf fremden Pins, oder ein Pin ist nicht freigegeben. Alle CS-Pins
/// am Bus müssen bekannt sein, sonst antworten zwei Bausteine zugleich.
pub fn spi_wiring(cfg: &Config, gpio: &Gpio, bus: u8) -> Option<SpiWiring> {
    if bus != 2 && bus != 3 {
        return None;
    }
    // 5 Bytes je SPI
    let at = 5 * usize::from(bus - 1);
    let &[sck, sdi, sdo, ..] = cfg.bytes(find(PGN_SPI_PIN_CONFIG)?).get(at..at + 5)? else {
        return None;
    };
    let pin = |tag| tag_to_pin(tag).filter(|p| gpio.check(*p).is_ok());
    let (sck, sdi, sdo) = (pin(sck)?, pin(sdi)?, pin(sdo)?);
    // AF5 von SPI2: PB13 bis PB15. AF6 von SPI3: PC10 bis PC12 oder PB3 bis PB5
    let first = match (bus, sck) {
        (2, Pin { port: 1, num: 13 }) | (3, Pin { port: 2, num: 10 } | Pin { port: 1, num: 3 }) => {
            sck
        }
        _ => return None,
    };
    let next = |n| Pin {
        port: first.port,
        num: first.num + n,
    };
    if sdi != next(1) || sdo != next(2) {
        return None;
    }
    let cs = |tag: u8, device: u8| -> Option<Option<Pin>> {
        if tag == 0 || device != bus {
            return Some(None);
        }
        Some(Some(pin(tag)?))
    };
    let &[flash_cs, flash_bus, ..] = cfg.bytes(find(PGN_FLASH_CONFIG)?) else {
        return None;
    };
    let &[_, osd_cs, osd_bus, ..] = cfg.bytes(find(PGN_MAX7456_CONFIG)?) else {
        return None;
    };
    let &[baro_type, baro_bus, baro_cs, ..] = cfg.bytes(find(PGN_BAROMETER_CONFIG)?) else {
        return None;
    };
    Some(SpiWiring {
        bus,
        sck,
        sdi,
        sdo,
        flash_cs: cs(flash_cs, flash_bus)?,
        osd_cs: cs(osd_cs, osd_bus)?,
        baro_cs: cs(
            if baro_type == BUS_TYPE_SPI {
                baro_cs
            } else {
                0
            },
            baro_bus,
        )?,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    /// Seite lesen: Sie muss leer sein. `true`: nach dem Löschen
    Blank(u16, bool),
    Program(u16),
    /// Wartet auf Meldung und Baustein
    Written(u16),
    Verify(u16),
    Erasing,
    Done,
    Refused,
    Failed,
}

/// Beschreibt, liest und löscht den letzten Sektor. Beginnt nur, wenn er leer ist, und lässt ihn leer zurück.
/// `step` in der Hauptschleife aufrufen; ein Schritt bearbeitet höchstens eine Seite.
pub struct FlashTest {
    state: State,
    since_ms: u32,
    /// Bytes mit falschem Inhalt
    pub errors: u32,
    pub pages: u32,
    pub program_ms: u32,
    pub erase_ms: u32,
}

const PAGE: usize = 256;
/// Länger braucht kein Baustein für einen Sektor.
const LIMIT_MS: u32 = 10_000;

impl FlashTest {
    pub const fn new() -> Self {
        Self {
            state: State::Idle,
            since_ms: 0,
            errors: 0,
            pages: 0,
            program_ms: 0,
            erase_ms: 0,
        }
    }

    pub fn start(&mut self, now_ms: u32) {
        *self = Self {
            state: State::Blank(0, false),
            since_ms: now_ms,
            ..Self::new()
        };
    }

    pub fn state(&self) -> &'static str {
        match self.state {
            State::Idle => "IDLE",
            State::Done => "DONE",
            State::Refused => "NOT_EMPTY",
            State::Failed => "FAILED",
            _ => "RUNNING",
        }
    }

    pub fn step<F: FlashChip, B: SpiDevice>(&mut self, chip: &mut F, bus: &mut B) {
        let g = *chip.geometry();
        let pages = g.pages_per_sector;
        let base = g.total_size.saturating_sub(g.sector_size);
        let address = |page: u16| base + u32::from(page) * PAGE as u32;
        let now = bus.now_ms();
        let after = |page: u16, next: fn(u16) -> State, end: State| {
            if page + 1 < pages {
                next(page + 1)
            } else {
                end
            }
        };
        if usize::from(g.page_size) != PAGE || pages == 0 {
            self.state = State::Failed;
            return;
        }
        match self.state {
            State::Idle | State::Done | State::Refused | State::Failed => {}
            State::Blank(page, erased) => {
                let mut buf = [0u8; PAGE];
                let n = chip.read(bus, address(page), &mut buf);
                let wrong = buf.iter().filter(|b| **b != 0xFF).count() as u32;
                self.state = if n != PAGE {
                    State::Failed
                } else if erased {
                    self.errors += wrong;
                    after(page, |p| State::Blank(p, true), State::Done)
                } else if wrong > 0 {
                    State::Refused
                } else {
                    self.since_ms = now;
                    after(page, |p| State::Blank(p, false), State::Program(0))
                };
            }
            State::Program(page) => {
                let data = pattern(address(page));
                let (a, b) = data.split_at(100);
                let n = chip.program(bus, address(page), [a, b]);
                self.state = if n as usize == PAGE {
                    State::Written(page)
                } else {
                    State::Failed
                };
            }
            State::Written(page) => {
                if chip.written(bus).is_some() {
                    self.pages += 1;
                }
                if chip.is_ready(bus) {
                    self.program_ms = now.wrapping_sub(self.since_ms);
                    self.state = after(page, State::Program, State::Verify(0));
                }
            }
            State::Verify(page) => {
                let mut buf = [0u8; PAGE];
                let n = chip.read(bus, address(page), &mut buf);
                let wrong = buf
                    .iter()
                    .zip(pattern(address(page)))
                    .filter(|(a, b)| **a != *b);
                self.errors += wrong.count() as u32;
                self.state = after(page, State::Verify, State::Erasing);
                if n != PAGE {
                    self.state = State::Failed;
                } else if self.state == State::Erasing {
                    chip.erase_sector(bus, base);
                    // `now` von vor dem Schritt: Eine spätere Zeit ergäbe unten eine negative Dauer.
                    self.since_ms = now;
                }
            }
            State::Erasing => {
                self.erase_ms = now.wrapping_sub(self.since_ms);
                if chip.is_ready(bus) {
                    self.state = State::Blank(0, true);
                }
            }
        }
        let waiting = matches!(self.state, State::Written(_) | State::Erasing);
        if waiting && now.wrapping_sub(self.since_ms) > LIMIT_MS {
            self.state = State::Failed;
        }
    }
}

impl Default for FlashTest {
    fn default() -> Self {
        Self::new()
    }
}

/// Muster, das sich weder je Seite noch je Sektor wiederholt.
fn pattern(address: u32) -> [u8; PAGE] {
    core::array::from_fn(|i| {
        let a = address.wrapping_add(i as u32);
        (a.wrapping_mul(0x9E37_79B1) >> 24) as u8
    })
}
