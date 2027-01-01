// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich von Kamera-Schaltern und Kameramenü (`CameraControl`) mit dem
//! C-Original `rcdeviceUpdate` (src/main/io/rcdevice_cam.c).
//!
//! Dieselben Eingaben (`rcModeActivationMask`, `rcData`, `armingFlags`,
//! `armingDisableFlags`, `cmsInMenu`, `attitude`) und dieselben Bytes an der
//! Kameraschnittstelle gehen an beide Seiten. Nach jedem Durchlauf müssen
//! gesendete Bytes, Menüzustand, Schalterzustand und Ton übereinstimmen.
//!
//! Der Ton ist in C lesbar: `beeper()` hinterlässt ihn in
//! `beeper.c:currentBeeperEntry` (Zeiger auf den Tabelleneintrag, Mode-Byte
//! an Offset 0). Weil C dort nach Priorität entscheidet (src/main/io/beeper.c:270)
//! und ein Ton mit gleicher oder schlechterer Priorität verworfen wird, bildet
//! [`BeepMirror`] die Wirkung von `beeper()` nach und vergleicht mit dem,
//! was C tatsächlich hält.
mod common;

use bf_common::crc::crc8_dvb_s2_update;
use bf_config::gen_pg::RcdeviceConfig;
use bf_config::pg::Config;
use bf_io::camera::control::{CameraBeep, CameraControl, ControlInput};
use bf_io::camera::device::{feature, Camera};
use bf_io::data::arming_flag;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;

use common::{assert_bytes, boot_telemetry, Pipe};

/// Index der Kameraschnittstelle in C (Kennung 52 = UART2, `id - SERIAL_PORT_USART1`).
const CAM_PORT: i32 = 1;
/// C: serielle Kennung der Kamera (UART2).
const CAM_UART: i8 = 52;

/// Bitnummern in `rcModeActivationMask`, aus `boxId_e` in
/// src/main/fc/rc_modes.h abgezählt (BOXARM = 0, BOXANGLE = 1, …);
/// `box_ids_match_c` prüft sie gegen C's `IS_RC_MODE_ACTIVE`.
const BOX_CAMERA1: u64 = 28;
const BOX_CAMERA2: u64 = 29;
const BOX_CAMERA3: u64 = 30;
const BOX_STICK_COMMAND_DISABLE: u64 = 45;
const BOX_BEEPER_MUTE: u64 = 46;

/// C: ARMING_DISABLED_RUNAWAY_TAKEOFF | ARMING_DISABLED_CRASH_DETECTED
/// (src/main/fc/runtime_config.h:48-49)
const LOCKED_FLAGS: u32 = (1 << 5) | (1 << 6);

/// C: BEEPER_CAM_CONNECTION_OPEN / …_CLOSE (src/main/io/beeper.h:59-60),
/// abgezählt ab BEEPER_SILENCE = 0, mit den Prioritäten aus der Tabelle
/// (src/main/io/beeper.c:247-248). Paar aus (Mode, Priorität).
const BEEPER_CAM_OPEN: (u8, u8) = (21, 21);
const BEEPER_CAM_CLOSE: (u8, u8) = (22, 22);

/// C: rcUsToNorm (src/main/rx/rx.h:96), gleiche Reihenfolge wie in control.rs.
const fn us_to_norm(us: f32) -> f32 {
    (us - 1500.0) * 2.0 / 1000.0
}

/// C: rcUsToNorm(FIVE_KEY_CABLE_JOYSTICK_MIN 1080) (src/main/io/rcdevice_cam.h:31)
const LO: f32 = us_to_norm(1080.0);
/// C: rcUsToNorm(FIVE_KEY_CABLE_JOYSTICK_MAX 1920) (src/main/io/rcdevice_cam.h:32)
const HI: f32 = us_to_norm(1920.0);
/// C: rcUsToNorm(FIVE_KEY_CABLE_JOYSTICK_MID_START 1350) (src/main/io/rcdevice_cam.h:33)
const MID_START: f32 = us_to_norm(1350.0);
/// C: rcUsToNorm(FIVE_KEY_CABLE_JOYSTICK_MID_END 1650) (src/main/io/rcdevice_cam.h:34)
const MID_END: f32 = us_to_norm(1650.0);

/// Ein f32-Schritt toward +unendlich.
fn next_up(x: f32) -> f32 {
    assert!(x.is_finite() && x != 0.0);
    if x > 0.0 {
        f32::from_bits(x.to_bits() + 1)
    } else {
        f32::from_bits(x.to_bits() - 1)
    }
}

/// Ein f32-Schritt toward -unendlich.
fn next_down(x: f32) -> f32 {
    assert!(x.is_finite() && x != 0.0);
    if x > 0.0 {
        f32::from_bits(x.to_bits() - 1)
    } else {
        f32::from_bits(x.to_bits() + 1)
    }
}

/// Knüppel in der Mitte (Roll, Nick, Gier, Gas).
const MID: [f32; 4] = [0.0, 0.0, 0.0, 0.0];
/// Gier oben: Menü öffnen bzw. Enter.
const YAW_UP: [f32; 4] = [0.0, 0.0, 0.9, 0.0];
/// Gier unten: Verbindung trennen.
const YAW_DOWN: [f32; 4] = [0.0, 0.0, -0.9, 0.0];
/// Roll links.
const ROLL_LEFT: [f32; 4] = [-0.9, 0.0, 0.0, 0.0];

/// Rohwerte, die an beide Seiten gehen; [`control_input`] leitet daraus die
/// Rust-Eingaben ab, [`apply_input`] schreibt sie nach C.
#[derive(Clone, Copy)]
struct RawInput {
    boxes: u64,
    arming_flags: u8,
    arming_disable: u32,
    in_cms: bool,
    sticks: [f32; 4],
    attitude: [i16; 3],
}

/// Ruhiger Grundzustand: Knüppel mittig, keine Schalter, nicht scharf.
fn base_input() -> RawInput {
    RawInput {
        boxes: 0,
        arming_flags: 0,
        arming_disable: 0,
        in_cms: false,
        sticks: MID,
        attitude: [0; 3],
    }
}

/// Rust-Eingaben aus den Rohwerten. C: IS_RC_MODE_ACTIVE, ARMING_FLAG(ARMED),
/// getArmingDisableFlags, cmsInMenu, rcData, attitude.
fn control_input(raw: &RawInput) -> ControlInput {
    ControlInput {
        switches: [
            raw.boxes & (1 << BOX_CAMERA1) != 0,
            raw.boxes & (1 << BOX_CAMERA2) != 0,
            raw.boxes & (1 << BOX_CAMERA3) != 0,
        ],
        armed: raw.arming_flags & arming_flag::ARMED != 0,
        locked: raw.arming_disable & LOCKED_FLAGS != 0,
        stick_commands_disabled: raw.boxes & (1 << BOX_STICK_COMMAND_DISABLE) != 0,
        in_cms: raw.in_cms,
        sticks: raw.sticks,
        attitude: raw.attitude,
    }
}

/// Schreiben der Rohwerte in die C-Variablen, die `rcdeviceUpdate` liest.
fn apply_input(fc: &Fc, raw: &RawInput) {
    let mut rc_data = [0.0f32; 18];
    rc_data[..4].copy_from_slice(&raw.sticks);
    fc.write("rcData", rc_data);
    fc.write("armingFlags", raw.arming_flags);
    fc.write("armingDisableFlags", raw.arming_disable);
    fc.write("rcModeActivationMask", raw.boxes);
    fc.write("cmsInMenu", raw.in_cms);
    fc.write("attitude", raw.attitude);
}

// --- Antworten der nachgebauten Kamera -------------------------------------
// Wie in tests/camera_device.rs: die Prüfsumme über ein vollständiges Paket
// ist 0, wenn das letzte Byte der laufenden Prüfsumme entspricht.

/// Antwort auf die Geräteinformation: fünf Byte mit Version und Fähigkeiten.
fn info_answer(version: u8, features: u16) -> Vec<u8> {
    let mut a = vec![0xCC, version, features as u8, (features >> 8) as u8];
    let crc = a.iter().fold(0u8, |c, &b| crc8_dvb_s2_update(c, &[b]));
    a.push(crc);
    a
}

/// Antwort auf Druck und Loslassen: zwei Byte (C: expectedResponsesLength).
fn key_answer() -> [u8; 2] {
    [0xCC, crc8_dvb_s2_update(0, &[0xCC])]
}

/// Antwort auf das Öffnen oder Schliessen des Menüs: drei Byte mit Status.
/// Das niedrige Nibble ist das Ergebnis (C: recvBuf[1] & 0x0F).
fn connection_answer(status: u8) -> Vec<u8> {
    let mut a = vec![0xCC, status];
    let crc = a.iter().fold(0u8, |c, &b| crc8_dvb_s2_update(c, &[b]));
    a.push(crc);
    a
}

/// Lageanfrage der Kamera: `CC 50 crc` (C: rcdeviceReceive, Zustand WAITING_CRC).
fn attitude_request() -> [u8; 3] {
    [0xCC, 0x50, crc8_dvb_s2_update(0, &[0xCC, 0x50])]
}

/// Paket wie `runcamDeviceSendPacket` es baut: CC Befehl Parameter crc.
fn packet(command: u8, param: &[u8]) -> Vec<u8> {
    let mut p = vec![0xCC, command];
    p.extend_from_slice(param);
    let crc = p.iter().fold(0u8, |c, &b| crc8_dvb_s2_update(c, &[b]));
    p.push(crc);
    p
}

/// C: runcamDeviceSimulate5KeyOSDCableButtonPress (Befehl 0x02).
fn press_packet(operation: u8) -> Vec<u8> {
    packet(0x02, &[operation])
}

/// C: runcamDeviceSimulate5KeyOSDCableButtonRelease (Befehl 0x03).
fn release_packet() -> Vec<u8> {
    packet(0x03, &[])
}

/// C: runcamDeviceOpen/Close5KeyOSDCableConnection (Befehl 0x04, 0x01/0x02).
fn connect_packet(open: bool) -> Vec<u8> {
    packet(0x04, &[if open { 0x01 } else { 0x02 }])
}

/// C: runcamSplitSendCommand für eine Kamerataste (src/main/io/rcdevice.c:230).
fn rcsplit_button(operation: u8) -> Vec<u8> {
    let mut p = vec![0x55, 0x01, operation.wrapping_add(1), 0xAA];
    let crc = crc8_high_first(&p);
    p[3] = crc;
    p.push(0xAA);
    p
}

/// C: crc8HighFirst (src/main/io/rcdevice.c:214).
fn crc8_high_first(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x31
            } else {
                crc << 1
            };
        }
    }
    crc
}

// --- C-Seite ----------------------------------------------------------------

/// Zustand in C: rcdeviceInMenu, isButtonPressed, waitingDeviceResponse und
/// switchStates (src/main/io/rcdevice_cam.c:46-49). `switchStates` ist ein
/// Feld aus drei Ein-Byte-Strukturen; die Tests prüfen das Verhalten.
fn c_state(fc: &Fc) -> (bool, bool, bool, [bool; 3]) {
    let in_menu: u8 = fc.read("rcdeviceInMenu");
    let pressed: u8 = fc.read("isButtonPressed");
    let waiting: u8 = fc.read("waitingDeviceResponse");
    let switches: [u8; 3] = fc.read("switchStates");
    (
        in_menu != 0,
        pressed != 0,
        waiting != 0,
        switches.map(|b| b != 0),
    )
}

/// Ton in C: Zeiger auf den Tabelleneintrag in `currentBeeperEntry`
/// (src/main/io/beeper.c:252); das Mode-Byte steht an Offset 0
/// (src/main/io/beeper.c:215-220).
fn c_beep(fc: &Fc) -> Option<u8> {
    let entry: *const u8 = fc.read("beeper.c:currentBeeperEntry");
    if entry.is_null() {
        None
    } else {
        // SAFETY: Zeiger auf einen Eintrag der statischen beeperTable.
        Some(unsafe { *entry })
    }
}

/// Die wartende Anfrage in C, sofern eine offen ist und jetzt nicht abläuft.
/// Layout der Warteschlange wie in tests/camera_device.rs am gebauten
/// Original geprüft (queue-relativ): itemCount @2, command @8,
/// timeoutTimestamp @28, protocolVersion @111.
fn c_waiting(fc: &Fc, now_ms: u32) -> Option<(u8, u8)> {
    let q: [u8; 144] = fc.read("waitingResponseQueue");
    if q[2] == 0 {
        return None;
    }
    let ts = u32::from_le_bytes([q[28], q[29], q[30], q[31]]);
    if ts != 0 && now_ms.wrapping_sub(ts) as i32 > 0 {
        return None;
    }
    Some((q[8], q[111]))
}

/// C: `bool IS_RC_MODE_ACTIVE(boxId_e)` (src/main/fc/rc_modes.c:65).
fn c_mode_active(fc: &Fc, bit: u64) -> bool {
    // SAFETY: Signatur aus src/main/fc/rc_modes.h:150.
    unsafe { fc.func::<extern "C" fn(u32) -> bool>("IS_RC_MODE_ACTIVE")(bit as u32) }
}

/// Bildet nach, was C's `beeper()` (src/main/io/beeper.c:270) aus einem
/// Kameraton macht: `currentBeeperEntry` wird nur von einem Ton mit echt
/// kleinerer Prioritätszahl verdrängt (0 = höchste Priorität), bei
/// BOXBEEPERMUTE löscht `beeperSilence()` ihn. Der Spiegel startet mit dem
/// Zustand, den C nach dem Boot hat.
struct BeepMirror {
    /// (Mode, Priorität) des Eintrags, den C gerade hält
    current: Option<(u8, u8)>,
}

impl BeepMirror {
    fn new(fc: &Fc) -> Self {
        let entry: *const u8 = fc.read("beeper.c:currentBeeperEntry");
        if entry.is_null() {
            Self { current: None }
        } else {
            // SAFETY: Zeiger auf einen Eintrag der statischen beeperTable;
            // Mode @0, Priorität @1 (src/main/io/beeper.c:215-218).
            let mode = unsafe { *entry };
            let priority = unsafe { *entry.add(1) };
            Self {
                current: Some((mode, priority)),
            }
        }
    }

    /// C: beeper(mode) für einen Kameraton; `muted` ist BOXBEEPERMUTE.
    fn on_beep(&mut self, beep: CameraBeep, muted: bool) {
        let (mode, priority) = match beep {
            CameraBeep::Open => BEEPER_CAM_OPEN,
            CameraBeep::Close => BEEPER_CAM_CLOSE,
        };
        if muted {
            // C: beeperSilence()
            self.current = None;
            return;
        }
        if let Some((_, held)) = self.current {
            // C: already got better beeper — bei gleicher Priorität auch
            if priority >= held {
                return;
            }
        }
        self.current = Some((mode, priority));
    }

    fn expected(&self) -> Option<u8> {
        self.current.map(|(mode, _)| mode)
    }
}

// --- Beide Seiten nebeneinander ---------------------------------------------

/// C- und Rust-Seite mit gleicher Zeit, gleichen Eingaben und gleichen
/// Eingangsbytes an der Kameraschnittstelle.
struct Dual {
    fc: Fc,
    rcfg: RcdeviceConfig,
    camera: Camera,
    control: CameraControl,
    pipe: Pipe,
    mirror: BeepMirror,
    now_ms: u32,
}

impl Dual {
    /// Startet beide Seiten. C hat die Kamera schon beim Boot gesucht
    /// (rcdeviceInit in src/main/fc/init.c:924); Rust startet gleich.
    fn boot(change: impl Fn(&mut Config)) -> Self {
        let (fc, cfg) = boot_telemetry(1, |cfg| {
            cfg.get_mut::<RcdeviceConfig>().rcdevice_uart = CAM_UART;
            change(cfg);
        });
        let boot_ms = (fc.time() / 1000) as u32;
        let c_sent = fc.serial_tx(CAM_PORT);
        let rcfg = *cfg.get::<RcdeviceConfig>();
        let mut camera = Camera::new();
        let mut pipe = Pipe::default();
        camera.init(&rcfg, boot_ms, &mut pipe);
        assert_bytes(&pipe.tx, &c_sent, "Start der Kamera-Suche");
        let _ = std::mem::take(&mut pipe.tx);
        let mirror = BeepMirror::new(&fc);
        Self {
            fc,
            rcfg,
            camera,
            control: CameraControl::new(),
            pipe,
            mirror,
            now_ms: boot_ms,
        }
    }

    /// Stellt die Zeit auf beiden Seiten.
    fn set_time(&mut self, ms: u32) {
        self.now_ms = ms;
        self.fc.set_time(u64::from(ms) * 1000);
    }

    /// Ein Durchlauf von `rcdeviceUpdate` auf beiden Seiten. `rx` kommt vor
    /// dem Durchlauf an der Kameraschnittstelle an. Vergleicht gesendete
    /// Bytes, Zustand und Ton; gibt die Rust-Bytes und -Töne zurück.
    fn step(&mut self, raw: &RawInput, rx: &[u8]) -> (Vec<u8>, Vec<CameraBeep>) {
        apply_input(&self.fc, raw);
        // Die abgezählten Bitnummern müssen zu C's IS_RC_MODE_ACTIVE passen.
        for (bit, expected) in [
            (BOX_CAMERA1, raw.boxes & (1 << BOX_CAMERA1) != 0),
            (BOX_CAMERA2, raw.boxes & (1 << BOX_CAMERA2) != 0),
            (BOX_CAMERA3, raw.boxes & (1 << BOX_CAMERA3) != 0),
            (
                BOX_STICK_COMMAND_DISABLE,
                raw.boxes & (1 << BOX_STICK_COMMAND_DISABLE) != 0,
            ),
            (BOX_BEEPER_MUTE, raw.boxes & (1 << BOX_BEEPER_MUTE) != 0),
        ] {
            assert_eq!(
                c_mode_active(&self.fc, bit),
                expected,
                "IS_RC_MODE_ACTIVE({bit})"
            );
        }
        self.fc.serial_rx(CAM_PORT, rx);
        self.pipe.rx.extend(rx.iter().copied());
        self.fc.set_time(u64::from(self.now_ms) * 1000);
        // SAFETY: `void rcdeviceUpdate(timeUs_t)` (src/main/io/rcdevice_cam.h:41)
        unsafe { self.fc.func::<extern "C" fn(u32)>("rcdeviceUpdate")(self.now_ms * 1000) };

        let input = control_input(raw);
        let mut beeps = Vec::new();
        self.control.update(
            &mut self.camera,
            &self.rcfg,
            &input,
            self.now_ms,
            &mut self.pipe,
            &mut |b| beeps.push(b),
        );

        let c_sent = self.fc.serial_tx(CAM_PORT);
        let r_sent = std::mem::take(&mut self.pipe.tx);
        assert_bytes(&r_sent, &c_sent, "gesendete Bytes");
        let muted = raw.boxes & (1 << BOX_BEEPER_MUTE) != 0;
        for b in beeps.iter().copied() {
            self.mirror.on_beep(b, muted);
        }
        assert_eq!(c_beep(&self.fc), self.mirror.expected(), "Ton");
        let (c_menu, c_pressed, c_waiting, c_switches) = c_state(&self.fc);
        assert_eq!(self.control.in_menu(), c_menu, "rcdeviceInMenu");
        assert_eq!(
            self.control.is_button_pressed(),
            c_pressed,
            "isButtonPressed"
        );
        assert_eq!(
            self.control.waiting_device_response(),
            c_waiting,
            "waitingDeviceResponse"
        );
        assert_eq!(self.control.switch_states(), c_switches, "switchStates");
        (r_sent, beeps)
    }
}

/// Ein Schritt mit nur geänderten Knüppeln, sonst Grundzustand.
fn sticks_step(d: &mut Dual, sticks: [f32; 4], rx: &[u8]) -> (Vec<u8>, Vec<CameraBeep>) {
    d.step(
        &RawInput {
            sticks,
            ..base_input()
        },
        rx,
    )
}

/// Eine Menütaste drücken: Knüppel in Position (Druck), Antwort darauf,
/// Knüppel mittig (Release, C: isButtonPressed steht noch), Antwort darauf.
fn press_key(d: &mut Dual, sticks: [f32; 4], operation: u8) {
    let (sent, _) = sticks_step(d, sticks, &[]);
    assert_eq!(sent, press_packet(operation), "Druck {operation:#04x}");
    let (sent, _) = sticks_step(d, MID, &key_answer());
    assert_eq!(sent, release_packet(), "Release nach {operation:#04x}");
    let (sent, _) = sticks_step(d, MID, &key_answer());
    assert!(sent.is_empty(), "nach dem Release von {operation:#04x}");
    assert!(!d.control.is_button_pressed());
    assert!(!d.control.waiting_device_response());
}

/// Menü öffnen (Antwort mit Ergebnis 1) und das folgende Release aufräumen.
fn open_menu(d: &mut Dual) {
    let (sent, _) = sticks_step(d, YAW_UP, &[]);
    assert_eq!(sent, connect_packet(true), "Menü öffnen");
    let (_, beeps) = sticks_step(d, YAW_UP, &connection_answer(0x01));
    assert_eq!(beeps, [CameraBeep::Open]);
    assert!(d.control.in_menu());
    let (sent, _) = sticks_step(d, MID, &[]);
    assert_eq!(sent, release_packet(), "Release nach dem Öffnen");
    sticks_step(d, MID, &key_answer());
    assert!(!d.control.is_button_pressed());
}

// --- Tests ------------------------------------------------------------------

/// Die abgezählten Bitnummern gegen C's `IS_RC_MODE_ACTIVE`:
/// jedes Bit allein gesetzt, Nachbarn müssen aus bleiben.
#[test]
fn box_ids_match_c() {
    let d = Dual::boot(|_| {});
    for bit in [27u64, 28, 29, 30, 31, 44, 45, 46, 47] {
        d.fc.write("rcModeActivationMask", 1u64 << bit);
        assert!(c_mode_active(&d.fc, bit), "Bit {bit} ist in C nicht aktiv");
        for other in [bit - 1, bit + 1] {
            assert!(
                !c_mode_active(&d.fc, other),
                "Bit {other} ist in C aktiv, obwohl nur {bit} gesetzt ist"
            );
        }
    }
    // Und die Rust-Ableitung benutzt dieselben Bits.
    let raw = RawInput {
        boxes: (1 << BOX_CAMERA1) | (1 << BOX_STICK_COMMAND_DISABLE),
        ..base_input()
    };
    let input = control_input(&raw);
    assert_eq!(input.switches, [true, false, false]);
    assert!(input.stick_commands_disabled);
}

/// Jeder Schalter mit Fähigkeit aus der Konfiguration: Taste im alten
/// Format (Protokoll 0 aus der Konfiguration), Toggle, Startzustand.
#[test]
fn switches_with_config_feature() {
    for (bit, feat, operation) in [
        (BOX_CAMERA1, feature::WIFI_BUTTON, 0x00u8),
        (BOX_CAMERA2, feature::POWER_BUTTON, 0x01),
        (BOX_CAMERA3, feature::CHANGE_MODE, 0x02),
    ] {
        let mut d = Dual::boot(|cfg| {
            cfg.get_mut::<RcdeviceConfig>().feature = u32::from(feat);
        });
        let on = RawInput {
            boxes: 1 << bit,
            ..base_input()
        };
        // Beim Start gilt der Schalter als schon betätigt (rcdeviceInit);
        // die anderen Schalter sind aus und werden zurückgesetzt.
        let (sent, _) = d.step(&on, &[]);
        assert!(sent.is_empty(), "Schalter {bit} beim Start schon betätigt");
        let mut expected = [false; 3];
        expected[(bit - BOX_CAMERA1) as usize] = true;
        assert_eq!(
            d.control.switch_states(),
            expected,
            "Startzustand für Schalter {bit}"
        );
        // Aus schalten setzt den Zustand zurück.
        d.step(&base_input(), &[]);
        assert_eq!(d.control.switch_states(), [false, false, false]);
        // Wieder ein: die Taste geht raus (stille Kamera, Protokoll 0).
        let (sent, _) = d.step(&on, &[]);
        assert_eq!(sent, rcsplit_button(operation), "Taste für Schalter {bit}");
        // Toggle: solange der Schalter ein ist, nichts mehr.
        let (sent, _) = d.step(&on, &[]);
        assert!(sent.is_empty(), "Toggle für Schalter {bit}");
        // Aus und wieder ein: noch einmal.
        d.step(&base_input(), &[]);
        let (sent, _) = d.step(&on, &[]);
        assert_eq!(sent, rcsplit_button(operation), "Taste für Schalter {bit}");
    }
}

/// Jeder Schalter mit Fähigkeit aus der Kamera-Antwort (Protokoll 1).
#[test]
fn switches_with_camera_features() {
    for (bit, feat, operation) in [
        (BOX_CAMERA1, feature::WIFI_BUTTON, 0x00u8),
        (BOX_CAMERA2, feature::POWER_BUTTON, 0x01),
        (BOX_CAMERA3, feature::CHANGE_MODE, 0x02),
    ] {
        let mut d = Dual::boot(|_| {});
        let on = RawInput {
            boxes: 1 << bit,
            ..base_input()
        };
        // Erster Durchlauf mit Antwort und Schalter zusammen: die Fähigkeit
        // ist schon da, aber der Schalter gilt noch als betätigt (rcdeviceInit).
        let (sent, _) = d.step(&on, &info_answer(1, feat));
        assert!(sent.is_empty(), "Schalter {bit} beim Start schon betätigt");
        assert_eq!(d.camera.features(), feat);
        d.step(&base_input(), &[]);
        let (sent, _) = d.step(&on, &[]);
        assert_eq!(sent, packet(0x01, &[operation]), "Taste für Schalter {bit}");
    }
}

/// Ohne Fähigkeit wird nichts gesendet und der Schalter verrastet nicht:
/// C versucht es in jedem Durchlauf wieder.
#[test]
fn switches_without_feature() {
    for bit in [BOX_CAMERA1, BOX_CAMERA2, BOX_CAMERA3] {
        let mut d = Dual::boot(|_| {});
        d.step(&base_input(), &info_answer(1, 0));
        d.step(&base_input(), &[]);
        assert_eq!(d.control.switch_states(), [false, false, false]);
        let on = RawInput {
            boxes: 1 << bit,
            ..base_input()
        };
        for _ in 0..3 {
            let (sent, _) = d.step(&on, &[]);
            assert!(sent.is_empty(), "Schalter {bit} ohne Fähigkeit");
        }
        assert_eq!(
            d.control.switch_states(),
            [false, false, false],
            "Schalter {bit} ohne Fähigkeit verrastet nicht"
        );
    }
}

/// Scharf und gesperrt: BOXCAMERA1 und BOXCAMERA3 sperrt C, BOXCAMERA2 nicht.
/// Der blockierte Schalter verrastet nicht und sendet nach der Freigabe
/// sofort; der andere togglelt.
#[test]
fn switches_armed_and_locked() {
    for (bit, feat, operation) in [
        (BOX_CAMERA1, feature::WIFI_BUTTON, 0x00u8),
        (BOX_CAMERA2, feature::POWER_BUTTON, 0x01),
        (BOX_CAMERA3, feature::CHANGE_MODE, 0x02),
    ] {
        let blocked = bit != BOX_CAMERA2;
        for (label, case) in [
            (
                "scharf",
                RawInput {
                    arming_flags: arming_flag::ARMED,
                    ..base_input()
                },
            ),
            (
                "Durchgehen",
                RawInput {
                    arming_disable: 1 << 5,
                    ..base_input()
                },
            ),
            (
                "Absturz",
                RawInput {
                    arming_disable: 1 << 6,
                    ..base_input()
                },
            ),
        ] {
            let mut d = Dual::boot(|cfg| {
                cfg.get_mut::<RcdeviceConfig>().feature = u32::from(feat);
            });
            d.step(&base_input(), &[]);
            let on = RawInput {
                boxes: 1 << bit,
                ..case
            };
            let (sent, _) = d.step(&on, &[]);
            assert_eq!(sent.is_empty(), blocked, "{label}, Schalter {bit}");
            let index = (bit - BOX_CAMERA1) as usize;
            assert_eq!(
                d.control.switch_states()[index],
                !blocked,
                "{label}, Schalter {bit}: Verrastung"
            );
            // Freigabe: blockiert sendet jetzt, sonst togglelt der Schalter.
            let free = RawInput {
                boxes: 1 << bit,
                ..base_input()
            };
            let (sent, _) = d.step(&free, &[]);
            if blocked {
                assert_eq!(sent, rcsplit_button(operation), "{label}, Schalter {bit}");
            } else {
                assert!(sent.is_empty(), "{label}, Schalter {bit}: Toggle");
            }
        }
    }
}

/// Menü öffnen, alle fünf Tasten, schliessen — jeder Schritt gegen C.
#[test]
fn menu_open_keys_close() {
    let mut d = Dual::boot(|_| {});
    // Kamera meldet Protokoll 1 ohne Fähigkeiten; das Menü braucht keine.
    sticks_step(&mut d, MID, &info_answer(1, 0));
    assert!(d.camera.is_ready());

    open_menu(&mut d);

    // Alle fünf Tasten: Left, Up, Right, Down, Enter
    press_key(&mut d, ROLL_LEFT, 0x02);
    press_key(&mut d, [0.0, 0.9, 0.0, 0.0], 0x04);
    press_key(&mut d, [0.9, 0.0, 0.0, 0.0], 0x03);
    press_key(&mut d, [0.0, -0.9, 0.0, 0.0], 0x05);
    press_key(&mut d, YAW_UP, 0x01);

    // Schliessen: Gier unten bei mittigem Gas, Roll und Nick
    let (sent, _) = sticks_step(&mut d, YAW_DOWN, &[]);
    assert_eq!(sent, connect_packet(false), "Menü schliessen");
    let (_, beeps) = sticks_step(&mut d, YAW_DOWN, &connection_answer(0x01));
    assert_eq!(beeps, [CameraBeep::Close]);
    assert!(!d.control.in_menu());
    let (sent, _) = sticks_step(&mut d, MID, &[]);
    assert_eq!(sent, release_packet());
    sticks_step(&mut d, MID, &key_answer());
}

/// Antwort auf das Öffnen und Schliessen mit Ergebnis 0, 1 und 5 sowie
/// gesetztem hohen Nibble: `errorCode` ist in C ein bool, jede Zahl
/// ungleich 0 gilt als 1 (nur das niedrige Nibble zählt).
#[test]
fn connection_answer_results() {
    for status in [0x00u8, 0x01, 0x05, 0x10, 0x51] {
        let mut d = Dual::boot(|_| {});
        sticks_step(&mut d, MID, &info_answer(1, 0));
        let error_code = status & 0x0F != 0;

        // Öffnen
        let (sent, _) = sticks_step(&mut d, YAW_UP, &[]);
        assert_eq!(sent, connect_packet(true));
        let (_, beeps) = sticks_step(&mut d, YAW_UP, &connection_answer(status));
        assert_eq!(
            d.control.in_menu(),
            error_code,
            "Öffnen mit Status {status:#04x}"
        );
        let expected = if error_code {
            CameraBeep::Open
        } else {
            CameraBeep::Close
        };
        assert_eq!(beeps, [expected], "Ton beim Öffnen mit {status:#04x}");
        let (sent, _) = sticks_step(&mut d, MID, &[]);
        assert_eq!(sent, release_packet());
        sticks_step(&mut d, MID, &key_answer());

        if d.control.in_menu() {
            // Schliessen mit Ergebnis 0: nichts passiert, kein Ton.
            let (sent, _) = sticks_step(&mut d, YAW_DOWN, &[]);
            assert_eq!(sent, connect_packet(false));
            let (_, beeps) = sticks_step(&mut d, YAW_DOWN, &connection_answer(0x00));
            assert!(beeps.is_empty(), "Schliessen mit Ergebnis 0 ohne Ton");
            assert!(d.control.in_menu(), "Menü bleibt bei Ergebnis 0 offen");
            let (sent, _) = sticks_step(&mut d, MID, &[]);
            assert_eq!(sent, release_packet());
            sticks_step(&mut d, MID, &key_answer());

            // Schliessen mit Ergebnis 5: Menü zu, Ton Close.
            let (sent, _) = sticks_step(&mut d, YAW_DOWN, &[]);
            assert_eq!(sent, connect_packet(false));
            let (_, beeps) = sticks_step(&mut d, YAW_DOWN, &connection_answer(0x05));
            assert_eq!(beeps, [CameraBeep::Close]);
            assert!(!d.control.in_menu());
            let (sent, _) = sticks_step(&mut d, MID, &[]);
            assert_eq!(sent, release_packet());
            sticks_step(&mut d, MID, &key_answer());
        }
    }
}

/// Zeitüberschreitung mitten im Menü: Wiederholungen nach 400 ms, nach der
/// zweiten ist die Anfrage abgelaufen. `isButtonPressed` bleibt dabei
/// stehen (C: der Fehlerzweig löscht es nicht), das Release geht im
/// selben Durchlauf raus.
#[test]
fn timeout_in_menu() {
    let mut d = Dual::boot(|_| {});
    sticks_step(&mut d, MID, &info_answer(1, 0));
    open_menu(&mut d);

    // Taste links drücken — die Kamera antwortet nicht.
    let t0 = d.now_ms;
    let (sent, _) = sticks_step(&mut d, ROLL_LEFT, &[]);
    assert_eq!(sent, press_packet(0x02));
    assert!(d.control.waiting_device_response());

    // Genau an der Grenze noch nichts (C: jetzt > Zeitpunkt).
    d.set_time(t0 + 400);
    let (sent, _) = sticks_step(&mut d, MID, &[]);
    assert!(sent.is_empty(), "vor der ersten Wiederholung");
    assert!(d.control.waiting_device_response());

    // Erste und zweite Wiederholung.
    d.set_time(t0 + 401);
    let (sent, _) = sticks_step(&mut d, MID, &[]);
    assert_eq!(sent, press_packet(0x02), "erste Wiederholung");
    d.set_time(t0 + 802);
    let (sent, _) = sticks_step(&mut d, MID, &[]);
    assert_eq!(sent, press_packet(0x02), "zweite Wiederholung");

    // Abgelaufen: waitingDeviceResponse wird gelöscht, isButtonPressed
    // bleibt, und das Release geht im selben Durchlauf raus.
    d.set_time(t0 + 1203);
    let (sent, _) = sticks_step(&mut d, MID, &[]);
    assert_eq!(sent, release_packet(), "Release nach der Zeitgrenze");
    assert!(
        d.control.is_button_pressed(),
        "isButtonPressed bleibt stehen"
    );
    assert!(d.control.in_menu(), "das Menü bleibt offen");

    // Release beantworten räumt auf.
    let (sent, _) = sticks_step(&mut d, MID, &key_answer());
    assert!(sent.is_empty());
    assert!(!d.control.is_button_pressed());
    assert!(!d.control.waiting_device_response());
}

/// Knüppel genau auf jeder Grenze und einen f32-Schritt daneben.
/// Alle Vergleiche sind streng (C: IS_HI/IS_LO/IS_MID).
#[test]
fn stick_boundaries() {
    let mut d = Dual::boot(|_| {});
    sticks_step(&mut d, MID, &info_answer(1, 0));

    // --- Öffnen (ausserhalb des Menüs): Gier oben ---
    // Genau auf HI: IS_HI ist streng, es öffnet nicht.
    let (sent, _) = sticks_step(&mut d, [0.0, 0.0, HI, 0.0], &[]);
    assert!(sent.is_empty(), "Gier genau auf HI öffnet nicht");
    // Ein Schritt darunter auch nicht.
    let (sent, _) = sticks_step(&mut d, [0.0, 0.0, next_down(HI), 0.0], &[]);
    assert!(sent.is_empty(), "Gier einen Schritt unter HI öffnet nicht");
    // Gas genau auf MID_END: nicht mittig, es öffnet nicht.
    let (sent, _) = sticks_step(&mut d, [0.0, 0.0, next_up(HI), MID_END], &[]);
    assert!(sent.is_empty(), "Gas genau auf MID_END öffnet nicht");
    // Roll genau auf MID_START: nicht mittig.
    let (sent, _) = sticks_step(&mut d, [MID_START, 0.0, next_up(HI), 0.0], &[]);
    assert!(sent.is_empty(), "Roll genau auf MID_START öffnet nicht");
    // Ein Schritt über HI und alle anderen mittig: öffnet.
    let (sent, _) = sticks_step(&mut d, [0.0, 0.0, next_up(HI), 0.0], &[]);
    assert_eq!(sent, connect_packet(true), "Gier einen Schritt über HI");
    sticks_step(&mut d, YAW_UP, &connection_answer(0x01));
    assert!(d.control.in_menu());

    // --- Release an der mittleren Grenze (isButtonPressed steht) ---
    // Gier genau auf MID_END: nicht mittig, kein Release.
    let (sent, _) = sticks_step(&mut d, [0.0, 0.0, MID_END, 0.0], &[]);
    assert!(sent.is_empty(), "Gier genau auf MID_END löst nicht aus");
    // Roll genau auf MID_END: auch nicht.
    let (sent, _) = sticks_step(&mut d, [MID_END, 0.0, 0.0, 0.0], &[]);
    assert!(sent.is_empty(), "Roll genau auf MID_END löst nicht aus");
    // Ein Schritt innen: alle mittig, das Release geht raus.
    let (sent, _) = sticks_step(&mut d, [next_down(MID_END), 0.0, 0.0, 0.0], &[]);
    assert_eq!(sent, release_packet(), "Release einen Schritt innen");
    sticks_step(&mut d, MID, &key_answer());
    assert!(!d.control.is_button_pressed());

    // --- Tasten im Menü an den Grenzen ---
    // Roll genau auf LO: nicht links; ein Schritt darunter: Left.
    let (sent, _) = sticks_step(&mut d, [LO, 0.0, 0.0, 0.0], &[]);
    assert!(sent.is_empty(), "Roll genau auf LO ist nicht links");
    let (sent, _) = sticks_step(&mut d, [next_up(LO), 0.0, 0.0, 0.0], &[]);
    assert!(
        sent.is_empty(),
        "Roll einen Schritt über LO ist nicht links"
    );
    press_key(&mut d, [next_down(LO), 0.0, 0.0, 0.0], 0x02);
    // Nick genau auf HI: nicht oben; ein Schritt darüber: Up.
    let (sent, _) = sticks_step(&mut d, [0.0, HI, 0.0, 0.0], &[]);
    assert!(sent.is_empty(), "Nick genau auf HI ist nicht oben");
    press_key(&mut d, [0.0, next_up(HI), 0.0, 0.0], 0x04);
    // Roll genau auf HI: nicht rechts; ein Schritt darüber: Right.
    let (sent, _) = sticks_step(&mut d, [HI, 0.0, 0.0, 0.0], &[]);
    assert!(sent.is_empty(), "Roll genau auf HI ist nicht rechts");
    press_key(&mut d, [next_up(HI), 0.0, 0.0, 0.0], 0x03);
    // Nick genau auf LO: nicht unten; ein Schritt darunter: Down.
    let (sent, _) = sticks_step(&mut d, [0.0, LO, 0.0, 0.0], &[]);
    assert!(sent.is_empty(), "Nick genau auf LO ist nicht unten");
    press_key(&mut d, [0.0, next_down(LO), 0.0, 0.0], 0x05);
    // Enter: Gas einen Schritt innen an MID_END, Rest mittig, Gier oben.
    let (sent, _) = sticks_step(&mut d, [0.0, 0.0, next_up(HI), MID_END], &[]);
    assert!(sent.is_empty(), "Gas genau auf MID_END: kein Enter");
    press_key(&mut d, [0.0, 0.0, next_up(HI), next_down(MID_END)], 0x01);
    // Enter: Roll einen Schritt innen an MID_START.
    let (sent, _) = sticks_step(&mut d, [MID_START, 0.0, next_up(HI), 0.0], &[]);
    assert!(sent.is_empty(), "Roll genau auf MID_START: kein Enter");
    press_key(&mut d, [next_up(MID_START), 0.0, next_up(HI), 0.0], 0x01);

    // --- Schliessen: Gier unten ---
    // Genau auf LO: IS_LO ist streng, es schliesst nicht.
    let (sent, _) = sticks_step(&mut d, [0.0, 0.0, LO, 0.0], &[]);
    assert!(sent.is_empty(), "Gier genau auf LO schliesst nicht");
    // Gas genau auf MID_END: nicht mittig, es schliesst nicht.
    let (sent, _) = sticks_step(&mut d, [0.0, 0.0, next_down(LO), MID_END], &[]);
    assert!(sent.is_empty(), "Gas genau auf MID_END schliesst nicht");
    // Ein Schritt darunter bei mittigem Gas: schliesst.
    let (sent, _) = sticks_step(&mut d, [0.0, 0.0, next_down(LO), 0.0], &[]);
    assert_eq!(sent, connect_packet(false), "Gier einen Schritt unter LO");
    sticks_step(&mut d, YAW_DOWN, &connection_answer(0x01));
    assert!(!d.control.in_menu());
    let (sent, _) = sticks_step(&mut d, MID, &[]);
    assert_eq!(sent, release_packet());
    sticks_step(&mut d, MID, &key_answer());
}

/// Nachweise, dass die interessanten Fälle in den Zufallsabläufen
/// wirklich vorkamen.
#[derive(Default, Debug)]
struct Coverage {
    answering_flows: u32,
    silent_flows: u32,
    button_v1: u32,
    button_rcsplit: u32,
    presses: u32,
    releases: u32,
    opens: u32,
    closes: u32,
    attitude: u32,
    beeps: u32,
    /// Menüpakte, die bei offener Anfrage gesendet wurden:
    /// Wiederholungen oder eine neue Anfrage nach einer Zeitgrenze.
    menu_while_waiting: u32,
    /// Wie oben, aber ein anderes Paket als die offene Anfrage:
    /// die Zeitgrenze ist abgelaufen.
    timeouts: u32,
    unexpected: u32,
}

/// Zufällige Knüppellage. Mittig kommt häufig vor, damit die
/// Knüppelkombinationen des Menüs überhaupt erreichbar sind; Grenzwerte
/// und Schritte daneben kommen daneben gehäuft vor.
fn random_stick(rng: &mut Rng) -> f32 {
    match rng.next_u32() % 16 {
        0..=5 => rng.f32_range(-0.25, 0.25), // mittig
        6 => 0.0,
        7 => MID_START,                   // genau auf der Grenze: nicht mittig
        8 => MID_END,                     // genau auf der Grenze: nicht mittig
        9 => next_up(MID_START),          // einen Schritt innen: mittig
        10 => next_down(MID_END),         // einen Schritt innen: mittig
        11 => rng.f32_range(0.85, 1.2),   // oben
        12 => next_up(HI),                // einen Schritt über der Grenze: oben
        13 => rng.f32_range(-1.2, -0.85), // unten
        14 => next_down(LO),              // einen Schritt unter der Grenze: unten
        _ => rng.f32_range(-1.2, 1.2),    // beliebig
    }
}

/// Zufällige Eingaben für einen Durchlauf.
fn random_input(rng: &mut Rng) -> RawInput {
    let mut boxes = 0u64;
    for bit in [
        BOX_CAMERA1,
        BOX_CAMERA2,
        BOX_CAMERA3,
        BOX_STICK_COMMAND_DISABLE,
        BOX_BEEPER_MUTE,
    ] {
        if rng.next_u32().is_multiple_of(3) {
            boxes |= 1 << bit;
        }
    }
    let arming_flags = if rng.next_u32().is_multiple_of(4) {
        arming_flag::ARMED
    } else {
        0
    };
    let mut arming_disable = 0u32;
    if rng.next_u32().is_multiple_of(4) {
        arming_disable |= 1 << 5;
    }
    if rng.next_u32().is_multiple_of(4) {
        arming_disable |= 1 << 6;
    }
    RawInput {
        boxes,
        arming_flags,
        arming_disable,
        in_cms: rng.next_u32().is_multiple_of(8),
        sticks: core::array::from_fn(|_| random_stick(rng)),
        attitude: core::array::from_fn(|_| (rng.next_u32() % 3601) as i16 - 1800),
    }
}

/// 300 zufällige Abläufe zu 80 Schritten. Die Kamera antwortet richtig
/// oder gar nicht; ohne falsche Prüfsummen und ohne unbekannte Befehle,
/// damit F-089 und F-090 nicht auslösen, und mit beantworteters Suche
/// beziehungsweise langem Suchabstand, damit F-088 nicht auslöst.
/// Nach jedem Schritt sind Bytes und Zustand gleich.
#[test]
fn random_flows_match_c() {
    let mut rng = Rng::new(0xCA11);
    let mut cov = Coverage::default();
    for flow in 0..300 {
        let answering = rng.next_u32().is_multiple_of(2);
        let mut d = if answering {
            cov.answering_flows += 1;
            Dual::boot(|_| {})
        } else {
            cov.silent_flows += 1;
            // Stille Kamera: Fähigkeiten aus der Konfiguration, langer
            // Suchabstand, damit die Suche im Ablauf nicht abläuft (F-088).
            let word = rng.next_u32() & 0xFFFF;
            Dual::boot(|cfg| {
                let r = cfg.get_mut::<RcdeviceConfig>();
                r.initDeviceAttemptInterval = 60_000;
                r.feature = u32::from(word as u16);
            })
        };
        if answering {
            // Die Suche sofort richtig beantworten (F-088 bleibt aus),
            // nur gültige Protokollversionen 0 und 1.
            let version = (rng.next_u32() % 2) as u8;
            let features = (rng.next_u32() & 0xFFFF) as u16;
            d.step(&base_input(), &info_answer(version, features));
            assert!(d.camera.is_ready(), "Ablauf {flow}: Kamera bereit");
        }
        // Paket der offenen Menü-Anfrage, um Wiederholungen zu erkennen.
        let mut open_packet: Vec<u8> = Vec::new();
        for _step in 0..80 {
            let pause = rng.next_u32() % 701;
            d.set_time(d.now_ms + pause);
            let raw = random_input(&mut rng);
            // Antwort der Kamera zusammenstellen; nur wenn beide Eingänge
            // leer sind, bleiben die Byteströme auf beiden Seiten gleich.
            // Lageanfragen gibt es nur, wenn die Fähigkeit vorhanden ist:
            // sonst bliebe die Anfrage in C und Rust gleich unerledigt
            // liegen und der Eingang verstopfte für den restlichen Ablauf.
            let attitude_supported = d.camera.features() & feature::ATTITUDE != 0
                || d.rcfg.feature & u32::from(feature::ATTITUDE) != 0;
            let mut rx = Vec::new();
            if answering && d.pipe.rx.is_empty() {
                match c_waiting(&d.fc, d.now_ms) {
                    Some((0x02 | 0x03, _)) => {
                        if !rng.next_u32().is_multiple_of(3) {
                            rx = key_answer().to_vec();
                        }
                    }
                    Some((0x04, _)) => {
                        if !rng.next_u32().is_multiple_of(3) {
                            rx = connection_answer(rng.next_u32() as u8);
                        }
                    }
                    Some(_) => cov.unexpected += 1,
                    None => {
                        // Keine Anfrage offen: die Kamera darf nach der Lage fragen.
                        if attitude_supported && rng.next_u32().is_multiple_of(4) {
                            rx = attitude_request().to_vec();
                        }
                    }
                }
            }
            let waiting_before = d.control.waiting_device_response();
            let (sent, beeps) = d.step(&raw, &rx);
            cov.beeps += beeps.len() as u32;
            // Gesendetes einordnen.
            if sent.starts_with(&[0xCC, 0x01]) {
                cov.button_v1 += 1;
            } else if sent.starts_with(&[0x55, 0x01, 0xFF]) {
                cov.unexpected += 1; // Suche nach der alten Kamera (F-088)
            } else if sent.starts_with(&[0x55, 0x01]) {
                cov.button_rcsplit += 1;
            } else if sent.starts_with(&[0xCC, 0x02]) {
                cov.presses += 1;
            } else if sent.starts_with(&[0xCC, 0x03]) {
                cov.releases += 1;
            } else if sent.starts_with(&[0xCC, 0x04]) {
                if sent[2] == 0x01 {
                    cov.opens += 1;
                } else {
                    cov.closes += 1;
                }
            } else if sent.starts_with(&[0xCC, 0x50]) {
                cov.attitude += 1;
            } else if !sent.is_empty() {
                cov.unexpected += 1;
            }
            // Menüpaket bei offener Anfrage: Wiederholung oder neue
            // Anfrage nach einer Zeitgrenze.
            let is_menu = sent.starts_with(&[0xCC, 0x02])
                || sent.starts_with(&[0xCC, 0x03])
                || sent.starts_with(&[0xCC, 0x04]);
            if is_menu {
                if waiting_before {
                    cov.menu_while_waiting += 1;
                    if sent != open_packet {
                        cov.timeouts += 1;
                    }
                }
                open_packet = sent;
            }
        }
    }
    // Nachweise, dass die interessanten Fälle wirklich vorkamen.
    assert!(
        cov.answering_flows > 0 && cov.silent_flows > 0,
        "beide Kameras: {cov:?}"
    );
    assert!(cov.button_v1 > 0, "Tasten mit Protokoll 1: {cov:?}");
    assert!(cov.button_rcsplit > 0, "Tasten im alten Format: {cov:?}");
    assert!(cov.presses > 0, "Menütasten: {cov:?}");
    assert!(cov.releases > 0, "Releases: {cov:?}");
    assert!(cov.opens > 0 && cov.closes > 0, "Menü auf und zu: {cov:?}");
    assert!(cov.attitude > 0, "Lageanfragen: {cov:?}");
    assert!(cov.beeps > 0, "Töne: {cov:?}");
    assert!(cov.menu_while_waiting > 0, "Wiederholungen: {cov:?}");
    assert!(cov.timeouts > 0, "Zeitgrenzen: {cov:?}");
    assert_eq!(cov.unexpected, 0, "unerwartete Pakete: {cov:?}");
}
