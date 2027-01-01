// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/rx/rx_spi_common.c, src/main/rx/expresslrs.c
//! Knopf und Leuchte gegen das C-Original, dazu ganze Flüge, in denen Rust und C
//! von Anfang an nebeneinander laufen, ohne den Zustand zwischendurch zu kopieren.
//!
//! Hinweis: `CElrs::poll()` in bf-oracle-fc maskiert den Rückgabewert von
//! `expressLrsDataReceived` mit `& 1` (RX_SPI_RECEIVED_BIND), obwohl
//! `RX_SPI_RECEIVED_DATA = (1 << 1) = 2` ist. `Outcome::flag` ist daher für
//! `Step::Poll` immer `false`. Verglichen wird `Poll::packet` mit dem DATA-Bit
//! von `rfPacketStatus`, das vor dem Poll gelesen wird.
//!
//! `led_timing_matches_c` und `button_edges_match_c` stellen die Uhr genau und
//! prüfen, was die Flüge mit zufälligen Pollzeiten nicht erreichen: die Grenzen
//! beider Intervalle, den Überlauf der Uhr und die Flanken des Knopfs.
mod common;
use common::*;

use bf_config::gen_pg::RxSpiConfig;
use bf_elrs::base::BINDING_RATE;
use bf_elrs::front::{Button, Front, Led};

/// C: `RX_SPI_RECEIVED_DATA` in rx/rx_spi.h
const RX_SPI_RECEIVED_DATA: u8 = 1 << 1;
/// Jeder wievielte Schritt wird mit dem ganzen Zustand verglichen.
const STATE_EVERY: u32 = 16;
/// Simulierte Zeit je Flug in µs. Vorgabe: 60 s.
const FLIGHT_US: u64 = 60_000_000;

/// Ein Schritt der Funkstrecke auf beiden Seiten, ohne Kopieren. Vor dem
/// Schritt stehen Uhr und Messwerte in `r.hw` auf dem Stand von C; der
/// Telemetrierahmen wird vor dem Schritt in C geholt. Vergleicht Rückgaben,
/// Befehle und — je nach `compare_state` — den ganzen Zustand. Liefert, ob
/// ein MSP-Teilrahmen anfiel.
fn fly_step(
    w: &mut World,
    r: &mut Link<Sim>,
    front: &mut Front,
    button: bool,
    compare_state: bool,
) -> bool {
    let step = w.next();
    // `w.next` hat die Uhr von C schon auf den Zeitpunkt des Schritts gestellt.
    r.hw.us = w.now as u32;
    r.hw.ms = (w.now / 1000) as u32;
    if let Step::Packet { rssi, snr, .. } = step {
        r.hw.stats = (rssi, snr);
    }
    // Der Rahmen muss vor dem Schritt in C geholt werden, der ihn verbraucht.
    if step == Step::Telemetry {
        r.frame = w.c.next_frame();
    }
    // Vor dem Schritt lesen: der Poll in C löscht `rfPacketStatus`, der
    // Timer-Wechsel in C liest `tock_next` vor dem Überlauf.
    let rf_packet_status = if step == Step::Poll {
        w.c.c.read::<u8>("rfPacketStatus")
    } else {
        0
    };
    let tock_next = if step == Step::Timer {
        w.c.state().tock_next
    } else {
        0
    };
    let out = w.apply(step);
    let mut request = false;
    match step {
        Step::Packet { data, time_us, .. } => {
            let flag = r.packet(&data, time_us);
            assert_eq!(flag, out.flag, "Rückgabe bei {step:?}");
            if flag {
                assert_eq!(r.payload, w.c.payload(), "Payload bei {step:?}");
            }
            if out.request.is_some() {
                assert_eq!(r.request, out.request, "MSP-Teilrahmen bei {step:?}");
                request = true;
            }
        }
        Step::Hop => assert_eq!(r.hop_due(), out.flag, "Frequenzwechsel bei {step:?}"),
        Step::TelemetryDue => {
            assert_eq!(
                r.telemetry_due(),
                out.flag,
                "Telemetrie fällig bei {step:?}"
            )
        }
        Step::Telemetry => assert_eq!(r.telemetry(), out.telemetry, "Telemetrie bei {step:?}"),
        Step::Timer => {
            let edge = r.on_timer();
            assert_eq!(edge == Edge::Tock, tock_next == 1, "Flanke bei {step:?}");
        }
        Step::Poll => {
            let p = front.poll(r, true, button);
            // `out.flag` ist durch den Masken-Fehler in `CElrs::poll()` immer
            // false; verglichen wird mit dem DATA-Bit des tatsächlichen
            // `rfPacketStatus` vor dem Poll.
            let expected_packet = (rf_packet_status & RX_SPI_RECEIVED_DATA) != 0;
            assert_eq!(p.packet, expected_packet, "Paket bei {step:?}");
            assert_eq!(p.save, out.save, "Speichern bei {step:?}");
            assert_eq!(p.report, out.report, "Messwerte bei {step:?}");
            if let Some(mode) = out.mode {
                assert_eq!(r.mode(), mode, "Betriebsart bei {step:?}");
            }
            if let Some(led) = &front.led {
                let pin = w.c.c.read::<[bool; 8]>("bf_pin")[5];
                assert_eq!(led.level(), pin, "Leuchte bei {step:?}");
            }
        }
    }
    assert_eq!(r.hw.events, out.events, "Befehle bei {step:?}");
    r.hw.events.clear();
    if compare_state {
        let settings = w.c.settings();
        assert_eq!(r.cfg.UID, settings.uid, "Kennung bei {step:?}");
        assert_eq!(r.cfg.modelId, settings.model, "Modell bei {step:?}");
        same(r, &w.c, "Schritt");
    }
    request
}

/// Lässt beide Seiten `us` Mikrosekunden lang laufen. Zählt die Wechsel des
/// Leuchtenpegels und liefert ihre Zahl, damit der Vergleich nicht leer läuft.
fn run_for(w: &mut World, r: &mut Link<Sim>, front: &mut Front, button: bool, us: u64) -> u32 {
    let end = w.now + us;
    let mut n = 0u32;
    let mut changes = 0u32;
    let mut last = front.led.as_ref().is_some_and(|l| l.level());
    while w.now < end {
        n = n.wrapping_add(1);
        fly_step(w, r, front, button, n.is_multiple_of(STATE_EVERY));
        let level = front.led.as_ref().is_some_and(|l| l.level());
        if level != last {
            changes += 1;
            last = level;
        }
    }
    changes
}

#[test]
fn led_and_button_match_c() {
    for v4 in [false, true] {
        for inverted in [false, true] {
            led_and_button(v4, inverted);
        }
    }
}

/// Leuchte und Knopf gegen C, beide Polungen: 30 s mit Sender, 30 s ohne,
/// dann den Knopf 2 s drücken (Pegel 0) und loslassen (Pegel 1). Nach jedem
/// Poll muss der Pegel der Leuchte auf beiden Seiten gleich sein.
fn led_and_button(v4: bool, inverted: bool) {
    const RATE: u8 = 2;
    let mut w = World::new(v4, RATE, 7);
    // Leuchte (Pin 5) und Knopf (Pin 4) eintragen. Die Konfiguration muss vor
    // `c.start` stehen, deshalb wird der Start wiederholt: `rxSpiCommonIOInit`
    // liest die Pins dabei ein. Der Knopf liegt vorher auf 1 (nicht gedrückt).
    let mut spi: RxSpiConfig = w.c.c.read("rxSpiConfig_System");
    spi.bindIoTag = 4;
    spi.ledIoTag = 5;
    spi.ledInversion = u8::from(inverted);
    w.c.c.write("rxSpiConfig_System", spi);
    w.c.set_pin(4, true);
    let settings = w.c.settings();
    // Interval des Timers vor dem Wiederhol-Start; C nutzt ihn dabei weiter.
    let before = w.c.state();
    assert!(
        w.c.start(settings, true),
        "zweiter Start v4={v4} inverted={inverted}"
    );
    // Der wiederholte Start muss bis auf den ersten Timer-Befehl wie ein
    // frischer aussehen: C nutzt dabei die gespeicherte `timerState.intervalUs`
    // statt des Standardwerts (expressLrsInitialiseTimer). Der Rest muss
    // übereinstimmen, damit die Zeitplanung der Welt weiter stimmt.
    let log = w.c.take_log();
    let version = if v4 { Version::V4 } else { Version::V3 };
    let cfg = Config {
        resetIoTag: 1,
        busyIoTag: 2,
        UID,
        domain: 0,
        rateIndex: RATE,
        modelId: 0xFF,
    };
    let mut fresh = Link::new(
        Sim {
            us: 1_000_000,
            ms: 1000,
            ..Default::default()
        },
        version,
        cfg,
    );
    fresh.init();
    let events = log.radio();
    assert_eq!(
        events.first(),
        Some(&Event::TimerSetup((before.interval_us / 2 - 1) as u16)),
        "erster Timer-Befehl v4={v4} inverted={inverted}"
    );
    assert_eq!(
        events.get(1..),
        fresh.hw.events.get(1..),
        "Befehle des Starts v4={v4} inverted={inverted}"
    );
    assert!(
        !events.iter().any(|e| matches!(e, Event::TimerStart(_))),
        "Timer gestartet v4={v4} inverted={inverted}"
    );

    // Rust läuft von Anfang an neben C her, mit Knopf und Leuchte.
    let mut r = w.rust();
    let mut front = Front {
        button: Some(Button::new(true)),
        led: Some(Led::new(inverted)),
    };
    let mut button = true;
    assert_eq!(
        front.led.as_ref().is_some_and(|l| l.level()),
        w.c.c.read::<[bool; 8]>("bf_pin")[5],
        "Leuchte nach dem Start v4={v4} inverted={inverted}"
    );

    // 30 s mit Sender, 30 s ohne Sender.
    let mut changes = run_for(&mut w, &mut r, &mut front, button, 30_000_000);
    w.tx.on = false;
    changes += run_for(&mut w, &mut r, &mut front, button, 30_000_000);
    // Knopf 2 s drücken, dann loslassen; der Sender ist wieder da.
    w.tx.on = true;
    button = false;
    w.c.set_pin(4, false);
    changes += run_for(&mut w, &mut r, &mut front, button, 2_000_000);
    button = true;
    w.c.set_pin(4, true);
    changes += run_for(&mut w, &mut r, &mut front, button, 2_000_000);

    // Der Knopf hat auf beiden Seiten den Koppelmodus ausgelöst.
    assert!(
        w.c.state().binding != 0,
        "C nie im Koppelmodus v4={v4} inverted={inverted}"
    );
    assert!(
        r.binding,
        "Rust nie im Koppelmodus v4={v4} inverted={inverted}"
    );
    // Die Leuchte muss unterwegs wirklich geblinkt haben, sonst wäre der
    // Pegelvergleich oben leer gelaufen.
    assert!(
        changes >= 20,
        "Leuchte zu selten gewechselt ({changes}) v4={v4} inverted={inverted}"
    );
}

/// Was ein Flug an besonderen Ereignissen gesehen hat.
#[derive(Default)]
struct Coverage {
    /// Abgeschlossene Kopplungen
    binds: u32,
    /// MSP-Teilrahmen
    requests: u32,
    /// Sender-aus-Phasen
    tx_off: u32,
    /// Modellwechsel
    models: u32,
    /// Wechsel der Betriebsart
    rates: u32,
}

#[test]
fn whole_flights_match_c() {
    let mut cov = Coverage::default();
    for v4 in [false, true] {
        for seed in 0..10u32 {
            cov.add(flight(v4, seed));
        }
    }
    println!(
        "Flüge: {} Kopplungen, {} MSP-Anfragen, {} Sender-aus, {} Modellwechsel, {} Betriebsartwechsel",
        cov.binds, cov.requests, cov.tx_off, cov.models, cov.rates
    );
    assert!(cov.binds >= 20, "zu wenige Kopplungen: {}", cov.binds);
    assert!(cov.requests > 0, "keine MSP-Anfrage");
    assert!(cov.tx_off > 0, "nie Sender aus");
    assert!(cov.models > 0, "nie Modell gewechselt");
    assert!(cov.rates > 0, "nie Betriebsart gewechselt");
}

impl Coverage {
    fn add(&mut self, other: Coverage) {
        self.binds += other.binds;
        self.requests += other.requests;
        self.tx_off += other.tx_off;
        self.models += other.models;
        self.rates += other.rates;
    }
}

/// Ein ganzer Flug: `FLIGHT_US` simulierte Zeit, beide Versionen, zehn
/// Startwerte, Betriebsart `seed % 6`. Rust und C laufen ab dem ersten
/// Schritt nebeneinander, ohne dass der Zustand kopiert wird. Unterwegs
/// wechseln Sender, Betriebsart, Verhältnis und Schaltermodus, Modellnummer
/// und Verluste, es gibt MSP-Anfragen und genau einmal wird gekoppelt.
fn flight(v4: bool, seed: u32) -> Coverage {
    let rate = (seed % 6) as u8;
    let mut w = World::new(v4, rate, seed);
    // Nur einmal am Anfang kopieren.
    let mut r = w.rust();
    let mut front = Front {
        button: None,
        led: None,
    };
    let mut cov = Coverage::default();
    let mut ev = Rng::new(seed.wrapping_mul(2_654_435_761).wrapping_add(0x9E37_79B9));
    let end = w.now + FLIGHT_US;
    let mut next_ev = w.now + u64::from(ev.next_u32() % 4_000_000);
    let mut tx_back_at = w.now;
    // Genau einmal koppeln, zwischen 10 s und 30 s.
    let bind_at = w.now + 10_000_000 + u64::from(ev.next_u32() % 20_000_000);
    let mut bound = false;
    let mut bind_entered = false;
    let mut bind_until = 0u64;
    let mut n = 0u32;
    while w.now < end {
        if !w.tx.on && w.now >= tx_back_at {
            w.tx.on = true;
        }
        if !bound && w.now >= bind_at {
            // Koppeln auslösen: Empfänger in den Koppelmodus, der Sender
            // schickt Kopplungspakete mit einer neuen Kennung. Währenddessen
            // gibt es keine anderen Ereignisse.
            bound = true;
            w.tx.on = true;
            w.c.bind();
            r.bind();
            w.tx.bind = true;
            w.tx.rate = usize::from(BINDING_RATE);
            w.tx.uid = [0, 0, 77, 66, 55, 40];
            bind_until = w.now + 10_000_000;
        } else if !w.tx.bind && w.now >= next_ev {
            next_ev = w.now + 1_000_000 + u64::from(ev.next_u32() % 9_000_000);
            match ev.next_u32() % 7 {
                0 => {
                    // Sender für 0,1 bis 8 s aus.
                    cov.tx_off += 1;
                    w.tx.on = false;
                    tx_back_at = w.now + 100_000 + u64::from(ev.next_u32() % 7_900_001);
                }
                1 => {
                    cov.rates += 1;
                    w.tx.rate = (ev.next_u32() % 6) as usize;
                }
                2 => w.tx.ratio = (ev.next_u32() % 8) as u8,
                3 => w.tx.hybrid = !w.tx.hybrid,
                4 => {
                    cov.models += 1;
                    w.tx.set_model(ev.next_u32() as u8);
                }
                5 => {
                    w.tx.send_msp(&[0, 0, 0x7A, 0, 0, 0x30, 0, 100, 1, 2, 3, 4, 5])
                }
                _ => w.loss = ev.next_u32() % 501,
            }
        }
        n = n.wrapping_add(1);
        if fly_step(
            &mut w,
            &mut r,
            &mut front,
            true,
            n.is_multiple_of(STATE_EVERY),
        ) {
            cov.requests += 1;
        }
        // Ist der Empfänger im Koppelmodus und kommt er wieder heraus, ist
        // die Kopplung durch; der Sender schickt dann normale Pakete mit der
        // neuen Kennung. Nach der Frist wird aufgegeben.
        if bound && w.tx.bind {
            if w.c.state().binding != 0 {
                bind_entered = true;
            } else if bind_entered {
                cov.binds += 1;
                w.tx.bind = false;
            } else if w.now >= bind_until {
                w.tx.bind = false;
            }
        }
    }
    assert!(bound, "nie zum Koppeln gekommen v4={v4} seed={seed}");
    assert_eq!(
        cov.binds, 1,
        "Kopplung nicht abgeschlossen v4={v4} seed={seed}"
    );
    cov
}

/// Stellt die Uhr von C auf `ms` Millisekunden; `millis()` ist `bf_us / 1000`.
fn set_ms(c: &CElrs, ms: u32) {
    c.set_time(ms.wrapping_mul(1000));
}

/// Pegel der Leuchte in C (Pin 5).
fn c_led(c: &CElrs) -> bool {
    c.c.read::<[bool; 8]>("bf_pin")[5]
}

/// Ein gestarteter Empfänger mit Leuchte an Pin 5 und Knopf an Pin 4.
/// Der Knopf liegt vor dem Start auf `button_high`, die Uhr bei `ms`.
fn started(v4: bool, inverted: bool, button_high: bool, ms: u32) -> CElrs {
    let c = CElrs::new(v4, false);
    let mut spi: RxSpiConfig = c.c.read("rxSpiConfig_System");
    spi.bindIoTag = 4;
    spi.ledIoTag = 5;
    spi.ledInversion = u8::from(inverted);
    c.c.write("rxSpiConfig_System", spi);
    c.set_pin(4, button_high);
    set_ms(&c, ms);
    let settings = Settings {
        reset_pin: 1,
        busy_pin: 2,
        uid: UID,
        domain: 0,
        rate: 2,
        model: 0xFF,
    };
    assert!(c.start(settings, true), "Start v4={v4} inverted={inverted}");
    c.take_log();
    c
}

/// Schickt ein Paket mit gültiger Prüfsumme. `init` ist der Anfangswert, den
/// der Empfänger in seinem Zustand erwartet; `p[0]` trägt hier nur die
/// Paketart, die Prüfsummenbits kommen hinzu.
fn send(c: &CElrs, ms: u32, mut p: [u8; 8], init: u16, what: &str) {
    let v = c.crc(&p, init);
    p[0] |= (v >> 8 << 2) as u8;
    p[7] = v as u8;
    set_ms(c, ms);
    assert!(
        c.packet(&p, ms.wrapping_mul(1000), -60, 20),
        "Paket gültig: {what}"
    );
}

/// Ein Poll in C und danach der passende Aufruf an der Rust-Leuchte mit
/// derselben Millisekunde. Was die Leuchte in C in diesem Poll sieht, steht
/// vor dem Poll fest: `rfPacketStatus` wird erst nach der Leuchte gelöscht,
/// und `inBindingMode` ändert sich im Poll nur durch das Koppeln am Anfang.
/// Liefert den Pegel in C.
fn poll_led(c: &mut CElrs, led: &mut Led, ms: u32, what: &str) -> bool {
    set_ms(c, ms);
    let packet = c.c.read::<u8>("rfPacketStatus") != 0;
    c.poll();
    let binding = c.state().binding != 0;
    if binding {
        led.blink_bind(ms);
    } else {
        led.blink_loss(ms, packet);
    }
    let pin = c_led(c);
    assert_eq!(
        led.level(),
        pin,
        "Leuchte bei ms={ms} binding={binding} packet={packet} {what}"
    );
    c.take_log();
    pin
}

#[test]
fn led_timing_matches_c() {
    for v4 in [false, true] {
        for inverted in [false, true] {
            led_timing(v4, inverted);
        }
    }
}

/// Leuchte gegen C mit genau gestellter Uhr: die Grenzen beider Intervalle,
/// ein Paket, das die Leuchte anchält, der Wechsel in den Koppelmodus und
/// zurück, und der Überlauf der Uhr. Beide Seiten bekommen je denselben
/// Millisekundenwert.
fn led_timing(v4: bool, inverted: bool) {
    let what = format!("v4={v4} inverted={inverted}");
    let mut c = started(v4, inverted, true, 500);
    let mut led = Led::new(inverted);
    let mut changes = 0u32;
    let mut last = c_led(&c);
    assert_eq!(led.level(), last, "Startpegel {what}");
    let mut track = |pin: bool| {
        if pin != last {
            changes += 1;
            last = pin;
        }
    };

    // Verlustintervall 1000 ms bei Zeit 0: unter der Grenze geschieht
    // nichts, an der Grenze kippt die Leuchte.
    track(poll_led(&mut c, &mut led, 500, &what));
    track(poll_led(&mut c, &mut led, 999, &what));
    track(poll_led(&mut c, &mut led, 1000, &what));
    track(poll_led(&mut c, &mut led, 1999, &what));
    track(poll_led(&mut c, &mut led, 2000, &what));

    // Ein gültiges Paket hält die Leuchte an und setzt die Zeit neu.
    let s = c.state();
    let sync = if v4 {
        [
            2,
            s.fhss_index as u8,
            s.nonce as u8,
            29,
            5 << 1,
            UID[4],
            UID[5],
            0,
        ]
    } else {
        [
            2,
            s.fhss_index as u8,
            s.nonce as u8,
            5 << 1 | 4 << 4,
            UID[3],
            UID[4],
            UID[5],
            0,
        ]
    };
    send(&c, 2400, sync, s.crc_init as u16, "Sync-Paket");
    track(poll_led(&mut c, &mut led, 2500, &what)); // an, Zeit 2500
    track(poll_led(&mut c, &mut led, 3499, &what)); // 3500 > 3499: bleibt an
    track(poll_led(&mut c, &mut led, 3500, &what)); // kippt aus

    // Koppelmodus: eigenes Intervall 250 ms mit eigener Zeit (bisher 0).
    c.bind();
    track(poll_led(&mut c, &mut led, 3600, &what)); // koppelt, kippt
    track(poll_led(&mut c, &mut led, 3849, &what)); // 3850 > 3849: nichts
    track(poll_led(&mut c, &mut led, 3850, &what)); // kippt
    track(poll_led(&mut c, &mut led, 4099, &what));
    track(poll_led(&mut c, &mut led, 4100, &what)); // kippt
    assert!(c.state().binding != 0, "nie im Koppelmodus {what}");

    // Ein Paket während des Koppelns ändert die Leuchte nicht.
    send(
        &c,
        4300,
        [1, 2, 0x7A, 0, 0, 0, 0, 0],
        if v4 { 4 } else { 0 },
        "Paket im Koppelmodus",
    );
    track(poll_led(&mut c, &mut led, 4350, &what)); // kippt wie ohne Paket

    // Die Kopplung abschliessen: ein MSP-Paket mit neuer Kennung beendet den
    // Koppelmodus. Danach gilt wieder das Verlustintervall.
    send(
        &c,
        4400,
        [1, 1, 9, 77, 66, 55, 40, 0],
        if v4 { 4 } else { 0 },
        "Kopplung abschliessen",
    );
    track(poll_led(&mut c, &mut led, 4500, &what)); // Paket -> an, Zeit 4500
    assert!(c.state().binding == 0, "Koppelmodus nicht verlassen {what}");
    track(poll_led(&mut c, &mut led, 5499, &what)); // bleibt an
    track(poll_led(&mut c, &mut led, 5500, &what)); // kippt aus

    // Überlauf der Uhr: die Verlustzeit steht kurz davor.
    track(poll_led(&mut c, &mut led, 4_293_900, &what)); // kippt, Zeit 4293900
    track(poll_led(&mut c, &mut led, 4_294_000, &what)); // 4294900 > 4294000: nichts
    track(poll_led(&mut c, &mut led, 100, &what)); // Überlauf: 4294900 > 100: steht
    track(poll_led(&mut c, &mut led, 4_294_899, &what)); // steht
    track(poll_led(&mut c, &mut led, 4_294_900, &what)); // Grenze: kippt wieder

    // Der Koppelmodus nach dem Überlauf: die Bind-Zeit von vor dem Überlauf
    // (4100) gilt unverändert weiter.
    c.bind();
    track(poll_led(&mut c, &mut led, 4_294_950, &what)); // koppelt erneut, kippt
    track(poll_led(&mut c, &mut led, 4_294_967, &what)); // 4295200 > 4294967: nichts
    track(poll_led(&mut c, &mut led, 20, &what)); // Überlauf: steht
    track(poll_led(&mut c, &mut led, 4_294_967, &what)); // steht weiter
    assert!(changes >= 10, "zu wenige Wechsel ({changes}) {what}");
}

#[test]
fn button_edges_match_c() {
    for v4 in [false, true] {
        for high in [false, true] {
            button_edges(v4, high);
        }
    }
}

/// Knopf gegen C: Gedrückt gehalten beim Start löst nichts aus, erst der
/// Wechsel von hoch nach niedrig, auch ein zweites Mal nach dem Loslassen.
/// Je Poll wird `Button::pressed` mit dem verglichen, was C tat: Ob C in dem
/// Poll den Koppelmodus betrat, zeigt die Funkkonfiguration im Protokoll. In
/// dem kurzen Zeitfenster gibt es keinen anderen Grund dafür (kein Paket,
/// kein Wechsel der Betriebsart, keine Verbindung).
fn button_edges(v4: bool, high: bool) {
    let what = format!("v4={v4} high={high}");
    let mut c = started(v4, false, high, 1000);
    let mut button = Button::new(high);
    let mut edges = 0u32;
    // Pegel je Poll: erst bleiben, dann drücken, halten, loslassen, noch einmal.
    for (i, level) in [high, high, !high, !high, high, !high, high]
        .into_iter()
        .enumerate()
    {
        let ms = 1100 + 100 * i as u32;
        c.set_pin(4, level);
        set_ms(&c, ms);
        c.poll();
        let entered = c
            .take_log()
            .radio()
            .iter()
            .any(|e| matches!(e, Event::Configure { .. }));
        let pressed = button.pressed(level);
        assert_eq!(pressed, entered, "Knopf bei ms={ms} pegel={level} {what}");
        if entered {
            edges += 1;
        }
        assert_eq!(
            c.state().binding != 0,
            edges > 0,
            "Koppelmodus bei ms={ms} {what}"
        );
    }
    assert_eq!(edges, 2, "Kanten {what}");
}
