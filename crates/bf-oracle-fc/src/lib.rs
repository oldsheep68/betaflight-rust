// SPDX-License-Identifier: GPL-3.0-or-later
//! Flugcode des C-Originals für Vergleichstests am PC: Regler, Lage, Mischer, Empfänger, Scharfschalten,
//! Failsafe und Kommandozeile. Jedes [`Fc`] lädt eine eigene Kopie; Tests stören sich nicht.
//!
//! Die Uhr läuft nur über [`Fc::set_time`] und `delay` im C-Code.

pub mod device;
pub mod elrs;
pub mod esc4way;
pub mod fat;
pub mod flight;
pub mod mavlink;
pub mod sd;
pub mod spi;
mod symbols;

use bf_config::gen_pg::PG_META;
use bf_config::pg::{Config, PgState};
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::atomic::{AtomicU32, Ordering};

extern "C" {
    fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn dlerror() -> *const c_char;
}

/// Lädt eine eigene Kopie der Bibliothek: Gleicher Pfad heisst gleicher Zustand.
fn load(so: &str) -> *mut c_void {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("bf_fc_{}_{n}.so", std::process::id()));
    std::fs::copy(so, &path).expect("Kopie der Bibliothek");
    let name = CString::new(path.to_str().expect("Pfad")).expect("Pfad");
    // SAFETY: gültiger Pfad; die Bibliothek hat keine Startfunktionen.
    let handle = unsafe { dlopen(name.as_ptr(), 2) };
    std::fs::remove_file(&path).ok();
    if handle.is_null() {
        // SAFETY: dlerror liefert nach einem Fehler einen gültigen Text.
        panic!("dlopen: {:?}", unsafe { CStr::from_ptr(dlerror()) });
    }
    handle
}

/// Eine eigene Kopie des C-Flugcodes mit frischem Zustand.
pub struct Fc {
    handle: *mut c_void,
    lib: symbols::Lib,
    last_rx: Cell<u64>,
}

impl Fc {
    /// Lädt den Flugcode. Konfiguration und Module sind noch nicht eingerichtet, siehe [`Fc::boot`].
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self::open(symbols::Lib::Fc)
    }

    /// Eigene Kopie einer der Bibliotheken; sie muss `bf_time` enthalten.
    fn open(lib: symbols::Lib) -> Self {
        Self {
            handle: load(lib.path()),
            lib,
            last_rx: Cell::new(0),
        }
    }

    /// Wie [`Fc::new`], aber mit OSD, CMS, Blackbox, aller Telemetrie, VTX-Protokollen und Kompass.
    pub fn full() -> Self {
        Self::open(symbols::Lib::Full)
    }

    /// Adresse einer C-Funktion oder Variablen, auch modulinterner (`static`) und solcher innerhalb einer Funktion.
    /// Ist ein Name mehrfach vergeben, die Quelldatei voranstellen: `"sbus.c:sbusDataReceive"`.
    pub fn addr(&self, name: &str) -> *mut c_void {
        let c = CString::new(name).expect("Name");
        // SAFETY: Handle und Name sind gültig.
        let p = unsafe { dlsym(self.handle, c.as_ptr()) };
        if !p.is_null() {
            return p;
        }
        // SAFETY: `bf_time` ist immer vorhanden; beide Offsets stammen aus derselben Datei.
        unsafe {
            dlsym(self.handle, c"bf_time".as_ptr())
                .cast::<u8>()
                .offset(symbols::find(self.lib, name) - symbols::find(self.lib, "bf_time"))
                .cast()
        }
    }

    /// C-Funktion mit dem angegebenen Typ, z. B. `fc.func::<extern "C" fn(f32) -> f32>("getRcDeflection")`.
    ///
    /// # Safety
    /// `F` muss ein `extern "C" fn` mit genau der C-Signatur sein.
    pub unsafe fn func<F: Copy>(&self, name: &str) -> F {
        assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
        let p = self.addr(name);
        // SAFETY: vom Aufrufer zugesichert.
        unsafe { std::mem::transmute_copy(&p) }
    }

    /// Beantwortet eine MSP-Anfrage wie `mspFcProcessCommand` (msp.c:5066): Ergebnis (1 gut, 0 ohne Antwort,
    /// -1 Fehler oder unbekannt) und Antwortdaten. Eine Nachbehandlung (Neustart usw.) wird nicht ausgeführt.
    pub fn msp(&self, cmd: u16, payload: &[u8]) -> (i32, Vec<u8>) {
        #[repr(C)]
        struct Packet {
            ptr: *mut u8,
            end: *mut u8,
            cmd: i16,
            result: i16,
            flags: u8,
            direction: u8,
        }
        let packet = |b: &mut [u8]| {
            let r = b.as_mut_ptr_range();
            Packet {
                ptr: r.start,
                end: r.end,
                cmd: cmd as i16,
                result: 0,
                flags: 0,
                direction: 0,
            }
        };
        // C liest über das Ende hinaus; dort stehen hier Nullen wie bei `bf_common::sbuf::Reader`
        let mut input = payload.to_vec();
        input.resize(payload.len() + 512, 0);
        let mut output = vec![0u8; 4096];
        let (mut request, mut reply) = (packet(&mut input[..payload.len()]), packet(&mut output));
        let mut post: *mut c_void = std::ptr::null_mut();
        // SAFETY: Aufbau wie `mspPacket_t` (msp.h:49); beide Puffer leben bis nach dem Aufruf.
        let result = unsafe {
            self.func::<extern "C" fn(c_int, *mut Packet, *mut Packet, *mut *mut c_void) -> c_int>(
                "mspFcProcessCommand",
            )(0, &mut request, &mut reply, &mut post)
        };
        let len = reply.ptr as usize - output.as_ptr() as usize;
        output.truncate(len);
        (result, output)
    }

    /// Ruft eine C-Funktion ohne Parameter und Rückgabewert auf.
    pub fn call(&self, name: &str) {
        // SAFETY: Aufrufer nennt nur `void f(void)`.
        unsafe { self.func::<extern "C" fn()>(name)() }
    }

    /// Liest eine globale C-Variable. `T` muss denselben Aufbau haben (Zahlen, Felder, `#[repr(C)]`).
    pub fn read<T: Copy>(&self, name: &str) -> T {
        // SAFETY: Adresse stammt aus der Bibliothek; Typ nach Vertrag gleich.
        unsafe { self.addr(name).cast::<T>().read_unaligned() }
    }

    /// Setzt eine globale C-Variable.
    pub fn write<T: Copy>(&self, name: &str, value: T) {
        // SAFETY: wie bei `read`.
        unsafe { self.addr(name).cast::<T>().write_unaligned(value) }
    }

    /// Feld einer C-Struktur unter seinem C-Namen, z. B. `"pidRuntime.angleGain"`, `"pidRuntime.pidCoefficient[2].Ki"`,
    /// `"mixerRuntime.currentMixer[0].yaw"`, `"gyro.gyroADCf[1]"`, `"acc.accADC.v[2]"`, `"pidData[0].Sum"`, `"rMat.m[2][2]"`.
    /// `f64` nimmt jeden `float` und jede Ganzzahl bis 32 Bit genau auf.
    pub fn field(&self, name: &str) -> f64 {
        let c = CString::new(name).expect("Name");
        let mut v = 0.0;
        // SAFETY: Signatur aus fields.c.
        let known = unsafe {
            self.func::<extern "C" fn(*const c_char, *mut f64) -> bool>("bf_field_get")(
                c.as_ptr(),
                &mut v,
            )
        };
        assert!(known, "Feld fehlt in shim/fields.c: {name}");
        v
    }

    /// Setzt ein Feld, siehe [`Fc::field`].
    pub fn set_field(&self, name: &str, value: f64) {
        let c = CString::new(name).expect("Name");
        // SAFETY: Signatur aus fields.c.
        let known = unsafe {
            self.func::<extern "C" fn(*const c_char, f64) -> bool>("bf_field_set")(
                c.as_ptr(),
                value,
            )
        };
        assert!(known, "Feld fehlt in shim/fields.c: {name}");
    }

    /// Namen aller Felder für [`Fc::field`].
    pub fn field_names(&self) -> Vec<String> {
        // SAFETY: Signatur aus fields.c; die Namen sind feste Texte der Bibliothek.
        unsafe {
            let name = self.func::<extern "C" fn(u32) -> *const c_char>("bf_field_name");
            (0..)
                .map(|i| name(i))
                .take_while(|p| !p.is_null())
                .map(|p| CStr::from_ptr(p).to_string_lossy().into_owned())
                .collect()
        }
    }

    pub fn set_time(&self, us: u64) {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.func::<extern "C" fn(u64)>("bf_time_set")(us) }
    }

    pub fn time(&self) -> u64 {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.func::<extern "C" fn() -> u64>("bf_time")() }
    }

    /// Bytes einer Konfigurationsgruppe; `None`, wenn das C-Ziel sie nicht kennt.
    pub fn pg(&self, pgn: u16) -> Option<Vec<u8>> {
        // SAFETY: Signaturen aus platform.c, Puffer hat die gemeldete Länge.
        unsafe {
            let len = self.func::<extern "C" fn(u16) -> u32>("bf_pg_size")(pgn);
            let mut buf = vec![0u8; len as usize];
            let get = self.func::<extern "C" fn(u16, *mut u8, u32) -> bool>("bf_pg_get");
            (len > 0 && get(pgn, buf.as_mut_ptr(), len)).then_some(buf)
        }
    }

    /// Setzt eine Gruppe. `false`: unbekannt oder andere Länge als in C.
    pub fn set_pg(&self, pgn: u16, data: &[u8]) -> bool {
        // SAFETY: Signatur aus platform.c.
        unsafe {
            self.func::<extern "C" fn(u16, *const u8, u32) -> bool>("bf_pg_set")(
                pgn,
                data.as_ptr(),
                data.len() as u32,
            )
        }
    }

    /// Überträgt die Rust-Konfiguration. Liefert die Nummern der Gruppen, die ohne Standardwert sind oder
    /// die das C-Ziel nicht oder in anderer Länge hat; sie bleiben unverändert.
    pub fn set_config(&self, cfg: &Config) -> Vec<u16> {
        (0..PG_META.len())
            .filter(|&i| {
                cfg.state(i) == PgState::Unported || !self.set_pg(PG_META[i].pgn, cfg.bytes(i))
            })
            .map(|i| PG_META[i].pgn)
            .collect()
    }

    /// Macht `defaults` zu den Standardwerten des C-Codes, z. B. die des Boards. Vor [`Fc::boot`] aufrufen.
    pub fn set_defaults(&self, defaults: &Config) {
        // SAFETY: Signatur aus shim/pg.c.
        let set =
            unsafe { self.func::<extern "C" fn(u16, *const u8, u32) -> bool>("bf_pg_default") };
        for (i, meta) in PG_META.iter().enumerate() {
            if defaults.state(i) != PgState::Unported {
                set(
                    meta.pgn,
                    defaults.bytes(i).as_ptr(),
                    defaults.bytes(i).len() as u32,
                );
            }
        }
    }

    /// Startet wie `main.c`: Standardwerte, dann `cfg` wie aus dem Flash laden und prüfen, dann alle Module
    /// einrichten. `cfg` stammt aus `Config::with_board`. Danach steht die Uhr bei etwa 0,5 s.
    pub fn boot(&self, cfg: &Config) {
        self.call("initPhase1");
        self.set_config(cfg);
        self.call("writeUnmodifiedConfigToEEPROM");
        // SAFETY: Signatur aus config/config.h.
        assert!(unsafe { self.func::<extern "C" fn() -> bool>("readEEPROM")() });
        self.call("initPhase2");
        self.call("initPhase3");
        self.call("bf_acc_scale");
    }

    /// Ruft einen Task über den Namen aus der CLI-Liste `tasks` auf, mit der aktuellen Uhrzeit:
    /// GYRO, FILTER, PID, ACC, ATTITUDE, RX, SERIAL, BATTERY_VOLTAGE, BATTERY_CURRENT, BATTERY_ALERTS, …
    pub fn task(&self, name: &str) {
        let c = CString::new(name).expect("Name");
        // SAFETY: Signatur aus platform.c.
        let known =
            unsafe { self.func::<extern "C" fn(*const c_char) -> bool>("bf_task")(c.as_ptr()) };
        assert!(known, "C-Task fehlt: {name}");
    }

    /// Rohwerte des virtuellen Sensors: Gyro 16,4 je °/s, Beschleunigung 2048 je g. Ausrichtung wie im Board.
    pub fn set_sensors(&self, gyro: [i16; 3], acc: [i16; 3]) {
        // SAFETY: Signatur aus platform.c.
        unsafe {
            self.func::<extern "C" fn(*const i16, *const i16)>("bf_sensors")(
                gyro.as_ptr(),
                acc.as_ptr(),
            )
        }
    }

    /// Ein Gyrotakt wie im Scheduler: Uhr um `us` weiter, Gyro lesen, bei Bedarf filtern und regeln.
    /// `true`: Der Regler lief.
    pub fn gyro_cycle(&self, us: u64) -> bool {
        self.set_time(self.time() + us);
        self.task("GYRO");
        // SAFETY: Signaturen aus fc/core.h.
        let (filter, pid) = unsafe {
            (
                self.func::<extern "C" fn() -> bool>("gyroFilterReady"),
                self.func::<extern "C" fn() -> bool>("pidLoopReady"),
            )
        };
        if filter() {
            self.task("FILTER");
        }
        let ready = pid();
        if ready {
            self.task("PID");
        }
        ready
    }

    /// Ein Empfängertakt wie im Scheduler: neue Daten oder Ausfall prüfen, danach Kanäle, Betriebsarten und
    /// Knüppel auswerten. `true`: Es wurde ausgewertet.
    pub fn rx_cycle(&self) -> bool {
        let delta = (self.time() - self.last_rx.get()) as i32;
        // SAFETY: Signatur aus platform.c.
        let ready = unsafe { self.func::<extern "C" fn(i32) -> bool>("bf_rx_check")(delta) };
        if ready {
            for _ in 0..3 {
                self.task("RX");
            }
            self.last_rx.set(self.time());
        }
        ready
    }

    /// `ARMING_DISABLED_*` als Bits, 0 = bereit.
    pub fn arming_disable_flags(&self) -> u32 {
        // SAFETY: Signatur aus fc/runtime_config.h; das Enum braucht mit 27 Bits 4 Byte.
        unsafe { self.func::<extern "C" fn() -> u32>("getArmingDisableFlags")() }
    }

    /// Text, den der C-Code seit dem letzten Aufruf auf UART `port` (0 = UART1) gesendet hat.
    pub fn serial_tx(&self, port: i32) -> Vec<u8> {
        let mut buf = vec![0u8; 65536];
        // SAFETY: Signatur aus platform.c, Puffer passt.
        let n = unsafe {
            self.func::<extern "C" fn(i32, *mut u8, u32) -> u32>("bf_serial_tx")(
                port,
                buf.as_mut_ptr(),
                65536,
            )
        };
        buf.truncate(n as usize);
        buf
    }

    /// Führt CLI-Zeilen aus und liefert den vollständigen Text samt Eingabeaufforderung, wie er am PC ankommt.
    /// `save` und `exit` beenden die CLI; danach ein neues [`Fc`] benutzen.
    pub fn cli(&self, lines: &str) -> String {
        // UART8, sonst frei
        const PORT: i32 = 7;
        // SAFETY: Signaturen aus platform.c und cli/cli.h; der Port lebt so lange wie die Bibliothek.
        let process = unsafe {
            let port =
                self.func::<extern "C" fn(i32) -> *mut c_void>("bf_serial_open_for_test")(PORT);
            self.func::<extern "C" fn(*mut c_void, bool)>("cliEnter")(port, true);
            self.func::<extern "C" fn() -> bool>("cliProcess")
        };
        for line in lines.lines() {
            self.serial_rx(PORT, format!("{line}\n").as_bytes());
            process();
        }
        process();
        String::from_utf8_lossy(&self.serial_tx(PORT)).into_owned()
    }

    /// Bytes, die an UART `port` ankommen. `false`: Port nicht offen.
    pub fn serial_rx(&self, port: i32, data: &[u8]) -> bool {
        // SAFETY: Signatur aus platform.c.
        let rx = unsafe { self.func::<extern "C" fn(i32, u8) -> bool>("bf_serial_rx") };
        data.iter().all(|&b| rx(port, b))
    }

    /// Baudrate, `portMode_e` und `portOptions_e` von UART `port`; `None`: nicht offen.
    pub fn uart_settings(&self, port: i32) -> Option<(u32, u32, u32)> {
        let (mut mode, mut options) = (0u32, 0u32);
        // SAFETY: Signatur aus platform.c.
        let baud = unsafe {
            self.func::<extern "C" fn(i32, *mut u32, *mut u32) -> u32>("bf_serial_info")(
                port,
                &mut mode,
                &mut options,
            )
        };
        (baud != 0).then_some((baud, mode, options))
    }

    /// Nur [`Fc::full`]: Zuletzt gesendete Farben (r, g, b) der LED-Kette und Zahl der Übertragungen.
    pub fn leds(&self) -> ([[u8; 3]; 64], u32) {
        // SAFETY: platform.c hält 64 mal 3 Byte bereit.
        unsafe {
            let v = self.func::<extern "C" fn() -> *const [[u8; 3]; 64]>("bf_led_colors")();
            (
                v.read(),
                self.func::<extern "C" fn() -> u32>("bf_led_frames")(),
            )
        }
    }

    /// Nur [`Fc::full`]: Meldet nach `boot` einen Bildschirm an (SD 30 x 16, HD 53 x 20). OSD und CMS zeichnen dorthin.
    pub fn screen_init(&self, cols: u8, rows: u8) {
        // SAFETY: Signatur aus platform.c.
        unsafe { self.func::<extern "C" fn(u8, u8)>("bf_screen_init")(cols, rows) }
    }

    /// Nur [`Fc::full`]: Zeichen und Attribut der Zelle in Zeile `y`, Spalte `x`; leere Zellen enthalten `' '`.
    pub fn screen_cell(&self, x: usize, y: usize) -> (u8, u8) {
        assert!(x < 64 && y < 32);
        // SAFETY: platform.c hält 2 mal 32 mal 64 Byte bereit.
        unsafe {
            let c = self.func::<extern "C" fn() -> *const [[[u8; 64]; 32]; 2]>("bf_screen_cells")();
            ((*c)[0][y][x], (*c)[1][y][x])
        }
    }

    /// Zuletzt geschriebene Motorwerte (DShot 48..2047, 0 = aus) und die Zahl der Ausgaben seit dem Start.
    pub fn motors(&self) -> ([f32; 8], u32) {
        // SAFETY: platform.c hält 8 Werte bereit.
        unsafe {
            let v = self.func::<extern "C" fn() -> *const [f32; 8]>("bf_motor_values")();
            (
                v.read(),
                self.func::<extern "C" fn() -> u32>("bf_motor_updates")(),
            )
        }
    }
}

impl Drop for Fc {
    fn drop(&mut self) {
        // SAFETY: Handle stammt von dlopen und wird danach nicht mehr benutzt.
        unsafe { dlclose(self.handle) };
    }
}
