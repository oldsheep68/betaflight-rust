// SPDX-License-Identifier: GPL-3.0-or-later
//! LED-Kette: gleiche Konfiguration und gleiche Eingaben für Rust und C.
#![allow(dead_code)]

use super::{apply, random_data, vtx_device, vtx_table, UART};
use bf_config::gen_pg::{
    FeatureConfig, LedStripConfig, LedStripStatusModeConfig, VtxSettingsConfig, VtxTableConfig,
};
use bf_config::pg::Config;
use bf_io::data::FlightData;
use bf_io::led::{Hsv, LedInput, Strip, VtxState, MAX_LEDS};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

const PG_STATUS_MODE: u16 = 545; // C: PG_LED_STRIP_STATUS_MODE_CONFIG

/// Eine LED. `functions` ist 0..9, `overlays` ein Bit je Zusatz, `directions` ein Bit je Richtung. C: `DEFINE_LED`
pub fn led(x: u32, y: u32, color: u32, directions: u32, function: u32, overlays: u32) -> u32 {
    x << 4 | y | function << 8 | overlays << 12 | color << 22 | directions << 26
}

/// `count` zufällige LED, der Rest ist leer. Etwa jede dritte trägt einen Zusatz aus `overlays`.
pub fn random_leds(
    rng: &mut Rng,
    count: usize,
    functions: &[u32],
    overlays: u32,
) -> [u32; MAX_LEDS] {
    let mut leds = [0; MAX_LEDS];
    for l in leds.iter_mut().take(count) {
        let r = rng.next_u32();
        let function = functions[(rng.next_u32() as usize) % functions.len()];
        let overlay = if r >> 16 & 1 != 0 {
            rng.next_u32() & overlays
        } else {
            0
        };
        *l = led(
            r & 15,
            r >> 4 & 15,
            r >> 8 & 15,
            r >> 20 & 63,
            function,
            overlay,
        );
        if *l == 0 {
            *l = 1; // ein leerer Eintrag beendet die Kette
        }
    }
    leds
}

/// Startet C mit eingeschalteter LED-Kette. Ein Videosender (Tramp) ist nur mit `vtx` da.
pub fn boot_led(vtx: bool, change: impl Fn(&mut Config)) -> (Fc, Config) {
    let mut cfg = test_config();
    cfg.get_mut::<FeatureConfig>().enabledFeatures |= 1 << 16; // FEATURE_LED_STRIP
    if vtx {
        let v = cfg.get_mut::<VtxSettingsConfig>();
        (v.vtx_type, v.vtx_uart) = (4, UART);
        vtx_table(cfg.get_mut::<VtxTableConfig>(), [0; 5], [25, 200, 400, 600]);
    }
    change(&mut cfg);
    let fc = Fc::full();
    fc.boot(&cfg);
    (fc, cfg)
}

/// Neue Kette, Farben oder Hilfskanal in beide Seiten; C rechnet Lage und Zählung neu.
pub fn set_leds(fc: &Fc, cfg: &mut Config, change: impl Fn(&mut LedStripStatusModeConfig)) {
    change(cfg.get_mut::<LedStripStatusModeConfig>());
    let i = bf_config::pg::find(PG_STATUS_MODE).expect("PG");
    assert!(fc.set_pg(PG_STATUS_MODE, cfg.bytes(i)));
    fc.call("reevaluateLedConfig");
}

pub fn c_strip(fc: &Fc) -> Strip {
    fc.read("light_ws2811strip.c:ledColorBuffer")
}

pub fn set_c_strip(fc: &Fc, strip: &Strip) {
    fc.write("light_ws2811strip.c:ledColorBuffer", *strip);
}

/// Zufällige Farben, damit jede unverändert gelassene LED auffällt
pub fn random_strip(rng: &mut Rng) -> Strip {
    core::array::from_fn(|_| {
        let r = rng.next_u32();
        Hsv::new((r % 360) as u16, (r >> 16) as u8, (r >> 24) as u8)
    })
}

/// Eingaben, die nicht in [`FlightData`] stehen
#[derive(Clone, Copy, Debug, Default)]
pub struct Extra {
    pub min_sats: u8,
    pub crash_flip: bool,
    pub receiving: bool,
    pub beeper_on: bool,
}

pub fn random_inputs(rng: &mut Rng) -> (FlightData, Extra) {
    let d = random_data(rng);
    let r = rng.next_u32();
    let extra = Extra {
        min_sats: 4 + (r & 15) as u8,
        crash_flip: r >> 8 & 3 == 0,
        receiving: r >> 10 & 3 != 0,
        beeper_on: r >> 12 & 1 != 0,
    };
    (d, extra)
}

/// Überträgt alle Eingaben nach C.
pub fn apply_led(fc: &Fc, d: &FlightData, extra: &Extra) {
    apply(fc, d);
    fc.write("core.c:crashFlipModeActive", extra.crash_flip);
    fc.write("rx.c:rxSignalReceived", extra.receiving);
    fc.write("beeper.c:beeperIsOn", extra.beeper_on);
    // SAFETY: `minSats` ist Byte `offset` von `gpsRescueConfig`; der Test in c_side.rs prüft das über C.
    unsafe {
        fc.addr("gpsRescueConfig_System")
            .cast::<u8>()
            .add(MIN_SATS_OFFSET)
            .write(extra.min_sats);
    }
    assert_eq!(
        unsafe { fc.func::<extern "C" fn() -> u8>("gnssGetMinSats")() },
        extra.min_sats
    );
}

const MIN_SATS_OFFSET: usize = core::mem::offset_of!(bf_config::gen_pg::GpsRescueConfig, minSats);

pub fn input<'a>(
    cfg: &'a Config,
    d: &'a FlightData,
    extra: &Extra,
    vtx: Option<VtxState>,
) -> LedInput<'a> {
    LedInput {
        data: d,
        cfg: cfg.get::<LedStripStatusModeConfig>(),
        strip: cfg.get::<LedStripConfig>(),
        min_sats: extra.min_sats,
        crash_flip: extra.crash_flip,
        receiving: extra.receiving,
        beeper_on: extra.beeper_on,
        vtx,
    }
}

/// Ruft eine Schicht in C auf, etwa `applyLedBlinkLayer`; liefert den neuen Zeitpunkt.
pub fn c_layer(fc: &Fc, name: &str, update: bool, timer: u32) -> u32 {
    let mut timer = timer;
    // SAFETY: `static void …Layer(bool updateNow, timeUs_t *timer)`
    unsafe {
        fc.func::<extern "C" fn(bool, *mut u32)>(&format!("ledstrip.c:{name}"))(update, &mut timer)
    };
    timer
}

/// Was der Videosender in C gerade meldet, wie es `applyLedVtxLayer` abfragt.
pub fn c_vtx_state(fc: &Fc) -> Option<VtxState> {
    let dev = vtx_device(fc);
    if dev.is_null() {
        return None;
    }
    let (mut band, mut channel, mut power, mut status) = (255u8, 255u8, 0u8, 0u32);
    type Two = extern "C" fn(*mut std::ffi::c_void, *mut u8, *mut u8) -> bool;
    type One = extern "C" fn(*mut std::ffi::c_void, *mut u8) -> bool;
    type Status = extern "C" fn(*mut std::ffi::c_void, *mut u32) -> bool;
    type Lookup = extern "C" fn(*mut std::ffi::c_void, u8, u8) -> u16;
    // SAFETY: Signaturen aus drivers/vtx_common.h.
    unsafe {
        let known = fc.func::<Two>("vtxCommonGetBandAndChannel")(dev, &mut band, &mut channel);
        Some(VtxState {
            band_and_channel: known.then_some((band, channel)),
            power_index: fc.func::<One>("vtxCommonGetPowerIndex")(dev, &mut power).then_some(power),
            status: fc.func::<Status>("vtxCommonGetStatus")(dev, &mut status).then_some(status),
            frequency: fc.func::<Lookup>("vtxCommonLookupFrequency")(dev, band, channel),
        })
    }
}
