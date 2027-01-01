// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüft den Vergleich selbst: Rust übernimmt den Zustand von C, danach ist alles gleich; eine Abweichung fällt auf.
mod common;
use common::*;

#[test]
fn state_of_c() {
    for f in [F32, F16, F32_BIG] {
        let mut p = Pair::ready(f, &f.disk(1));
        p.check("übernommen");
        p.check_disks("Start");
        assert_eq!(p.r.state, State::Ready);
        assert!(p.r.files[FREE].size > 0 && p.r.files[CWD].kind != Kind::None);
        p.r.cache[3].used += 1;
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.check("Fehler")));
        assert!(caught.is_err());
    }
}
