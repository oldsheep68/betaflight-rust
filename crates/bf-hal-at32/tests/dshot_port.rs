// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/AT32/dshot_bitbang.c und
// src/platform/AT32/dshot_bitbang_stdperiph.c
//! T-1792: DShot über GPIO-Ports am AT32F435 am Registermodell. Der DMA-Hook
//! behandelt CHEN, DTCNT und die Merker wie der Chip; Schreibzugriffe auf
//! DTCNT, PADDR oder MADDR bei CHEN = 1 lassen den Test scheitern.
mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use bf_drivers::dshot_bitbang::Decoder;
use bf_hal_at32::dshot_port::{dmamux_request, Buffers, DmaChannel, DshotPort, Pacer, Setup};
use bf_hal_at32::dshot_port::{Protocol, MAX_MOTORS, MAX_PORTS};
use bf_hal_at32::gpio::Pin;
use bf_hal_at32::mmio::Mmio;
use bf_hal_at32::regs::{CRM_AHBEN1, CRM_APB2EN, DMA1_BASE, DMA2_BASE, TMR1_BASE, TMR8_BASE};
use common::{Model, Op, Regs};

/// `chen` in `CTRL`. C: at32f435_437_dma.h:583
const CHEN: u32 = 1;
/// Fertig-Merker je Kanal in `STS`/`CLR`. C: platform/dma.h:85 (`DMA_IT_TCIF`)
const FDT: u32 = 1 << 1;
/// Fehler-Merker je Kanal. C: platform/dma.h:87 (`DMA_IT_TEIF`)
const DTERR: u32 = 1 << 3;
/// `CTRL` der Ausgabe ohne CHEN, aus den Bits des Headers berechnet:
/// dtd (1<<4), mincm (1<<7), pwidth Wort (2<<8), mwidth Wort (2<<10),
/// chpl sehr hoch (3<<12), fdtien (1<<1), dterrien (1<<3).
/// C: at32f435_437_dma.h:583-596
const OUT_CTRL: u32 = 1 << 4 | 1 << 7 | 2 << 8 | 2 << 10 | 3 << 12 | 1 << 1 | 1 << 3;
/// `CTRL` des Empfangs ohne CHEN: pwidth und mwidth Halbwort (je 1 << 8/10).
const IN_CTRL: u32 = 1 << 7 | 1 << 8 | 1 << 10 | 3 << 12 | 1 << 1 | 1 << 3;

/// `cfgr` des GPIO-Ports. C: at32f435_437_gpio.h:178
const GPIO_CFGR: u32 = 0x00;
/// `omode`. C: at32f435_437_gpio.h:205
const GPIO_OMODE: u32 = 0x04;
/// `odrvr`. C: at32f435_437_gpio.h:233
const GPIO_ODRVR: u32 = 0x08;
/// `pull`. C: at32f435_437_gpio.h:260
const GPIO_PULL: u32 = 0x0C;
/// `idt`. C: at32f435_437_gpio.h:287
const GPIO_IDT: u32 = 0x10;
/// `scr`. C: at32f435_437_gpio.h:343
const GPIO_SCR: u32 = 0x18;

/// `ctrl1` des Timers. C: at32f435_437_tmr.h:450
const TMR_CTRL1: u32 = 0x00;
/// `ctrl2`. C: at32f435_437_tmr.h:470
const TMR_CTRL2: u32 = 0x04;
/// `iden`. C: at32f435_437_tmr.h:516
const TMR_IDEN: u32 = 0x0C;
/// `swevt`. C: at32f435_437_tmr.h:568
const TMR_SWEVT: u32 = 0x14;
/// `cm1`. C: at32f435_437_tmr.h:588
const TMR_CM1: u32 = 0x18;
/// `cce`. C: at32f435_437_tmr.h:668
const TMR_CCE: u32 = 0x20;
/// `cval`. C: at32f435_437_tmr.h:694
const TMR_CVAL: u32 = 0x24;
/// `div`. C: at32f435_437_tmr.h:707
const TMR_DIV: u32 = 0x28;
/// `pr`. C: at32f435_437_tmr.h:719
const TMR_PR: u32 = 0x2C;
/// `c1dt`. C: at32f435_437_tmr.h:744
const TMR_C1DT: u32 = 0x34;

/// Adresse, über die der Test die DMA-Simulation einen Schritt weiterdreht.
/// Der Treiber kommt an diese Adresse nie heran.
const TICK: u32 = 0xE000_EF00;

/// Erste Adresse des GPIO-Ports. C: GPIOA_BASE bis GPIOH_BASE (at32f435_437.h:485-492)
fn gpio_base(port: u8) -> u32 {
    0x4002_0000 + u32::from(port) * 0x400
}

/// Basis des DMA-Controllers. C: DMA1_BASE/DMA2_BASE (at32f435_437.h:494,517)
fn dma_base(controller: u8) -> u32 {
    if controller == 1 {
        DMA1_BASE
    } else {
        DMA2_BASE
    }
}

/// `CTRL` eines Kanals: Basis + 0x08 + 0x14 · (Kanal − 1). C: at32f435_437_dma.h:576
fn dma_ctrl(controller: u8, channel: u8) -> u32 {
    dma_base(controller) + 0x08 + 0x14 * u32::from(channel - 1)
}

fn dma_dtcnt(controller: u8, channel: u8) -> u32 {
    dma_ctrl(controller, channel) + 4
}

fn dma_paddr(controller: u8, channel: u8) -> u32 {
    dma_ctrl(controller, channel) + 8
}

fn dma_maddr(controller: u8, channel: u8) -> u32 {
    dma_ctrl(controller, channel) + 12
}

fn dma_sts(controller: u8) -> u32 {
    dma_base(controller)
}

fn dma_clr(controller: u8) -> u32 {
    dma_base(controller) + 4
}

/// Stelle des 4-Bit-Merkelfelds. C: flagsShift (platform/dma.h:82)
fn dma_shift(channel: u8) -> u32 {
    4 * u32::from(channel - 1)
}

/// `MUXSEL` des Controllers. C: at32f435_437_dma.h:501
fn dma_muxsel(controller: u8) -> u32 {
    dma_base(controller) + 0x100
}

/// `MUXC(x)CTRL` eines Kanals. C: DMA1MUX_CHANNEL1_BASE (at32f435_437.h:503)
fn dma_mux(controller: u8, channel: u8) -> u32 {
    dma_base(controller) + 0x104 + 4 * u32::from(channel - 1)
}

/// Zufallswerte für die Tests (xorshift32)
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
}

/// DMA-Simulation, die Hook und Test gemeinsam nutzen. Der Hook behandelt
/// CHEN, DTCNT und die Merker wie der Chip: DTCNT zählt je Beat herunter,
/// bei 0 fällt CHEN und der Fertig-Merker steht; CLR löscht Merker in STS;
/// DTCNT, PADDR und MADDR bei CHEN = 1 lassen den Test scheitern.
struct Sim {
    /// Vollständige Adresse der Puffer und ihre unteren 32 Bit; MADDR führt
    /// nur die unteren, der Hook setzt die Adresse über die Differenz zusammen.
    buf_full: usize,
    buf_low: u32,
    /// Beat-Zähler je laufendem (Controller, Kanal).
    running: BTreeMap<(u8, u8), u32>,
    /// Letzter geschriebener CTRL-Wert je Kanal, für die Flankenerkennung.
    ctrl: BTreeMap<(u8, u8), u32>,
    /// Wörter, die Ausgabekanäle nach SCR geschrieben haben: (PADDR, Wert).
    scr: Vec<(u32, u32)>,
    /// Kanal, der CHEN nicht loslässt (Hardwarefehler).
    sticky: Option<(u8, u8)>,
}

impl Sim {
    fn new(buffers: &Buffers) -> Self {
        let full = core::ptr::from_ref(buffers).addr();
        Self {
            buf_full: full,
            buf_low: full as u32,
            running: BTreeMap::new(),
            ctrl: BTreeMap::new(),
            scr: Vec::new(),
            sticky: None,
        }
    }

    /// Ein Hook-Aufruf nach jedem Schreiben und vor jedem Lesen.
    fn on_op(&mut self, regs: &mut Regs, op: Op) {
        match op {
            Op::Read(TICK) => self.beat(regs),
            Op::Write(addr, value) => self.on_write(regs, addr, value),
            Op::Read(addr) => {
                // Ein Kanal, der nicht anhält, zeigt CHEN auch beim Lesen.
                if let Some((c, ch)) = self.sticky {
                    if addr == dma_ctrl(c, ch) {
                        let ctrl = regs.get(&addr).copied().unwrap_or(0) | CHEN;
                        regs.insert(addr, ctrl);
                        self.ctrl.insert((c, ch), ctrl);
                    }
                }
            }
            _ => {}
        }
    }

    fn on_write(&mut self, regs: &mut Regs, addr: u32, value: u32) {
        // CLR löscht die Merker in STS.
        for c in [1u8, 2] {
            if addr == dma_clr(c) {
                let sts = dma_sts(c);
                let old = regs.get(&sts).copied().unwrap_or(0);
                regs.insert(sts, old & !value);
                return;
            }
        }
        // Kanalregister?
        for c in [1u8, 2] {
            for ch in 1..=7u8 {
                let ctrl_addr = dma_ctrl(c, ch);
                let off = addr.wrapping_sub(ctrl_addr);
                if off > 12 || !off.is_multiple_of(4) {
                    continue;
                }
                let key = (c, ch);
                if off != 0 {
                    // DTCNT, PADDR, MADDR: nur bei CHEN = 0 schreibbar.
                    let current = regs.get(&ctrl_addr).copied().unwrap_or(0);
                    assert_eq!(
                        current & CHEN,
                        0,
                        "DTCNT/PADDR/MADDR bei CHEN = 1 geschrieben (DMA{c} Kanal {ch})"
                    );
                    return;
                }
                // CTRL: Flanken von CHEN behandeln.
                let old = self.ctrl.get(&key).copied().unwrap_or(0);
                let mut new = value;
                if self.sticky == Some(key) && new & CHEN == 0 {
                    // Der Kanal hält nicht an: CHEN bleibt gesetzt.
                    new |= CHEN;
                    regs.insert(addr, new);
                }
                if old & CHEN == 0 && new & CHEN != 0 {
                    self.running.insert(key, 0);
                } else if old & CHEN != 0 && new & CHEN == 0 {
                    self.running.remove(&key);
                }
                self.ctrl.insert(key, new);
                return;
            }
        }
    }

    /// Einen Beat je laufendem Kanal übertragen, wie der Chip es auf eine
    /// DMA-Anforderung hin täte.
    fn beat(&mut self, regs: &mut Regs) {
        let keys: Vec<(u8, u8)> = self.running.keys().copied().collect();
        for (c, ch) in keys {
            let ctrl_addr = dma_ctrl(c, ch);
            let ctrl = regs.get(&ctrl_addr).copied().unwrap_or(0);
            if ctrl & CHEN == 0 {
                self.running.remove(&(c, ch));
                continue;
            }
            let Some(beat) = self.running.get(&(c, ch)).copied() else {
                continue;
            };
            let dtcnt_addr = dma_dtcnt(c, ch);
            let left = regs.get(&dtcnt_addr).copied().unwrap_or(0);
            if left == 0 {
                self.finish(regs, c, ch, ctrl);
                continue;
            }
            let paddr = regs.get(&dma_paddr(c, ch)).copied().unwrap_or(0);
            let maddr = regs.get(&dma_maddr(c, ch)).copied().unwrap_or(0);
            // Breiten aus CTRL: pwidth Bits 9:8, mwidth Bits 11:10.
            let pwidth = 1usize << ((ctrl >> 8) & 3);
            let mwidth = 1usize << ((ctrl >> 10) & 3);
            // Speicheradresse aus MADDR und der Pufferbasis zusammensetzen.
            let offset = maddr.wrapping_sub(self.buf_low) as usize + mwidth * beat as usize;
            assert!(
                offset + mwidth <= core::mem::size_of::<Buffers>(),
                "MADDR außerhalb der Puffer"
            );
            if ctrl & (1 << 4) != 0 {
                // Richtung Speicher zu Peripherie: Wort aus dem Puffer nach PADDR.
                let word = match mwidth {
                    2 => u32::from(unsafe {
                        // SAFETY: `offset` liegt innerhalb der geleakten Puffer (geprüft).
                        ((self.buf_full + offset) as *const u16).read_volatile()
                    }),
                    4 => unsafe {
                        // SAFETY: wie oben.
                        ((self.buf_full + offset) as *const u32).read_volatile()
                    },
                    _ => panic!("ungewöhnliche Speicherbreite {mwidth}"),
                };
                let mask = if pwidth >= 4 {
                    u32::MAX
                } else {
                    (1u32 << (8 * pwidth)) - 1
                };
                regs.insert(paddr, word & mask);
                self.scr.push((paddr, word & mask));
            } else {
                // Richtung Peripherie zu Speicher: Wert von PADDR in den Puffer.
                let value = regs.get(&paddr).copied().unwrap_or(0);
                match mwidth {
                    2 => unsafe {
                        // SAFETY: `offset` liegt innerhalb der geleakten Puffer (geprüft).
                        ((self.buf_full + offset) as *mut u16).write_volatile(value as u16)
                    },
                    4 => unsafe {
                        // SAFETY: wie oben.
                        ((self.buf_full + offset) as *mut u32).write_volatile(value)
                    },
                    _ => panic!("ungewöhnliche Speicherbreite {mwidth}"),
                }
            }
            let left = left - 1;
            regs.insert(dtcnt_addr, left);
            if left == 0 {
                self.finish(regs, c, ch, ctrl);
            } else {
                self.running.insert((c, ch), beat + 1);
            }
        }
    }

    /// Transferende: CHEN fällt, der Fertig-Merker steht.
    fn finish(&mut self, regs: &mut Regs, c: u8, ch: u8, ctrl: u32) {
        let ctrl_addr = dma_ctrl(c, ch);
        regs.insert(ctrl_addr, ctrl & !CHEN);
        self.ctrl.insert((c, ch), ctrl & !CHEN);
        let sts = dma_sts(c);
        let flags = regs.get(&sts).copied().unwrap_or(0) | (FDT << dma_shift(ch));
        regs.insert(sts, flags);
        self.running.remove(&(c, ch));
    }
}

/// Modell mit DMA-Hook und die Adressen der geleakten Puffer.
struct Rig {
    model: &'static Model,
    sim: Rc<RefCell<Sim>>,
    out: [u32; MAX_PORTS],
    inp: [u32; MAX_PORTS],
}

/// Frisch geleakte Puffer und ein Modell, dessen Hook die DMA-Simulation treibt.
fn rig() -> (Rig, &'static mut Buffers) {
    let buffers: &'static mut Buffers = Box::leak(Box::default());
    let out = std::array::from_fn(|i| core::ptr::from_ref(&buffers.output[i]).addr() as u32);
    let inp = std::array::from_fn(|i| core::ptr::from_ref(&buffers.input[i]).addr() as u32);
    let sim = Rc::new(RefCell::new(Sim::new(buffers)));
    let hook_sim = sim.clone();
    let model: &'static Model = Box::leak(Box::new(Model::with_hook(move |regs, op| {
        hook_sim.borrow_mut().on_op(regs, op);
    })));
    (
        Rig {
            model,
            sim,
            out,
            inp,
        },
        buffers,
    )
}

/// Treiber mit `hold_low` und `new` auf dem Modell.
fn treiber(rig: &Rig, buffers: &'static mut Buffers, setup: &Setup) -> DshotPort<&'static Model> {
    DshotPort::hold_low(&rig.model, setup);
    DshotPort::new(rig.model, setup, buffers).expect("Treiber")
}

/// Aufbau mit vier Motoren auf den Ports `porte` (Pin 6 aufwärts je Port),
/// Taktgeber abwechselnd an TMR1 und TMR8, DMA-Kanäle aufsteigend.
fn aufbau(porte: &[u8], protocol: Protocol, bidir: bool) -> Setup {
    let mut pins = [None; MAX_MOTORS];
    for (i, slot) in pins.iter_mut().enumerate().take(4) {
        *slot = Some(Pin {
            port: porte[i % porte.len()],
            num: 6 + (i / porte.len()) as u8,
        });
    }
    let mut pacers = [None; MAX_PORTS];
    for (j, slot) in pacers.iter_mut().enumerate().take(porte.len()) {
        *slot = Some(Pacer {
            port: porte[j],
            tim: if j % 2 == 0 { 1 } else { 8 },
            channel: j as u8,
            clock_hz: 288_000_000,
            dma: DmaChannel {
                controller: if j % 2 == 0 { 1 } else { 2 },
                channel: j as u8 + 1,
            },
        });
    }
    Setup {
        pins,
        protocol,
        bidirectional: bidir,
        pacers,
    }
}

/// Erwartete SCR-Wörter eines Ports, unabhängig aus Paket und Pins berechnet.
/// Je Bit drei Abschnitte: setzen, abhängig vom Bit löschen, löschen; mit
/// Telemetrie umgekehrt; dahinter drei Haltezustände.
/// C: `bbOutputDataInit` und `bbOutputDataSet` (dshot_bitbang.c:90-152)
fn erwartet(pins: &[(u8, u16)], bidir: bool) -> Vec<u32> {
    let mut words = [0u32; 51];
    for &(pin, packet) in pins {
        let (set_mask, reset_mask, middle) = if bidir {
            (1u32 << (pin + 16), 1u32 << pin, 1u32 << pin)
        } else {
            (1u32 << pin, 1u32 << (pin + 16), 1u32 << (pin + 16))
        };
        let mut value = packet;
        for pos in 0..16usize {
            words[pos * 3] |= set_mask;
            if value & 0x8000 == 0 {
                words[pos * 3 + 1] |= middle;
            }
            words[pos * 3 + 2] |= reset_mask;
            value <<= 1;
        }
        words[48] |= reset_mask;
    }
    words.to_vec()
}

/// Pins und Pakete eines Ports aus dem Aufbau.
fn port_pins(setup: &Setup, packets: &[u16; MAX_MOTORS], port: u8) -> Vec<(u8, u16)> {
    let mut out = Vec::new();
    for (i, pin) in setup.pins.iter().enumerate() {
        if let Some(pin) = pin {
            if pin.port == port {
                out.push((pin.num, packets[i]));
            }
        }
    }
    out
}

/// Pegel der Leitung je Bit (21 Bits), wenn ein Regler `value` (12 Bit)
/// meldet: Startbit, dann vier GCR-Codes zu 5 Bit, NRZI (Wechsel bei jeder 1),
/// Ruhepegel high. C: dshot_bitbang_decode.c mit der GCR-Tabelle.
fn antwort(value: u16) -> [bool; 21] {
    const CODE: [u32; 16] = [
        0x19, 0x1B, 0x12, 0x13, 0x1D, 0x15, 0x16, 0x17, 0x1A, 0x09, 0x0A, 0x0B, 0x1E, 0x0D, 0x0E,
        0x0F,
    ];
    let v = u32::from(value & 0xFFF) << 4;
    let v = v | (!(v >> 4 ^ v >> 8 ^ v >> 12) & 0xF);
    let bits = (0..4).fold(1u32, |b, i| {
        b << 5 | CODE[((v >> (12 - 4 * i)) & 15) as usize]
    });
    let mut level = true;
    std::array::from_fn(|i| {
        level ^= (bits >> (20 - i)) & 1 == 1;
        level
    })
}

/// 140 Abtastwerte eines Ports, 3 je Bit; die Antwort beginnt nach `delay`
/// Werten, davor und danach ruht die Leitung high. `fremd` setzt beliebige
/// andere Bits, die der Decoder nicht lesen darf.
fn abtastwerte(pin: u8, value: u16, delay: usize, fremd: u16) -> Vec<u16> {
    let pegel = antwort(value);
    (0..140usize)
        .map(|i| {
            let bit = i.checked_sub(delay).map(|n| n / 3);
            let high = bit.and_then(|n| pegel.get(n).copied()).unwrap_or(true);
            (if high { 1u16 << pin } else { 0 }) | (fremd & !(1u16 << pin))
        })
        .collect()
}

/// `n` Takte der DMA-Simulation: Jeder laufende Kanal überträgt je ein Wort.
fn ticks(model: &Model, n: usize) {
    for _ in 0..n {
        model.read(TICK);
    }
}

/// Wörter, die die DMA-Simulation an `addr` (SCR eines Ports) geschrieben hat.
fn scr_words(sim: &Rc<RefCell<Sim>>, addr: u32) -> Vec<u32> {
    sim.borrow()
        .scr
        .iter()
        .filter(|(a, _)| *a == addr)
        .map(|(_, w)| *w)
        .collect()
}

/// Zufällige Pakete für alle Motorplätze.
fn pakete(rng: &mut Rng) -> [u16; MAX_MOTORS] {
    let mut packets = [0u16; MAX_MOTORS];
    for slot in packets.iter_mut() {
        *slot = rng.next() as u16;
    }
    packets
}

/// Alle Schreibwerte an einer Adresse in ihrer Reihenfolge.
fn folge(model: &Model, addr: u32) -> Vec<u32> {
    model
        .writes()
        .into_iter()
        .filter(|(a, _)| *a == addr)
        .map(|(_, v)| v)
        .collect()
}

/// Vier Motoren auf Pin 6 bis 9 eines Ports, ein Taktgeber, DShot600.
fn einzel(port: u8, tim: u8, channel: u8, controller: u8, dma_ch: u8) -> Setup {
    let mut pins = [None; MAX_MOTORS];
    for (i, slot) in pins.iter_mut().enumerate().take(4) {
        *slot = Some(Pin {
            port,
            num: 6 + i as u8,
        });
    }
    let mut pacers = [None; MAX_PORTS];
    pacers[0] = Some(Pacer {
        port,
        tim,
        channel,
        clock_hz: 288_000_000,
        dma: DmaChannel {
            controller,
            channel: dma_ch,
        },
    });
    Setup {
        pins,
        protocol: Protocol::Dshot600,
        bidirectional: false,
        pacers,
    }
}

/// DShot150/300/600, je ein bis vier Ports, mit und ohne Telemetrie: Die
/// Wörter, die die Kanäle nach SCR schreiben, entsprechen der im Test
/// unabhängig aus dem Paket berechneten Folge.
#[test]
fn pegel_folgen_dem_paket() {
    const PORTE: [u8; 4] = [0, 2, 3, 4];
    let mut rng = Rng(0x1792);
    for protocol in [Protocol::Dshot150, Protocol::Dshot300, Protocol::Dshot600] {
        for n in 1..=4usize {
            for bidir in [false, true] {
                let (rig, buffers) = rig();
                let setup = aufbau(&PORTE[..n], protocol, bidir);
                let mut d = treiber(&rig, buffers, &setup);
                let packets = pakete(&mut rng);
                let text = format!("{protocol:?} {n} Ports bidir={bidir}");
                d.write(&packets, 1000);
                // Alle Ausgabekanäle übertragen ihre 51 Wörter.
                ticks(rig.model, 51);
                for pacer in setup.pacers.iter().take(n).flatten() {
                    let addr = gpio_base(pacer.port) + GPIO_SCR;
                    let geschrieben = scr_words(&rig.sim, addr);
                    assert_eq!(geschrieben.len(), 51, "{text}: Wortzahl an {addr:#x}");
                    let pins = port_pins(&setup, &packets, pacer.port);
                    assert_eq!(
                        geschrieben,
                        erwartet(&pins, bidir),
                        "{text}: Pegel an Port {}",
                        pacer.port
                    );
                }
            }
        }
    }
}

/// Alle Register nach `new` mit von Hand aus den Headern berechneten Zahlen:
/// PC6 bis PC9 an TMR1 CH1 (DMA1 Kanal 1), dazu zwei Ports am selben Timer.
#[test]
fn register_nach_new() {
    // Ein Port: PC6 bis PC9 an TMR1 CH1, DMA1 Kanal 1, 288 MHz, DShot600.
    for bidir in [false, true] {
        let (rig, buffers) = rig();
        let mut pins = [None; MAX_MOTORS];
        for (i, slot) in pins.iter_mut().enumerate().take(4) {
            *slot = Some(Pin {
                port: 2,
                num: 6 + i as u8,
            });
        }
        let mut pacers = [None; MAX_PORTS];
        pacers[0] = Some(Pacer {
            port: 2,
            tim: 1,
            channel: 0,
            clock_hz: 288_000_000,
            dma: DmaChannel {
                controller: 1,
                channel: 1,
            },
        });
        let setup = Setup {
            pins,
            protocol: Protocol::Dshot600,
            bidirectional: bidir,
            pacers,
        };
        let out0 = rig.out[0];
        let _d = treiber(&rig, buffers, &setup);
        let gpio = gpio_base(2);
        let tmr = TMR1_BASE;
        let text = format!("bidir={bidir}");
        // Takte: GPIOC (Bit 2), DMA1 (Bit 22), TMR1 (Bit 0).
        assert_eq!(
            rig.model.get(CRM_AHBEN1),
            1 << 2 | 1 << 22,
            "{text}: AHBEN1"
        );
        assert_eq!(rig.model.get(CRM_APB2EN), 1, "{text}: APB2EN");
        // DMAMUX: eingeschaltet, Anforderung TMR1_CH1 = 0x2A (dma.h:240).
        assert_eq!(rig.model.get(dma_muxsel(1)), 1, "{text}: MUXSEL");
        assert_eq!(rig.model.get(dma_mux(1, 1)), 0x2A, "{text}: MUXC1CTRL");
        // DMA1 Kanal 1: Ausgabe geladen, nicht gestartet.
        assert_eq!(rig.model.get(dma_ctrl(1, 1)), OUT_CTRL, "{text}: CTRL");
        assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 51, "{text}: DTCNT");
        assert_eq!(
            rig.model.get(dma_paddr(1, 1)),
            gpio + GPIO_SCR,
            "{text}: PADDR"
        );
        assert_eq!(rig.model.get(dma_maddr(1, 1)), out0, "{text}: MADDR");
        assert_eq!(rig.model.get(dma_sts(1)), 0, "{text}: STS");
        // Timer TMR1: 288 MHz / 1,8 MHz − 1 = 159; Eingang 288 MHz / 2,25 MHz − 1 = 127.
        assert_eq!(rig.model.get(tmr + TMR_CTRL1), 0x81, "{text}: tmren|prben");
        assert_eq!(rig.model.get(tmr + TMR_CTRL2), 1 << 8, "{text}: c1ios");
        assert_eq!(rig.model.get(tmr + TMR_IDEN), 0, "{text}: iden");
        assert_eq!(rig.model.get(tmr + TMR_SWEVT), 1, "{text}: swevt");
        assert_eq!(
            rig.model.get(tmr + TMR_CM1),
            6 << 4 | 1 << 3,
            "{text}: PWM A | Preload"
        );
        assert_eq!(rig.model.get(tmr + TMR_CCE), 0b11, "{text}: c1en|c1p");
        assert_eq!(rig.model.get(tmr + TMR_CVAL), 0, "{text}: cval");
        assert_eq!(rig.model.get(tmr + TMR_DIV), 0, "{text}: div");
        assert_eq!(rig.model.get(tmr + TMR_PR), 159, "{text}: pr");
        assert_eq!(rig.model.get(tmr + TMR_C1DT), 10, "{text}: c1dt");
        // GPIOC: Pins 6 bis 9 als Ausgang, stärker, Pull-up, Gegentakt.
        assert_eq!(rig.model.get(gpio + GPIO_CFGR), 0x55000, "{text}: cfgr");
        assert_eq!(rig.model.get(gpio + GPIO_OMODE), 0, "{text}: omode");
        assert_eq!(rig.model.get(gpio + GPIO_ODRVR), 0x55000, "{text}: odrvr");
        assert_eq!(rig.model.get(gpio + GPIO_PULL), 0x55000, "{text}: pull");
        let idle = if bidir { 0x3C0 } else { 0x3C00000 };
        assert_eq!(rig.model.get(gpio + GPIO_SCR), idle, "{text}: scr");
    }
    // Zwei Ports am selben Timer: PC6/PC7 an TMR1 CH1 (DMA1.1), PD6/PD7 an
    // TMR1 CH2 (DMA1.2). Die Zeitbasis wird nur einmal eingerichtet.
    {
        let (rig, buffers) = rig();
        let mut pins = [None; MAX_MOTORS];
        let belegung = [(2u8, 6u8), (3, 6), (2, 7), (3, 7)];
        for (slot, &(port, num)) in pins.iter_mut().zip(belegung.iter()) {
            *slot = Some(Pin { port, num });
        }
        let mut pacers = [None; MAX_PORTS];
        pacers[0] = Some(Pacer {
            port: 2,
            tim: 1,
            channel: 0,
            clock_hz: 288_000_000,
            dma: DmaChannel {
                controller: 1,
                channel: 1,
            },
        });
        pacers[1] = Some(Pacer {
            port: 3,
            tim: 1,
            channel: 1,
            clock_hz: 288_000_000,
            dma: DmaChannel {
                controller: 1,
                channel: 2,
            },
        });
        let setup = Setup {
            pins,
            protocol: Protocol::Dshot600,
            bidirectional: false,
            pacers,
        };
        let out0 = rig.out[0];
        let out1 = rig.out[1];
        let _d = treiber(&rig, buffers, &setup);
        let tmr = TMR1_BASE;
        // Zeitbasis einmal: div, swevt, ctrl1, pr.
        assert_eq!(rig.model.get(tmr + TMR_DIV), 0, "div");
        assert_eq!(rig.model.get(tmr + TMR_SWEVT), 1, "swevt");
        assert_eq!(rig.model.get(tmr + TMR_CTRL1), 0x81, "ctrl1");
        assert_eq!(rig.model.get(tmr + TMR_PR), 159, "pr");
        // Beide Kanäle eingerichtet: CH1 und CH2.
        assert_eq!(rig.model.get(tmr + TMR_CM1), 0x68 | 0x6800, "cm1");
        assert_eq!(rig.model.get(tmr + TMR_CCE), 0x33, "cce");
        assert_eq!(rig.model.get(tmr + TMR_CTRL2), 1 << 8 | 1 << 10, "ctrl2");
        assert_eq!(rig.model.get(tmr + TMR_C1DT), 10, "c1dt");
        assert_eq!(rig.model.get(tmr + TMR_C1DT + 4), 10, "c2dt");
        // Je Port CTRL, DTCNT, PADDR, MADDR, DMAMUX.
        assert_eq!(rig.model.get(dma_ctrl(1, 1)), OUT_CTRL, "CTRL Kanal 1");
        assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 51, "DTCNT Kanal 1");
        assert_eq!(
            rig.model.get(dma_paddr(1, 1)),
            gpio_base(2) + GPIO_SCR,
            "PADDR Kanal 1"
        );
        assert_eq!(rig.model.get(dma_maddr(1, 1)), out0, "MADDR Kanal 1");
        assert_eq!(rig.model.get(dma_mux(1, 1)), 0x2A, "MUX Kanal 1");
        assert_eq!(rig.model.get(dma_ctrl(1, 2)), OUT_CTRL, "CTRL Kanal 2");
        assert_eq!(rig.model.get(dma_dtcnt(1, 2)), 51, "DTCNT Kanal 2");
        assert_eq!(
            rig.model.get(dma_paddr(1, 2)),
            gpio_base(3) + GPIO_SCR,
            "PADDR Kanal 2"
        );
        assert_eq!(rig.model.get(dma_maddr(1, 2)), out1, "MADDR Kanal 2");
        assert_eq!(rig.model.get(dma_mux(1, 2)), 0x2B, "MUX Kanal 2");
        assert_eq!(rig.model.get(dma_muxsel(1)), 1, "MUXSEL");
        // Takte und GPIO.
        assert_eq!(
            rig.model.get(CRM_AHBEN1),
            1 << 2 | 1 << 3 | 1 << 22,
            "AHBEN1"
        );
        assert_eq!(rig.model.get(CRM_APB2EN), 1, "APB2EN");
        assert_eq!(
            rig.model.get(gpio_base(2) + GPIO_CFGR),
            1 << 12 | 1 << 14,
            "cfgr GPIOC"
        );
        assert_eq!(
            rig.model.get(gpio_base(3) + GPIO_CFGR),
            1 << 12 | 1 << 14,
            "cfgr GPIOD"
        );
    }
}

/// Alle acht Kombinationen von `dmamux_request` gegen die Zahlen aus dem
/// Header (at32f435_437_dma.h:240-250).
#[test]
fn dmamux_request_aus_dem_header() {
    assert_eq!(dmamux_request(1, 0), Some(0x2A), "TMR1_CH1");
    assert_eq!(dmamux_request(1, 1), Some(0x2B), "TMR1_CH2");
    assert_eq!(dmamux_request(1, 2), Some(0x2C), "TMR1_CH3");
    assert_eq!(dmamux_request(1, 3), Some(0x2D), "TMR1_CH4");
    assert_eq!(dmamux_request(8, 0), Some(0x31), "TMR8_CH1");
    assert_eq!(dmamux_request(8, 1), Some(0x32), "TMR8_CH2");
    assert_eq!(dmamux_request(8, 2), Some(0x33), "TMR8_CH3");
    assert_eq!(dmamux_request(8, 3), Some(0x34), "TMR8_CH4");
    assert_eq!(dmamux_request(2, 0), None, "kein Taktgeber");
    assert_eq!(dmamux_request(1, 4), None, "Kanal zu groß");
    assert_eq!(dmamux_request(8, 4), None, "Kanal zu groß");
    assert_eq!(dmamux_request(0, 0), None, "Timer 0");
}

/// Empfang: nach der Ausgabe schaltet der Interrupt auf Eingang, die
/// Abtastwerte eines erfundenen Reglers dekodiert der Decoder, danach sendet
/// der Treiber wieder.
#[test]
fn empfang_und_wieder_senden() {
    let (rig, buffers) = rig();
    let setup = aufbau(&[2], Protocol::Dshot600, true);
    let mut d = treiber(&rig, buffers, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let gpio = gpio_base(2);
    let tmr = TMR1_BASE;
    let mut rng = Rng(0xE4F);
    let packets = pakete(&mut rng);
    let t0 = 1000u32;
    d.write(&packets, t0);
    ticks(rig.model, 51);
    // Der Chip hat den Kanal abgeschaltet und den Fertig-Merker gesetzt.
    assert_eq!(rig.model.get(dma_sts(1)) & FDT, FDT, "Fertig-Merker");
    assert_eq!(rig.model.get(dma_ctrl(1, 1)) & CHEN, 0, "CHEN gefallen");
    d.on_interrupt(dma);
    // Umschalten auf Empfang: Pins Eingang, Kanal auf IDT geladen, Zähler 0.
    assert_eq!(rig.model.get(gpio + GPIO_CFGR), 0, "Motorpins sind Eingang");
    assert_eq!(
        rig.model.get(dma_ctrl(1, 1)),
        IN_CTRL | CHEN,
        "Empfang läuft"
    );
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 140, "DTCNT Empfang");
    assert_eq!(rig.model.get(dma_paddr(1, 1)), gpio + GPIO_IDT, "PADDR IDT");
    assert_eq!(rig.model.get(dma_maddr(1, 1)), rig.inp[0], "MADDR Empfang");
    assert_eq!(rig.model.get(tmr + TMR_CVAL), 0, "Zähler auf 0");
    assert_eq!(rig.model.get(tmr + TMR_PR), 127, "Periode Empfang");
    assert_eq!(
        rig.model.get(tmr + TMR_IDEN) & (1 << 9),
        1 << 9,
        "Anforderung an"
    );
    assert!(!d.ready(0), "Empfang läuft noch");
    // Antwort des erfundenen Reglers einspeisen: 0x123 an Pin 6.
    let wert = 0x123u16;
    for wort in abtastwerte(6, wert, 20, 0xA5A5) {
        rig.model.set(gpio + GPIO_IDT, u32::from(wort));
        rig.model.read(TICK);
    }
    assert_eq!(rig.model.get(dma_sts(1)) & FDT, FDT, "Empfang fertig");
    d.on_interrupt(dma);
    assert!(d.ready(0), "Empfang ist komplett");
    let (samples, bit) = d.reply(0).expect("Antwort");
    assert_eq!(bit, 6, "Bitnummer");
    assert_eq!(samples.len(), 140, "Abtastwerte");
    let mut decoder = Decoder::default();
    assert_eq!(
        decoder.decode(t0 + 100, samples, bit),
        u32::from(wert),
        "dekodierter Wert"
    );
    // Danach wieder senden.
    let packets2 = pakete(&mut rng);
    let t1 = t0 + 500;
    rig.sim.borrow_mut().scr.clear();
    d.write(&packets2, t1);
    assert_eq!(
        rig.model.get(gpio + GPIO_CFGR) & 0x55000,
        0x55000,
        "wieder Ausgang"
    );
    assert_eq!(
        rig.model.get(dma_ctrl(1, 1)),
        OUT_CTRL | CHEN,
        "Ausgabe läuft"
    );
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 51, "DTCNT Ausgabe");
    assert_eq!(rig.model.get(dma_paddr(1, 1)), gpio + GPIO_SCR, "PADDR SCR");
    assert_eq!(rig.model.get(tmr + TMR_PR), 159, "Periode Ausgabe");
    ticks(rig.model, 51);
    assert_eq!(
        scr_words(&rig.sim, gpio + GPIO_SCR),
        erwartet(&port_pins(&setup, &packets2, 2), true),
        "Pegel des zweiten Pakets"
    );
}

/// Übertragungsfehler (DTERR): der Interrupt lädt den Kanal beim nächsten
/// `write` neu, genau ein Fehler wird gezählt, danach geht es normal weiter.
#[test]
fn uebertragungsfehler() {
    for bidir in [false, true] {
        let (rig, buffers) = rig();
        let setup = aufbau(&[2], Protocol::Dshot600, bidir);
        let mut d = treiber(&rig, buffers, &setup);
        let dma = DmaChannel {
            controller: 1,
            channel: 1,
        };
        let gpio = gpio_base(2);
        let tmr = TMR1_BASE;
        let mut rng = Rng(0xD7EE12 ^ u32::from(bidir));
        let packets = pakete(&mut rng);
        let text = format!("bidir={bidir}");
        let t0 = 1000u32;
        d.write(&packets, t0);
        ticks(rig.model, 10); // mitten im Transfer
                              // DTERR-Merker setzen, wie der Chip es bei einem Fehler täte.
        let sts = dma_sts(1);
        rig.model.set(sts, rig.model.get(sts) | DTERR);
        d.on_interrupt(dma);
        assert_eq!(rig.model.get(dma_ctrl(1, 1)) & CHEN, 0, "{text}: Kanal aus");
        assert_eq!(
            rig.model.get(tmr + TMR_IDEN) & (1 << 9),
            0,
            "{text}: Anforderung aus"
        );
        assert_eq!(rig.model.get(sts) & 0xF, 0, "{text}: Merker gelöscht");
        // Nächstes Paket innerhalb der Stall-Zeit (56 µs): der Fehler zählt
        // einmal, der Kanal wird neu geladen und gestartet.
        let t1 = t0 + 30;
        d.write(&packets, t1);
        assert_eq!(d.failures(), 1, "{text}: failures");
        assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 51, "{text}: neu geladen");
        assert_eq!(
            rig.model.get(dma_ctrl(1, 1)),
            OUT_CTRL | CHEN,
            "{text}: gestartet"
        );
        // Es geht normal weiter.
        ticks(rig.model, 51);
        d.on_interrupt(dma);
        let t2 = t1 + 500;
        rig.sim.borrow_mut().scr.clear();
        d.write(&packets, t2);
        assert_eq!(d.failures(), 1, "{text}: failures bleiben");
        ticks(rig.model, 51);
        assert_eq!(
            scr_words(&rig.sim, gpio + GPIO_SCR),
            erwartet(&port_pins(&setup, &packets, 2), bidir),
            "{text}: Pegel danach"
        );
    }
}

/// Nie fertige Übertragung: Läuft ein Ausgaberahmen über die Zeitgrenze, gibt
/// `write` ihn auf, zählt einen Fehler, lädt den Kanal neu und sendet.
#[test]
fn nie_fertige_uebertragung() {
    let (rig, buffers) = rig();
    let setup = aufbau(&[2], Protocol::Dshot600, true);
    let mut d = treiber(&rig, buffers, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let gpio = gpio_base(2);
    let mut rng = Rng(0x51A11);
    let packets = pakete(&mut rng);
    let t0 = 1000u32;
    d.write(&packets, t0);
    ticks(rig.model, 10); // DTCNT = 41, der Kanal läuft ohne Takt nicht fertig
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 41, "Mitten im Transfer");
    // Innerhalb der Stall-Zeit (56 µs) geschieht nichts.
    let t1 = t0 + 30;
    d.write(&packets, t1);
    assert_eq!(d.failures(), 0, "noch innerhalb der Zeit");
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 41, "unverändert");
    assert_eq!(rig.model.get(dma_ctrl(1, 1)) & CHEN, CHEN, "läuft noch");
    // Nach Ablauf der Zeit: aufgeben, zählen, neu laden. `write` hat mit
    // t1 die Sendezeit neu gesetzt, darum zählt die Frist ab t1.
    let t2 = t1 + 57;
    rig.sim.borrow_mut().scr.clear();
    d.write(&packets, t2);
    assert_eq!(d.failures(), 1, "hangender Rahmen zählt");
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 51, "neu geladen");
    assert_eq!(rig.model.get(dma_ctrl(1, 1)), OUT_CTRL | CHEN, "gestartet");
    ticks(rig.model, 51);
    assert_eq!(
        scr_words(&rig.sim, gpio + GPIO_SCR),
        erwartet(&port_pins(&setup, &packets, 2), true),
        "Pegel nach dem Neuladen"
    );
    d.on_interrupt(dma);
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 140, "Empfang läuft");
    // Danach geht es normal weiter.
    let t3 = t2 + 500;
    d.write(&packets, t3);
    assert_eq!(d.failures(), 1, "failures bleiben");
    assert_eq!(
        rig.model.get(dma_ctrl(1, 1)),
        OUT_CTRL | CHEN,
        "wieder Ausgabe"
    );
}

/// Nicht anhaltender Kanal: `write` schreibt nichts um, zählt den Fehler und
/// versucht es beim nächsten Aufruf wieder; lässt der Kanal wieder los, geht
/// es normal weiter.
#[test]
fn nicht_anhaltender_kanal() {
    let (rig, buffers) = rig();
    let setup = aufbau(&[2], Protocol::Dshot600, true);
    let mut d = treiber(&rig, buffers, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let mut rng = Rng(0x57ACC);
    let packets = pakete(&mut rng);
    let t0 = 1000u32;
    d.write(&packets, t0);
    ticks(rig.model, 10); // DTCNT = 41
                          // Der Kanal hält nicht mehr an.
    rig.sim.borrow_mut().sticky = Some((1, 1));
    let t1 = t0 + 57; // nach der Stall-Zeit
    d.write(&packets, t1);
    assert_eq!(d.failures(), 1, "der hängende Rahmen zählt");
    // Nichts wurde umgeschrieben; der Hook hätte bei einem Schreibzugriff
    // auf DTCNT/PADDR/MADDR bei CHEN = 1 angeschlagen.
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 41, "DTCNT unverändert");
    assert_eq!(rig.model.get(dma_ctrl(1, 1)) & CHEN, CHEN, "CHEN bleibt");
    // Nächster Aufruf versucht es wieder, zählt nicht noch einmal.
    let t2 = t1 + 500;
    d.write(&packets, t2);
    assert_eq!(d.failures(), 1, "nicht doppelt gezählt");
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 41, "immer noch unverändert");
    // Lässt der Kanal wieder los, geht es normal weiter.
    rig.sim.borrow_mut().sticky = None;
    let t3 = t2 + 500;
    d.write(&packets, t3);
    assert_eq!(d.failures(), 1, "failures bleiben");
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 51, "neu geladen");
    assert_eq!(rig.model.get(dma_ctrl(1, 1)), OUT_CTRL | CHEN, "gestartet");
    ticks(rig.model, 51);
    d.on_interrupt(dma);
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 140, "Empfang läuft");
}

/// Ausbleibende Antwort: `ready` wird nach der Wartezeit wahr, `reply` ist
/// `None`, das nächste `write` zählt einen Fehler und sendet wieder.
#[test]
fn ausbleibende_antwort() {
    let (rig, buffers) = rig();
    let setup = aufbau(&[2], Protocol::Dshot600, true);
    let mut d = treiber(&rig, buffers, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let gpio = gpio_base(2);
    let mut rng = Rng(0xA05);
    let packets = pakete(&mut rng);
    let t0 = 1000u32;
    d.write(&packets, t0);
    ticks(rig.model, 51);
    d.on_interrupt(dma); // schaltet auf Empfang, keine Antwort kommt
    assert!(!d.ready(0), "Empfang läuft");
    // DShot600: (140 · 1e6 / 2_250_000) · 5/4 = 77 µs Wartezeit.
    assert!(!d.ready(77), "innerhalb der Wartezeit");
    assert!(d.ready(78), "über der Wartezeit");
    assert!(d.reply(0).is_none(), "abgebrochen");
    let t1 = t0 + 500;
    rig.sim.borrow_mut().scr.clear();
    d.write(&packets, t1);
    assert_eq!(d.failures(), 1, "abgebrochener Empfang zählt");
    assert_eq!(
        rig.model.get(dma_ctrl(1, 1)),
        OUT_CTRL | CHEN,
        "wieder Ausgabe"
    );
    ticks(rig.model, 51);
    assert_eq!(
        scr_words(&rig.sim, gpio + GPIO_SCR),
        erwartet(&port_pins(&setup, &packets, 2), true),
        "Pegel danach"
    );
}

/// Fremde Pins: Alle übrigen Bits der GPIO-Register bleiben unverändert, auch
/// wenn sie vorher zufällig gesetzt waren; SCR-Schreibzugriffe enthalten nur
/// Motorbits, IDT wird nie geschrieben.
#[test]
fn fremde_pins_bleiben_unveraendert() {
    let (rig, buffers) = rig();
    let mut rng = Rng(0xF12E);
    let gpio = gpio_base(2);
    let foreign = rng.next();
    for off in [GPIO_CFGR, GPIO_OMODE, GPIO_ODRVR, GPIO_PULL] {
        rig.model.set(gpio + off, foreign);
    }
    rig.model.set(CRM_AHBEN1, foreign);
    rig.model.set(CRM_APB2EN, foreign);
    let setup = aufbau(&[2], Protocol::Dshot600, false);
    let mut d = treiber(&rig, buffers, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let mut rng = Rng(0xB17);
    let packets = pakete(&mut rng);
    d.write(&packets, 1000);
    ticks(rig.model, 51);
    d.on_interrupt(dma);
    d.write(&packets, 2000);
    ticks(rig.model, 51);
    // Pins 6 bis 9: je 2 Bit in cfgr/odrvr/pull (Maske 3 << 2·Pin), je 1 Bit in omode.
    let pairs = 0xFF000u32;
    let bits = 0x3C0u32;
    for off in [GPIO_CFGR, GPIO_ODRVR, GPIO_PULL] {
        let now = rig.model.get(gpio + off);
        assert_eq!(now & !pairs, foreign & !pairs, "fremde Bits in {off:#x}");
    }
    let now = rig.model.get(gpio + GPIO_OMODE);
    assert_eq!(now & !bits, foreign & !bits, "fremde Bits in omode");
    // Takte: nur die eigenen Bits kamen dazu.
    let eigene = 1 << 2 | 1 << 22;
    assert_eq!(
        rig.model.get(CRM_AHBEN1) & !eigene,
        foreign & !eigene,
        "fremde Taktbits AHBEN1"
    );
    assert_eq!(
        rig.model.get(CRM_APB2EN) & !1,
        foreign & !1,
        "fremde Taktbits APB2EN"
    );
    // SCR-Schreibzugriffe enthalten nur Motorbits (beide Hälften), IDT nie.
    let scr_mask = 0x3C0 | 0x3C00000;
    for (addr, value) in rig.model.writes() {
        if addr == gpio + GPIO_SCR {
            assert_eq!(value & !scr_mask, 0, "SCR schreibt fremde Pins");
        }
        assert_ne!(addr, gpio + GPIO_IDT, "IDT ist nur lesend");
    }
}

/// Verbotene Pins und doppelte Kanäle: `new` liefert `None`, und kein
/// Register wurde geschrieben. `hold_low` fasst verbotene Pins nicht an.
#[test]
fn verbotenes_und_doppelte() {
    // Verbotene Pins PA11/PA12 (USB) und PA13/PA14 (SWD).
    for num in [11u8, 12, 13, 14] {
        let (rig, buffers) = rig();
        let mut setup = aufbau(&[0], Protocol::Dshot600, false);
        if let Some(slot) = setup.pins.get_mut(0) {
            *slot = Some(Pin { port: 0, num });
        }
        assert!(
            DshotPort::new(rig.model, &setup, buffers).is_none(),
            "PA{num}"
        );
        assert!(rig.model.log().is_empty(), "PA{num}: kein Registerzugriff");
    }
    // hold_low fasst verbotene Pins nicht an.
    {
        let (rig, _buffers) = rig();
        let mut setup = aufbau(&[2], Protocol::Dshot600, false);
        setup.pins = [
            Some(Pin { port: 0, num: 11 }),
            Some(Pin { port: 0, num: 12 }),
            Some(Pin { port: 0, num: 13 }),
            Some(Pin { port: 0, num: 14 }),
            None,
            None,
            None,
            None,
        ];
        DshotPort::hold_low(&rig.model, &setup);
        assert!(
            rig.model.log().is_empty(),
            "hold_low fasst verbotene Pins an"
        );
    }
    // Ungültiger Port.
    {
        let (rig, buffers) = rig();
        let mut setup = aufbau(&[2], Protocol::Dshot600, false);
        if let Some(slot) = setup.pins.get_mut(0) {
            *slot = Some(Pin { port: 8, num: 6 });
        }
        assert!(
            DshotPort::new(rig.model, &setup, buffers).is_none(),
            "Port 8"
        );
        assert!(rig.model.log().is_empty());
    }
    // Proshot.
    {
        let (rig, buffers) = rig();
        let setup = aufbau(&[2], Protocol::Proshot1000, false);
        assert!(
            DshotPort::new(rig.model, &setup, buffers).is_none(),
            "Proshot"
        );
        assert!(rig.model.log().is_empty());
    }
    // Port ohne Taktgeber.
    {
        let (rig, buffers) = rig();
        let mut setup = aufbau(&[2], Protocol::Dshot600, false);
        if let Some(slot) = setup.pacers.get_mut(0) {
            *slot = None;
        }
        assert!(
            DshotPort::new(rig.model, &setup, buffers).is_none(),
            "ohne Taktgeber"
        );
        assert!(rig.model.log().is_empty());
    }
    // Derselbe DMA-Kanal zweimal.
    {
        let (rig, buffers) = rig();
        let mut setup = aufbau(&[2, 3], Protocol::Dshot600, false);
        if let Some(Some(p)) = setup.pacers.get_mut(1) {
            p.dma = DmaChannel {
                controller: 1,
                channel: 1,
            };
        }
        assert!(
            DshotPort::new(rig.model, &setup, buffers).is_none(),
            "doppelter DMA-Kanal"
        );
        assert!(rig.model.log().is_empty());
    }
    // Derselbe Timerkanal zweimal.
    {
        let (rig, buffers) = rig();
        let mut setup = aufbau(&[2, 3], Protocol::Dshot600, false);
        if let Some(Some(p)) = setup.pacers.get_mut(1) {
            p.tim = 1;
            p.channel = 0;
        }
        assert!(
            DshotPort::new(rig.model, &setup, buffers).is_none(),
            "doppelter Timerkanal"
        );
        assert!(rig.model.log().is_empty());
    }
    // Unbrauchbare Taktgeber.
    for (tim, channel, controller, dma_ch) in [
        (2u8, 0u8, 1u8, 1u8),
        (1, 4, 1, 1),
        (1, 0, 3, 1),
        (1, 0, 1, 0),
        (1, 0, 1, 8),
    ] {
        let (rig, buffers) = rig();
        let mut setup = aufbau(&[2], Protocol::Dshot600, false);
        if let Some(Some(p)) = setup.pacers.get_mut(0) {
            p.tim = tim;
            p.channel = channel;
            p.dma = DmaChannel {
                controller,
                channel: dma_ch,
            };
        }
        assert!(
            DshotPort::new(rig.model, &setup, buffers).is_none(),
            "Taktgeber {tim}/{channel}/{controller}/{dma_ch}"
        );
        assert!(rig.model.log().is_empty());
    }
    // Zu viele Ports: fünf Ports mit je einem Motor.
    {
        let (rig, buffers) = rig();
        let mut pins = [None; MAX_MOTORS];
        for (i, slot) in pins.iter_mut().enumerate().take(5) {
            *slot = Some(Pin {
                port: 1 + i as u8,
                num: 6,
            });
        }
        let mut pacers = [None; MAX_PORTS];
        for (j, slot) in pacers.iter_mut().enumerate() {
            *slot = Some(Pacer {
                port: 1 + j as u8,
                tim: if j % 2 == 0 { 1 } else { 8 },
                channel: j as u8,
                clock_hz: 288_000_000,
                dma: DmaChannel {
                    controller: if j % 2 == 0 { 1 } else { 2 },
                    channel: j as u8 + 1,
                },
            });
        }
        let setup = Setup {
            pins,
            protocol: Protocol::Dshot600,
            bidirectional: false,
            pacers,
        };
        assert!(
            DshotPort::new(rig.model, &setup, buffers).is_none(),
            "zu viele Ports"
        );
        assert!(rig.model.log().is_empty());
    }
}

/// `hold_low` allein, mit fremden Bits in allen Registern: Je Pin ein
/// SCR-Schreibzugriff auf low, dann Gegentakt, stärker, Pull-up und Ausgang
/// nur für die Motorpins; alle anderen Bits bleiben stehen. Kein Schreibzugriff
/// außerhalb der GPIO-Register des Ports und seines Taktbits.
/// C: `dshotBitbangDevInit` mit `IOConfigGPIO` (dshot_bitbang.c:802-867);
/// Pegel wie auf dem F405 (`pin_to_output` mit `high = false`).
#[test]
fn hold_low_pegel_und_modus() {
    for bidir in [false, true] {
        let (rig, _buffers) = rig();
        let gpio = gpio_base(2);
        rig.model.set(gpio + GPIO_CFGR, u32::MAX);
        rig.model.set(gpio + GPIO_OMODE, u32::MAX);
        rig.model.set(gpio + GPIO_ODRVR, u32::MAX);
        rig.model.set(gpio + GPIO_PULL, u32::MAX);
        rig.model.set(CRM_AHBEN1, 0xFF00_0000);
        let mut pins = [None; MAX_MOTORS];
        pins[0] = Some(Pin { port: 2, num: 6 });
        pins[1] = Some(Pin { port: 2, num: 7 });
        let mut pacers = [None; MAX_PORTS];
        pacers[0] = Some(Pacer {
            port: 2,
            tim: 1,
            channel: 0,
            clock_hz: 288_000_000,
            dma: DmaChannel {
                controller: 1,
                channel: 1,
            },
        });
        let setup = Setup {
            pins,
            protocol: Protocol::Dshot600,
            bidirectional: bidir,
            pacers,
        };
        DshotPort::hold_low(&rig.model, &setup);
        let text = format!("bidir={bidir}");
        // Je Pin ein eigener Schreibzugriff auf low (BR, obere Hälfte).
        assert_eq!(
            folge(rig.model, gpio + GPIO_SCR),
            vec![1 << 22, 1 << 23],
            "{text}: SCR-Folge"
        );
        // Nur die Register des Ports und sein Taktbit dürfen beschrieben werden.
        for (addr, _) in rig.model.writes() {
            assert!(
                addr == CRM_AHBEN1
                    || addr == gpio + GPIO_CFGR
                    || addr == gpio + GPIO_OMODE
                    || addr == gpio + GPIO_ODRVR
                    || addr == gpio + GPIO_PULL
                    || addr == gpio + GPIO_SCR,
                "{text}: Schreibzugriff an {addr:#x}"
            );
        }
        // Pins 6 und 7: Bitpaare 12 bis 15 = 01 (Ausgang, stärker, Pull-up).
        assert_eq!(rig.model.get(gpio + GPIO_CFGR), 0xFFFF_5FFF, "{text}: cfgr");
        assert_eq!(
            rig.model.get(gpio + GPIO_ODRVR),
            0xFFFF_5FFF,
            "{text}: odrvr"
        );
        assert_eq!(rig.model.get(gpio + GPIO_PULL), 0xFFFF_5FFF, "{text}: pull");
        // Gegentakt: Die Bits der Motorpins sind gelöscht, der Rest bleibt.
        assert_eq!(
            rig.model.get(gpio + GPIO_OMODE),
            0xFFFF_FF3F,
            "{text}: omode"
        );
        // Takt des Ports dazu, fremde Bits bleiben.
        assert_eq!(rig.model.get(CRM_AHBEN1), 0xFF00_0004, "{text}: AHBEN1");
    }
}

/// `new` ohne vorheriges `hold_low`: Der Treiber schaltet selbst die Takte
/// von GPIO-Port, Timer, DMA und DMAMUX ein — einmal TMR1 an DMA1 (GPIOC),
/// einmal TMR8 an DMA2 (GPIOD). Der jeweils andere Timer und DMA-Controller
/// bleiben unangetastet. Bits: at32f435_437_crm.h:1082-1094 (AHBEN1),
/// 1216-1217 (APB2EN), at32f435_437_dma.h:240-250 (DMAMUX-Anforderungen).
#[test]
fn new_schaltet_takt_und_beide_timer() {
    // TMR1 an DMA1, GPIOC (Port 2).
    {
        let (rig, buffers) = rig();
        let setup = einzel(2, 1, 0, 1, 1);
        let out0 = rig.out[0];
        let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
        let tmr = TMR1_BASE;
        assert_eq!(
            rig.model.get(CRM_AHBEN1),
            1 << 2 | 1 << 22,
            "AHBEN1 GPIOC + DMA1"
        );
        assert_eq!(rig.model.get(CRM_APB2EN), 1 << 0, "APB2EN TMR1");
        assert_eq!(rig.model.get(dma_muxsel(1)), 1, "MUXSEL DMA1");
        assert_eq!(rig.model.get(dma_mux(1, 1)), 0x2A, "MUX TMR1_CH1");
        assert_eq!(rig.model.get(tmr + TMR_CTRL1), 0x81, "ctrl1");
        assert_eq!(rig.model.get(tmr + TMR_CTRL2), 1 << 8, "ctrl2");
        assert_eq!(rig.model.get(tmr + TMR_SWEVT), 1, "swevt");
        assert_eq!(rig.model.get(tmr + TMR_CM1), 0x68, "cm1");
        assert_eq!(rig.model.get(tmr + TMR_CCE), 0b11, "cce");
        assert_eq!(rig.model.get(tmr + TMR_DIV), 0, "div");
        assert_eq!(rig.model.get(tmr + TMR_PR), 159, "pr");
        assert_eq!(rig.model.get(tmr + TMR_C1DT), 10, "c1dt");
        assert_eq!(rig.model.get(dma_ctrl(1, 1)), OUT_CTRL, "CTRL");
        assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 51, "DTCNT");
        assert_eq!(
            rig.model.get(dma_paddr(1, 1)),
            gpio_base(2) + GPIO_SCR,
            "PADDR"
        );
        assert_eq!(rig.model.get(dma_maddr(1, 1)), out0, "MADDR");
        // TMR8 und DMA2 bleiben unangetastet.
        assert_eq!(rig.model.get(TMR8_BASE + TMR_CTRL1), 0, "TMR8 ctrl1");
        assert_eq!(rig.model.get(TMR8_BASE + TMR_PR), 0, "TMR8 pr");
        assert_eq!(rig.model.get(dma_ctrl(2, 1)), 0, "DMA2 CTRL");
    }
    // TMR8 an DMA2, GPIOD (Port 3).
    {
        let (rig, buffers) = rig();
        let setup = einzel(3, 8, 0, 2, 1);
        let out0 = rig.out[0];
        let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
        let tmr = TMR8_BASE;
        assert_eq!(
            rig.model.get(CRM_AHBEN1),
            1 << 3 | 1 << 24,
            "AHBEN1 GPIOD + DMA2"
        );
        assert_eq!(rig.model.get(CRM_APB2EN), 1 << 1, "APB2EN TMR8");
        assert_eq!(rig.model.get(dma_muxsel(2)), 1, "MUXSEL DMA2");
        assert_eq!(rig.model.get(dma_mux(2, 1)), 0x31, "MUX TMR8_CH1");
        assert_eq!(rig.model.get(tmr + TMR_CTRL1), 0x81, "ctrl1");
        assert_eq!(rig.model.get(tmr + TMR_CTRL2), 1 << 8, "ctrl2");
        assert_eq!(rig.model.get(tmr + TMR_SWEVT), 1, "swevt");
        assert_eq!(rig.model.get(tmr + TMR_CM1), 0x68, "cm1");
        assert_eq!(rig.model.get(tmr + TMR_CCE), 0b11, "cce");
        assert_eq!(rig.model.get(tmr + TMR_DIV), 0, "div");
        assert_eq!(rig.model.get(tmr + TMR_PR), 159, "pr");
        assert_eq!(rig.model.get(tmr + TMR_C1DT), 10, "c1dt");
        assert_eq!(rig.model.get(dma_ctrl(2, 1)), OUT_CTRL, "CTRL");
        assert_eq!(rig.model.get(dma_dtcnt(2, 1)), 51, "DTCNT");
        assert_eq!(
            rig.model.get(dma_paddr(2, 1)),
            gpio_base(3) + GPIO_SCR,
            "PADDR"
        );
        assert_eq!(rig.model.get(dma_maddr(2, 1)), out0, "MADDR");
        // TMR1 und DMA1 bleiben unangetastet.
        assert_eq!(rig.model.get(TMR1_BASE + TMR_CTRL1), 0, "TMR1 ctrl1");
        assert_eq!(rig.model.get(TMR1_BASE + TMR_PR), 0, "TMR1 pr");
        assert_eq!(rig.model.get(dma_ctrl(1, 1)), 0, "DMA1 CTRL");
    }
}

/// Schreibfolgen am Timer mit fremden Werten in den Registern: Jeder
/// Schreibzugriff räumt genau die eigenen Felder ab und lässt die übrigen
/// Bits stehen, in der Reihenfolge der C-Aufrufe. C: `bbTIM_TimeBaseInit`
/// mit `tmr_base_init`, `tmr_clock_source_div_set`, `tmr_cnt_dir_set`,
/// `tmr_period_buffer_enable` und `bbTimerChannelInit` mit
/// `tmr_output_channel_config` (dshot_bitbang_stdperiph.c:80-114, 256-264).
/// C schreibt in der Zeitbasis nie `tmren`; das tut nur `bbTimerChannelInit`.
#[test]
fn timer_schreibfolge_wie_c() {
    let (rig, buffers) = rig();
    let tmr = TMR1_BASE;
    // Fremde Werte in genau den Feldern, die der Treiber räumt, und in
    // fremden Feldern, die stehen bleiben müssen.
    rig.model.set(tmr + TMR_CTRL1, 0x370); // clkdiv = 3, cnt_dir = 7
    rig.model.set(tmr + TMR_CTRL2, 1 << 20 | 1 << 9); // Bit 20 fremd, c1cios an
    rig.model.set(tmr + TMR_CM1, 0x5AA7); // CH2-Byte fremd, CH1-Byte fremd
    rig.model.set(tmr + TMR_CCE, 0x00FC); // CH2-Feld fremd, CH1-Feld fremd
    let setup = einzel(2, 1, 0, 1, 1);
    let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
    // Zeitbasis: clkdiv und cnt_dir löschen, prben setzen; im Kanal tmren
    // kurz aus und wieder an.
    assert_eq!(
        folge(rig.model, tmr + TMR_CTRL1),
        vec![0x70, 0x00, 0x80, 0x80, 0x81],
        "ctrl1-Folge"
    );
    assert_eq!(rig.model.get(tmr + TMR_CTRL1), 0x81, "ctrl1");
    // Gegenausgang aus (c1cios), Ruhepegel an (c1ios), Bit 20 bleibt.
    assert_eq!(
        folge(rig.model, tmr + TMR_CTRL2),
        vec![1 << 20, 1 << 20 | 1 << 8],
        "ctrl2-Folge"
    );
    // PWM-Modus A (6) in c1octrl, dann Preload (c1oben); CH2-Byte bleibt.
    assert_eq!(
        folge(rig.model, tmr + TMR_CM1),
        vec![0x5AE7, 0x5AEF],
        "cm1-Folge"
    );
    // c1cp aus, c1p an, c1cen aus, c1en an (zweimal); CH2-Feld bleibt.
    assert_eq!(
        folge(rig.model, tmr + TMR_CCE),
        vec![0xF4, 0xF6, 0xF2, 0xF3, 0xF3],
        "cce-Folge"
    );
    assert_eq!(rig.model.get(tmr + TMR_CCE), 0x00F3, "cce");
    // Periode zweimal: Zeitbasis und Umschalten auf Ausgabe.
    assert_eq!(folge(rig.model, tmr + TMR_PR), vec![159, 159], "pr-Folge");
    assert_eq!(folge(rig.model, tmr + TMR_SWEVT), vec![1], "swevt-Folge");
    assert_eq!(folge(rig.model, tmr + TMR_DIV), vec![0], "div-Folge");
    assert_eq!(folge(rig.model, tmr + TMR_C1DT), vec![10], "c1dt-Folge");
    // Die DMA-Anforderung bleibt bis zum ersten `write` aus.
    assert!(folge(rig.model, tmr + TMR_IDEN).is_empty(), "iden-Folge");
}

/// Zeitgrenzen je Protokoll, exakt an der Grenze. C: `bbTelemetryTimeoutUs`
/// und `bbOutputTimeoutUs` aus `bbTimebaseSetup` (dshot_bitbang.c).
#[test]
fn zeitgrenzen_an_der_grenze() {
    // (Protokoll, Wartezeit Empfang in µs, Zeitgrenze Ausgabe in µs)
    for (protocol, warten_us, frist_us) in [
        (Protocol::Dshot150, 310, 226),
        (Protocol::Dshot300, 155, 112),
        (Protocol::Dshot600, 77, 56),
    ] {
        let text = format!("{protocol:?}");
        // Empfang: `ready` wird erst über der Wartezeit wahr und bricht ab.
        {
            let (rig, buffers) = rig();
            let mut setup = einzel(2, 1, 0, 1, 1);
            setup.protocol = protocol;
            setup.bidirectional = true;
            let mut d = treiber(&rig, buffers, &setup);
            let dma = DmaChannel {
                controller: 1,
                channel: 1,
            };
            let packets = [0x1234u16; MAX_MOTORS];
            d.write(&packets, 1000);
            ticks(rig.model, 51);
            d.on_interrupt(dma);
            assert!(!d.ready(warten_us), "{text}: innerhalb der Wartezeit");
            assert!(d.ready(warten_us + 1), "{text}: über der Wartezeit");
            assert!(d.reply(0).is_none(), "{text}: abgebrochen");
        }
        // Ausgabe: Ein hängender Rahmen zählt genau an der Frist noch nicht,
        // erst darüber; die Frist läuft ab dem letzten `write`.
        {
            let (rig, buffers) = rig();
            let mut setup = einzel(2, 1, 0, 1, 1);
            setup.protocol = protocol;
            setup.bidirectional = true;
            let mut d = treiber(&rig, buffers, &setup);
            let packets = [0x1234u16; MAX_MOTORS];
            d.write(&packets, 1000);
            // Kein Takt: Der Kanal wird nicht fertig.
            d.write(&packets, 1000 + frist_us);
            assert_eq!(d.failures(), 0, "{text}: genau an der Frist");
            d.write(&packets, 1000 + 2 * frist_us + 1);
            assert_eq!(d.failures(), 1, "{text}: über der Frist");
        }
    }
}

/// Zwei Ports an verschiedenen Timern: GPIOC Pin 6 an TMR1 CH1 (DMA1 Kanal 1),
/// GPIOD Pin 6 an TMR8 CH2 (DMA2 Kanal 1).
fn zwei_timer(bidir: bool) -> Setup {
    let mut pins = [None; MAX_MOTORS];
    pins[0] = Some(Pin { port: 2, num: 6 });
    pins[1] = Some(Pin { port: 3, num: 6 });
    let mut pacers = [None; MAX_PORTS];
    pacers[0] = Some(Pacer {
        port: 2,
        tim: 1,
        channel: 0,
        clock_hz: 288_000_000,
        dma: DmaChannel {
            controller: 1,
            channel: 1,
        },
    });
    pacers[1] = Some(Pacer {
        port: 3,
        tim: 8,
        channel: 1,
        clock_hz: 288_000_000,
        dma: DmaChannel {
            controller: 2,
            channel: 1,
        },
    });
    Setup {
        pins,
        protocol: Protocol::Dshot600,
        bidirectional: bidir,
        pacers,
    }
}

/// `reqsel` im DMAMUX-Kanalregister ist ein Feld von 7 Bit: `new` ersetzt es
/// ganz — vorbelegte Bits im Feld verschwinden, Bits darüber bleiben stehen.
/// C: `dmamux_init` (dma_at32f43x.c:90-94), `reqsel` (at32f435_437_dma.h:641)
#[test]
fn dmamux_reqsel_ersetzt_das_feld() {
    // TMR1_CH1 = 0x2A an DMA1 Kanal 1; Bit 0 der Anforderung ist 0, darum
    // fällt ein stehen gebliebenes Bit 0 aus dem Vorgängerwert auf.
    {
        let (rig, buffers) = rig();
        rig.model.set(dma_mux(1, 1), 0xFFFF_FFFF);
        let setup = einzel(2, 1, 0, 1, 1);
        let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
        assert_eq!(
            rig.model.get(dma_mux(1, 1)),
            0xFFFF_FFAA,
            "MUX DMA1 Kanal 1"
        );
    }
    // TMR8_CH2 = 0x32 an DMA2 Kanal 1; auch hier ist Bit 0 der Anforderung 0.
    {
        let (rig, buffers) = rig();
        rig.model.set(dma_mux(2, 1), 0xFFFF_FFFF);
        let setup = einzel(3, 8, 1, 2, 1);
        let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
        assert_eq!(
            rig.model.get(dma_mux(2, 1)),
            0xFFFF_FFB2,
            "MUX DMA2 Kanal 1"
        );
    }
}

/// Taktgeberkanäle CH3 und CH4: Die Kanalregister liegen in `cm2`, die Felder
/// im unteren beziehungsweise oberen Byte; `cce` folgt je Kanal 4 Bit,
/// `ctrl2` je 2 Bit. C: `bbTimerChannelInit`
/// (dshot_bitbang_stdperiph.c:80-114) mit `tmr_output_channel_config`
/// (at32f435_437_tmr.c:344-427).
#[test]
fn pacer_kanal_zwei_und_drei() {
    // CH3: cm2 unteres Byte, cce ab Bit 8, ctrl2 ab Bit 12, c3dt.
    {
        let (rig, buffers) = rig();
        let setup = einzel(2, 1, 2, 1, 3);
        let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
        let tmr = TMR1_BASE;
        assert_eq!(rig.model.get(tmr + TMR_CM1), 0, "cm1 bleibt frei");
        assert_eq!(
            rig.model.get(tmr + TMR_CM1 + 4),
            0x68,
            "cm2: PWM A | Preload"
        );
        assert_eq!(rig.model.get(tmr + TMR_CCE), 0x300, "cce: c3en | c3p");
        assert_eq!(rig.model.get(tmr + TMR_CTRL2), 1 << 12, "ctrl2: c3ios");
        assert_eq!(rig.model.get(tmr + TMR_C1DT + 8), 10, "c3dt");
        assert_eq!(rig.model.get(dma_mux(1, 3)), 0x2C, "MUX TMR1_CH3");
    }
    // CH4: cm2 oberes Byte, cce ab Bit 12, ctrl2 ab Bit 14, c4dt.
    {
        let (rig, buffers) = rig();
        let setup = einzel(2, 1, 3, 1, 4);
        let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
        let tmr = TMR1_BASE;
        assert_eq!(rig.model.get(tmr + TMR_CM1), 0, "cm1 bleibt frei");
        assert_eq!(
            rig.model.get(tmr + TMR_CM1 + 4),
            0x6800,
            "cm2: PWM A | Preload"
        );
        assert_eq!(rig.model.get(tmr + TMR_CCE), 0x3000, "cce: c4en | c4p");
        assert_eq!(rig.model.get(tmr + TMR_CTRL2), 1 << 14, "ctrl2: c4ios");
        assert_eq!(rig.model.get(tmr + TMR_C1DT + 12), 10, "c4dt");
        assert_eq!(rig.model.get(dma_mux(1, 4)), 0x2D, "MUX TMR1_CH4");
    }
}

/// `new` schaltet Takte nur hinzu: Vorbelegte Bits in `CRM_AHBEN1` und
/// `CRM_APB2EN` bleiben stehen, auch Bit 0 (GPIOA) in `AHBEN1`.
/// C: `RCC_ClockCmd` setzt nur Bits (at32f435_437_crm.h:1082-1094, 1216-1217)
#[test]
fn new_loescht_keine_fremden_taktbits() {
    let (rig, buffers) = rig();
    rig.model.set(CRM_AHBEN1, 0xFFFF_FFFF);
    rig.model.set(CRM_APB2EN, 0xFFFF_FFFF);
    let setup = einzel(2, 1, 0, 1, 1);
    let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
    assert_eq!(rig.model.get(CRM_AHBEN1), 0xFFFF_FFFF, "AHBEN1");
    assert_eq!(rig.model.get(CRM_APB2EN), 0xFFFF_FFFF, "APB2EN");
}

/// Zwei Ports an verschiedenen Timern: Jeder Timer bekommt seine eigene
/// Zeitbasis genau einmal. C richtet sie je Port in `bbMotorConfig` mit
/// `bbTIM_TimeBaseInit` ein (dshot_bitbang_stdperiph.c:256-264); die Vorgabe
/// der Aufgabe ist einmal je Timer.
#[test]
fn zeitbasis_je_timer() {
    let (rig, buffers) = rig();
    let setup = zwei_timer(false);
    let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
    for (name, base) in [("TMR1", TMR1_BASE), ("TMR8", TMR8_BASE)] {
        assert_eq!(folge(rig.model, base + TMR_DIV), vec![0], "{name}: div");
        assert_eq!(folge(rig.model, base + TMR_SWEVT), vec![1], "{name}: swevt");
        assert_eq!(rig.model.get(base + TMR_CTRL1), 0x81, "{name}: ctrl1");
        assert_eq!(rig.model.get(base + TMR_PR), 159, "{name}: pr");
    }
}

/// Nach `write` steht in `iden` jedes Timers die gesammelte DMA-Anforderung
/// seiner Kanäle, und nur die seinen. C: `bbFindMotorPacer` sammelt je Timer,
/// `bbTIM_DMACmd` schaltet je Pacer (dshot_bitbang.c:249-320).
#[test]
fn dma_anforderung_steht_am_eigenen_timer() {
    // Ein Port an TMR1 CH1: Bit 9.
    {
        let (rig, buffers) = rig();
        let setup = einzel(2, 1, 0, 1, 1);
        let mut d = treiber(&rig, buffers, &setup);
        d.write(&[0x1234u16; MAX_MOTORS], 1000);
        assert_eq!(rig.model.get(TMR1_BASE + TMR_IDEN), 1 << 9, "TMR1");
        assert_eq!(rig.model.get(TMR8_BASE + TMR_IDEN), 0, "TMR8 bleibt frei");
    }
    // Zwei Ports an verschiedenen Timern: TMR1 CH1 ergibt Bit 9 am TMR1,
    // TMR8 CH2 ergibt Bit 10 am TMR8; nichts verrutscht zum anderen Timer.
    {
        let (rig, buffers) = rig();
        let setup = zwei_timer(false);
        let mut d = treiber(&rig, buffers, &setup);
        d.write(&[0x1234u16; MAX_MOTORS], 1000);
        assert_eq!(rig.model.get(TMR1_BASE + TMR_IDEN), 1 << 9, "TMR1");
        assert_eq!(rig.model.get(TMR8_BASE + TMR_IDEN), 1 << 10, "TMR8");
    }
    // Zwei Ports am selben Timer mit CH1 und CH2: beide Bits in einem Wert.
    {
        let (rig, buffers) = rig();
        let mut setup = zwei_timer(false);
        if let Some(Some(p)) = setup.pacers.get_mut(1) {
            p.tim = 1;
            p.channel = 1;
            p.dma = DmaChannel {
                controller: 1,
                channel: 2,
            };
        }
        let mut d = treiber(&rig, buffers, &setup);
        d.write(&[0x1234u16; MAX_MOTORS], 1000);
        assert_eq!(
            rig.model.get(TMR1_BASE + TMR_IDEN),
            1 << 9 | 1 << 10,
            "TMR1 sammelt beide Kanäle"
        );
        assert_eq!(rig.model.get(TMR8_BASE + TMR_IDEN), 0, "TMR8 bleibt frei");
    }
}

/// Interrupt auf DMA-Kanal 2: Das Merkelfeld des Kanals steht um
/// 4 · (Kanal − 1) Bits verschoben in `STS`, der Treiber muss es dort lesen.
/// C: `bbDMAEventPending` mit `flagsShift` (platform/dma.h:82) und
/// `bbDMAIrqHandler` (dshot_bitbang.c:266-319)
#[test]
fn interrupt_auf_dma_kanal_zwei() {
    let (rig, buffers) = rig();
    let mut pins = [None; MAX_MOTORS];
    pins[0] = Some(Pin { port: 2, num: 6 });
    pins[1] = Some(Pin { port: 3, num: 6 });
    let mut pacers = [None; MAX_PORTS];
    pacers[0] = Some(Pacer {
        port: 2,
        tim: 1,
        channel: 0,
        clock_hz: 288_000_000,
        dma: DmaChannel {
            controller: 1,
            channel: 1,
        },
    });
    pacers[1] = Some(Pacer {
        port: 3,
        tim: 8,
        channel: 0,
        clock_hz: 288_000_000,
        dma: DmaChannel {
            controller: 1,
            channel: 2,
        },
    });
    let setup = Setup {
        pins,
        protocol: Protocol::Dshot600,
        bidirectional: true,
        pacers,
    };
    let mut d = treiber(&rig, buffers, &setup);
    d.write(&[0x1234u16; MAX_MOTORS], 1000);
    ticks(rig.model, 51);
    // Beide Kanäle sind fertig; der Fertig-Merker von Kanal 2 steht an Bit 5.
    assert_eq!(
        rig.model.get(dma_sts(1)) & (FDT << 4),
        FDT << 4,
        "Fertig-Merker Kanal 2"
    );
    d.on_interrupt(DmaChannel {
        controller: 1,
        channel: 1,
    });
    d.on_interrupt(DmaChannel {
        controller: 1,
        channel: 2,
    });
    // Beide Ports sind auf Empfang umgeschaltet.
    assert_eq!(rig.model.get(gpio_base(2) + GPIO_CFGR), 0, "GPIOC Eingang");
    assert_eq!(rig.model.get(gpio_base(3) + GPIO_CFGR), 0, "GPIOD Eingang");
    assert_eq!(
        rig.model.get(dma_ctrl(1, 2)),
        IN_CTRL | CHEN,
        "Kanal 2 empfängt"
    );
    assert_eq!(rig.model.get(dma_dtcnt(1, 2)), 140, "DTCNT Kanal 2");
    assert_eq!(
        rig.model.get(dma_paddr(1, 2)),
        gpio_base(3) + GPIO_IDT,
        "PADDR Kanal 2"
    );
}

/// Ausgabepuffer direkt nach `new`, vor dem ersten `write`: C
/// `bbOutputDataInit` setzt je Bit die Setz- und Löschmaske und das Haltebit,
/// die mittleren Wörter und die Haltewörter 49/50 bleiben 0; die bitabhängigen
/// Mittelwörter setzt erst `bbWriteInt` in `write`.
/// C: `bbOutputDataInit` (dshot_bitbang.c:90-152)
#[test]
fn puffer_nach_new_wie_c() {
    for bidir in [false, true] {
        let (rig, buffers) = rig();
        let peek: *const Buffers = &*buffers;
        let setup = aufbau(&[2], Protocol::Dshot600, bidir);
        let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
        // SAFETY: `peek` zeigt auf die geleakten Puffer, die den ganzen Test
        // leben. Nach `new` ist kein DMA-Kanal gestartet (CHEN wurde nie
        // gesetzt), es schreibt also niemand nebenläufig hinein; wir lesen nur.
        let gesehen = unsafe { &*peek };
        let mut erwartet = [0u32; 51];
        for pin in 6u8..10 {
            let (set_mask, reset_mask) = if bidir {
                (1u32 << (pin + 16), 1u32 << pin)
            } else {
                (1u32 << pin, 1u32 << (pin + 16))
            };
            for symbol in 0..16usize {
                erwartet[symbol * 3] |= set_mask;
                erwartet[symbol * 3 + 2] |= reset_mask;
            }
            erwartet[48] |= reset_mask;
        }
        assert_eq!(gesehen.output[0], erwartet, "bidir={bidir}");
    }
}

/// Ein von `write` aufgegebener Rahmen wird nicht nachträglich als Antwort
/// gewertet: Kommt sein Fertig-Merker spät, bleibt der Port auf Ausgabe und
/// der Empfang startet nicht. C: `bbDMAIrqHandler` prüft `outputPending`
/// (dshot_bitbang.c:266-319)
#[test]
fn aufgegebener_rahmen_zaehlt_nicht_als_antwort() {
    let (rig, buffers) = rig();
    let setup = aufbau(&[2], Protocol::Dshot600, true);
    let mut d = treiber(&rig, buffers, &setup);
    let dma = DmaChannel {
        controller: 1,
        channel: 1,
    };
    let gpio = gpio_base(2);
    let tmr = TMR1_BASE;
    let packets = [0x1234u16; MAX_MOTORS];
    d.write(&packets, 1000);
    ticks(rig.model, 10); // DTCNT = 41, der Kanal läuft
                          // Der Kanal hält nicht an; `write` gibt den Rahmen nach der Frist auf.
    rig.sim.borrow_mut().sticky = Some((1, 1));
    d.write(&packets, 1000 + 57);
    assert_eq!(d.failures(), 1, "hangender Rahmen zählt");
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 41, "nichts umgeschrieben");
    // Der Fertig-Merker des aufgegebenen Rahmens kommt spät.
    let sts = dma_sts(1);
    rig.model.set(sts, rig.model.get(sts) | FDT);
    d.on_interrupt(dma);
    // Der Port bleibt auf Ausgabe, der Empfang startet nicht.
    assert_eq!(
        rig.model.get(gpio + GPIO_CFGR) & 0x55000,
        0x55000,
        "bleibt Ausgang"
    );
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 41, "kein Empfang geladen");
    assert_eq!(rig.model.get(tmr + TMR_PR), 159, "Periode bleibt Ausgabe");
    assert!(d.ready(0), "kein Empfang anhängig");
    assert_eq!(rig.model.get(sts) & 0xF, 0, "Merker bedient");
    // Lässt der Kanal wieder los, geht es normal weiter.
    rig.sim.borrow_mut().sticky = None;
    d.write(&packets, 2000);
    assert_eq!(d.failures(), 1, "failures bleiben");
    assert_eq!(rig.model.get(dma_dtcnt(1, 1)), 51, "neu geladen");
    assert_eq!(
        rig.model.get(dma_ctrl(1, 1)),
        OUT_CTRL | CHEN,
        "wieder gestartet"
    );
}

/// Puffer-Vorbelegung: `new` beschreibt die Ausgabepuffer genau so, wie C
/// `bbOutputDataInit` es vorschreibt — Setz- und Löschwörter mit `|=`, die
/// Mittelwörter je Bit und die Haltewörter 49 und 50 mit `= 0`. C schreibt
/// `buffer[symbol_index * MOTOR_DSHOT_STATE_PER_SYMBOL + 1] = 0`,
/// `buffer[hold_bit_index + 1] = 0` und `buffer[hold_bit_index + 2] = 0`
/// (dshot_bitbang.c:104-106, 131-133). Die bisherigen Tests mit frisch
/// genullten Puffern konnten ein fehlendes `= 0` nicht sehen.
#[test]
fn puffer_init_ueberschreibt_vorbelegung() {
    for bidir in [false, true] {
        let (rig, buffers) = rig();
        // Jedes Wort ein eigenes, niemals 0 seiendes Muster.
        let mut vorgabe = [[0u32; 51]; MAX_PORTS];
        for (r, row) in vorgabe.iter_mut().enumerate() {
            for (i, w) in row.iter_mut().enumerate() {
                *w = 0xA5A5_0000 | ((r as u32) << 8) | (i as u32) | 1;
            }
        }
        buffers.output = vorgabe;
        let peek: *const Buffers = &*buffers;
        let setup = aufbau(&[2], Protocol::Dshot600, bidir);
        let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
        // SAFETY: Wie in `puffer_nach_new_wie_c`: `peek` zeigt auf die
        // geleakten Puffer, nach `new` läuft kein Kanal, wir lesen nur.
        let gesehen = unsafe { &*peek };
        // Erwartung wie C: `|=` auf der Vorbelegung, `= 0` auf den
        // Mittelwörtern und den Haltewörtern 49 und 50.
        let mut erwartet = vorgabe;
        for pin in 6u8..10 {
            let (set_mask, reset_mask) = if bidir {
                (1u32 << (pin + 16), 1u32 << pin)
            } else {
                (1u32 << pin, 1u32 << (pin + 16))
            };
            for symbol in 0..16usize {
                erwartet[0][symbol * 3] |= set_mask;
                erwartet[0][symbol * 3 + 1] = 0;
                erwartet[0][symbol * 3 + 2] |= reset_mask;
            }
            erwartet[0][48] |= reset_mask;
            erwartet[0][49] = 0;
            erwartet[0][50] = 0;
        }
        assert_eq!(gesehen.output[0], erwartet[0], "bidir={bidir}");
        // Ports ohne Motor bleiben unangetastet.
        for (r, (ist, soll)) in gesehen
            .output
            .iter()
            .zip(vorgabe.iter())
            .enumerate()
            .skip(1)
        {
            assert_eq!(ist, soll, "Port {r} unverändert");
        }
    }
}

/// Registerkonstanten aus `regs.rs` gegen die Zahlen aus den Headern des
/// Originals. Die bisherigen Tests leiten ihre Adressen aus diesen Konstanten
/// selbst ab und die übrigen Testdateien benutzen sie in ihren Erwartungen,
/// darum bliebe ein falscher Wert überall unbemerkt; hier stehen die
/// Header-Zahlen fest daneben. Quellen: `startup/at32f435_437.h:419,429-430,
/// 474,477,480-481,494,517` (Basen), `at32f435_437_crm.h:113-114,152-153,
/// 156-161,813` (Takte, hickstbl), `at32f435_437_dma.h:240-250` (DMAMUX),
/// `at32f435_437_usb.h:726` (vbusig), `at32f435_437_flash.h:250-287`
/// (sts/ctrl), `at32f435_437_adc.h:88,460-483,611,836` (ADC),
/// `at32f435_437_crm.h:805-825,1169-1206,1438-1452` (ctrl, apb1en, ctrlsts),
/// `at32f435_437_dma.h:195-197,240-250` (DMAMUX).
#[test]
fn registerkonstanten_wie_in_den_headern() {
    use bf_hal_at32::regs::{
        ADC1_BASE, ADC1_CTRL2, ADC1_OSQ1, ADCCOM_CCTRL_ADCDIV4, ADC_CTRL2_ADCAL,
        ADC_CTRL2_ADCALINIT, ADC_CTRL2_ADCEN, ADC_CTRL2_DTALIGN, ADC_CTRL2_OCDMAEN,
        ADC_CTRL2_OCDRCEN, ADC_CTRL2_OCSWTRG, ADC_CTRL2_RPEN, CRM_AHBEN1, CRM_AHBEN1_DMA1,
        CRM_AHBEN1_DMA2, CRM_APB1EN, CRM_APB1EN_PWC, CRM_APB1EN_UART4, CRM_APB1EN_UART5,
        CRM_APB1EN_UART7, CRM_APB1EN_UART8, CRM_APB1EN_USART2, CRM_APB1EN_USART3, CRM_APB2EN,
        CRM_APB2EN_ADC1, CRM_APB2EN_SCFG, CRM_APB2EN_TMR1, CRM_APB2EN_TMR8, CRM_CTRL, CRM_CTRLSTS,
        CRM_CTRLSTS_RSTFC, CRM_CTRLSTS_SWRSTF, CRM_CTRL_HEXTEN, CRM_CTRL_HEXTSTBL, CRM_CTRL_HICKEN,
        CRM_CTRL_HICKSTBL, CRM_CTRL_PLLEN, CRM_CTRL_PLLSTBL, DMA1_BASE, DMA2_BASE, DMAMUX_ADC1,
        DMAMUX_ADC2, DMAMUX_ADC3, DMAMUX_TMR1_CH1, DMAMUX_TMR8_CH1, FLASH_CTRL, FLASH_CTRL_ERSTR,
        FLASH_CTRL_FPRGM, FLASH_CTRL_OPLK, FLASH_CTRL_SECERS, FLASH_STS, FLASH_STS_EPPERR,
        FLASH_STS_OBF, FLASH_STS_ODF, FLASH_STS_PRGMERR, OTGFS1_GCCFG_VBUSIG, TMR1_BASE, TMR8_BASE,
    };
    // Basen: PERIPH_BASE 0x4000_0000, APB2PERIPH_BASE +0x1_0000,
    // AHBPERIPH1_BASE +0x2_0000 (startup/at32f435_437.h:419,429-430).
    assert_eq!(TMR1_BASE, 0x4001_0000, "TMR1_BASE");
    assert_eq!(TMR8_BASE, 0x4001_0400, "TMR8_BASE");
    assert_eq!(ADC1_BASE, 0x4001_2000, "ADC1_BASE");
    assert_eq!(DMA1_BASE, 0x4002_6400, "DMA1_BASE");
    assert_eq!(DMA2_BASE, 0x4002_6600, "DMA2_BASE");
    // CRM ab 0x4002_3800: AHBEN1 Offset 0x30, APB2EN Offset 0x44 (crm.h).
    assert_eq!(CRM_AHBEN1, 0x4002_3830, "CRM_AHBEN1");
    assert_eq!(CRM_APB2EN, 0x4002_3844, "CRM_APB2EN");
    // Taktbits: crm.h:113-114 (DMA an AHBEN1), 152-153 (TMR an APB2EN),
    // 156-161 (ADC1, SCFG an APB2EN), 813 (hickstbl Bit [1] in CTRL).
    assert_eq!(CRM_AHBEN1_DMA1, 1 << 22, "CRM_AHBEN1_DMA1");
    assert_eq!(CRM_AHBEN1_DMA2, 1 << 24, "CRM_AHBEN1_DMA2");
    assert_eq!(CRM_APB2EN_TMR1, 1, "CRM_APB2EN_TMR1");
    assert_eq!(CRM_APB2EN_TMR8, 1 << 1, "CRM_APB2EN_TMR8");
    assert_eq!(CRM_APB2EN_ADC1, 1 << 8, "CRM_APB2EN_ADC1");
    assert_eq!(CRM_APB2EN_SCFG, 1 << 14, "CRM_APB2EN_SCFG");
    assert_eq!(CRM_CTRL_HICKSTBL, 1 << 1, "CRM_CTRL_HICKSTBL");
    // DMAMUX-Anforderungen: dma.h:240-250.
    assert_eq!(DMAMUX_TMR1_CH1, 0x2A, "DMAMUX_TMR1_CH1");
    assert_eq!(DMAMUX_TMR8_CH1, 0x31, "DMAMUX_TMR8_CH1");
    // USB: usb.h:726, vbusig Bit [21] in GCCFG.
    assert_eq!(OTGFS1_GCCFG_VBUSIG, 1 << 21, "OTGFS1_GCCFG_VBUSIG");
    // Flash: flash.h:83,259, prgmerr Bit [2] = 0x0000_0004.
    assert_eq!(FLASH_STS_PRGMERR, 0x4, "FLASH_STS_PRGMERR");
    // ADC: adc.h:460 (ctrl2 Offset 0x08), 611 (osq1 Offset 0x2C),
    // 468 (rpen Bit [1]), 88 und 836 (ADC_HCLK_DIV_4 = 2, adcdiv [19:16]).
    assert_eq!(ADC1_CTRL2, 0x4001_2008, "ADC1_CTRL2");
    assert_eq!(ADC1_OSQ1, 0x4001_202C, "ADC1_OSQ1");
    assert_eq!(ADC_CTRL2_RPEN, 1 << 1, "ADC_CTRL2_RPEN");
    assert_eq!(ADCCOM_CCTRL_ADCDIV4, 2 << 16, "ADCCOM_CCTRL_ADCDIV4");
    // CRM_CTRL ab 0x4002_3800 (Offset 0x00, crm.h:805): hicken [0],
    // hickstbl [1], hexten [16], hextstbl [17], pllen [24], pllstbl [25]
    // (crm.h:811-825).
    assert_eq!(CRM_CTRL, 0x4002_3800, "CRM_CTRL");
    assert_eq!(CRM_CTRL_HICKEN, 1 << 0, "CRM_CTRL_HICKEN");
    assert_eq!(CRM_CTRL_HEXTEN, 1 << 16, "CRM_CTRL_HEXTEN");
    assert_eq!(CRM_CTRL_HEXTSTBL, 1 << 17, "CRM_CTRL_HEXTSTBL");
    assert_eq!(CRM_CTRL_PLLEN, 1 << 24, "CRM_CTRL_PLLEN");
    assert_eq!(CRM_CTRL_PLLSTBL, 1 << 25, "CRM_CTRL_PLLSTBL");
    // CRM_APB1EN Offset 0x40 (crm.h:1169): usart2en [17] bis uart8en [31],
    // pwcen [28] (crm.h:138-150, 1191-1205).
    assert_eq!(CRM_APB1EN, 0x4002_3840, "CRM_APB1EN");
    assert_eq!(CRM_APB1EN_USART2, 1 << 17, "CRM_APB1EN_USART2");
    assert_eq!(CRM_APB1EN_USART3, 1 << 18, "CRM_APB1EN_USART3");
    assert_eq!(CRM_APB1EN_UART4, 1 << 19, "CRM_APB1EN_UART4");
    assert_eq!(CRM_APB1EN_UART5, 1 << 20, "CRM_APB1EN_UART5");
    assert_eq!(CRM_APB1EN_PWC, 1 << 28, "CRM_APB1EN_PWC");
    assert_eq!(CRM_APB1EN_UART7, 1 << 30, "CRM_APB1EN_UART7");
    assert_eq!(CRM_APB1EN_UART8, 1 << 31, "CRM_APB1EN_UART8");
    // CRM_CTRLSTS Offset 0x74 (crm.h:1438): rstfc [24], swrstf [28]
    // (crm.h:1448-1452).
    assert_eq!(CRM_CTRLSTS, 0x4002_3874, "CRM_CTRLSTS");
    assert_eq!(CRM_CTRLSTS_RSTFC, 1 << 24, "CRM_CTRLSTS_RSTFC");
    assert_eq!(CRM_CTRLSTS_SWRSTF, 1 << 28, "CRM_CTRLSTS_SWRSTF");
    // Flash ab FLASH_REG_BASE = AHBPERIPH1_BASE + 0x3C00 = 0x4002_3C00
    // (startup/at32f435_437.h:585): sts Offset 0x0C mit obf [0], prgmerr [2],
    // epperr [4], odf [5] (flash.h:250-266), ctrl Offset 0x10 mit fprgm [0],
    // secers [1], erstr [6], oplk [7] (flash.h:268-287).
    assert_eq!(FLASH_STS, 0x4002_3C0C, "FLASH_STS");
    assert_eq!(FLASH_STS_OBF, 1 << 0, "FLASH_STS_OBF");
    assert_eq!(FLASH_STS_EPPERR, 1 << 4, "FLASH_STS_EPPERR");
    assert_eq!(FLASH_STS_ODF, 1 << 5, "FLASH_STS_ODF");
    assert_eq!(FLASH_CTRL, 0x4002_3C10, "FLASH_CTRL");
    assert_eq!(FLASH_CTRL_FPRGM, 1 << 0, "FLASH_CTRL_FPRGM");
    assert_eq!(FLASH_CTRL_SECERS, 1 << 1, "FLASH_CTRL_SECERS");
    assert_eq!(FLASH_CTRL_ERSTR, 1 << 6, "FLASH_CTRL_ERSTR");
    assert_eq!(FLASH_CTRL_OPLK, 1 << 7, "FLASH_CTRL_OPLK");
    // ADC CTRL2 (adc.h:460-483): adcen [0], rpen [1], adcal [2],
    // adcalinit [3], ocdmaen [8], ocdrcen [9], dtalign [11], ocswtrg [30].
    assert_eq!(ADC_CTRL2_ADCEN, 1 << 0, "ADC_CTRL2_ADCEN");
    assert_eq!(ADC_CTRL2_ADCAL, 1 << 2, "ADC_CTRL2_ADCAL");
    assert_eq!(ADC_CTRL2_ADCALINIT, 1 << 3, "ADC_CTRL2_ADCALINIT");
    assert_eq!(ADC_CTRL2_OCDMAEN, 1 << 8, "ADC_CTRL2_OCDMAEN");
    assert_eq!(ADC_CTRL2_OCDRCEN, 1 << 9, "ADC_CTRL2_OCDRCEN");
    assert_eq!(ADC_CTRL2_DTALIGN, 1 << 11, "ADC_CTRL2_DTALIGN");
    assert_eq!(ADC_CTRL2_OCSWTRG, 1 << 30, "ADC_CTRL2_OCSWTRG");
    // DMAMUX-Anforderungen der Wandler (dma.h:195-197).
    assert_eq!(DMAMUX_ADC1, 0x05, "DMAMUX_ADC1");
    assert_eq!(DMAMUX_ADC2, 0x24, "DMAMUX_ADC2");
    assert_eq!(DMAMUX_ADC3, 0x25, "DMAMUX_ADC3");
}

/// DMA-Kanalvorbelegung in `new` als Schreibfolge: C `bbDMAPreconfigure`
/// lädt beide Richtungen (dshot_bitbang_stdperiph.c:213-248), danach lädt
/// `bbSwitchToOutput` am Ende von `bbMotorConfig` die Ausgabe noch einmal
/// (dshot_bitbang_stdperiph.c:135-183). Darum steht an CTRL, DTCNT, PADDR
/// und MADDR je Kanal die Folge Ausgabe, Empfang, Ausgabe. Die Endwerte
/// allein sehen ein falsches Ziel im Empfangs-Laden nicht, weil
/// `switch_to_output` es sofort überschreibt; nur die Folge zeigt es.
#[test]
fn kanal_vorbelegung_in_new() {
    for bidir in [false, true] {
        let (rig, buffers) = rig();
        let mut setup = einzel(2, 1, 0, 1, 1);
        setup.bidirectional = bidir;
        let out0 = rig.out[0];
        let in0 = rig.inp[0];
        let _d = DshotPort::new(rig.model, &setup, buffers).expect("Treiber");
        let gpio = gpio_base(2);
        let text = format!("bidir={bidir}");
        // CTRL: Ausgabe geladen, Empfang geladen, `stop` schreibt den
        // gelöschten CHEN-Wert noch einmal, Ausgabe durch `switch_to_output`.
        assert_eq!(
            folge(rig.model, dma_ctrl(1, 1)),
            vec![OUT_CTRL, IN_CTRL, IN_CTRL, OUT_CTRL],
            "{text}: CTRL-Folge"
        );
        assert_eq!(
            folge(rig.model, dma_dtcnt(1, 1)),
            vec![51, 140, 51],
            "{text}: DTCNT-Folge"
        );
        // PADDR: SCR der Ausgabe, IDT des Empfangs (gpio.h:287, Offset 0x10),
        // wieder SCR.
        assert_eq!(
            folge(rig.model, dma_paddr(1, 1)),
            vec![gpio + GPIO_SCR, gpio + GPIO_IDT, gpio + GPIO_SCR],
            "{text}: PADDR-Folge"
        );
        assert_eq!(
            folge(rig.model, dma_maddr(1, 1)),
            vec![out0, in0, out0],
            "{text}: MADDR-Folge"
        );
    }
}
