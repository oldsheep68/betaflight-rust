#!/usr/bin/env python3
"""Erzeugt crates/bf-config/src/gen_tables.rs aus der ELF eines F405-Boards des C-Originals.

Aufruf: gen_tables.py <elf>        benötigt pyelftools
Aufbau der C-Strukturen: 32-Bit-ARM mit kurzen Enums, Grössen gegen die Symboltabelle geprüft.
"""
import struct
import sys
from pathlib import Path

from elftools.elf.elffile import ELFFile

elf = ELFFile(open(sys.argv[1], "rb"))
secs = [(s["sh_addr"], s.data()) for s in elf.iter_sections() if s["sh_flags"] & 2 and s["sh_type"] == "SHT_PROGBITS"]
syms = {s.name.split(".")[0]: (s["st_value"], s["st_size"]) for s in elf.get_section_by_name(".symtab").iter_symbols()
        if s["st_info"]["type"] == "STT_OBJECT"}
TIM = {0x40010000: 1, 0x40000000: 2, 0x40000400: 3, 0x40000800: 4, 0x40000C00: 5, 0x40001000: 6, 0x40001400: 7,
       0x40010400: 8, 0x40014000: 9, 0x40014400: 10, 0x40014800: 11, 0x40001800: 12, 0x40001C00: 13, 0x40002000: 14}


def mem(addr, n):
    for a, d in secs:
        if a <= addr and addr + n <= a + len(d):
            return d[addr - a:addr - a + n]
    raise KeyError(hex(addr))


def text(addr):
    if not addr:
        return None
    out = b""
    while (c := mem(addr + len(out), 1)) != b"\0":
        out += c
    return out.decode()


def rows(name, fmt):
    addr, size = syms[name]
    n = struct.calcsize("<" + fmt)
    assert size % n == 0, (name, size, n)
    return [struct.unpack("<" + fmt, mem(addr + i, n)) for i in range(0, size, n)]


def quoted(s):
    return '""' if s is None else '"' + s.replace('"', '\\"') + '"'


def table(name, typ, items, doc):
    return f"/// {doc}\npub static {name}: [{typ}; {len(items)}] = [\n" + "".join(f"    {i},\n" for i in items) + "];\n\n"


def names(sym, rust, doc):
    items = [text(p) for (p,) in rows(sym, "I")]
    while items and items[-1] is None:  # C beendet manche Listen mit NULL
        items.pop()
    return table(rust, "&str", [quoted(i) for i in items], doc)


def spec(vals):  # dmaChannelSpec_t: Code = Controller << 12 | Strom << 8 | Kanal, 0 = keine Option
    return "[" + ", ".join(f"0x{vals[i]:04x}" for i in range(0, len(vals), 3)) + "]"


def flt(v):
    # kürzeste Schreibweise, die denselben f32 ergibt
    return next(repr(float(t)) for d in range(1, 10) if struct.pack("<f", float(t := f"{v:.{d}g}")) == struct.pack("<f", v))


o = '''// SPDX-License-Identifier: GPL-3.0-or-later
// Automatisch erzeugt von spec/tools/gen_tables.py aus der ELF des C-Originals (JHEF405PRO). Nicht von Hand ändern.
//! Namen und Zuordnungstabellen des F405-Builds.

/// C: `cliResourceValue_t`. Pin Nummer `i` (0..`max_index`, bei 0 genau einer) der Gruppe `pgn` liegt bei
/// Offset `stride * i + offset`; bei `max_index` 0 bei `offset`.
pub struct Resource { pub owner: u8, pub pgn: u16, pub stride: u8, pub offset: u8, pub max_index: u8 }
/// C: `timerHardware_t`. `tag` = (Port + 1) << 4 | Pin, `channel` 0, 4, 8, 12 für CH1..CH4, `output` Bit 0 invertiert,
/// Bit 1 N-Kanal.
pub struct TimerHw { pub tim: u8, pub tag: u8, pub channel: u8, pub output: u8, pub af: u8 }
/// C: `dmaTimerMapping_t`. Codes: Controller << 12 | Strom << 8 | Kanal, 0 = Option fehlt.
pub struct TimerDma { pub tim: u8, pub channel: u8, pub codes: [u16; 3] }
/// C: `dmaPeripheralMapping_t`. `device`: 0 SPI_SDO, 1 SPI_SDI, 2 ADC, 3 SDIO, 4 UART_TX, 5 UART_RX, 6 TIMUP.
pub struct PeriphDma { pub device: u8, pub index: u8, pub codes: [u16; 2] }
/// C: `dmaoptEntry_t`
pub struct DmaoptEntry { pub name: &'static str, pub device: u8, pub pgn: u16, pub stride: u8, pub offset: u8, pub max_index: u8, pub presence_mask: u32 }
/// C: `box_t`
pub struct BoxInfo { pub name: &'static str, pub id: u8, pub permanent_id: u8 }
/// C: `beeperTableEntry_t`: Betriebsart, Vorrang (0 = höchster), Tonfolge in 10 ms (Ton, Pause, ... 0xFE = wiederholen, 0xFF = Ende)
pub struct BeeperEntry { pub mode: u8, pub priority: u8, pub sequence: &'static [u8], pub name: &'static str }
/// C: `motorMixer_t`
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MotorMix { pub throttle: f32, pub roll: f32, pub pitch: f32, pub yaw: f32 }
/// C: `mixer_t`. Leere Liste: eigene Regeln oder keine Motoren.
pub struct Mixer { pub motor_count: u8, pub use_servo: bool, pub motors: &'static [MotorMix] }

'''
o += names("featureNames", "FEATURE_NAMES", "C: `featureNames`, Bitnummer = Index, leer = unbenutzt")
o += names("mixerNames", "MIXER_NAMES", "C: `mixerNames`, Index = `mixerMode` - 1")
o += names("ownerNames", "OWNER_NAMES", "C: `ownerNames`, Index = `resourceOwner_e`")
o += names("serialPortNames", "SERIAL_PORT_NAMES", "C: `serialPortNames`, Reihenfolge wie `serialPortIdentifiers`")
o += table("BOXES", "BoxInfo", [f"BoxInfo {{ name: {quoted(text(n))}, id: {i}, permanent_id: {p} }}" for n, i, p in rows("boxes", "IBBxx")],
           "C: `boxes` in `msp/msp_box.c`")
beep = []
for mode, prio, seq, name in rows("beeperTable", "BBxxII"):
    s = b""
    if seq >= 0x20000000:  # MULTI_BEEPS: die Folge entsteht zur Laufzeit
        seq = 0
    while seq and (not s or s[-1] not in (0xFE, 0xFF)):
        s += mem(seq + len(s), 1)
    beep.append(f"BeeperEntry {{ mode: {mode}, priority: {prio}, sequence: &{list(s)}, name: {quoted(text(name))} }}")
o += table("BEEPER_TABLE", "BeeperEntry", beep, "C: `beeperTable`")
mix = []
for count, servo, rules in rows("mixers", "BBxxI"):
    r = [struct.unpack("<4f", mem(rules + 16 * i, 16)) for i in range(count)] if rules else []
    mix.append(f"Mixer {{ motor_count: {count}, use_servo: {str(bool(servo)).lower()}, motors: &["
               + ", ".join(f"MotorMix {{ throttle: {flt(a)}, roll: {flt(b)}, pitch: {flt(c)}, yaw: {flt(d)} }}" for a, b, c, d in r) + "] }")
o += table("MIXERS", "Mixer", mix, "C: `mixers`, Index = `mixerMode` (0 = leer, 3 = QUADX)")
o += table("RESOURCES", "Resource", [f"Resource {{ owner: {a}, pgn: {b}, stride: {c}, offset: {d}, max_index: {e} }}"
           for a, b, c, d, e in rows("resourceTable", "BxHBBBx")], "C: `resourceTable`")
o += table("TIMER_HW", "TimerHw", [f"TimerHw {{ tim: {TIM[r[0]]}, tag: 0x{r[1]:02x}, channel: {r[2]}, output: {r[3]}, af: {r[4]} }}"
           for r in rows("fullTimerHardware", "IBBBBIIIIBxxx") if r[0]], "C: `fullTimerHardware`. Reihenfolge zählt: `timerIOConfig.index` ist die n-te Zeile mit diesem Pin.")
o += table("TIMER_DMA", "TimerDma", [f"TimerDma {{ tim: {TIM[r[0]]}, channel: {r[1]}, codes: {spec(r[2:])} }}"
           for r in rows("dmaTimerMapping", "IBxxx" + "HxxII" * 3)], "C: `dmaTimerMapping`")
o += table("PERIPH_DMA", "PeriphDma", [f"PeriphDma {{ device: {r[0]}, index: {r[1]}, codes: {spec(r[2:])} }}"
           for r in rows("dmaPeripheralMapping", "BBxx" + "HxxII" * 2)], "C: `dmaPeripheralMapping`")
o += table("DMAOPT_ENTRIES", "DmaoptEntry", [f"DmaoptEntry {{ name: {quoted(text(n))}, device: {d}, pgn: {p}, stride: {s}, offset: {f}, max_index: {m}, presence_mask: 0x{k:x} }}"
           for n, d, p, s, f, m, k, _ in rows("dmaoptEntryTable", "IBxHBBBxI?xxx")], "C: `dmaoptEntryTable`")
Path(__file__).resolve().parents[2].joinpath("crates/bf-config/src/gen_tables.rs").write_text(o.rstrip() + "\n")
