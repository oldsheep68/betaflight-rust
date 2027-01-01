// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/rcdevice_cam.c

//! Schalter für die Kamera und das Kameramenü über die Knüppel.
//! C: src/main/io/rcdevice_cam.c (rcdeviceUpdate mit rcdeviceCameraControlProcess
//! und rcdevice5KeySimulationProcess)

use bf_config::gen_pg::RcdeviceConfig;
use bf_hal_api::serial::Serial;

use super::device::{
    feature, Answer, Camera, Outcome, RCDEVICE_PROTOCOL_COMMAND_5KEY_CONNECTION,
    RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_PRESS,
    RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_RELEASE,
};

/// C: rcdevice_camera_control_opeation_e (src/main/io/rcdevice.h:66)
const CAM_CTRL_SIMULATE_WIFI_BTN: u8 = 0x00;
/// C: RCDEVICE_PROTOCOL_CAM_CTRL_SIMULATE_POWER_BTN
const CAM_CTRL_SIMULATE_POWER_BTN: u8 = 0x01;
/// C: RCDEVICE_PROTOCOL_CAM_CTRL_CHANGE_MODE
const CAM_CTRL_CHANGE_MODE: u8 = 0x02;
/// C: RCDEVICE_PROTOCOL_CAM_CTRL_UNKNOWN_CAMERA_OPERATION
const CAM_CTRL_UNKNOWN: u8 = 0xFF;

/// C: rcdevice_5key_simulation_operation_e (src/main/io/rcdevice.h:76)
const SIM_SET: u8 = 0x01;
const SIM_LEFT: u8 = 0x02;
const SIM_RIGHT: u8 = 0x03;
const SIM_UP: u8 = 0x04;
const SIM_DOWN: u8 = 0x05;

/// C: RCDEVICE_5key_connection_event_e (src/main/io/rcdevice.h:82)
const CONNECTION_OPEN: u8 = 0x01;
const CONNECTION_CLOSE: u8 = 0x02;

/// C: rcdeviceCamSimulationKeyEvent_e (src/main/io/rcdevice.h:89)
const KEY_NONE: u8 = 0;
const KEY_ENTER: u8 = 1;
const KEY_LEFT: u8 = 2;
const KEY_UP: u8 = 3;
const KEY_RIGHT: u8 = 4;
const KEY_DOWN: u8 = 5;
const KEY_CONNECTION_CLOSE: u8 = 6;
const KEY_CONNECTION_OPEN: u8 = 7;
const KEY_RELEASE: u8 = 8;

/// C: rcUsToNorm (src/main/rx/rx.h:96) mit PWM_RANGE_MIDDLE 1500,
/// NORMALISED_RANGE 2.0 und PWM_RANGE 1000 (src/main/rx/rx.h:28-40).
/// Reihenfolge der Rechenoperationen wie in C.
const fn us_to_norm(us: f32) -> f32 {
    (us - 1500.0) * 2.0 / 1000.0
}

/// C: rcUsToNorm(FIVE_KEY_CABLE_JOYSTICK_MIN 1080) (src/main/io/rcdevice_cam.h:31)
const JOYSTICK_LO: f32 = us_to_norm(1080.0);
/// C: rcUsToNorm(FIVE_KEY_CABLE_JOYSTICK_MAX 1920) (src/main/io/rcdevice_cam.h:32)
const JOYSTICK_HI: f32 = us_to_norm(1920.0);
/// C: rcUsToNorm(FIVE_KEY_CABLE_JOYSTICK_MID_START 1350) (src/main/io/rcdevice_cam.h:33)
const JOYSTICK_MID_START: f32 = us_to_norm(1350.0);
/// C: rcUsToNorm(FIVE_KEY_CABLE_JOYSTICK_MID_END 1650) (src/main/io/rcdevice_cam.h:34)
const JOYSTICK_MID_END: f32 = us_to_norm(1650.0);

/// C: IS_HI(X) (src/main/io/rcdevice_cam.c:44), Vergleich streng.
fn is_hi(value: f32) -> bool {
    value > JOYSTICK_HI
}

/// C: IS_LO(X) (src/main/io/rcdevice_cam.c:45), Vergleich streng.
fn is_lo(value: f32) -> bool {
    value < JOYSTICK_LO
}

/// C: IS_MID(X) (src/main/io/rcdevice_cam.c:46), beide Vergleiche streng.
fn is_mid(value: f32) -> bool {
    value > JOYSTICK_MID_START && value < JOYSTICK_MID_END
}

/// Eingaben eines Durchlaufs
#[derive(Clone, Copy, Debug)]
pub struct ControlInput {
    /// C: IS_RC_MODE_ACTIVE(BOXCAMERA1..3)
    pub switches: [bool; 3],
    /// C: ARMING_FLAG(ARMED)
    pub armed: bool,
    /// Sperrgrund Durchgehen oder Absturz. C: ARMING_DISABLED_RUNAWAY_TAKEOFF, …_CRASH_DETECTED
    pub locked: bool,
    /// C: IS_RC_MODE_ACTIVE(BOXSTICKCOMMANDDISABLE)
    pub stick_commands_disabled: bool,
    /// C: cmsInMenu
    pub in_cms: bool,
    /// Roll, Nick, Gier, Gas, normiert. C: rcData
    pub sticks: [f32; 4],
    /// Zehntelgrad: Roll, Nick, Gier. C: attitude
    pub attitude: [i16; 3],
}

/// Ton an den Summer. C: BEEPER_CAM_CONNECTION_OPEN, …_CLOSE (src/main/io/beeper.h:59)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraBeep {
    /// C: BEEPER_CAM_CONNECTION_OPEN
    Open,
    /// C: BEEPER_CAM_CONNECTION_CLOSE
    Close,
}

/// Zustand der Kamerabedienung. C: die Modulvariablen `switchStates`,
/// `rcdeviceInMenu`, `isButtonPressed` und `waitingDeviceResponse`
/// (src/main/io/rcdevice_cam.c:46-49).
pub struct CameraControl {
    /// C: switchStates[BOXCAMERA3 - BOXCAMERA1 + 1]
    switch_states: [bool; 3],
    /// C: rcdeviceInMenu
    in_menu: bool,
    /// C: isButtonPressed
    is_button_pressed: bool,
    /// C: waitingDeviceResponse
    waiting_device_response: bool,
}

impl Default for CameraControl {
    fn default() -> Self {
        Self::new()
    }
}

impl CameraControl {
    /// Schalter gelten als schon betätigt, das Menü ist zu.
    /// C: rcdeviceInit (src/main/io/rcdevice_cam.c:310) setzt alle `isActivated` auf true
    pub const fn new() -> Self {
        Self {
            switch_states: [true; 3],
            in_menu: false,
            is_button_pressed: false,
            waiting_device_response: false,
        }
    }

    /// Ein Durchlauf der Kamerabedienung.
    /// C: rcdeviceUpdate (src/main/io/rcdevice_cam.c:294): empfangen, Schalter,
    /// Knüppel, Lageanfrage — in dieser Reihenfolge.
    pub fn update(
        &mut self,
        camera: &mut Camera,
        cfg: &RcdeviceConfig,
        input: &ControlInput,
        now_ms: u32,
        port: &mut dyn Serial,
        beep: &mut dyn FnMut(CameraBeep),
    ) {
        // C: rcdeviceReceive; die Antworten auf Menütasten gehen an
        // rcdeviceSimulationRespHandle.
        camera.receive(cfg, now_ms, port, &mut |answer| {
            self.handle_answer(answer, beep)
        });
        self.camera_control_process(camera, cfg, input, port);
        self.five_key_simulation_process(camera, input, now_ms, port);
        // C: die Lageanfrage wird nur quittiert, wenn die Fähigkeit vorhanden ist;
        // sonst bleibt sie beim nächsten Mal wieder stehen.
        if is_feature_supported(camera, cfg, feature::ATTITUDE) && camera.take_attitude_request() {
            // C: rcdeviceProcessDeviceRequest (src/main/io/rcdevice_cam.c:285)
            camera.send_attitude(
                input.attitude[0],
                input.attitude[1],
                input.attitude[2],
                port,
            );
        }
    }

    /// Das Kameramenü ist offen; das OSD wartet dann. C: rcdeviceInMenu
    pub fn in_menu(&self) -> bool {
        self.in_menu
    }

    /// C: isButtonPressed (src/main/io/rcdevice_cam.c:48)
    pub fn is_button_pressed(&self) -> bool {
        self.is_button_pressed
    }

    /// C: waitingDeviceResponse (src/main/io/rcdevice_cam.c:49)
    pub fn waiting_device_response(&self) -> bool {
        self.waiting_device_response
    }

    /// C: switchStates (src/main/io/rcdevice_cam.c:46)
    pub fn switch_states(&self) -> [bool; 3] {
        self.switch_states
    }

    /// Antwort auf eine Menütaste auswerten.
    /// C: rcdeviceSimulationRespHandle (src/main/io/rcdevice_cam.c:132)
    fn handle_answer(&mut self, answer: Answer, beep: &mut dyn FnMut(CameraBeep)) {
        if answer.outcome != Outcome::Success {
            // C: rcdeviceSimulationOSDCableFailed (src/main/io/rcdevice_cam.c:121)
            // hat keine weitere Wirkung als waitingDeviceResponse; der frühere
            // Rücksprung beim Schliessen ist toter Code, danach kommt nichts mehr.
            self.waiting_device_response = false;
            return;
        }
        match answer.command {
            RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_RELEASE => {
                self.is_button_pressed = false;
            }
            RCDEVICE_PROTOCOL_COMMAND_5KEY_CONNECTION => {
                // C: isButtonPressed wird auch in der Antwort auf das Schliessen
                // gesetzt, vor der Auswertung des Ergebnisses.
                self.is_button_pressed = true;
                // C: bool errorCode = (recvBuf[1] & 0x0F); jede Zahl ungleich 0
                // gilt in C als 1.
                let error_code = answer.data & 0x0F != 0;
                if answer.parameter == CONNECTION_OPEN {
                    if error_code {
                        self.in_menu = true;
                        beep(CameraBeep::Open);
                    } else {
                        beep(CameraBeep::Close);
                    }
                } else if answer.parameter == CONNECTION_CLOSE && error_code {
                    self.in_menu = false;
                    beep(CameraBeep::Close);
                }
            }
            RCDEVICE_PROTOCOL_COMMAND_5KEY_SIMULATION_PRESS => {
                self.is_button_pressed = true;
            }
            _ => {}
        }
        self.waiting_device_response = false;
    }

    /// C: rcdeviceCameraControlProcess (src/main/io/rcdevice_cam.c:70)
    fn camera_control_process(
        &mut self,
        camera: &mut Camera,
        cfg: &RcdeviceConfig,
        input: &ControlInput,
        port: &mut dyn Serial,
    ) {
        for (index, (state, active)) in self
            .switch_states
            .iter_mut()
            .zip(input.switches.iter())
            .enumerate()
        {
            if *active {
                // C: check last state of this mode, if it's true, then ignore it.
                // Here is a logic to make a toggle control for this mode
                if *state {
                    continue;
                }
                let behavior = match index {
                    // C: BOXCAMERA1
                    0 => {
                        if is_feature_supported(camera, cfg, feature::WIFI_BUTTON)
                            && !input.armed
                            && !input.locked
                        {
                            // C: avoid display wifi page when arming; bei neuerer
                            // Split-Firmware bleibt das analoge Video an und nur ein
                            // Wifi-Symbol erscheint — der Sperrgrund gilt für die alte.
                            CAM_CTRL_SIMULATE_WIFI_BTN
                        } else {
                            CAM_CTRL_UNKNOWN
                        }
                    }
                    // C: BOXCAMERA2
                    1 => {
                        if is_feature_supported(camera, cfg, feature::POWER_BUTTON) {
                            CAM_CTRL_SIMULATE_POWER_BTN
                        } else {
                            CAM_CTRL_UNKNOWN
                        }
                    }
                    // C: BOXCAMERA3
                    2 => {
                        if is_feature_supported(camera, cfg, feature::CHANGE_MODE)
                            && !input.armed
                            && !input.locked
                        {
                            // C: avoid change camera mode when arming
                            CAM_CTRL_CHANGE_MODE
                        } else {
                            CAM_CTRL_UNKNOWN
                        }
                    }
                    // C: default — bei drei Schaltern unerreichbar
                    _ => CAM_CTRL_UNKNOWN,
                };
                if behavior != CAM_CTRL_UNKNOWN {
                    // C wertet den Rückgabewert von runcamDeviceSimulateCameraButton
                    // nicht aus: isActivated wird auch dann gesetzt, wenn bei einer
                    // Protokollversion ausser 0 und 1 nichts gesendet wird.
                    camera.button(behavior, port);
                    *state = true;
                }
            } else {
                *state = false;
            }
        }
    }

    /// C: rcdevice5KeySimulationProcess (src/main/io/rcdevice_cam.c:227)
    fn five_key_simulation_process(
        &mut self,
        camera: &mut Camera,
        input: &ControlInput,
        now_ms: u32,
        port: &mut dyn Serial,
    ) {
        // C: #ifdef USE_CMS — im Ziel definiert; das CMS-Menü hat Vorrang.
        if input.in_cms {
            return;
        }
        if input.armed || input.stick_commands_disabled || input.locked {
            return;
        }
        let [roll, pitch, yaw, throttle] = input.sticks;
        if self.is_button_pressed {
            if is_mid(yaw) && is_mid(pitch) && is_mid(roll) {
                self.send_key_event(camera, KEY_RELEASE, now_ms, port);
                self.waiting_device_response = true;
            }
        } else {
            if self.waiting_device_response {
                return;
            }
            let mut key = KEY_NONE;
            if is_mid(throttle) && is_mid(roll) && is_mid(pitch) && is_lo(yaw) {
                // C: Disconnect Lo YAW
                if self.in_menu {
                    key = KEY_CONNECTION_CLOSE;
                }
            } else if self.in_menu {
                if is_lo(roll) {
                    // C: Left LO ROLL
                    key = KEY_LEFT;
                } else if is_hi(pitch) {
                    // C: Up HI PITCH
                    key = KEY_UP;
                } else if is_hi(roll) {
                    // C: Right HI ROLL
                    key = KEY_RIGHT;
                } else if is_lo(pitch) {
                    // C: Down LO PITCH
                    key = KEY_DOWN;
                } else if is_mid(throttle) && is_mid(roll) && is_mid(pitch) && is_hi(yaw) {
                    // C: Enter HI YAW
                    key = KEY_ENTER;
                }
            } else if is_mid(throttle) && is_mid(roll) && is_mid(pitch) && is_hi(yaw) {
                // C: Enter HI YAW
                key = KEY_CONNECTION_OPEN;
            }
            if key != KEY_NONE {
                self.send_key_event(camera, key, now_ms, port);
                self.is_button_pressed = true;
                self.waiting_device_response = true;
            }
        }
    }

    /// C: rcdeviceSend5KeyOSDCableSimualtionEvent (src/main/io/rcdevice_cam.c:202)
    /// mit rcdeviceCamSimulate5KeyCablePress (src/main/io/rcdevice_cam.c:174)
    fn send_key_event(&mut self, camera: &mut Camera, key: u8, now_ms: u32, port: &mut dyn Serial) {
        match key {
            KEY_CONNECTION_OPEN => camera.connect_menu(true, now_ms, port),
            KEY_CONNECTION_CLOSE => camera.connect_menu(false, now_ms, port),
            KEY_ENTER | KEY_LEFT | KEY_UP | KEY_RIGHT | KEY_DOWN => {
                camera.press(key_operation(key), now_ms, port)
            }
            KEY_RELEASE => camera.release(now_ms, port),
            // C: RCDEVICE_CAM_KEY_NONE und default — nichts
            _ => {}
        }
    }
}

/// C: isFeatureSupported (src/main/io/rcdevice_cam.c:56): Fähigkeit in der
/// Kamera oder in der Konfiguration.
fn is_feature_supported(camera: &Camera, cfg: &RcdeviceConfig, feature: u16) -> bool {
    camera.features() & feature != 0 || cfg.feature & u32::from(feature) != 0
}

/// C: die Operation aus rcdeviceCamSimulate5KeyCablePress
/// (src/main/io/rcdevice_cam.c:174)
fn key_operation(key: u8) -> u8 {
    match key {
        KEY_LEFT => SIM_LEFT,
        KEY_UP => SIM_UP,
        KEY_RIGHT => SIM_RIGHT,
        KEY_DOWN => SIM_DOWN,
        KEY_ENTER => SIM_SET,
        // C: RCDEVICE_CAM_KEY_NONE und default
        _ => 0x00, // RCDEVICE_PROTOCOL_5KEY_SIMULATION_NONE
    }
}
