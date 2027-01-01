// SPDX-License-Identifier: GPL-3.0-or-later
//! Vergleicht die Reglertelemetrie (KISS) mit dem C-Original: 20000 Aufrufe alle
//! 10 ms mit gestörten Rahmen für 1, 4 und 8 Motoren, dazu Prüfsumme, Layout,
//! Alter, Wartezeit und der Überlauf der Uhr (F-087).

use bf_config::gen_pg::{EscSensorConfig, FeatureConfig};
use bf_io::data::EscReading;
use bf_io::esc_sensor::{EscSensor, BAUD};
use bf_oracle::Rng;
use bf_oracle_fc::{flight::test_config, Fc};

/// UART2 (Kennung 52), an `Fc::serial_rx` und `Fc::uart_settings` Nummer 1.
const ESC_UART: i8 = 52;
const ESC_PORT: i32 = 1;
/// C: `FEATURE_ESC_SENSOR` (src/main/config/feature.h:71)
const FEATURE_ESC_SENSOR: u32 = 1 << 27;
/// C: `ESC_SENSOR_COMBINED` (src/main/sensors/esc_sensor.h:51)
const COMBINED: u8 = 255;
/// C: `escSensorTriggerState_t` (src/main/sensors/esc_sensor.c:107)
const TRIGGER_READY: u8 = 1;
const TRIGGER_PENDING: u8 = 2;
/// C: `DEBUG_ESC_SENSOR` (src/main/build/debug.h:120); nur dann zählt C die Fehler.
const DEBUG_ESC_SENSOR: u8 = 8;
/// C: `MODE_RX` (src/main/drivers/serial.h:31), `SERIAL_NOT_INVERTED` (ebd. 37)
const MODE_RX: u32 = 1;
const SERIAL_NOT_INVERTED: u32 = 0;

/// `escSensorData_t` aus C: Alter, Temperatur, Spannung, Strom, Ladung,
/// Drehzahl, zwei Füllbytes. C: src/main/sensors/esc_sensor.h:36
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct CReading {
    data_age: u8,
    temperature: u8,
    voltage: u16,
    current: i32,
    consumption: i32,
    rpm: i16,
    pad: [u8; 2],
}

/// Die Felder eines C-`escSensorData_t` als Tupel, zum Vergleich mit Rust.
fn c_fields(r: &CReading) -> (u8, u8, u16, i32, i32, i16, [u8; 2]) {
    (
        r.data_age,
        r.temperature,
        r.voltage,
        r.current,
        r.consumption,
        r.rpm,
        r.pad,
    )
}

/// Dieselben Felder eines Rust-`EscReading`.
fn reading_fields(r: &EscReading) -> (u8, u8, u16, i32, i32, i16, [u8; 2]) {
    (
        r.data_age,
        r.temperature,
        r.voltage,
        r.current,
        r.consumption,
        r.rpm,
        r._pad,
    )
}

/// Startet C mit der Reglertelemetrie an UART2 und `motor_count` Motoren.
/// Mit `feature` ist `FEATURE_ESC_SENSOR` schon beim Start eingeschaltet, dann
/// öffnet C die Schnittstelle in `escSensorInit` (src/main/fc/init.c:830).
fn boot_esc(motor_count: u8, feature: bool) -> Fc {
    let mut cfg = test_config();
    if feature {
        cfg.get_mut::<FeatureConfig>().enabledFeatures |= FEATURE_ESC_SENSOR;
    }
    cfg.get_mut::<EscSensorConfig>().esc_sensor_uart = ESC_UART;
    let fc = Fc::full();
    fc.boot(&cfg);
    fc.set_field("mixerRuntime.motorCount", f64::from(motor_count));
    fc.call("motorEnable");
    if feature {
        assert_eq!(
            fc.uart_settings(ESC_PORT),
            Some((BAUD, MODE_RX, SERIAL_NOT_INVERTED)),
            "C hat UART2 nicht mit der KISS-Baudrate geöffnet"
        );
    }
    fc
}

/// Die C-Funktionen, die der Test immer wieder aufruft.
struct CSide {
    process: extern "C" fn(u32),
    get: extern "C" fn(u8) -> *mut CReading,
}

impl CSide {
    fn new(fc: &Fc) -> Self {
        Self {
            // SAFETY: `void escSensorProcess(timeUs_t)` und
            // `escSensorData_t *getEscSensorData(uint8_t)`, src/main/sensors/esc_sensor.c
            process: unsafe { fc.func("escSensorProcess") },
            get: unsafe { fc.func("getEscSensorData") },
        }
    }
}

/// Ein KISS-Rahmen mit zufälligem Inhalt; `ok` bestimmt die Prüfsumme.
fn frame(rng: &mut Rng, ok: bool) -> [u8; 10] {
    let mut f = [0u8; 10];
    rng.bytes(&mut f[..9]);
    let crc = bf_common::crc::crc8_update(0, &f[..9], 0x07);
    f[9] = if ok { crc } else { crc ^ 0xFF };
    f
}

/// Gibt Bytes auf beiden Seiten aus: bei C über die Schnittstelle (der
/// Interrupt ruft `escSensorDataReceive`), bei Rust über `receive`.
fn feed(fc: &Fc, esc: &mut EscSensor, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    assert!(fc.serial_rx(ESC_PORT, bytes), "UART2 ist nicht offen");
    for &b in bytes {
        esc.receive(b);
    }
}

/// Vergleicht alle Messwerte, `combined` und die Fehlerzähler beider Seiten.
fn compare(
    fc: &Fc,
    esc: &EscSensor,
    motor_count: u8,
    get: extern "C" fn(u8) -> *mut CReading,
    what: &str,
) {
    let c_motors: [CReading; 8] = fc.read("esc_sensor.c:escSensorData");
    for (i, c) in c_motors.iter().enumerate() {
        assert_eq!(
            reading_fields(&esc.reading(i as u8)),
            c_fields(c),
            "{what}: Regler {i}"
        );
    }
    let p = get(COMBINED);
    assert!(!p.is_null(), "{what}: C liefert NULL für combined");
    // SAFETY: Zeiger aus C auf ein `escSensorData_t`; der Aufruf hat den
    // zusammengefassten Wert frisch gerechnet, soweit sich etwas geändert hat.
    let c = unsafe { p.read_unaligned() };
    assert_eq!(
        reading_fields(&esc.combined(motor_count)),
        c_fields(&c),
        "{what}: combined"
    );
    assert_eq!(
        esc.timeouts(),
        fc.read::<u16>("esc_sensor.c:totalTimeoutCount"),
        "{what}: Timeouts"
    );
    assert_eq!(
        esc.crc_errors(),
        fc.read::<u16>("esc_sensor.c:totalCrcErrorCount"),
        "{what}: CRC-Fehler"
    );
}

/// Ein Aufruf auf beiden Seiten zur Zeit `t` (Motoren an); vergleicht den
/// angefragten Regler und danach alle Messwerte. Liefert Rusts Anfrage.
fn step(
    fc: &Fc,
    c: &CSide,
    esc: &mut EscSensor,
    t: u32,
    motor_count: u8,
    what: &str,
) -> Option<u8> {
    let state: u8 = fc.read("esc_sensor.c:escSensorTriggerState");
    let motor: u8 = fc.read("esc_sensor.c:escSensorMotor");
    fc.set_time(u64::from(t));
    (c.process)(t);
    let requested = esc.process(t, true, motor_count);
    // C fragt genau dann an, wenn der Ablauf vorher bereit war.
    assert_eq!(
        requested,
        (state == TRIGGER_READY).then_some(motor),
        "{what}: abgefragter Regler"
    );
    if let Some(m) = requested {
        assert_eq!(
            fc.read::<u8>("esc_sensor.c:escSensorMotor"),
            m,
            "{what}: C hat einen anderen Regler angefragt"
        );
    }
    compare(fc, esc, motor_count, c.get, what);
    requested
}

/// 20000 Aufrufe alle 10 ms mit gestörten Rahmen gegen `esc_sensor.c`.
#[test]
fn matches_c_over_disturbed_frames() {
    for motor_count in [1u8, 4, 8] {
        let fc = boot_esc(motor_count, true);
        // Nur bei diesem Debug-Modus zählt C die Fehlerzähler mit (DEBUG_SET
        // wertet den Zähler sonst nicht aus); Rust zählt immer.
        fc.write("debugMode", DEBUG_ESC_SENSOR);
        let c = CSide::new(&fc);
        let mut esc = EscSensor::new();
        let mut rng = Rng::new(0x5EED + u32::from(motor_count));
        let mut t = 6_000_000u32;
        for call in 0..20_000u32 {
            // Vor dem Aufruf kommt eine Antwort auf die offene Anfrage,
            // eine Störung oder nichts.
            let open = fc.read::<u8>("esc_sensor.c:escSensorTriggerState") == TRIGGER_PENDING;
            let mut bytes = Vec::new();
            if open {
                match rng.next_u32() % 6 {
                    0..=2 => {}                                // keine Antwort
                    3 => bytes.extend(frame(&mut rng, true)),  // ganzer Rahmen
                    4 => bytes.extend(frame(&mut rng, false)), // falsche Prüfsumme
                    _ => {
                        // zu wenige oder zu viele Bytes
                        if rng.next_u32().is_multiple_of(2) {
                            let n = 1 + (rng.next_u32() % 9) as usize; // 1..=9
                            let mut b = vec![0u8; n];
                            rng.bytes(&mut b);
                            bytes.extend(b);
                        } else {
                            let ok = rng.next_u32().is_multiple_of(2);
                            bytes.extend(frame(&mut rng, ok));
                            let n = 1 + (rng.next_u32() % 5) as usize; // 1..=5 überzählige
                            let mut b = vec![0u8; n];
                            rng.bytes(&mut b);
                            bytes.extend(b);
                        }
                    }
                }
            } else if rng.next_u32().is_multiple_of(8) {
                // verirrte Bytes ohne offene Anfrage; beide Seiten verwerfen sie
                let n = 1 + (rng.next_u32() % 12) as usize;
                let mut b = vec![0u8; n];
                rng.bytes(&mut b);
                bytes.extend(b);
            }
            feed(&fc, &mut esc, &bytes);
            let what = format!("Motorenzahl {motor_count}, Aufruf {call}");
            step(&fc, &c, &mut esc, t, motor_count, &what);
            t += 10_000;
        }
        // Die Störungen müssen wirklich vorgekommen sein.
        assert!(
            esc.crc_errors() > 100,
            "Motorenzahl {motor_count}: CRC-Fehler"
        );
        assert!(esc.timeouts() > 10, "Motorenzahl {motor_count}: Timeouts");
    }
}

/// Die Prüfsumme stimmt mit `calculateCrc8` aus C überein.
#[test]
fn crc_matches_calculate_crc8() {
    let fc = Fc::full();
    // SAFETY: `uint8_t calculateCrc8(const uint8_t *Buf, const uint8_t BufLen)`,
    // src/main/sensors/esc_sensor.c:285; der Puffer lebt während des Aufrufs.
    let calculate = unsafe { fc.func::<extern "C" fn(*const u8, u8) -> u8>("calculateCrc8") };
    let mut rng = Rng::new(3);
    for len in 0..=20u8 {
        for _ in 0..50 {
            let mut buf = vec![0u8; len as usize];
            rng.bytes(&mut buf);
            assert_eq!(
                bf_common::crc::crc8_update(0, &buf, 0x07),
                calculate(buf.as_ptr(), len),
                "Länge {len}, Puffer {buf:02x?}"
            );
        }
    }
}

/// Layout der C-Daten, das Feature-Bit und der Startzustand.
#[test]
fn c_layout_and_feature_flag() {
    assert_eq!(size_of::<CReading>(), 16);
    // Ohne `FEATURE_ESC_SENSOR` liefert `getEscSensorData` NULL
    // (Bit 27 von `runtimeFeatureMask`).
    let fc = boot_esc(4, false);
    // SAFETY: `escSensorData_t *getEscSensorData(uint8_t)`
    let get = unsafe { fc.func::<extern "C" fn(u8) -> *mut CReading>("getEscSensorData") };
    assert!(get(0).is_null());
    assert!(get(COMBINED).is_null());
    assert_eq!(
        fc.read::<u32>("feature.c:runtimeFeatureMask") & FEATURE_ESC_SENSOR,
        0
    );
    // SAFETY: `void featureEnableImmediate(uint32_t)`, src/main/config/feature.c
    unsafe { fc.func::<extern "C" fn(u32)>("featureEnableImmediate")(FEATURE_ESC_SENSOR) };
    assert_eq!(
        fc.read::<u32>("feature.c:runtimeFeatureMask") & FEATURE_ESC_SENSOR,
        FEATURE_ESC_SENSOR
    );
    let (a, b) = (get(0), get(1));
    assert!(!a.is_null() && !b.is_null());
    // Der Abstand zweier Regler belegt die Grösse von `escSensorData_t`.
    assert_eq!(b as usize - a as usize, size_of::<CReading>());
    let raw: [CReading; 8] = fc.read("esc_sensor.c:escSensorData");
    // SAFETY: `a` zeigt auf das erste Element desselben Arrays.
    assert_eq!(unsafe { a.read_unaligned() }, raw[0]);
    // Mit dem Feature beim Start öffnet C die Schnittstelle und macht alle
    // Regler ungültig, wie `EscSensor::new`.
    let fc = boot_esc(4, true);
    let raw: [CReading; 8] = fc.read("esc_sensor.c:escSensorData");
    let esc = EscSensor::new();
    for (i, r) in raw.iter().enumerate() {
        assert_eq!(r.data_age, EscReading::INVALID, "Regler {i} nach dem Start");
        assert_eq!(
            reading_fields(&esc.reading(i as u8)),
            c_fields(r),
            "Regler {i}"
        );
    }
}

/// Die Wartezeit nach einer Anfrage endet genau bei 100 ms: bei 99 ms wird
/// noch gewartet, bei 100 und 101 ms ist sie zu Ende.
#[test]
fn request_timeout_at_99_100_101_ms() {
    let fc = boot_esc(1, true);
    fc.write("debugMode", DEBUG_ESC_SENSOR);
    let c = CSide::new(&fc);
    let mut esc = EscSensor::new();
    let mut rng = Rng::new(11);
    let mut t = 6_000_000u32;
    assert_eq!(step(&fc, &c, &mut esc, t, 1, "Start"), None);
    t += 10_000;
    assert_eq!(step(&fc, &c, &mut esc, t, 1, "Anfrage"), Some(0));
    // Eine gültige Antwort, damit das Alter bei 0 steht.
    feed(&fc, &mut esc, &frame(&mut rng, true));
    t += 10_000;
    assert_eq!(step(&fc, &c, &mut esc, t, 1, "Antwort"), None);
    assert_eq!(esc.reading(0).data_age, 0);
    // Neue Anfrage ohne Antwort.
    t += 10_000;
    assert_eq!(step(&fc, &c, &mut esc, t, 1, "Anfrage 2"), Some(0));
    let start = t;
    // 99 ms nach der Anfrage: es wird noch gewartet.
    assert_eq!(step(&fc, &c, &mut esc, start + 99_000, 1, "99 ms"), None);
    assert_eq!(
        esc.reading(0).data_age,
        0,
        "99 ms: noch keine Zeitüberschreitung"
    );
    assert_eq!(esc.timeouts(), 0);
    // 100 ms: die Wartezeit ist zu Ende.
    assert_eq!(step(&fc, &c, &mut esc, start + 100_000, 1, "100 ms"), None);
    assert_eq!(esc.reading(0).data_age, 1, "100 ms: Zeitüberschreitung");
    assert_eq!(esc.timeouts(), 1);
    // Die nächste Anfrage kommt beim nächsten Aufruf.
    let next = start + 110_000;
    assert_eq!(step(&fc, &c, &mut esc, next, 1, "danach"), Some(0));
    // 101 ms: auch ein später Aufruf holt die Zeitüberschreitung nach.
    assert_eq!(step(&fc, &c, &mut esc, next + 101_000, 1, "101 ms"), None);
    assert_eq!(esc.reading(0).data_age, 2, "101 ms: Zeitüberschreitung");
    assert_eq!(esc.timeouts(), 2);
}

/// 300 Fehler in Folge: Das Alter steigt bis 255 und bleibt dort.
#[test]
fn data_age_caps_at_invalid() {
    let fc = boot_esc(1, true);
    fc.write("debugMode", DEBUG_ESC_SENSOR);
    let c = CSide::new(&fc);
    let mut esc = EscSensor::new();
    let mut rng = Rng::new(9);
    let mut t = 6_000_000u32;
    assert_eq!(step(&fc, &c, &mut esc, t, 1, "Start"), None);
    t += 10_000;
    assert_eq!(step(&fc, &c, &mut esc, t, 1, "Anfrage"), Some(0));
    feed(&fc, &mut esc, &frame(&mut rng, true));
    t += 10_000;
    assert_eq!(step(&fc, &c, &mut esc, t, 1, "Antwort"), None);
    assert_eq!(esc.reading(0).data_age, 0);
    for n in 1..=300u32 {
        t += 10_000;
        assert_eq!(
            step(&fc, &c, &mut esc, t, 1, "Anfrage"),
            Some(0),
            "Runde {n}"
        );
        feed(&fc, &mut esc, &frame(&mut rng, false));
        t += 10_000;
        assert_eq!(step(&fc, &c, &mut esc, t, 1, "Fehler"), None, "Runde {n}");
        assert_eq!(
            esc.reading(0).data_age,
            n.min(255) as u8,
            "Runde {n}: Alter"
        );
    }
    assert_eq!(esc.crc_errors(), 300);
    assert_eq!(esc.timeouts(), 0);
}

/// F-087: Läuft die Uhr über, während ein Regler nicht antwortet, fragt Rust
/// weiter ab. C bleibt stehen (siehe `esc_sensor_hangs_when_the_clock_wraps`
/// in tests/c_side.rs); Rust fragt spätestens 110 ms nach der Anfrage den
/// nächsten Regler an.
#[test]
fn clock_wrap_keeps_polling() {
    let mut esc = EscSensor::new();
    assert_eq!(esc.process(6_000_000, true, 4), None); // Startwartezeit vorbei
    let start = u32::MAX - 20_000; // Anfrage 20 ms vor dem Überlauf
    assert_eq!(esc.process(start, true, 4), Some(0));
    // Alle 10 ms aufrufen: nach 100 ms ist die Wartezeit zu Ende (C-FIX(F-087)).
    for k in 1..=10u32 {
        let t = start.wrapping_add(k * 10_000);
        assert_eq!(esc.process(t, true, 4), None, "Aufruf nach {} ms", k * 10);
    }
    assert_eq!(esc.timeouts(), 1, "nach 100 ms ist die Wartezeit zu Ende");
    // Beim nächsten Aufruf, 110 ms nach der Anfrage, kommt der nächste Regler dran.
    assert_eq!(
        esc.process(start.wrapping_add(110_000), true, 4),
        Some(1),
        "nächster Regler nach spätestens 110 ms"
    );
}

/// Solange die Motoren aus sind (C: `motorIsEnabled`), geschieht nichts.
#[test]
fn disabled_motors_do_nothing() {
    let fc = boot_esc(4, true);
    fc.write("debugMode", DEBUG_ESC_SENSOR);
    let c = CSide::new(&fc);
    let mut esc = EscSensor::new();
    fc.call("motorDisable");
    let mut t = 6_000_000u32;
    for call in 0..10u32 {
        t += 10_000;
        fc.set_time(u64::from(t));
        (c.process)(t);
        assert_eq!(esc.process(t, false, 4), None, "Aufruf {call}");
    }
    compare(&fc, &esc, 4, c.get, "Motoren aus");
    assert_eq!(esc.timeouts(), 0);
    assert_eq!(esc.crc_errors(), 0);
    for i in 0..8u8 {
        assert_eq!(esc.reading(i).data_age, EscReading::INVALID);
    }
    // Wieder an: der Ablauf startet wie bei C von vorn.
    fc.call("motorEnable");
    assert_eq!(step(&fc, &c, &mut esc, t + 10_000, 4, "wieder an"), None);
    assert_eq!(step(&fc, &c, &mut esc, t + 20_000, 4, "Anfrage"), Some(0));
}

/// `motor_count` 0: `combined` liefert lauter Null und `process` fragt
/// niemanden ab (C teilt dort durch 0); Werte über 8 werden auf 8 begrenzt.
#[test]
fn motor_count_zero_and_clamped() {
    let mut esc = EscSensor::new();
    assert_eq!(esc.combined(0), EscReading::default());
    assert_eq!(esc.combined(200), esc.combined(8));
    // Bei 0 Motoren friert der Ablauf ein.
    assert_eq!(esc.process(6_000_000, true, 0), None);
    assert_eq!(esc.process(6_010_000, true, 0), None);
    assert_eq!(
        esc.process(6_020_000, true, 4),
        None,
        "Startwartezeit erst jetzt vorbei"
    );
    assert_eq!(esc.process(6_030_000, true, 4), Some(0));
    // Über 8 hinaus wird auf 8 begrenzt: nach Regler 7 kommt Regler 0.
    let mut esc = EscSensor::new();
    let mut rng = Rng::new(5);
    assert_eq!(esc.process(6_000_000, true, 200), None);
    let mut t = 6_010_000u32;
    for want in [0u8, 1, 2, 3, 4, 5, 6, 7, 0, 1] {
        assert_eq!(esc.process(t, true, 200), Some(want), "Anfrage bei {t}");
        for b in frame(&mut rng, true) {
            esc.receive(b);
        }
        t += 10_000;
        assert_eq!(esc.process(t, true, 200), None, "Auswertung bei {t}");
        t += 10_000;
    }
}

/// Vor der ersten Anfrage sind Puffer und Länge 0: `receive` verwirft alles.
#[test]
fn receive_before_first_request_discards() {
    let mut esc = EscSensor::new();
    let mut rng = Rng::new(2);
    // 15 Bytes vor der ersten Anfrage; ein Puffer ohne Längenprüfung liefe über.
    for _ in 0..15 {
        esc.receive(rng.next_u32() as u8);
    }
    assert_eq!(esc.process(6_000_000, true, 1), None); // Startwartezeit vorbei
    assert_eq!(esc.process(6_010_000, true, 1), Some(0)); // Anfrage, Puffer neu
                                                          // Die verworfenen Bytes sind nicht im Puffer: ohne neue Bytes bleibt der
                                                          // Rahmen unvollständig und es wird nichts ausgewertet.
    assert_eq!(esc.process(6_020_000, true, 1), None);
    assert_eq!(esc.reading(0).data_age, EscReading::INVALID);
    assert_eq!(esc.crc_errors(), 0);
    // Erst ein neuer Rahmen wird ausgewertet.
    for b in frame(&mut rng, true) {
        esc.receive(b);
    }
    assert_eq!(esc.process(6_030_000, true, 1), None);
    assert_eq!(esc.reading(0).data_age, 0);
}

/// C rechnet mit ganzen Millisekunden: Eine Anfrage kurz vor dem Wechsel der Millisekunde läuft bis zu 1 ms früher ab.
#[test]
fn timeout_ends_on_the_same_millisecond() {
    let mut esc = EscSensor::new();
    assert_eq!(esc.process(6_000_000, true, 4), None);
    assert_eq!(esc.process(6_010_999, true, 4), Some(0));
    assert_eq!(esc.process(6_109_999, true, 4), None);
    assert_eq!(esc.timeouts(), 0);
    assert_eq!(esc.process(6_110_000, true, 4), None);
    assert_eq!(esc.timeouts(), 1);
}

/// Gegenprüfung T-5382: C `selectNextMotor` vergleicht mit `==`
/// (src/main/sensors/esc_sensor.c:339), Rust mit `>=`. Bei konstanter
/// Motorzahl ist das gleich; wird `motorCount` zur Laufzeit unter den
/// aktuellen Regler verkleinert, zählt C weiter und fragt Regler ausserhalb
/// der Motorzahl ab (ab Regler 8 hinter `escSensorData[8]`, ein Fehler im
/// C-Original). In der Firmware steht die Motorzahl seit dem Start fest
/// (src/main/flight/mixer_init.c:426-473), darum bleibt Rust unverändert;
/// der Test hält die Divergenz fest. Vor der Feststellung scheiterte die
/// Gleichheitsprüfung an genau dieser Stelle (C: Some(6), Rust: Some(0)).
#[test]
fn motor_count_shrink_diverges_from_c() {
    let fc = boot_esc(8, true);
    fc.write("debugMode", DEBUG_ESC_SENSOR);
    let c = CSide::new(&fc);
    let mut esc = EscSensor::new();
    let mut rng = Rng::new(21);
    let mut t = 6_000_000u32;
    // Startwartezeit vorbei, dann mit gültigen Rahmen bis Regler 5 vorrücken.
    assert_eq!(step(&fc, &c, &mut esc, t, 8, "Start"), None);
    while fc.read::<u8>("esc_sensor.c:escSensorMotor") < 5 {
        t += 10_000;
        assert!(step(&fc, &c, &mut esc, t, 8, "Anfrage").is_some());
        feed(&fc, &mut esc, &frame(&mut rng, true));
        t += 10_000;
        assert_eq!(step(&fc, &c, &mut esc, t, 8, "Auswertung"), None);
    }
    // Motorzahl zur Laufzeit unter den aktuellen Regler verkleinern.
    fc.set_field("mixerRuntime.motorCount", 2.0);
    // Die Anfrage für Regler 5 läuft auf beiden Seiten gleich: C prüft die
    // Motorzahl bei der Anfrage nicht.
    t += 10_000;
    fc.set_time(u64::from(t));
    (c.process)(t);
    assert_eq!(esc.process(t, true, 2), Some(5), "Anfrage 5");
    assert_eq!(
        fc.read::<u8>("esc_sensor.c:escSensorTriggerState"),
        TRIGGER_PENDING
    );
    feed(&fc, &mut esc, &frame(&mut rng, true));
    // Auswertung: beide Seiten schreiben Regler 5. Danach zählt C mit `==`
    // auf Regler 6 weiter (6 == 2 ist falsch).
    t += 10_000;
    fc.set_time(u64::from(t));
    (c.process)(t);
    assert_eq!(esc.process(t, true, 2), None, "Auswertung 5");
    assert_eq!(
        fc.read::<u8>("esc_sensor.c:escSensorMotor"),
        6,
        "C zählt weiter"
    );
    // Nächster Aufruf: C fragt Regler 6 ab, ausserhalb der Motorzahl 2;
    // Rust hat mit `>=` auf Regler 0 begrenzt. Die Divergenz ist gewollt
    // dokumentiert, siehe Bericht spec/evidence/review/T-1382.md.
    t += 10_000;
    fc.set_time(u64::from(t));
    (c.process)(t);
    assert_eq!(
        fc.read::<u8>("esc_sensor.c:escSensorTriggerState"),
        TRIGGER_PENDING
    );
    assert_eq!(
        fc.read::<u8>("esc_sensor.c:escSensorMotor"),
        6,
        "C fragt 6 ab"
    );
    assert_eq!(esc.process(t, true, 2), Some(0), "Rust begrenzt auf 0");
}
