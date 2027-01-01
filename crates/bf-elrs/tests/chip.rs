// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich des Funkbausteins mit dem C-Original: Start, Einrichten aller Betriebsarten,
//! Sendeleistung, Empfang und Messwerte. T-1674.
#[path = "common/chip.rs"]
mod common;
use common::*;

use bf_oracle::Rng;
use std::cell::{Cell, RefCell};

/// Einstellungen wie in `chip_world.rs`: Domain 0 ist ISM2400, also der SX1280.
fn settings() -> Settings {
    Settings {
        uid: [0, 0, 1, 2, 3, 4],
        rate: 3,
        model: 0xFF,
        ..Default::default()
    }
}

/// Ereignisse von C, wie sie `begin` nachbildet: bis vor den ersten Timer oder das Lauschen
/// am Interrupt-Pin, beides kommt in C erst nach `sx1280Init` dazu.
fn begin_events(c: &CElrs) -> Vec<Event> {
    let events = c_events(c);
    let end = events
        .iter()
        .position(|e| matches!(e, Event::TimerSetup(_) | Event::Listen))
        .unwrap_or(events.len());
    events[..end].to_vec()
}

#[test]
fn start_matches_c() {
    for v4 in [false, true] {
        let c = CElrs::new(v4, true);
        c.set_time(1_000_000);
        assert!(c.start(settings(), false), "v4={v4}");
        // Nach dem Start wartet C nicht auf BUSY, erst die Interrupt-Kette tut das
        assert!(!c.waits(BUSY), "v4={v4}");
        let expected = begin_events(&c);

        let bus = SimBus {
            us: 1_000_000,
            ..Default::default()
        };
        let mut sx = Sx1280::new(bus);
        assert!(sx.begin(), "v4={v4}");
        assert_eq!(sx.bus.events, expected, "v4={v4}");
        assert_eq!(sx.bus.reset, None, "v4={v4}");
    }
}

#[test]
fn no_chip_is_false() {
    // Kennung 0 oder 65535: kein Baustein
    for (msb, lsb) in [(0x00u8, 0x00u8), (0xFF, 0xFF)] {
        let mut c = CElrs::new(true, true);
        c.set_time(1_000_000);
        c.chip().registers[0x153] = msb;
        c.chip().registers[0x154] = lsb;
        assert!(!c.start(settings(), false), "Kennung {msb:#04x} {lsb:#04x}");
        // Auch ohne Baustein richtet C den Interrupt am DIO-Pin ein
        assert!(c.waits(DIO), "Kennung {msb:#04x} {lsb:#04x}");

        let mut bus = SimBus {
            us: 1_000_000,
            ..Default::default()
        };
        bus.chip.registers[0x153] = msb;
        bus.chip.registers[0x154] = lsb;
        let mut sx = Sx1280::new(bus);
        assert!(!sx.begin(), "Kennung {msb:#04x} {lsb:#04x}");
        assert_eq!(
            sx.bus.events,
            begin_events(&c),
            "Kennung {msb:#04x} {lsb:#04x}"
        );
    }
}

/// Tabellen der Betriebsarten. C: `sx1280LoraBandwidths_e`, `sx1280LoraSpreadingFactors_e`,
/// `sx1280LoraCodingRates_e`, `SX1280_RadioFlrcBandwidths_t`, `SX1280_RadioFlrcCodingRates_t`,
/// `SX1280_RadioFlrcGaussianFilter_t` in src/main/drivers/rx/rx_sx1280.h
const LORA_BW: [u8; 4] = [0x34, 0x26, 0x18, 0x0A];
const LORA_SF: [u8; 8] = [0x50, 0x60, 0x70, 0x80, 0x90, 0xA0, 0xB0, 0xC0];
const LORA_CR: [u8; 7] = [0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07];
const FLRC_BW: [u8; 6] = [0x45, 0x69, 0x86, 0xAA, 0xC7, 0xEB];
const FLRC_CR: [u8; 3] = [0x00, 0x02, 0x04];
const FLRC_BT: [u8; 3] = [0x00, 0x10, 0x20];

fn pick(rng: &mut Rng, table: &[u8]) -> u8 {
    table[rng.next_u32() as usize % table.len()]
}

/// 3000 Betriebsarten: zuerst FLRC mit Synchronwörtern, die mit 0x8C38 oder 0x630E anfangen
/// und deren letztes Byte 0 bis 255 durchläuft (C: Byte-Tausch in `sx1280SetPacketParamsFlrc`),
/// dann zufällige aus beiden Tabellen.
fn setups(rng: &mut Rng) -> Vec<Setup> {
    let mut out = Vec::new();
    for prefix in [0x8C38u32, 0x630E] {
        for cr in FLRC_CR {
            for last in 0..=255u8 {
                out.push(Setup {
                    modulation: Modulation {
                        flrc: true,
                        bw: pick(rng, &FLRC_BW),
                        sf: pick(rng, &FLRC_BT),
                        cr,
                    },
                    freq: rng.next_u32(),
                    preamble: rng.next_u32() as u8,
                    iq_inverted: rng.next_u32() & 1 != 0,
                    sync_word: prefix << 16
                        | u32::from(rng.next_u32() as u8) << 8
                        | u32::from(last),
                    crc_seed: rng.next_u32() as u16,
                });
            }
        }
    }
    while out.len() < 3000 {
        let flrc = rng.next_u32() & 1 != 0;
        let modulation = if flrc {
            Modulation {
                flrc: true,
                bw: pick(rng, &FLRC_BW),
                sf: pick(rng, &FLRC_BT),
                cr: pick(rng, &FLRC_CR),
            }
        } else {
            Modulation {
                flrc: false,
                bw: pick(rng, &LORA_BW),
                sf: pick(rng, &LORA_SF),
                cr: pick(rng, &LORA_CR),
            }
        };
        out.push(Setup {
            modulation,
            freq: rng.next_u32(),
            preamble: rng.next_u32() as u8,
            iq_inverted: rng.next_u32() & 1 != 0,
            sync_word: rng.next_u32(),
            crc_seed: rng.next_u32() as u16,
        });
    }
    out
}

#[test]
fn configure_matches_c() {
    let c = CElrs::new(true, true);
    c.set_time(1_000_000);
    // SAFETY: Signatur wie in src/main/drivers/rx/rx_sx1280.c:437
    let config = unsafe {
        c.c.func::<extern "C" fn(u8, u8, u8, u32, u8, bool, u32, u16, bool)>("sx1280Config")
    };
    c_events(&c);

    let mut rng = Rng::new(1);
    let mut sx = Sx1280::new(SimBus::default());
    sx.bus.us = 1_000_000;
    for (i, setup) in setups(&mut rng).iter().enumerate() {
        let m = &setup.modulation;
        config(
            m.bw,
            m.sf,
            m.cr,
            setup.freq,
            setup.preamble,
            setup.iq_inverted,
            setup.sync_word,
            setup.crc_seed,
            m.flrc,
        );
        let expected = c_events(&c);

        sx.bus.events.clear();
        sx.configure(setup);
        assert_eq!(sx.bus.events, expected, "Setup {i}: {setup:?}");
        assert_eq!(sx.flrc, m.flrc, "Setup {i}: {setup:?}");
    }
}

#[test]
fn power_matches_c() {
    let c = CElrs::new(true, true);
    // SAFETY: Signatur wie in src/main/drivers/rx/rx_sx1280.c:465
    let set_power = unsafe { c.c.func::<extern "C" fn(i8)>("sx1280SetOutputPower") };
    c_events(&c);

    let mut sx = Sx1280::new(SimBus::default());
    for dbm in -18..=13i8 {
        set_power(dbm);
        let expected = c_events(&c);

        sx.bus.events.clear();
        sx.power(dbm);
        assert_eq!(sx.bus.events, expected, "dbm={dbm}");
    }
}

#[test]
fn receive_matches_c() {
    let c = CElrs::new(true, true);
    c.set_time(1_000_000);
    // SAFETY: Signatur wie in src/main/drivers/rx/rx_sx1280.c:572
    let start_rx = unsafe { c.c.func::<extern "C" fn()>("sx1280StartReceiving") };
    c_events(&c);

    let mut sx = Sx1280::new(SimBus::default());
    sx.bus.us = 1_000_000;

    start_rx();
    let expected = c_events(&c);
    sx.bus.events.clear();
    sx.receive();
    assert_eq!(sx.bus.events, expected);

    // Solange eine Kette läuft, tut sich nichts. C: `sx1280Processing`
    c.c.write("rx_sx1280.c:sx1280Processing", 5u32);
    start_rx();
    assert!(c_events(&c).is_empty());
    sx.since = Some(5);
    sx.bus.events.clear();
    sx.receive();
    assert!(sx.bus.events.is_empty());
}

#[test]
fn stats_matches_c() {
    let c = CElrs::new(true, true);
    // SAFETY: Signatur wie in src/main/drivers/rx/rx_sx1280.c:580
    let get_stats = unsafe {
        c.c.func::<extern "C" fn(*mut i8, *mut i8)>("sx1280GetLastPacketStats")
    };
    let mut sx = Sx1280::new(SimBus::default());
    for flrc in [false, true] {
        // C: `sx1280PacketMode`, 1 LoRa, 3 FLRC
        c.c.write("rx_sx1280.c:sx1280PacketMode", if flrc { 3u8 } else { 1u8 });
        sx.flrc = flrc;
        for a in 0..=255u8 {
            for b in 0..=255u8 {
                c.c.write("rx_sx1280.c:packetStats", [a, b]);
                let mut rssi = 0i8;
                let mut snr = 0i8;
                get_stats(&mut rssi, &mut snr);
                sx.status = [a, b];
                assert_eq!(sx.stats(), (rssi, snr), "flrc={flrc} status=[{a}, {b}]");
            }
        }
    }
}

/// Bus, dessen BUSY immer 1 ist und dessen Uhr bei jedem Abfragen um 100 µs weiterzählt.
#[derive(Default)]
struct HungBus {
    us: Cell<u32>,
    sent: RefCell<Vec<Vec<u8>>>,
}

impl Bus for HungBus {
    fn micros(&self) -> u32 {
        let us = self.us.get();
        self.us.set(us + 100);
        us
    }
    fn millis(&self) -> u32 {
        self.micros() / 1000
    }
    fn delay_ms(&mut self, _ms: u32) {}
    fn timer_setup(&mut self, _reload: u16) {}
    fn timer_reload(&mut self, _reload: u16) {}
    fn timer_start(&mut self, _reload: u16) {}
    fn timer_stop(&mut self) {}
    fn reset(&mut self, _level: Option<bool>) {}
    fn busy(&self) -> bool {
        true
    }
    fn watch_busy(&mut self, _on: bool) {}
    fn listen(&mut self) -> bool {
        false
    }
    fn transfer(&mut self, data: &mut [u8]) {
        self.sent.borrow_mut().push(data.to_vec());
    }
    fn start(&mut self, data: &[u8]) {
        self.sent.borrow_mut().push(data.to_vec());
    }
}

#[test]
fn busy_hangs() {
    let mut sx = Sx1280::new(HungBus::default());
    sx.receive();
    // Nach gut 1000 µs wird trotzdem gesendet
    let sent = sx.bus.sent.borrow();
    assert_eq!(sent.as_slice(), &[vec![0x82, 0x00, 0xFF, 0xFF]]);
    let us = sx.bus.us.get();
    assert!((1100..=1500).contains(&us), "us={us}");
}

/// Alle 256 Leistungswerte statt nur -18 bis 13: Bei dbm ab 108 läuft `power + 18`
/// über. C rechnet in `int` und kürzt auf `uint8_t`, Rust mit `wrapping_add` auf `i8`.
/// T-5674: keine Abweichung gefunden.
#[test]
fn power_all_values_matches_c() {
    let c = CElrs::new(true, true);
    // SAFETY: Signatur wie in src/main/drivers/rx/rx_sx1280.c:465
    let set_power = unsafe { c.c.func::<extern "C" fn(i8)>("sx1280SetOutputPower") };
    c_events(&c);
    let mut sx = Sx1280::new(SimBus::default());
    for dbm in i8::MIN..=i8::MAX {
        set_power(dbm);
        let expected = c_events(&c);
        sx.bus.events.clear();
        sx.power(dbm);
        assert_eq!(sx.bus.events, expected, "dbm={dbm}");
    }
}

/// Alle 256 Präambellängen bei FLRC statt Zufallsstichprobe: C kürzt unter 8 auf 8 und
/// schiebt `((p / 4) - 1) << 4` in `int`, ab p = 68 über 8 Bit hinaus; Rust rechnet in
/// `u16` und kürzt mit `as u8`. T-5674: keine Abweichung gefunden.
#[test]
fn flrc_preamble_all_matches_c() {
    let c = CElrs::new(true, true);
    c.set_time(1_000_000);
    // SAFETY: Signatur wie in src/main/drivers/rx/rx_sx1280.c:437
    let config = unsafe {
        c.c.func::<extern "C" fn(u8, u8, u8, u32, u8, bool, u32, u16, bool)>("sx1280Config")
    };
    c_events(&c);
    let mut sx = Sx1280::new(SimBus::default());
    sx.bus.us = 1_000_000;
    for cr in FLRC_CR {
        for preamble in 0..=255u8 {
            let setup = Setup {
                modulation: Modulation {
                    flrc: true,
                    bw: FLRC_BW[0],
                    sf: FLRC_BT[0],
                    cr,
                },
                freq: 0x0102_0304,
                preamble,
                iq_inverted: false,
                sync_word: 0x1122_3344,
                crc_seed: 0x0506,
            };
            config(
                FLRC_BW[0],
                FLRC_BT[0],
                cr,
                setup.freq,
                preamble,
                false,
                setup.sync_word,
                setup.crc_seed,
                true,
            );
            let expected = c_events(&c);
            sx.bus.events.clear();
            sx.configure(&setup);
            assert_eq!(sx.bus.events, expected, "cr={cr:#04x} preamble={preamble}");
        }
    }
}

/// Kennungs-Grenzen mit gemischten Bytes: Nur 0x0000 und 0xFFFF heißen "kein Baustein",
/// nicht schon ein einzelnes Byte. T-5674: keine Abweichung gefunden.
#[test]
fn begin_firmware_boundaries_matches_c() {
    for (msb, lsb) in [(0x00u8, 0xFFu8), (0xFF, 0x00), (0x12, 0x34)] {
        let mut c = CElrs::new(true, true);
        c.set_time(1_000_000);
        c.chip().registers[0x153] = msb;
        c.chip().registers[0x154] = lsb;
        let c_ok = c.start(settings(), false);
        let expected = begin_events(&c);

        let mut bus = SimBus {
            us: 1_000_000,
            ..Default::default()
        };
        bus.chip.registers[0x153] = msb;
        bus.chip.registers[0x154] = lsb;
        let mut sx = Sx1280::new(bus);
        let r_ok = sx.begin();
        assert_eq!(r_ok, c_ok, "Kennung {msb:#04x} {lsb:#04x}");
        assert_eq!(sx.bus.events, expected, "Kennung {msb:#04x} {lsb:#04x}");
    }
}

/// Gewollte Abweichung von C, belegt in spec/evidence/review/T-1674.md: C speichert in
/// `sx1280Processing` den Startzeitpunkt und wertet 0 als frei. Eine Kette, die bei
/// `micros() == 0` beginnt, ist darin nicht von "frei" zu unterscheiden, und
/// `sx1280StartReceiving` liefe trotz laufender Kette durch. Rust hält `Some(0)` mit
/// `Option` für belegt und folgt damit der C-Absicht und der Vorgabe aus T-1674
/// (`since.is_some()`). Nach dem Start ist `micros() == 0` nicht erreichbar; Rust
/// bleibt unverändert, der Test hält die Abweichung als gewollt fest.
#[test]
fn receive_at_time_zero_differs_from_c() {
    let c = CElrs::new(true, true);
    c.set_time(0);
    // SAFETY: Signatur wie in src/main/drivers/rx/rx_sx1280.c:572
    let start_rx = unsafe { c.c.func::<extern "C" fn()>("sx1280StartReceiving") };
    c_events(&c);
    // C kann "Kette läuft seit µs 0" nicht von "frei" unterscheiden: beides ist 0.
    c.c.write("rx_sx1280.c:sx1280Processing", 0u32);
    start_rx();
    assert!(!c_events(&c).is_empty(), "C wertet 0 als frei und sendet");

    let mut sx = Sx1280::new(SimBus::default());
    sx.since = Some(0);
    sx.bus.events.clear();
    sx.receive();
    assert!(sx.bus.events.is_empty(), "Rust wertet Some(0) als belegt");
}
