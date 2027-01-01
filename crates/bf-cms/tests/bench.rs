// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüft den Prüfstand selbst: C startet, das Menü öffnet, Tasten wirken.
mod common;
use common::*;

#[test]
fn c_menu_opens_and_moves() {
    use bf_cms::row::Key;
    use std::ffi::c_void;
    let b = Bench::new(30, 16, |c| {
        c.get_mut::<bf_config::gen_pg::PidProfiles>()
            .simplified_pids_mode = 0;
    });
    b.compare();
    b.compare_config();
    let start = |n: &str| {
        // SAFETY: Signatur aus build.rs.
        unsafe { b.fc.func::<extern "C" fn(*const c_void)>("bf_cms_start")(b.fc.addr(n)) }
    };
    start("cms_menu_imu.c:cmsx_menuPid");
    let draw = |n: u32| {
        for _ in 0..n {
            let p: *mut c_void = b.fc.read("pCurrentDisplay");
            // SAFETY: Signatur aus cms.c.
            unsafe {
                b.fc.func::<extern "C" fn(*mut c_void, u32)>("cms.c:cmsDrawMenu")(
                    p,
                    b.fc.time() as u32,
                )
            };
        }
    };
    draw(1);
    println!("{}", lines(&b.c_cells(), 30));
    assert_eq!(b.c_row().as_deref(), Some("ROLL  P"));
    let p: *mut c_void = b.fc.read("pCurrentDisplay");
    // SAFETY: Signatur aus cms.c.
    let key = |k: Key| unsafe {
        b.fc.func::<extern "C" fn(*mut c_void, u8) -> u16>("cms.c:cmsHandleKey")(p, k as u8)
    };
    key(Key::Down);
    assert_eq!(b.c_row().as_deref(), Some("ROLL  I"));
    for n in [
        "cmsx_menuMain",
        "cmsx_menuQuick",
        "cmsx_menuFailsafe",
        "cmsx_menuGpsRescue",
        "cms_menu_osd.c:menuOsdActiveElems",
        "cms_menu_osd.c:menuTimers",
        "cmsx_menuFirmware",
        "cmsx_menuBlackbox",
    ] {
        b.fc.write("cmsInMenu", false);
        start(n);
        draw(2);
        println!("{n} {:?}\n{}", b.c_row(), lines(&b.c_cells(), 30));
    }
}
