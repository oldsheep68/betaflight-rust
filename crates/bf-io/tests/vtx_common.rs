// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich der gemeinsamen Videosender-Funktionen (`VtxCommon`) mit dem C-Original:
//! Aufrufe am Prüfgerät und Statusbytes müssen übereinstimmen.
mod common;

use std::cell::RefCell;
use std::ffi::c_void;

use bf_common::sbuf::Writer;
use bf_config::gen_pg::VtxTableConfig;
use bf_hal_api::serial::Serial;
use bf_io::vtx::common::VtxCommon;
use bf_io::vtx::table::VtxTable;
use bf_io::vtx::{VtxDevice, VtxInput};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

use common::{assert_bytes, boot_vtx, vtx_table};

/// Ein Aufruf am Prüfgerät, in der Reihenfolge von `vtxVTable_t` (src/main/drivers/vtx_common.h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Call {
    Process,
    Kind,
    IsReady,
    SetBandAndChannel(u8, u8),
    SetPowerByIndex(u8),
    SetPitMode(u8),
    SetFrequency(u16),
    BandAndChannel,
    PowerIndex,
    Frequency,
    Status,
    PowerLevels,
    CustomStatus,
}

/// Antworten des Prüfgeräts; die C- und die Rust-Seite lesen dieselben.
#[derive(Default)]
struct Answers {
    kind: u8,
    ready: bool,
    band_and_channel: Option<(u8, u8)>,
    power_index: Option<u8>,
    frequency: Option<u16>,
    status: Option<u32>,
    power_level_count: u8,
    levels: [u16; 8],
    powers: [u16; 8],
    custom_present: bool,
    custom_status: Vec<u8>,
}

#[derive(Default)]
struct State {
    answers: Answers,
    c_calls: Vec<Call>,
    rust_calls: Vec<Call>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// `sbuf_t`: Schreibstelle und Ende. C: src/main/common/streambuf.h:29
#[repr(C)]
struct CSbuf {
    ptr: *mut u8,
    end: *mut u8,
}

/// Funktionstabelle des C-Prüfgeräts in der Reihenfolge von `vtxVTable_t`.
/// C: src/main/drivers/vtx_common.h
#[repr(C)]
struct CVtable {
    process: extern "C" fn(*mut c_void, u32),
    /// `vtxDevType_e` ist in C ein 32-Bit-Enum, deshalb `u32` statt `u8`.
    get_device_type: extern "C" fn(*const c_void) -> u32,
    is_ready: extern "C" fn(*const c_void) -> bool,
    set_band_and_channel: extern "C" fn(*mut c_void, u8, u8),
    set_power_by_index: extern "C" fn(*mut c_void, u8),
    set_pit_mode: extern "C" fn(*mut c_void, u8),
    set_frequency: extern "C" fn(*mut c_void, u16),
    get_band_and_channel: extern "C" fn(*const c_void, *mut u8, *mut u8) -> bool,
    get_power_index: extern "C" fn(*const c_void, *mut u8) -> bool,
    get_frequency: extern "C" fn(*const c_void, *mut u16) -> bool,
    get_status: extern "C" fn(*const c_void, *mut u32) -> bool,
    get_power_levels: extern "C" fn(*const c_void, *mut u16, *mut u16) -> u8,
    serialize_custom_device_status: Option<extern "C" fn(*const c_void, *mut CSbuf)>,
}

/// `vtxDevice_t` ist ein Zeiger auf die Funktionstabelle. C: src/main/drivers/vtx_common.h
#[repr(C)]
struct CDevice {
    vtable: *const CVtable,
}

extern "C" fn c_process(_dev: *mut c_void, _now_us: u32) {
    STATE.with_borrow_mut(|s| s.c_calls.push(Call::Process));
}

extern "C" fn c_get_device_type(_dev: *const c_void) -> u32 {
    STATE.with_borrow_mut(|s| {
        s.c_calls.push(Call::Kind);
        u32::from(s.answers.kind)
    })
}

extern "C" fn c_is_ready(_dev: *const c_void) -> bool {
    STATE.with_borrow_mut(|s| {
        s.c_calls.push(Call::IsReady);
        s.answers.ready
    })
}

extern "C" fn c_set_band_and_channel(_dev: *mut c_void, band: u8, channel: u8) {
    STATE.with_borrow_mut(|s| s.c_calls.push(Call::SetBandAndChannel(band, channel)));
}

extern "C" fn c_set_power_by_index(_dev: *mut c_void, index: u8) {
    STATE.with_borrow_mut(|s| s.c_calls.push(Call::SetPowerByIndex(index)));
}

extern "C" fn c_set_pit_mode(_dev: *mut c_void, on: u8) {
    STATE.with_borrow_mut(|s| s.c_calls.push(Call::SetPitMode(on)));
}

extern "C" fn c_set_frequency(_dev: *mut c_void, freq: u16) {
    STATE.with_borrow_mut(|s| s.c_calls.push(Call::SetFrequency(freq)));
}

extern "C" fn c_get_band_and_channel(_dev: *const c_void, band: *mut u8, channel: *mut u8) -> bool {
    STATE.with_borrow_mut(|s| {
        s.c_calls.push(Call::BandAndChannel);
        match s.answers.band_and_channel {
            Some((b, c)) => {
                // SAFETY: C übergibt Zeiger auf je ein `uint8_t`.
                unsafe {
                    *band = b;
                    *channel = c;
                }
                true
            }
            // Wie die Geräte in C: bei `false` wird nichts geschrieben.
            None => false,
        }
    })
}

extern "C" fn c_get_power_index(_dev: *const c_void, index: *mut u8) -> bool {
    STATE.with_borrow_mut(|s| {
        s.c_calls.push(Call::PowerIndex);
        match s.answers.power_index {
            Some(i) => {
                // SAFETY: C übergibt einen Zeiger auf ein `uint8_t`.
                unsafe { *index = i };
                true
            }
            None => false,
        }
    })
}

extern "C" fn c_get_frequency(_dev: *const c_void, freq: *mut u16) -> bool {
    STATE.with_borrow_mut(|s| {
        s.c_calls.push(Call::Frequency);
        match s.answers.frequency {
            Some(f) => {
                // SAFETY: C übergibt einen Zeiger auf ein `uint16_t`.
                unsafe { *freq = f };
                true
            }
            None => false,
        }
    })
}

extern "C" fn c_get_status(_dev: *const c_void, status: *mut u32) -> bool {
    STATE.with_borrow_mut(|s| {
        s.c_calls.push(Call::Status);
        match s.answers.status {
            Some(v) => {
                // SAFETY: C übergibt einen Zeiger auf ein `unsigned`.
                unsafe { *status = v };
                true
            }
            None => false,
        }
    })
}

extern "C" fn c_get_power_levels(_dev: *const c_void, levels: *mut u16, powers: *mut u16) -> u8 {
    STATE.with_borrow_mut(|s| {
        s.c_calls.push(Call::PowerLevels);
        // SAFETY: C übergibt Felder mit VTX_TABLE_MAX_POWER_LEVELS (8) Elementen.
        unsafe {
            std::slice::from_raw_parts_mut(levels, 8).copy_from_slice(&s.answers.levels);
            std::slice::from_raw_parts_mut(powers, 8).copy_from_slice(&s.answers.powers);
        }
        s.answers.power_level_count
    })
}

extern "C" fn c_serialize_custom_device_status(_dev: *const c_void, dst: *mut CSbuf) {
    STATE.with_borrow_mut(|s| {
        s.c_calls.push(Call::CustomStatus);
        for &byte in &s.answers.custom_status {
            // SAFETY: wie `sbufWriteU8` in C (src/main/common/streambuf.c:36); der
            // Testpuffer ist gross genug, die Schreibstelle läuft nicht über das Ende.
            unsafe {
                *(*dst).ptr = byte;
                (*dst).ptr = (*dst).ptr.add(1);
            }
        }
    })
}

const fn vtable(custom: Option<extern "C" fn(*const c_void, *mut CSbuf)>) -> CVtable {
    CVtable {
        process: c_process,
        get_device_type: c_get_device_type,
        is_ready: c_is_ready,
        set_band_and_channel: c_set_band_and_channel,
        set_power_by_index: c_set_power_by_index,
        set_pit_mode: c_set_pit_mode,
        set_frequency: c_set_frequency,
        get_band_and_channel: c_get_band_and_channel,
        get_power_index: c_get_power_index,
        get_frequency: c_get_frequency,
        get_status: c_get_status,
        get_power_levels: c_get_power_levels,
        serialize_custom_device_status: custom,
    }
}

static VTABLE_CUSTOM: CVtable = vtable(Some(c_serialize_custom_device_status));
static VTABLE_NO_CUSTOM: CVtable = vtable(None);

/// Rust-Prüfgerät mit denselben Antworten wie das C-Prüfgerät.
struct TestDevice;

impl VtxDevice for TestDevice {
    fn kind(&self) -> u8 {
        STATE.with_borrow_mut(|s| {
            s.rust_calls.push(Call::Kind);
            s.answers.kind
        })
    }

    fn is_ready(&self) -> bool {
        STATE.with_borrow_mut(|s| {
            s.rust_calls.push(Call::IsReady);
            s.answers.ready
        })
    }

    fn process(&mut self, _input: &VtxInput, _port: &mut dyn Serial) {
        STATE.with_borrow_mut(|s| s.rust_calls.push(Call::Process));
    }

    fn set_band_and_channel(&mut self, _table: &VtxTable, band: u8, channel: u8) {
        STATE.with_borrow_mut(|s| s.rust_calls.push(Call::SetBandAndChannel(band, channel)));
    }

    fn set_power_by_index(&mut self, _table: &VtxTable, index: u8) {
        STATE.with_borrow_mut(|s| s.rust_calls.push(Call::SetPowerByIndex(index)));
    }

    fn set_pit_mode(&mut self, on: u8) {
        STATE.with_borrow_mut(|s| s.rust_calls.push(Call::SetPitMode(on)));
    }

    fn set_frequency(&mut self, freq: u16) {
        STATE.with_borrow_mut(|s| s.rust_calls.push(Call::SetFrequency(freq)));
    }

    fn band_and_channel(&self, _table: &VtxTable) -> Option<(u8, u8)> {
        STATE.with_borrow_mut(|s| {
            s.rust_calls.push(Call::BandAndChannel);
            s.answers.band_and_channel
        })
    }

    fn power_index(&self, _table: &VtxTable) -> Option<u8> {
        STATE.with_borrow_mut(|s| {
            s.rust_calls.push(Call::PowerIndex);
            s.answers.power_index
        })
    }

    fn frequency(&self, _table: &VtxTable) -> Option<u16> {
        STATE.with_borrow_mut(|s| {
            s.rust_calls.push(Call::Frequency);
            s.answers.frequency
        })
    }

    fn status(&self) -> Option<u32> {
        STATE.with_borrow_mut(|s| {
            s.rust_calls.push(Call::Status);
            s.answers.status
        })
    }

    fn power_levels(&self, levels: &mut [u16; 8], powers: &mut [u16; 8]) -> u8 {
        STATE.with_borrow_mut(|s| {
            s.rust_calls.push(Call::PowerLevels);
            *levels = s.answers.levels;
            *powers = s.answers.powers;
            s.answers.power_level_count
        })
    }

    fn custom_status(&self, out: &mut Writer) {
        STATE.with_borrow_mut(|s| {
            if s.answers.custom_present {
                s.rust_calls.push(Call::CustomStatus);
                out.data(&s.answers.custom_status);
            } else {
                // Wie C ohne `serializeCustomDeviceStatus` in der Tabelle.
                out.u8(0);
            }
        })
    }
}

/// C-Funktionen des Moduls und das ausgetauschte Prüfgerät.
struct CSide {
    dev: *mut c_void,
    set_band_and_channel: extern "C" fn(*mut c_void, u8, u8),
    set_power_by_index: extern "C" fn(*mut c_void, u8),
    set_frequency: extern "C" fn(*mut c_void, u16),
    get_band_and_channel: extern "C" fn(*mut c_void, *mut u8, *mut u8) -> bool,
    serialize_status: extern "C" fn(*mut c_void, *mut CSbuf),
}

/// Eine der fünf Funktionen des Moduls mit zufälligen Argumenten.
#[derive(Clone, Copy, Debug)]
enum Op {
    SetBandAndChannel(u8, u8),
    SetPowerByIndex(u8),
    SetFrequency(u16),
    GetBandAndChannel,
    SerializeStatus,
}

impl Op {
    /// Nummer für den Aufrufzähler, 0 bis 4.
    fn kind(self) -> usize {
        match self {
            Op::SetBandAndChannel(..) => 0,
            Op::SetPowerByIndex(..) => 1,
            Op::SetFrequency(..) => 2,
            Op::GetBandAndChannel => 3,
            Op::SerializeStatus => 4,
        }
    }
}

fn random_op(rng: &mut Rng, table: &VtxTable) -> Op {
    match rng.next_u32() % 5 {
        0 => Op::SetBandAndChannel((rng.next_u32() % 10) as u8, (rng.next_u32() % 10) as u8),
        1 => Op::SetPowerByIndex((rng.next_u32() % 10) as u8),
        2 => {
            let freq = match rng.next_u32() % 3 {
                0 => 0,
                1 => table.frequency(
                    1 + (rng.next_u32() % 5) as u8,
                    1 + (rng.next_u32() % 8) as u8,
                ),
                _ => (rng.next_u32() % 6001) as u16,
            };
            Op::SetFrequency(freq)
        }
        3 => Op::GetBandAndChannel,
        _ => Op::SerializeStatus,
    }
}

fn random_answers(rng: &mut Rng, table: &VtxTable) -> Answers {
    let band_and_channel = match rng.next_u32() % 3 {
        0 => None,
        1 => Some((0, 0)), // freie Frequenz
        _ => Some(((rng.next_u32() % 10) as u8, (rng.next_u32() % 10) as u8)),
    };
    let frequency = match rng.next_u32() % 4 {
        0 => None,
        1 => Some(table.frequency(
            1 + (rng.next_u32() % 5) as u8,
            1 + (rng.next_u32() % 8) as u8,
        )),
        _ => Some((rng.next_u32() % 6001) as u16),
    };
    let status = match rng.next_u32() % 3 {
        0 => None,
        1 => Some(rng.next_u32() % 4), // Pit-Modus und/oder gesperrt
        _ => Some(rng.next_u32()),
    };
    Answers {
        kind: [3u8, 4, 5][(rng.next_u32() % 3) as usize],
        ready: rng.next_u32().is_multiple_of(2),
        band_and_channel,
        power_index: (!rng.next_u32().is_multiple_of(3)).then(|| (rng.next_u32() % 10) as u8),
        frequency,
        status,
        power_level_count: (rng.next_u32() % 9) as u8,
        levels: core::array::from_fn(|_| rng.next_u32() as u16),
        powers: core::array::from_fn(|_| rng.next_u32() as u16),
        custom_present: rng.next_u32().is_multiple_of(2),
        custom_status: (0..rng.next_u32() % 5)
            .map(|_| rng.next_u32() as u8)
            .collect(),
    }
}

/// Führt einen Schritt auf beiden Seiten aus und vergleicht das Ergebnis.
fn run_op(c: &CSide, op: Op, common: &mut VtxCommon, dev: &mut TestDevice, table: &VtxTable) {
    match op {
        Op::SetBandAndChannel(band, channel) => {
            (c.set_band_and_channel)(c.dev, band, channel);
            common.set_band_and_channel(dev, table, band, channel);
        }
        Op::SetPowerByIndex(index) => {
            (c.set_power_by_index)(c.dev, index);
            common.set_power_by_index(dev, table, index);
        }
        Op::SetFrequency(freq) => {
            (c.set_frequency)(c.dev, freq);
            common.set_frequency(dev, freq);
        }
        Op::GetBandAndChannel => {
            let (mut band, mut channel) = (0, 0);
            let available = (c.get_band_and_channel)(c.dev, &mut band, &mut channel);
            let rust = common.band_and_channel(dev, table);
            assert_eq!(rust, available.then_some((band, channel)), "Band und Kanal");
        }
        Op::SerializeStatus => {
            let mut c_buf = [0u8; 128];
            let mut sbuf = CSbuf {
                ptr: c_buf.as_mut_ptr(),
                // SAFETY: `end` zeigt hinter den Puffer, wie `sbufInit` es setzt.
                end: unsafe { c_buf.as_mut_ptr().add(c_buf.len()) },
            };
            (c.serialize_status)(c.dev, &mut sbuf);
            // SAFETY: `ptr` steht innerhalb des Puffers, den die C-Seite beschrieben hat.
            let c_len = unsafe { sbuf.ptr.offset_from(c_buf.as_ptr()) } as usize;
            assert!(
                sbuf.ptr <= sbuf.end,
                "C hat über das Pufferende hinaus geschrieben"
            );

            let mut rust_buf = [0u8; 128];
            let mut writer = Writer::new(&mut rust_buf);
            common.serialize_status(dev, table, &mut writer);
            assert!(!writer.overflow(), "Rust-Puffer übergelaufen");
            assert_bytes(writer.as_slice(), &c_buf[..c_len], "Statusbytes");
        }
    }
}

/// 1250 zufällige Folgen gegen das C-Original; mit vier Tabellen sind das 5000.
/// Liefert die Zahl der Schritte je Funktion.
fn run_sequences(fc: &Fc, table: &VtxTable, rng: &mut Rng) -> [u32; 5] {
    // SAFETY: Signaturen aus src/main/drivers/vtx_common.h.
    let (
        set_device,
        set_band_and_channel,
        set_power_by_index,
        set_frequency,
        get_band_and_channel,
        serialize_status,
    ) = unsafe {
        (
            fc.func::<extern "C" fn(*mut c_void)>("vtxCommonSetDevice"),
            fc.func::<extern "C" fn(*mut c_void, u8, u8)>("vtxCommonSetBandAndChannel"),
            fc.func::<extern "C" fn(*mut c_void, u8)>("vtxCommonSetPowerByIndex"),
            fc.func::<extern "C" fn(*mut c_void, u16)>("vtxCommonSetFrequency"),
            fc.func::<extern "C" fn(*mut c_void, *mut u8, *mut u8) -> bool>(
                "vtxCommonGetBandAndChannel",
            ),
            fc.func::<extern "C" fn(*mut c_void, *mut CSbuf)>("vtxCommonSerializeDeviceStatus"),
        )
    };

    let mut counts = [0u32; 5];
    for sequence in 0..1250 {
        let answers = random_answers(rng, table);
        // Frisches Gerät pro Folge mit oder ohne eigene Zusatzangaben; C bekommt es neu angemeldet.
        let mut c_device = CDevice {
            vtable: if answers.custom_present {
                &VTABLE_CUSTOM
            } else {
                &VTABLE_NO_CUSTOM
            },
        };
        let c_side = CSide {
            dev: &mut c_device as *mut CDevice as *mut c_void,
            set_band_and_channel,
            set_power_by_index,
            set_frequency,
            get_band_and_channel,
            serialize_status,
        };
        set_device(c_side.dev);
        STATE.with_borrow_mut(|s| {
            s.answers = answers;
            s.c_calls.clear();
            s.rust_calls.clear();
        });
        // Gemerkte Band/Kanal-Wahl in C zurücksetzen (src/main/drivers/vtx_common.c:110).
        set_frequency(c_side.dev, 0);
        let mut common = VtxCommon::default();
        let mut dev = TestDevice;
        STATE.with_borrow_mut(|s| {
            s.c_calls.clear();
            s.rust_calls.clear();
        });

        for step in 0..1 + rng.next_u32() % 8 {
            let op = random_op(rng, table);
            counts[op.kind()] += 1;
            run_op(&c_side, op, &mut common, &mut dev, table);
            STATE.with_borrow_mut(|s| {
                assert_eq!(
                    s.rust_calls, s.c_calls,
                    "Folge {sequence}, Schritt {step}: Geräteaufrufe bei {op:?}"
                );
                s.c_calls.clear();
                s.rust_calls.clear();
            });
        }
    }
    counts
}

/// Tabelle mit anderer Geometrie als `vtx_table` (dort fest 5 Bänder, 8 Kanäle, 4 Stufen).
/// Frequenzen je (Band, Kanal) eindeutig; ausserhalb der Geometrie 0.
fn geometry_table(
    t: &mut VtxTableConfig,
    bands: u8,
    channels: u8,
    power_levels: u8,
    factory: [u8; 8],
) {
    (t.bands, t.channels, t.powerLevels) = (bands, channels, power_levels);
    for b in 0..8usize {
        for c in 0..8usize {
            t.frequency[b * 8 + c] = if b < bands as usize && c < channels as usize {
                5001 + b as u16 * 100 + c as u16
            } else {
                0
            };
        }
    }
    // Bewusste Doppelbelegung: Band 8 Kanal 1 traegt die Frequenz von Band 1 Kanal 1,
    // die Rueckwaertsauflösung muss das hoechste Band liefern.
    if bands >= 8 && channels >= 1 {
        t.frequency[7 * 8] = t.frequency[0];
    }
    t.isFactoryBand = factory;
    for i in 0..8 {
        t.powerValues[i] = 10 * (i as u16 + 1);
    }
}

/// Andere Tabellengeometrien gegen C: Grenzfall 8/8/8, kleine Tabellen, keine
/// Leistungsstufen und eine doppelt vergebene Frequenz. Deckt ab, was `matches_c`
/// mit fester Geometrie 5/8/4 nicht prueft.
#[test]
fn other_table_geometries_match_c() {
    let mut rng = Rng::new(1216);
    for (bands, channels, power_levels, factory) in [
        (8u8, 8u8, 8u8, [1, 0, 1, 0, 1, 0, 1, 0]),
        (8, 8, 8, [0; 8]),
        (3, 2, 2, [0, 1, 0, 0, 0, 0, 0, 0]),
        (5, 8, 0, [1, 1, 0, 0, 1, 0, 0, 0]),
        (1, 1, 1, [0; 8]),
    ] {
        let (fc, cfg) = boot_vtx(4, |t| {
            geometry_table(t, bands, channels, power_levels, factory)
        });
        let table = VtxTable::new(cfg.get::<VtxTableConfig>());
        run_sequences(&fc, &table, &mut rng);
    }
}

#[test]
fn matches_c() {
    let mut rng = Rng::new(1215);
    let mut counts = [0u32; 5];
    // Eigene und Werksbänder: alle, keine und zwei gemischte Belegungen.
    for factory in [[1u8; 5], [0; 5], [1, 0, 1, 0, 1], [0, 1, 0, 1, 0]] {
        let (fc, cfg) = boot_vtx(4, |t| vtx_table(t, factory, [25, 200, 400, 600]));
        let table = VtxTable::new(cfg.get::<VtxTableConfig>());
        for (sum, n) in counts.iter_mut().zip(run_sequences(&fc, &table, &mut rng)) {
            *sum += n;
        }
    }
    // Jede Funktion muss in den 5000 Folgen vorgekommen sein.
    let total: u32 = counts.iter().sum();
    assert!(total >= 5000, "zu wenige Schritte: {total}");
    for (name, n) in [
        "SetBandAndChannel",
        "SetPowerByIndex",
        "SetFrequency",
        "GetBandAndChannel",
        "SerializeStatus",
    ]
    .into_iter()
    .zip(counts)
    {
        assert!(n > 0, "{name} kam nicht vor");
    }
}
