// SPDX-License-Identifier: GPL-3.0-or-later
//! Abstands- und Flusssensoren in C: starten, mit Bytes füttern, Messwerte abholen.

use super::{PORT, UART};
use bf_config::gen_pg::{OpticalflowConfig, RangefinderConfig};
use bf_io::range::{DeviceInfo, FlowData, FlowInfo, Now};
use bf_oracle_fc::{flight::test_config, Fc};
use std::cell::Cell;
use std::ffi::c_void;

type Update = extern "C" fn(*mut c_void);
type ReadRange = extern "C" fn(*mut c_void) -> i32;
type ReadFlow = extern "C" fn(*mut c_void, *mut CFlowData);

/// C: `rangefinder_t`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CRange {
    delay_ms: u32,
    max_range_cm: i16,
    cone: i16,
    cone_extended: i16,
    init: usize,
    update: Option<Update>,
    read: Option<ReadRange>,
    pub max_tilt_cos: f32,
    /// C: `rawAltitude`
    pub raw_cm: i32,
    /// C: `calculatedAltitude`
    pub altitude_cm: i32,
    /// C: `lastValidResponseTimeMs`
    pub last_valid_ms: u32,
    /// C: `lastDataTimeUs`
    pub sample_time_us: u32,
    /// C: `dataIntervalUs`
    pub interval_us: i32,
    /// C: `snrThresholdReached`
    pub snr_reached: bool,
    /// C: `dynamicDistanceThreshold`
    pub threshold_cm: i32,
    pub snr: i16,
}

/// C: `opticalflowData_t`
#[repr(C)]
#[derive(Clone, Copy)]
struct CFlowData {
    time_us: u32,
    quality: i16,
    rate: [f32; 2],
    range_valid: bool,
    flow_valid: bool,
    dt_valid: bool,
}

/// C: `opticalflow_t`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CFlow {
    delay_ms: u32,
    min_range_cm: i16,
    min_quality: u8,
    gyro_delay_us: u32,
    init: usize,
    update: Option<Update>,
    read: Option<ReadFlow>,
    pub quality: i16,
    /// C: `rawFlowRates`
    pub raw: [f32; 2],
    /// C: `processedFlowRates`
    pub rates: [f32; 2],
    /// C: `flowRateValid`
    pub valid: [bool; 2],
    pub time_us: u32,
}

thread_local! {
    static DISTANCE: Cell<i32> = const { Cell::new(0) };
    static FLOW: Cell<FlowData> = const { Cell::new(FlowData {
        time_us: 0, quality: 0, rate: [0.0; 2], range_valid: false, flow_valid: false, dt_valid: false,
    }) };
}

extern "C" fn given_distance(_: *mut c_void) -> i32 {
    DISTANCE.get()
}

extern "C" fn given_flow(_: *mut c_void, out: *mut CFlowData) {
    let d = FLOW.get();
    // SAFETY: C übergibt die Adresse seiner lokalen Variablen.
    unsafe {
        out.write(CFlowData {
            time_us: d.time_us,
            quality: d.quality,
            rate: d.rate,
            range_valid: d.range_valid,
            flow_valid: d.flow_valid,
            dt_valid: d.dt_valid,
        });
    }
}

/// C mit einem Abstandssensor an [`UART`], auf Wunsch auch als Flusssensor.
pub struct CSensor {
    pub fc: Fc,
}

impl CSensor {
    /// `hardware` aus `range::hardware`, `flow` aus `range::flow_hardware` oder 0. `change` ändert die Einstellungen
    /// des Flusssensors. Danach steht die Uhr bei etwa 0,5 s, siehe [`CSensor::now`].
    pub fn new(hardware: u8, flow: u8, change: impl FnOnce(&mut OpticalflowConfig)) -> Self {
        let mut cfg = test_config();
        let range = cfg.get_mut::<RangefinderConfig>();
        (range.rangefinder_hardware, range.rangefinder_uart) = (hardware, UART);
        let optical = cfg.get_mut::<OpticalflowConfig>();
        (optical.opticalflow_hardware, optical.opticalflow_uart) = (flow, UART);
        change(optical);
        let fc = Fc::full();
        fc.boot(&cfg);
        assert!(
            fc.uart_settings(PORT).is_some(),
            "C hat UART3 nicht geöffnet"
        );
        let c = Self { fc };
        assert!(c.range_state().read.is_some(), "kein Abstandssensor");
        assert_eq!(c.flow_state().read.is_some(), flow != 0, "Flusssensor");
        c
    }

    /// Uhrzeit in C. Rust mit derselben Zeit starten.
    pub fn now(&self) -> Now {
        let us = self.fc.time();
        Now {
            ms: (us / 1000) as u32,
            us: us as u32,
        }
    }

    /// Stellt die Uhr auf `us` und lässt `rx` ankommen. Zurück kommt die Uhrzeit für Rust.
    pub fn feed(&self, us: u64, rx: &[u8]) -> Now {
        self.fc.set_time(us);
        if !rx.is_empty() {
            assert!(self.fc.serial_rx(PORT, rx));
        }
        self.now()
    }

    /// Seit dem letzten Aufruf gesendete Bytes.
    pub fn sent(&self) -> Vec<u8> {
        self.fc.serial_tx(PORT)
    }

    /// Bytes auswerten. C: `rangefinderUpdate`
    pub fn update_range(&self) {
        self.fc.call("rangefinderUpdate");
    }

    /// Messwert abholen. C: `rangefinder.dev.read`
    pub fn read_range(&self) -> i32 {
        let read = self.range_state().read.expect("Abstandssensor");
        read(std::ptr::null_mut())
    }

    /// Bytes auswerten und Fluss berechnen. C: `opticalflowUpdate`
    pub fn update_flow(&self) {
        self.fc.call("opticalflowUpdate");
    }

    /// C: `opticalflow.dev.read`
    pub fn read_flow(&self) -> FlowData {
        let read = self.flow_state().read.expect("Flusssensor");
        let mut d = CFlowData {
            time_us: 0,
            quality: 0,
            rate: [0.0; 2],
            range_valid: false,
            flow_valid: false,
            dt_valid: false,
        };
        read(std::ptr::null_mut(), &mut d);
        FlowData {
            time_us: d.time_us,
            quality: d.quality,
            rate: d.rate,
            range_valid: d.range_valid,
            flow_valid: d.flow_valid,
            dt_valid: d.dt_valid,
        }
    }

    pub fn range_info(&self) -> DeviceInfo {
        let r = self.range_state();
        DeviceInfo {
            delay_ms: r.delay_ms,
            max_range_cm: r.max_range_cm,
            cone: r.cone,
            cone_extended: r.cone_extended,
        }
    }

    pub fn flow_info(&self) -> FlowInfo {
        let f = self.flow_state();
        FlowInfo {
            delay_ms: f.delay_ms,
            min_range_cm: f.min_range_cm,
            min_quality: f.min_quality,
            gyro_delay_us: f.gyro_delay_us,
        }
    }

    /// C: `rangefinder`
    pub fn range_state(&self) -> CRange {
        self.fc.read("rangefinder")
    }

    /// C: `opticalflow`
    pub fn flow_state(&self) -> CFlow {
        self.fc.read("opticalflow.c:opticalflow")
    }

    /// Filtert `distance`, als käme der Wert vom Sensor. Die Uhr vorher mit [`CSensor::feed`] stellen.
    /// C: `rangefinderProcess`
    pub fn process_range(&self, distance: i32, cos_tilt: f32) -> bool {
        DISTANCE.set(distance);
        let mut r = self.range_state();
        r.read = Some(given_distance);
        self.fc.write("rangefinder", r);
        // SAFETY: Signatur aus sensors/rangefinder.h.
        let process = unsafe {
            self.fc
                .func::<extern "C" fn(u32, f32) -> bool>("rangefinderProcess")
        };
        process(self.now().us, cos_tilt)
    }

    /// C: `rangefinderIsHealthy`
    pub fn range_healthy(&self) -> bool {
        // SAFETY: Signatur aus sensors/rangefinder.h.
        unsafe {
            self.fc
                .func::<extern "C" fn() -> bool>("rangefinderIsHealthy")()
        }
    }

    /// Verarbeitet `data`, als käme es vom Sensor; `gyro_dps`: gefilterte Drehraten um Roll und Nick.
    /// C: `opticalflowProcess`
    pub fn process_flow(&self, data: FlowData, gyro_dps: [f32; 2]) {
        FLOW.set(data);
        let mut f = self.flow_state();
        f.read = Some(given_flow);
        self.fc.write("opticalflow.c:opticalflow", f);
        self.fc
            .write("gyroFilteredDownsampled", [gyro_dps[0], gyro_dps[1], 0.0]);
        self.fc.call("opticalflowProcess");
    }

    /// C: `isOpticalflowHealthy`
    pub fn flow_healthy(&self) -> bool {
        // SAFETY: Signatur aus sensors/opticalflow.h.
        unsafe {
            self.fc
                .func::<extern "C" fn() -> bool>("isOpticalflowHealthy")()
        }
    }
}
