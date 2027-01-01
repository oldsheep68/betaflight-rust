// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleich der Verbindung zum Empfänger (T-1248) gegen C: Beide Seiten bekommen
//! dieselben Bytes, C über `gps_task`, Rust über `Link::update` mit einem Port, der
//! Bytes und Baudrate festhält. Ein nachgebildeter Empfänger antwortet auf MON-VER,
//! `$PUBX` und Einstellungen, aber nur, wenn die Baudrate stimmt.
mod common;

use bf_config::gen_pg::GpsConfig;
use bf_config::pg::Config;
use bf_io::data::{arming_flag, sensors, state_flag};
use bf_io::gps::link::*;
use bf_io::gps::{DateTime, GpsPort, GpsState};
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::*;

/// Port, der Bytes und Baudrate festhält. C: die serielle Schnittstelle im Shim,
/// deren `isSerialTransmitBufferEmpty` immer true meldet.
#[derive(Default)]
struct TestPort {
    tx: Vec<u8>,
    baud: u32,
}

impl GpsPort for TestPort {
    fn tx_empty(&self) -> bool {
        true
    }
    fn write(&mut self, data: &[u8]) {
        self.tx.extend_from_slice(data);
    }
    fn baud(&self) -> u32 {
        self.baud
    }
    fn set_baud(&mut self, baud: u32) {
        self.baud = baud;
    }
}

/// Verhalten des Empfängers auf eine Einstellungsmeldung
#[derive(Clone, Copy, Debug)]
enum Ack {
    /// ACK-ACK im nächsten Schritt
    Ja,
    /// ACK-NACK im nächsten Schritt
    Nein,
    /// ACK-ACK erst nach so vielen Schritten
    Spaet(u32),
    /// Gar keine Antwort; der Flugcontroller gibt nach 150 ms auf
    Nie,
}

/// Nachgebildeter Empfänger. Antwortet auf MON-VER, `$PUBX,41` (Baudratenwechsel)
/// und Einstellungen, aber nur, wenn die Baudrate stimmt; sonst versteht er nur
/// verstümmelte Bytes. `hw` leer bedeutet ein NMEA-Empfänger ohne UBX.
struct Sim {
    /// Hardware-Kennung als Hextext für MON-VER, z. B. "000A0000" (M10)
    hw: &'static str,
    /// Baudrate des Empfängers
    baud: u32,
    /// Verhalten je Einstellungsmeldung, zyklisch
    script: Vec<Ack>,
    /// Zahl der bisherigen Einstellungsmeldungen
    n: usize,
    /// Verspätete Antworten: (Schritte bis zum Senden, Bytes)
    late: Vec<(u32, Vec<u8>)>,
    /// NMEA-Sätze, die der Empfänger im Takt von sich aus sendet
    nmea: Vec<Vec<u8>>,
    /// NAV-PVT-Meldungen im Takt senden
    nav: bool,
    /// Wochenzeit der nächsten NAV-PVT
    tow: u32,
    /// Schrittzähler für die Takte
    schritt: u32,
    /// Stumm: antwortet und sendet nichts (Modul aus oder abgestürzt)
    stumm: bool,
    /// Position und Fix der Navigationsmeldungen
    lat: i32,
    lon: i32,
    num_sv: u8,
    fix: bool,
}

impl Sim {
    /// UBX-Empfänger der Baureihe `hw` an `baud` mit dem Antwortverhalten `script`
    fn ubx(hw: &'static str, baud: u32, script: Vec<Ack>) -> Self {
        Self {
            hw,
            baud,
            script,
            n: 0,
            late: Vec::new(),
            nmea: Vec::new(),
            nav: false,
            tow: 0,
            schritt: 0,
            stumm: false,
            lat: 470_520_575,
            lon: 73_090_533,
            num_sv: 12,
            fix: true,
        }
    }

    /// NMEA-Empfänger an `baud`, der im Takt diese Sätze sendet
    fn nmea(baud: u32, saetze: &[&str]) -> Self {
        let mut sim = Self::ubx("", baud, vec![Ack::Ja]);
        sim.nmea = saetze
            .iter()
            .map(|s| nmea_sentence(s).into_bytes())
            .collect();
        sim
    }

    /// Ab der Konfiguration auch Navigationsmeldungen senden
    fn mit_nav(mut self) -> Self {
        self.nav = true;
        self
    }

    /// Verarbeitet die Bytes, die der Flugcontroller mit `fc_baud` gesendet hat,
    /// und liefert die Antwort für den nächsten Schritt.
    fn receive(&mut self, fc_baud: u32, tx: &[u8]) -> Vec<u8> {
        self.schritt += 1;
        let mut out = Vec::new();
        // Verspätete Antworten abarbeiten
        let mut i = 0;
        while i < self.late.len() {
            self.late[i].0 -= 1;
            if self.late[i].0 == 0 {
                let (_, bytes) = self.late.remove(i);
                out.extend_from_slice(&bytes);
            } else {
                i += 1;
            }
        }
        if self.stumm || fc_baud != self.baud {
            // Aus oder verstümmelte Bytes: nichts verstehen, nichts senden
            return out;
        }
        // Eigene Meldungen im Takt (100 ms)
        if self.schritt.is_multiple_of(10) {
            for satz in &self.nmea {
                out.extend_from_slice(satz);
            }
            if self.nav && !self.hw.is_empty() {
                out.extend_from_slice(&nav_pvt(
                    self.tow,
                    self.lat,
                    self.lon,
                    self.num_sv,
                    self.fix,
                ));
                self.tow = self.tow.wrapping_add(100);
            }
        }
        // $PUBX,41: Baudrate des Empfängers umstellen
        if let Some(baud) = pubx_baud(tx) {
            self.baud = baud;
        }
        // UBX-Meldungen beantworten
        if self.hw.is_empty() {
            return out;
        }
        for frame in ubx_frames(tx) {
            match (frame.0, frame.1) {
                (0x0A, 0x04) if frame.2.is_empty() => {
                    out.extend_from_slice(&mon_ver(self.hw));
                }
                (0x06, 0x3E) if frame.2.is_empty() => {
                    out.extend_from_slice(&gnss_data());
                }
                (0x06, _) => {
                    let verhalten = self
                        .script
                        .get(self.n % self.script.len())
                        .copied()
                        .unwrap_or(Ack::Ja);
                    match verhalten {
                        Ack::Ja => out.extend_from_slice(&ack(frame.0, frame.1, true)),
                        Ack::Nein => out.extend_from_slice(&ack(frame.0, frame.1, false)),
                        Ack::Spaet(k) => {
                            self.late.push((k, ack(frame.0, frame.1, true)));
                        }
                        Ack::Nie => {}
                    }
                    self.n += 1;
                }
                _ => {}
            }
        }
        out
    }
}

/// MON-VER-Antwort: `hwVersion` ab Byte 30 als Hextext, danach Nullbytes
fn mon_ver(hw: &str) -> Vec<u8> {
    let mut p = [0u8; 40];
    p[30..30 + hw.len()].copy_from_slice(hw.as_bytes());
    ubx_message(0x0A, 0x04, &p)
}

/// CFG-GNSS-Daten: GPS und SBAS an, Galileo aus (3 Konfigurationsblöcke)
fn gnss_data() -> Vec<u8> {
    let mut p = vec![0u8; 4 + 3 * 8];
    p[1] = 32; // numTrkChHw
    p[2] = 16; // numTrkChUse
    p[3] = 3; // numConfigBlocks
    for (i, (id, flags)) in [(0u8, 1u32), (1, 1), (2, 0)].iter().enumerate() {
        let base = 4 + 8 * i;
        p[base] = *id; // gnssId: GPS, SBAS, Galileo
        p[base + 1] = 8; // resTrkCh
        p[base + 2] = 16; // maxTrkCh
        p[base + 4..base + 8].copy_from_slice(&flags.to_le_bytes());
    }
    ubx_message(0x06, 0x3E, &p)
}

/// ACK-ACK oder ACK-NACK mit Klassenkennung und Meldungskennung
fn ack(class: u8, id: u8, accepted: bool) -> Vec<u8> {
    ubx_message(0x05, if accepted { 0x01 } else { 0x00 }, &[class, id])
}

/// NAV-PVT (92 Bytes) mit Datum 30.12.2026 12:00:01, Fix nach `fix`
fn nav_pvt(tow: u32, lat: i32, lon: i32, num_sv: u8, fix: bool) -> Vec<u8> {
    let mut p = [0u8; 92];
    p[0..4].copy_from_slice(&tow.to_le_bytes());
    p[4..6].copy_from_slice(&2026u16.to_le_bytes());
    (p[6], p[7], p[8], p[9], p[10], p[11]) = (12, 30, 12, 0, 1, 3); // Datum und Zeit gültig
    p[20] = 3; // fixType 3D
    p[21] = u8::from(fix); // flags: Fix gültig
    p[23] = num_sv;
    p[24..28].copy_from_slice(&lon.to_le_bytes());
    p[28..32].copy_from_slice(&lat.to_le_bytes());
    p[36..40].copy_from_slice(&5_000i32.to_le_bytes()); // hMSL: 5 m
    ubx_message(0x01, 0x07, &p)
}

/// Baudrate aus einem `$PUBX,41,1,0003,0001,<baud>,0*..`-Befehl
fn pubx_baud(tx: &[u8]) -> Option<u32> {
    let start = tx
        .windows(b"$PUBX,41,".len())
        .position(|w| w == b"$PUBX,41,")?;
    let rest = &tx[start..];
    // Feld 5 nach "$PUBX" ist die Baudrate
    let field = rest.split(|&b| b == b',').nth(5)?;
    let digits: Vec<u8> = field
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .copied()
        .collect();
    if digits.is_empty() {
        return None;
    }
    let mut baud = 0u32;
    for d in digits {
        baud = baud.checked_mul(10)?.checked_add(u32::from(d - b'0'))?;
    }
    Some(baud)
}

/// Vollständige UBX-Meldungen im Byte Strom: (Klasse, Kennung, Nutzdaten)
fn ubx_frames(tx: &[u8]) -> Vec<(u8, u8, Vec<u8>)> {
    let mut frames = Vec::new();
    let mut i = 0;
    while i + 6 <= tx.len() {
        if tx[i] == 0xB5 && tx[i + 1] == 0x62 {
            let len = u16::from_le_bytes([tx[i + 4], tx[i + 5]]) as usize;
            if i + 6 + len + 2 <= tx.len() {
                frames.push((tx[i + 2], tx[i + 3], tx[i + 6..i + 6 + len].to_vec()));
                i += 6 + len + 2;
                continue;
            }
        }
        i += 1;
    }
    frames
}

/// Beide Seiten im Gleichschritt mit einem nachgebildeten Empfänger dazwischen
struct Rig {
    fc: Fc,
    #[allow(dead_code)]
    cfg: Config,
    gps_cfg: GpsConfig,
    link: Link,
    gps: GpsState,
    port: TestPort,
    ms: u32,
    min_sats: u8,
    armed: bool,
    sim: Sim,
    /// Baudrate und Bytes des vorigen Schritts für den Empfänger
    pending: (u32, Vec<u8>),
    /// Zahl der Töne und Zeitpunkte der LED-Wechsel über den ganzen Lauf
    tone: u32,
    led_zeiten: Vec<u32>,
    /// Zeitpunkt der letzten Lösung über den ganzen Lauf; C: `gpsData.lastNavMessage`
    letzte_loesung: u32,
}

impl Rig {
    /// Startet beide Seiten mit dem Empfänger `sim`. Die C-Uhr gilt als gestellt,
    /// damit sie nicht aus den Meldungen gestellt wird (Eigenheit der Tests).
    fn new(provider: u8, change: impl Fn(&mut GpsConfig), sim: Sim) -> Self {
        Self::mit_uhr(provider, change, sim, true)
    }

    fn mit_uhr(
        provider: u8,
        change: impl Fn(&mut GpsConfig),
        sim: Sim,
        uhr_gestellt: bool,
    ) -> Self {
        let (fc, cfg) = boot_gps(provider, change);
        let gps_cfg = *cfg.get::<GpsConfig>();
        if uhr_gestellt {
            fc.write("time.c:started", 1i64);
        }
        let min_sats = unsafe { fc.func::<extern "C" fn() -> u8>("gnssGetMinSats")() };
        // `lastBaudStepMs` steht in C auf `millis()` beim Start (src/main/io/gps.c:454)
        let init_ms = fc.read::<u32>("gps.c:lastBaudStepMs");
        let mut port = TestPort::default();
        let link = Link::new(&gps_cfg, init_ms, &mut port);
        let ms = (fc.time() / 1000) as u32;
        // Startzustand auf beiden Seiten
        let c = gps_link(&fc);
        assert_eq!(
            (
                link.state(),
                link.position(),
                link.ack_state(),
                link.version()
            ),
            c,
            "Startzustand gps_link"
        );
        assert_eq!(
            Some(port.baud),
            fc.uart_settings(PORT).map(|s| s.0),
            "Startbaudrate"
        );
        assert!(!link.sensor_present(), "Startzustand Sensor");
        assert_eq!(link.timeouts(), 0, "Startzustand timeouts");
        let pending = (port.baud, Vec::new());
        Self {
            fc,
            cfg,
            gps_cfg,
            link,
            gps: GpsState::new(),
            port,
            ms,
            min_sats,
            armed: false,
            sim,
            pending,
            tone: 0,
            led_zeiten: Vec::new(),
            letzte_loesung: 0,
        }
    }

    /// Ein Schritt von 10 ms: der Empfänger antwortet auf den vorigen Schritt, dann
    /// laufen beide Seiten mit denselben Bytes; alles wird verglichen. Höchstens eine
    /// Lösung je Schritt, damit das Toggle von `GPS_update` eindeutig bleibt.
    fn step(&mut self, what: &str) -> Events {
        let (events, _, _) = self.schritt(what, true);
        events
    }

    /// Ein Schritt ohne Vergleich; für die Handgriffe, die C zu F-070 braucht.
    fn step_roh(&mut self, what: &str) -> Events {
        let (events, _, _) = self.schritt(what, false);
        events
    }

    fn schritt(&mut self, what: &str, vergleichen: bool) -> (Events, Vec<u8>, Vec<u8>) {
        // Baudrate zu Beginn des Schritts auf beiden Seiten
        let baud_start = self.port.baud;
        let c_baud_vor = self.fc.uart_settings(PORT).map(|s| s.0);
        assert_eq!(Some(baud_start), c_baud_vor, "{what}: Baudrate vorher");

        // Antwort des Empfängers auf den vorigen Schritt
        let (sent_baud, sent_tx) = std::mem::take(&mut self.pending);
        let mut rx = self.sim.receive(sent_baud, &sent_tx);
        if self.sim.baud != baud_start {
            // Bei unterschiedlicher Baudrate kommt nur Müll an
            rx.clear();
        }

        self.ms += 10;
        let ms = self.ms;
        let now_us = ms.wrapping_mul(1000);

        // C-Seite
        let c_update_vor = self.fc.read::<u8>("GPS_update");
        let c_beep_vor = self.fc.read::<bool>("gps.c:hasBeeped");
        let c_led_vor = self.fc.read::<u32>("gps.c:GPSLEDTime");
        self.fc.write(
            "armingFlags",
            if self.armed { arming_flag::ARMED } else { 0u8 },
        );
        let c_tx = gps_task(&self.fc, ms, &rx);
        let c_update = self.fc.read::<u8>("GPS_update");
        let c_beep = self.fc.read::<bool>("gps.c:hasBeeped");
        let c_led = self.fc.read::<u32>("gps.c:GPSLEDTime");
        let c_baud = self.fc.uart_settings(PORT).map(|s| s.0);
        let c_link = gps_link(&self.fc);
        let c_sensors = unsafe { self.fc.func::<extern "C" fn() -> u32>("sensorsMask")() };
        let b: [u8; 48] = self.fc.read("gpsData");
        let c_timeouts = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        let c_state = gps_state(&self.fc);

        // Rust-Seite
        let input = Input {
            now_ms: ms,
            now_us,
            armed: self.armed,
            min_sats: self.min_sats,
            rx: &rx,
        };
        let events = self
            .link
            .update(&input, &self.gps_cfg, &mut self.gps, &mut self.port);
        let r_tx = std::mem::take(&mut self.port.tx);

        if vergleichen {
            assert_bytes(&r_tx, &c_tx, &format!("{what}: gesendete Bytes"));
            assert_eq!(Some(self.port.baud), c_baud, "{what}: Baudrate");
            assert_eq!(
                (
                    self.link.state(),
                    self.link.position(),
                    self.link.ack_state(),
                    self.link.version()
                ),
                c_link,
                "{what}: gps_link"
            );
            assert_eq!(self.link.timeouts(), c_timeouts, "{what}: timeouts");
            assert_eq!(events.solution, c_update != c_update_vor, "{what}: Lösung");
            assert_eq!(events.beep, c_beep && !c_beep_vor, "{what}: Ton");
            assert_eq!(events.led_toggle, c_led != c_led_vor, "{what}: LED");
            assert_eq!(
                self.link.sensor_present(),
                c_sensors & sensors::GPS != 0,
                "{what}: Sensor vorhanden"
            );
            assert_gps(&self.gps, &c_state, what);
            assert_home(self, what);
        }

        self.tone += u32::from(events.beep);
        if events.solution {
            self.letzte_loesung = ms;
        }
        if events.led_toggle {
            self.led_zeiten.push(ms);
        }
        self.pending = (baud_start, r_tx.clone());
        (events, r_tx, c_tx)
    }

    /// Startpunkt neu setzen auf beiden Seiten (wie tryArm oder Kreiselausgleich)
    fn reset_home_beide(&mut self, what: &str) {
        self.fc.call("GPS_reset_home_position");
        let c_tx = self.fc.serial_tx(PORT);
        self.link
            .reset_home(&self.gps_cfg, self.min_sats, &mut self.gps, &mut self.port);
        let r_tx = std::mem::take(&mut self.port.tx);
        assert_bytes(&r_tx, &c_tx, &format!("{what}: Bytes beim Startpunkt"));
        assert_home(self, what);
    }

    /// Läuft, bis der Zustand `ziel` erreicht ist; höchstens `cap` Schritte
    fn bis_zustand(&mut self, ziel: u8, cap: u32, what: &str) {
        for schritt in 0..cap {
            if self.link.state() == ziel {
                return;
            }
            self.step(&format!("{what} Schritt {schritt}"));
        }
        panic!(
            "{what}: Zustand {ziel} nach {cap} Schritten nicht erreicht (ist {})",
            self.link.state()
        );
    }
}

/// Vergleicht die Felder, die C in `gpsSol` und den zugehörigen globalen Variablen
/// hält. Startpunkt und Entfernungen stehen in C in eigenen globalen Variablen
/// und werden in `assert_home` geprüft.
fn assert_gps(rust: &GpsState, c_state: &GpsState, what: &str) {
    let (r, c) = (&rust.data, &c_state.data);
    assert_eq!(
        (r.lat, r.lon, r.alt_cm),
        (c.lat, c.lon, c.alt_cm),
        "{what}: Position"
    );
    assert_eq!(
        (r.h_acc, r.v_acc, r.s_acc, r.head_acc),
        (c.h_acc, c.v_acc, c.s_acc, c.head_acc),
        "{what}: Genauigkeit"
    );
    assert_eq!(r.time, c.time, "{what}: Zeit der Lösung");
    assert_eq!(
        (r.pdop, r.hdop, r.vdop),
        (c.pdop, c.hdop, c.vdop),
        "{what}: DOP"
    );
    assert_eq!(r.velocity, c.velocity, "{what}: Geschwindigkeit");
    assert_eq!(
        (r.speed_3d, r.ground_speed, r.ground_course),
        (c.speed_3d, c.ground_speed, c.ground_course),
        "{what}: Tempo und Kurs"
    );
    assert_eq!(r.num_sat, c.num_sat, "{what}: Satellitenzahl");
    assert_eq!(
        (
            r.year,
            r.month,
            r.day,
            r.hour,
            r.min,
            r.sec,
            r.millis,
            r.date_valid
        ),
        (
            c.year,
            c.month,
            c.day,
            c.hour,
            c.min,
            c.sec,
            c.millis,
            c.date_valid
        ),
        "{what}: Datum und Uhrzeit"
    );
    assert_eq!(
        rust.nav_interval_ms, c_state.nav_interval_ms,
        "{what}: Abstand"
    );
    assert_eq!(
        rust.last_nav_ts, c_state.last_nav_ts,
        "{what}: letzte Lösungszeit"
    );
    assert_eq!(
        (rust.fix, rust.fix_ever),
        (c_state.fix, c_state.fix_ever),
        "{what}: Fix"
    );
    assert_eq!(rust.sat_count, c_state.sat_count, "{what}: Kanalzahl");
    assert_eq!(rust.sats, c_state.sats, "{what}: Satellitenliste");
}

/// Startpunkt und Entfernungen gegen die globalen Variablen in C.
fn assert_home(rig: &Rig, what: &str) {
    let fc = &rig.fc;
    assert_eq!(
        [
            rig.gps.data.home_lat,
            rig.gps.data.home_lon,
            rig.gps.data.home_alt_cm
        ],
        fc.read::<[i32; 3]>("GPS_home_llh"),
        "{what}: Startpunkt"
    );
    assert_eq!(
        rig.gps.data.distance_to_home,
        fc.read::<u16>("GPS_distanceToHome"),
        "{what}: Entfernung in m"
    );
    assert_eq!(
        rig.gps.data.direction_to_home,
        fc.read::<i16>("GPS_directionToHome"),
        "{what}: Richtung"
    );
    assert_eq!(
        rig.link.home().distance_cm(),
        fc.read::<u32>("GPS_distanceToHomeCm"),
        "{what}: Entfernung in cm"
    );
    assert_eq!(
        rig.link.home().flown_cm(),
        fc.read::<u32>("GPS_distanceFlownInCm"),
        "{what}: geflogene Strecke"
    );
    assert_eq!(
        rig.link.home().stamp(),
        fc.read::<u16>("gps.c:currentGpsStamp"),
        "{what}: Stempel"
    );
    assert_eq!(
        rig.link.home().is_set(),
        fc.read::<u8>("stateFlags") & state_flag::GPS_FIX_HOME != 0,
        "{what}: Startpunkt gesetzt"
    );
}

/// Startzustand nach `Link::new` gegen C nach `gpsInit`
#[test]
fn startzustand_gegen_c() {
    for provider in [0u8, 1] {
        for gps_baud in [1u8, 4, 6, 0, 7] {
            let rig = Rig::new(
                provider,
                |g| g.gps_baud = gps_baud,
                Sim::ubx("000A0000", 9600, vec![Ack::Ja]),
            );
            // Baudrate nach gpsInitData: 1..6 stehen für 9600..230400, sonst 230400
            let erwartet = match gps_baud {
                1 => 9600,
                2 => 19200,
                3 => 38400,
                4 => 57600,
                5 => 115200,
                _ => 230400,
            };
            assert_eq!(
                rig.port.baud, erwartet,
                "provider {provider} gps_baud {gps_baud}"
            );
            assert_eq!(rig.link.state(), GPS_STATE_DETECT_BAUD);
        }
    }
}

/// Kein Empfänger über 90 s: die Baudrate wird gesucht, nach zwei ganzen Durchläufen
/// gebremst; beide Seiten bleiben dabei Schritt für Schritt gleich.
#[test]
fn ubx_ohne_empfaenger_90s() {
    let mut sim = Sim::ubx("000A0000", 57600, vec![Ack::Ja]);
    sim.stumm = true;
    let mut rig = Rig::new(1, |_| {}, sim);
    let mut bauds = std::collections::BTreeSet::new();
    for schritt in 0..9000 {
        rig.step(&format!("Schritt {schritt}"));
        bauds.insert(rig.port.baud);
    }
    assert_eq!(rig.link.state(), GPS_STATE_DETECT_BAUD, "nie verbunden");
    assert!(bauds.len() > 1, "Baudrate nie gewechselt: {bauds:?}");
    assert!(
        bauds.contains(&9600) && bauds.contains(&230400),
        "nicht alle Raten: {bauds:?}"
    );
}

/// UBX: Baureihen M6 bis M10, jede Anfangsbaudrate, `gps_baud`, `autoConfig` und alle
/// Einstellungen; Antworten mit ACK, NACK, verspätet oder gar nicht. Beide Seiten
/// bleiben je Aufruf gleich, bis der Empfänger konfiguriert ist und Lösungen schickt.
#[test]
fn ubx_verbindung_und_konfiguration_gegen_c() {
    let mut rng = Rng::new(1248);
    let hw = ["00040007", "00070000", "00080000", "00190000", "000A0000"]; // M6 bis M10
    let bauds = [230400u32, 115200, 57600, 38400, 19200, 9600];
    let scripts: [Vec<Ack>; 4] = [
        vec![Ack::Ja],
        vec![Ack::Ja, Ack::Nein],
        vec![Ack::Spaet(5), Ack::Nie, Ack::Ja],
        vec![Ack::Nein, Ack::Spaet(20), Ack::Ja, Ack::Nie],
    ];
    let wahl = |rng: &mut Rng, n: u32| (rng.next_u32() % n) as usize;
    let mut verbunden = 0;
    for run in 0..40 {
        let model = hw[wahl(&mut rng, hw.len() as u32)];
        let sim_baud = bauds[wahl(&mut rng, bauds.len() as u32)];
        let gps_baud = match wahl(&mut rng, 8) {
            6 => 0, // BAUD_AUTO: kein Eintrag, also 230400
            7 => 7, // ungültig: auch 230400
            i => i as u8 + 1,
        };
        let auto = (rng.next_u32() & 1) as u8;
        let script = scripts[wahl(&mut rng, scripts.len() as u32)].clone();
        let sbas = (rng.next_u32() % 6) as u8;
        let galileo = (rng.next_u32() & 1) as u8;
        let ana = (rng.next_u32() & 1) as u8;
        let utc = (rng.next_u32() % 5) as u8;
        let rate = (1 + rng.next_u32() % 20) as u8;
        let integrity = (rng.next_u32() & 1) as u8;
        let acquire = (rng.next_u32() % 8) as u8;
        let flight = (rng.next_u32() % 8) as u8;
        let what = format!("Lauf {run} (M{model} sim {sim_baud} gps_baud {gps_baud} auto {auto})");
        let mut rig = Rig::new(
            1,
            |g| {
                g.gps_baud = gps_baud;
                g.autoConfig = auto;
                g.sbasMode = sbas;
                g.gps_ublox_use_galileo = galileo;
                g.gps_ublox_enable_ana = ana;
                g.gps_ublox_utc_standard = utc;
                g.gps_update_rate_hz = rate;
                g.sbas_integrity = integrity;
                g.gps_ublox_acquire_model = acquire;
                g.gps_ublox_flight_model = flight;
            },
            Sim::ubx(model, sim_baud, script).mit_nav(),
        );
        rig.bis_zustand(GPS_STATE_RECEIVING_DATA, 6000, &what);
        verbunden += 1;
        // Lösungen mit Fix und Flugmodell
        for schritt in 0..40 {
            rig.step(&format!("{what} Lösung {schritt}"));
        }
        assert!(rig.gps.fix, "{what}: kein Fix nach der Konfiguration");
        assert!(rig.link.sensor_present(), "{what}: Sensor fehlt");
    }
    assert_eq!(verbunden, 40);
}

/// Fix kommt und geht, die Verbindung bricht ab; nach C-FIX(F-070) setzt Rust Version
/// und Flugmodell zurück (C von Hand nachgezogen), und ein mit 9600 Baud neu
/// startendes Modul wird wiedergefunden.
#[test]
fn ubx_abbruch_und_neustart_f070() {
    let mut rig = Rig::new(
        1,
        |g| g.gps_baud = 4,
        Sim::ubx("000A0000", 57600, vec![Ack::Ja]).mit_nav(),
    );
    rig.bis_zustand(GPS_STATE_RECEIVING_DATA, 6000, "Verbindung");
    for schritt in 0..20 {
        rig.step(&format!("Fix {schritt}"));
    }
    assert!(rig.gps.fix, "kein Fix");
    // Fix geht weg
    rig.sim.fix = false;
    for schritt in 0..20 {
        rig.step(&format!("kein Fix {schritt}"));
    }
    assert!(!rig.gps.fix, "Fix bleibt");
    // Verbindung bricht ab: Modul stumm, nach 2500 ms seit der letzten Lösung
    // folgt LOST_COMMUNICATION. Die letzte Lösung kann bis zu 100 ms vor der
    // Stille liegen (Takt des Empfängers), darum zählt der Rig sie mit.
    rig.sim.stumm = true;
    rig.sim.nav = false;
    for schritt in 0..400 {
        rig.step(&format!("Abbruch {schritt}"));
        if rig.link.state() == GPS_STATE_LOST_COMMUNICATION {
            break;
        }
    }
    assert_eq!(
        rig.link.state(),
        GPS_STATE_LOST_COMMUNICATION,
        "kein Abbruch nach 4 s"
    );
    let abstand = rig.ms - rig.letzte_loesung;
    assert!(
        (2501..=2520).contains(&abstand),
        "Timeout nach {abstand} ms statt 2500"
    );
    // Der Schritt LOST -> DETECT_BAUD: Rust setzt Version und Flugmodell zurück
    // (C-FIX(F-070)), C nicht; der Schritt wird darum nicht verglichen.
    rig.step_roh("Abbruch nach DETECT_BAUD");
    assert_eq!(rig.link.state(), GPS_STATE_DETECT_BAUD);
    assert_eq!(
        rig.link.version(),
        UBX_VERSION_UNDEF,
        "F-070: Version zurückgesetzt"
    );
    // C von Hand auf denselben Stand bringen (src/main/io/gps.c:1623)
    unsafe {
        rig.fc.addr("gpsData").cast::<u8>().add(44).write(0u8); // platformVersion
        rig.fc.addr("gpsData").cast::<u8>().add(37).write(0u8); // ubloxUsingFlightModel
    }
    // Modul startet mit 9600 Baud neu und wird wiedergefunden
    rig.sim.stumm = false;
    rig.sim.baud = 9600;
    rig.sim.fix = true;
    rig.sim.nav = true;
    rig.bis_zustand(GPS_STATE_RECEIVING_DATA, 6000, "Neustart");
    for schritt in 0..20 {
        rig.step(&format!("wieder da {schritt}"));
    }
    assert!(rig.gps.fix, "kein Fix nach dem Neustart");
    assert_eq!(rig.link.version(), UBX_VERSION_M10);
}

/// NMEA: ohne und mit einem Befehl gleich wie C; die Konfiguration folgt dem
/// 500-ms-Takt, die Lösungen werden währenddessen schon gelesen.
#[test]
fn nmea_ohne_und_mit_einem_befehl_gegen_c() {
    let saetze = [
        "GNGGA,120001.20,4703.12345,N,00718.54321,E,1,12,0.8,545.4,M,46.9,M,,",
        "GNRMC,120001.20,A,4703.12345,N,00718.54321,E,19.4,84.4,301226,,,A",
        "GNGSA,A,3,01,02,03,04,05,06,07,08,09,10,11,12,1.50,0.80,1.20",
    ];
    for befehl in [None, Some(&b"$PUBX,40,GSV,0,0,0,0*59"[..])] {
        let mut rig = Rig::new(
            0,
            |g| {
                if let Some(b) = befehl {
                    g.nmeaCustomCommands[..b.len()].copy_from_slice(b);
                }
            },
            Sim::nmea(57600, &saetze),
        );
        let what = format!("NMEA Befehl {befehl:?}");
        for schritt in 0..2000 {
            rig.step(&format!("{what} Schritt {schritt}"));
        }
        assert_eq!(rig.link.state(), GPS_STATE_RECEIVING_DATA, "{what}");
        assert!(rig.gps.fix, "{what}: kein Fix");
        assert!(rig.link.sensor_present(), "{what}: Sensor fehlt");
        // C-COMPAT: bei autoConfig und Fix geht die Flugmodell-Meldung auch an
        // den NMEA-Empfänger (einmal, als UBX NAV5)
        assert!(rig.gps.data.num_sat > 0, "{what}: keine Satelliten");
    }
}

/// C-FIX(F-069): bei drei Befehlen sendet Rust alle, einen je 500 ms, erst danach
/// folgt RECEIVING_DATA. C sendet nur den ersten (src/main/io/gps.c:1030).
#[test]
fn nmea_drei_befehle_f069() {
    // Rust allein: alle drei Befehle im 500-ms-Takt
    let test_cfg = bf_oracle_fc::flight::test_config();
    let mut cfg = *test_cfg.get::<GpsConfig>();
    let befehle = b"AAA BBB CCC";
    cfg.nmeaCustomCommands[..befehle.len()].copy_from_slice(befehle);
    cfg.provider = GPS_NMEA;
    let mut port = TestPort::default();
    let mut link = Link::new(&cfg, 0, &mut port);
    let mut gps = GpsState::new();
    let mut gesendet: Vec<(u32, Vec<u8>)> = Vec::new();
    for ms in (10..=3000).step_by(10) {
        let input = Input {
            now_ms: ms,
            now_us: ms * 1000,
            armed: false,
            min_sats: 8,
            rx: &[],
        };
        link.update(&input, &cfg, &mut gps, &mut port);
        let tx = std::mem::take(&mut port.tx);
        if !tx.is_empty() {
            gesendet.push((ms, tx));
        }
    }
    let zeiten: Vec<u32> = gesendet.iter().map(|(ms, _)| *ms).collect();
    let bytes: Vec<u8> = gesendet
        .iter()
        .flat_map(|(_, tx)| tx.iter().copied())
        .collect();
    assert_eq!(bytes, b"AAA\r\nBBB\r\nCCC\r\n", "alle Befehle");
    assert_eq!(gesendet.len(), 3, "drei Sendetermine: {zeiten:?}");
    // Ein Befehl je 500 ms, erst danach RECEIVING_DATA
    assert_eq!(zeiten[1] - zeiten[0], 500, "Abstand 1: {zeiten:?}");
    assert_eq!(zeiten[2] - zeiten[1], 500, "Abstand 2: {zeiten:?}");
    assert_eq!(link.state(), GPS_STATE_RECEIVING_DATA);
    // C zum Vergleich: nur der erste Befehl, dann sofort RECEIVING_DATA
    let (fc, _) = boot_gps(0, |g| {
        g.nmeaCustomCommands[..befehle.len()].copy_from_slice(befehle);
    });
    let start = (fc.time() / 1000) as u32;
    let mut c_gesendet = Vec::new();
    for schritt in 0..300 {
        c_gesendet.extend(gps_task(&fc, start + 10 + schritt * 10, &[]));
    }
    assert_eq!(
        c_gesendet, b"AAA\r\n",
        "C sendet nur den ersten Befehl (F-069)"
    );
    assert_eq!(
        gps_link(&fc).0,
        GPS_STATE_RECEIVING_DATA,
        "C ist schon beim Empfangen"
    );
}

/// Scharf und unscharf, Startpunkt neu setzen, Ton genau einmal, LED höchstens
/// alle 150 ms. Unscharf bleibt der Startpunkt nur mit `gps_set_home_point_once`.
#[test]
fn scharf_unscharf_startpunkt_ton_und_led() {
    for once in [0, 1] {
        scharf_unscharf(once);
    }
}

fn scharf_unscharf(once: u8) {
    let mut rig = Rig::new(
        1,
        |g| g.gps_set_home_point_once = once,
        Sim::ubx("000A0000", 57600, vec![Ack::Ja]).mit_nav(),
    );
    rig.bis_zustand(GPS_STATE_RECEIVING_DATA, 6000, "Verbindung");
    // Unscharf mit Fix: Ton und LED
    for schritt in 0..100 {
        rig.step(&format!("unscharf {schritt}"));
    }
    assert!(rig.gps.fix, "kein Fix");
    // Scharf schalten und Startpunkt setzen (wie tryArm)
    rig.armed = true;
    rig.reset_home_beide("scharf");
    assert!(rig.link.home().is_set(), "Startpunkt nicht gesetzt");
    for schritt in 0..50 {
        rig.step(&format!("scharf {schritt}"));
    }
    rig.armed = false;
    for schritt in 0..50 {
        rig.step(&format!("wieder unscharf {schritt}"));
    }
    assert_eq!(rig.link.home().is_set(), once == 1, "Startpunkt unscharf");
    // Nochmal scharf an anderer Stelle: nur bei once = 0 neu gesetzt
    rig.armed = true;
    rig.sim.lat += 20_000;
    for schritt in 0..20 {
        rig.step(&format!("verschoben {schritt}"));
    }
    let vorher = rig.gps.data.home_lat;
    rig.reset_home_beide("nochmal scharf");
    assert_eq!(
        rig.gps.data.home_lat != vorher,
        once == 0,
        "neuer Startpunkt"
    );
    for schritt in 0..20 {
        rig.step(&format!("scharf 2 {schritt}"));
    }
    // Ton genau einmal über den ganzen Lauf, LED höchstens alle 150 ms
    assert_eq!(rig.tone, 1, "Ton nicht genau einmal");
    assert!(!rig.led_zeiten.is_empty(), "nie eine LED gewechselt");
    for fenster in rig.led_zeiten.windows(2) {
        assert!(
            fenster[1] - fenster[0] >= 150,
            "LED zu schnell: {:?}",
            rig.led_zeiten
        );
    }
}

/// Die Uhrzeit aus einer Meldung mit gültigem Datum kommt im Event an; C stellt
/// die Uhr im selben Schritt zum ersten Mal, solange sie noch nicht steht.
#[test]
fn uhrzeit_im_event() {
    let mut rig = Rig::mit_uhr(
        1,
        |g| g.gps_baud = 4,
        Sim::ubx("000A0000", 57600, vec![Ack::Ja]).mit_nav(),
        false,
    );
    assert_eq!(rig.fc.read::<i64>("time.c:started"), 0, "C-Uhr steht schon");
    let mut gesehen = None;
    let mut c_gestellt = false;
    for schritt in 0..6000 {
        let started_vor = rig.fc.read::<i64>("time.c:started");
        let events = rig.step(&format!("Uhr {schritt}"));
        let started = rig.fc.read::<i64>("time.c:started");
        if started_vor == 0 && started != 0 {
            // C stellt die Uhr zum ersten Mal: im selben Schritt meldet Rust sie
            assert!(
                events.time.is_some(),
                "C stellt die Uhr, Rust meldet nichts"
            );
            gesehen = events.time;
            c_gestellt = true;
            break;
        }
        assert!(
            !(events.time.is_some() && started_vor == 0),
            "Rust meldet eine Uhrzeit, C stellt die Uhr nicht"
        );
    }
    assert!(c_gestellt, "C hat die Uhr nie gestellt");
    // NAV-PVT meldet den 30.12.2026, 12:00:01.000
    assert_eq!(
        gesehen,
        Some(DateTime {
            year: 2026,
            month: 12,
            day: 30,
            hour: 12,
            min: 0,
            sec: 1,
            millis: 0,
        }),
        "Uhrzeit im Event"
    );
}
