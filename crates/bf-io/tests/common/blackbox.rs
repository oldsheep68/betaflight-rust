// SPDX-License-Identifier: GPL-3.0-or-later
//! Flugschreiber des C-Originals an UART3.
use super::{PORT, UART};
use bf_config::gen_pg::{BatteryProfiles, BlackboxConfig, PidProfiles};
use bf_config::pg::Config;
use bf_config::view::PgView;
use bf_io::blackbox::sysinfo::System;
use bf_io::blackbox::{condition, MainState};
use bf_oracle_fc::{flight::test_config, Fc};

/// Zustände von C. C: `blackboxState_e`
pub const DISABLED: u8 = 0;
pub const STOPPED: u8 = 1;
pub const SEND_SYSINFO: u8 = 8;
pub const PAUSED: u8 = 10;
pub const RUNNING: u8 = 11;

/// C mit Flugschreiber an UART3; `change` ändert die Konfiguration. Zurück kommt die, mit der C läuft.
/// Die Schnittstelle ist noch zu, siehe [`open`].
pub fn boot(change: impl Fn(&mut Config)) -> (Fc, Config) {
    let mut cfg = test_config();
    let b = cfg.get_mut::<BlackboxConfig>();
    (b.device, b.blackbox_uart) = (3, UART);
    change(&mut cfg);
    let fc = Fc::full();
    fc.boot(&cfg);
    (fc, cfg)
}

/// Öffnet nur die Schnittstelle; danach liefert `fc.serial_tx(PORT)`, was einzelne C-Funktionen schreiben.
pub fn open(fc: &Fc) {
    // SAFETY: Signatur aus blackbox_io.h.
    assert!(unsafe { fc.func::<extern "C" fn() -> bool>("blackboxDeviceOpen")() });
    fc.serial_tx(PORT);
}

pub fn state(fc: &Fc) -> u8 {
    fc.read("blackbox.c:blackboxState")
}

/// Ein Takt des Flugschreibers bei `now_us`; liefert die geschriebenen Bytes. C: `blackboxUpdate`
pub fn update(fc: &Fc, now_us: u64) -> Vec<u8> {
    fc.set_time(now_us);
    // SAFETY: Signatur aus blackbox.h.
    unsafe { fc.func::<extern "C" fn(u64)>("blackboxUpdate")(now_us) };
    fc.serial_tx(PORT)
}

/// `blackboxMainState_t` als Bytes; [`MainState`] hat denselben Aufbau.
pub type CMainState = [u8; size_of::<MainState>()];

pub fn c_main_state(s: &MainState) -> CMainState {
    let mut out = [0; size_of::<CMainState>()];
    // SAFETY: `MainState` ist `repr(C)` und gleich gross wie das Ziel.
    unsafe {
        std::ptr::copy_nonoverlapping(
            std::ptr::from_ref(s).cast::<u8>(),
            out.as_mut_ptr(),
            out.len(),
        );
    }
    out
}

/// Überträgt die Angaben, die nicht in der Konfiguration stehen und die C aus Variablen liest.
pub fn apply_system(fc: &Fc, s: &System) {
    fc.write("blackbox.c:blackboxIInterval", s.i_interval);
    fc.write("blackbox.c:blackboxPInterval", s.p_interval);
    fc.set_field("mixerRuntime.motorOutputLow", s.motor_output[0].into());
    fc.set_field("mixerRuntime.motorOutputHigh", s.motor_output[1].into());
    fc.set_field("acc.dev.acc_1G", s.acc_1g.into());
    fc.write(
        "blackbox.c:blackboxConditionCache",
        u64::from(s.vbat_logged) << condition::VBAT,
    );
    fc.write("blackbox.c:vbatReference", s.vbat_reference);
    fc.set_field("gyro.sampleLooptime", s.looptime.into());
    fc.write("activePidLoopDenom", s.pid_denom);
    fc.write("useDshotTelemetry", s.dshot_telemetry);
    fc.write("debugMode", s.debug_mode);
    fc.write("rc.c:smoothedRxRateHz", s.rx_rate_hz);
    let [a, b] = s.smoothing_cutoff.map(u16::to_le_bytes);
    let [c, d] = s.smoothing_setting;
    // SAFETY: `rcSmoothingFilter_t` beginnt mit neun Filtern zu 16 Byte (fc/rc_controls.h:104).
    unsafe {
        fc.addr("rc.c:rcSmoothingData")
            .cast::<u8>()
            .add(144)
            .cast::<[u8; 7]>()
            .write([c, d, a[0], a[1], b[0], b[1], s.smoothing_axis]);
    }
    fc.write(
        "currentPidProfile",
        element::<PidProfiles>(fc, s.pid_profile),
    );
    fc.write(
        "currentBatteryProfile",
        element::<BatteryProfiles>(fc, s.battery_profile),
    );
}

/// Adresse eines Profils in C
fn element<T: PgView>(fc: &Fc, index: u8) -> usize {
    let name = match T::PGN {
        PidProfiles::PGN => "pidProfiles_SystemArray",
        _ => "batteryProfiles_SystemArray",
    };
    fc.addr(name) as usize + usize::from(index) * size_of::<T>()
}
