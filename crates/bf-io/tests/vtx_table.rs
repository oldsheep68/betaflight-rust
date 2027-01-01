// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use bf_config::gen_pg::VtxTableConfig;
use bf_io::vtx::table::VtxTable;
use common::{boot_vtx, vtx_device, vtx_table};
use std::ffi::{c_char, c_void, CStr};

type Text = extern "C" fn(*mut c_void, i32) -> *const c_char;

#[test]
fn lookups_match_c() {
    for (bands, channels, levels) in [(5, 8, 4), (3, 5, 2), (0, 0, 0), (8, 8, 8)] {
        let (fc, cfg) = boot_vtx(4, |t| {
            vtx_table(t, [1, 0, 1, 0, 1], [25, 200, 400, 600]);
            (t.bands, t.channels, t.powerLevels) = (bands, channels, levels);
        });
        let table = VtxTable::new(cfg.get::<VtxTableConfig>());
        let dev = vtx_device(&fc);
        // SAFETY: Signaturen aus drivers/vtx_common.h.
        unsafe {
            let freq =
                fc.func::<extern "C" fn(*mut c_void, i32, i32) -> u16>("vtxCommonLookupFrequency");
            let place = fc.func::<extern "C" fn(*mut c_void, u16, *mut u8, *mut u8)>(
                "vtxCommonLookupBandChan",
            );
            let power = fc.func::<extern "C" fn(*mut c_void, i32, *mut u16) -> bool>(
                "vtxCommonLookupPowerValue",
            );
            let letter =
                fc.func::<extern "C" fn(*mut c_void, i32) -> u8>("vtxCommonLookupBandLetter");
            let text = |name: &str, i: u8| {
                CStr::from_ptr(fc.func::<Text>(name)(dev, i.into()))
                    .to_bytes()
                    .to_vec()
            };
            for i in 0..=10u8 {
                for channel in 0..=10u8 {
                    assert_eq!(
                        table.frequency(i, channel),
                        freq(dev, i.into(), channel.into())
                    );
                }
                let mut value = 0;
                let known = power(dev, i.into(), &mut value);
                assert_eq!(table.power_value(i), known.then_some(value));
                assert_eq!(table.band_letter(i), letter(dev, i.into()));
                assert_eq!(table.band_name(i), text("vtxCommonLookupBandName", i));
                assert_eq!(table.channel_name(i), text("vtxCommonLookupChannelName", i));
                assert_eq!(table.power_name(i), text("vtxCommonLookupPowerName", i));
            }
            for f in 0..6000 {
                let (mut band, mut channel) = (9, 9);
                place(dev, f, &mut band, &mut channel);
                assert_eq!(table.band_and_channel(f), (band, channel), "{f}");
            }
        }
        assert_eq!(table.power_values().len(), levels.into());
        assert!(table.is_factory_band(1) && !table.is_factory_band(2) && !table.is_factory_band(0));
    }
}
