// SPDX-License-Identifier: GPL-3.0-or-later
//! DShot-Befehle an die Regler gegen das C-Original (T-945, REQ-MOT-003).
//!
//! Verglichen wird die Folge der Ausgaben je Takt sowie die Befehlswerte je Motor und
//! der Warteschlangenzustand: für alle Befehle 0..=47, mit 1 bis 4 Schreibversuchen
//! (vier Plätze, drei nutzbar) und den Zykluszeiten 125, 250 und 312 µs.
//!
//! Im Orakel gelten die Motoren nie als ruhend (die vTable des Shims hat kein
//! `isMotorIdle`), deshalb bleibt ein Befehl in C bei IDLEWAIT stehen. Den Wechsel
//! nach STARTDELAY schaltet der Test in C von Hand um (`force_start_delay`); Rust
//! bekommt im selben Takt `motors_idle = true`.

use bf_drivers::dshot_command::{CommandQueue, StreamingReady, ALL_MOTORS, DSHOT_MAX_COMMAND};
use bf_oracle_fc::flight::test_config;
use bf_oracle_fc::Fc;

/// C: src/main/drivers/dshot_command.c:51 (dshotCommandControl_t, mit -fshort-enums 24 Byte:
/// state bei 0, Zähler bei 4, Nachlauf bei 8, Wiederholungen bei 12, Befehle ab 13).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CommandControlC {
    state: u8,
    _pad0: [u8; 3],
    next_command_cycle_delay: u32,
    delay_after_command_us: u32,
    repeats: u8,
    command: [u8; 8],
    _pad1: [u8; 3],
}
const _: () = assert!(core::mem::size_of::<CommandControlC>() == 24);

const QUEUE: &str = "dshot_command.c:commandQueue";
const HEAD: &str = "dshot_command.c:commandQueueHead";
const TAIL: &str = "dshot_command.c:commandQueueTail";

/// Anfangspause vor einer Befehlsfolge (C: `DSHOT_INITIAL_DELAY_US`).
const INITIAL_DELAY_US: u32 = 10_000;

/// C-Seite: ein gebooteter Flugcode mit DShot-Protokoll und gesetzter PID-Zykluszeit.
struct CSide {
    fc: Fc,
    write: extern "C" fn(u8, u8, u8, u8),
    output: extern "C" fn(u32) -> bool,
    current: extern "C" fn(u32) -> u8,
    empty: extern "C" fn() -> bool,
    processing: extern "C" fn() -> bool,
}

impl CSide {
    fn new(pid_loop_us: u32) -> Self {
        let fc = fc_with_dshot300();
        fc.set_time(5_000_000);
        // SAFETY: Signaturen wie in dshot_command.h; das Enum ist dank -fshort-enums ein u8.
        let set_pid = unsafe { fc.func::<extern "C" fn(u32)>("dshotSetPidLoopTime") };
        set_pid(pid_loop_us);
        Self {
            write: unsafe { fc.func("dshotCommandWrite") },
            output: unsafe { fc.func("dshotCommandOutputIsEnabled") },
            current: unsafe { fc.func("dshotCommandGetCurrent") },
            empty: unsafe { fc.func("dshotCommandQueueEmpty") },
            processing: unsafe { fc.func("dshotCommandIsProcessing") },
            fc,
        }
    }

    fn head(&self) -> u8 {
        self.fc.read(HEAD)
    }

    fn tail(&self) -> usize {
        usize::from(self.fc.read::<u8>(TAIL))
    }

    /// Der Eintrag, auf den der Schwanz der Warteschlange zeigt.
    fn entry(&self) -> CommandControlC {
        let queue: [CommandControlC; 4] = self.fc.read(QUEUE);
        queue[self.tail()]
    }

    /// Stellt den aktuellen Eintrag von Hand auf STARTDELAY mit der Anfangspause,
    /// wie es `dshotCommandOutputIsEnabled` bei ruhenden Motoren täte. Im Orakel
    /// sind die Motoren nie ruhend, deshalb bleibt C sonst in IDLEWAIT stehen.
    fn force_start_delay(&self, pid_loop_us: u32) {
        let mut queue: [CommandControlC; 4] = self.fc.read(QUEUE);
        let tail = self.tail();
        assert_eq!(queue[tail].state, 0, "C: Befehl muss bei IDLEWAIT stehen");
        assert_eq!(
            queue[tail].next_command_cycle_delay, 0,
            "C: Zähler muss 0 sein"
        );
        queue[tail].state = 1; // DSHOT_COMMAND_STATE_STARTDELAY
        queue[tail].next_command_cycle_delay = INITIAL_DELAY_US.div_ceil(pid_loop_us);
        self.fc.write(QUEUE, queue);
    }
}

/// Flugcode mit `dev_motorProtocol = 6` (DSHOT300), wie in der Aufgabe verlangt.
///
/// `Fc::boot` nimmt die Konfiguration unverändert; die Tests von bf-drivers können
/// die Typen aus bf-config nicht nennen, um `motorConfig` vorher zu ändern. Deshalb
/// läuft der Boot hier einzeln ab und setzt die Gruppe (PGN 6, Protokoll bei Byte 2)
/// vor der Motor-Initialisierung in initPhase2.
fn fc_with_dshot300() -> Fc {
    let cfg = test_config();
    let fc = Fc::new();
    fc.call("initPhase1");
    fc.set_config(&cfg);
    let mut motor = fc.pg(6).expect("motorConfig (PGN 6) bekannt");
    motor[2] = 6; // dev_motorProtocol = MOTOR_PROTOCOL_DSHOT300
    assert!(fc.set_pg(6, &motor), "motorConfig setzen");
    fc.call("writeUnmodifiedConfigToEEPROM");
    // SAFETY: Signatur wie in config/config.h.
    assert!(unsafe { fc.func::<extern "C" fn() -> bool>("readEEPROM") }());
    fc.call("initPhase2");
    fc.call("initPhase3");
    fc.call("bf_acc_scale");
    fc
}

/// Vergleicht den sichtbaren Warteschlangenzustand beider Seiten.
fn compare_state(c: &CSide, rust: &CommandQueue, what: &str) {
    assert_eq!(rust.is_empty(), (c.empty)(), "Warteschlange leer: {what}");
    assert_eq!(
        rust.is_processing(),
        (c.processing)(),
        "In Bearbeitung: {what}"
    );
    for m in 0..8u32 {
        assert_eq!(
            rust.current(m as usize),
            (c.current)(m),
            "Befehl an Motor {m}: {what}"
        );
    }
}

/// Zähler je Zweig, damit der Test zeigt, dass die Zweige wirklich vorkamen.
#[derive(Default)]
struct Counters {
    states: [u32; 4],
    sent: u32,
    skipped: u32,
}

impl Counters {
    fn tick(&mut self, c: &CSide, out: bool) {
        if let Some(slot) = self.states.get_mut(usize::from(c.entry().state)) {
            *slot += 1;
        }
        if out {
            self.sent += 1;
        } else {
            self.skipped += 1;
        }
    }
}

/// Wiederholungen je Befehlswert wie in C (dshot_command.c:195-205).
fn expected_repeats(command: u8) -> u8 {
    match command {
        7 | 8 | 9 | 10 | 12 | 13 | 14 | 20 | 21 => 10,
        _ => 1,
    }
}

#[test]
fn output_sequence_matches_c() {
    for pid_loop_us in [125u32, 250, 312] {
        let c = CSide::new(pid_loop_us);
        let mut rust = CommandQueue::new(pid_loop_us);
        let mut counters = Counters::default();
        let mut runs = 0u32;

        for depth in 1..=4usize {
            for command in 0..=DSHOT_MAX_COMMAND {
                runs += 1;
                let what = format!("pid={pid_loop_us}us tiefe={depth} befehl={command}");

                // Beide Seiten schreiben mit motors_idle = false. Der vierte
                // Schreibversuch scheitert an der vollen Warteschlange (3 nutzbar).
                let head0 = c.head();
                for k in 0..depth {
                    let motor = if k == 0 { ALL_MOTORS } else { (k - 1) as u8 };
                    let accepted = rust.write(motor, 8, command, true, false);
                    (c.write)(motor, 8, command, 0);
                    assert_eq!(accepted, !(depth == 4 && k == 3), "Angenommen: {what}");
                    compare_state(&c, &rust, &what);
                    if k == 0 {
                        // Der erste Befehl liegt jetzt am Schwanz der Warteschlange.
                        let entry = c.entry();
                        assert_eq!(entry.state, 0, "IDLEWAIT nach dem Schreiben: {what}");
                        assert_eq!(entry.next_command_cycle_delay, 0, "Zähler 0: {what}");
                        assert_eq!(
                            entry.repeats,
                            expected_repeats(command),
                            "Wiederholungen: {what}"
                        );
                        // C-COMPAT(F-016): auch Pieptöne 1..5 bekommen 1 ms Nachlauf.
                        assert_eq!(
                            entry.delay_after_command_us, 1000,
                            "Nachlauf immer 1 ms: {what}"
                        );
                        assert_eq!(entry.command, [command; 8], "An alle Motoren: {what}");
                    }
                }
                let accepted_writes = depth.min(3);
                assert_eq!(
                    usize::from(c.head()),
                    (usize::from(head0) + accepted_writes) % 4,
                    "C: Kopf nach {depth} Schreibversuchen: {what}"
                );

                // Drei Takte in IDLEWAIT: das Orakel meldet die Motoren nie als ruhend,
                // der Befehl bleibt stehen und die Ausgabe läuft weiter.
                for _ in 0..3 {
                    let c_out = (c.output)(8);
                    let r_out = rust.output_enabled(false);
                    assert!(c_out && r_out, "IDLEWAIT lässt die Ausgabe zu: {what}");
                    counters.tick(&c, c_out);
                    compare_state(&c, &rust, &what);
                }

                // Wechsel nach STARTDELAY: in C von Hand, in Rust im selben Takt
                // mit motors_idle = true.
                let c_out = (c.output)(8);
                let r_out = rust.output_enabled(true);
                assert_eq!(r_out, c_out, "Wechsel-Takt: {what}");
                assert!(c_out, "IDLEWAIT lässt die Ausgabe zu: {what}");
                c.force_start_delay(pid_loop_us);
                let entry = c.entry();
                assert_eq!(entry.state, 1, "C: STARTDELAY gesetzt: {what}");
                assert_eq!(
                    entry.next_command_cycle_delay,
                    INITIAL_DELAY_US.div_ceil(pid_loop_us),
                    "C: Anfangspause in Zyklen: {what}"
                );
                counters.tick(&c, c_out);
                compare_state(&c, &rust, &what);

                // Restliche Takte, bis beide Warteschlangen leer sind.
                let mut ticks = 0usize;
                loop {
                    compare_state(&c, &rust, &what);
                    if (c.empty)() {
                        break;
                    }
                    let c_out = (c.output)(8);
                    let r_out = rust.output_enabled(false);
                    assert_eq!(r_out, c_out, "Ausgabe in Takt {ticks}: {what}");
                    counters.tick(&c, c_out);
                    ticks += 1;
                    assert!(ticks < 10_000, "Warteschlange wird nicht leer: {what}");
                }
            }
        }

        assert_eq!(runs, 4 * 48, "Läufe je Zykluszeit");
        assert!(
            counters.states.iter().all(|&n| n > 0),
            "Alle Zustände müssen vorkommen: {:?}",
            counters.states
        );
        assert!(
            counters.sent > 0 && counters.skipped > 0,
            "Ausgabe und Pause: sent={} skipped={}",
            counters.sent,
            counters.skipped
        );
    }
}

#[test]
fn write_requires_streaming_ready() {
    // Frisch gebootet ist die 3-s-Erkennungspause noch nicht abgelaufen.
    let fc = fc_with_dshot300();
    // SAFETY: Signaturen wie in dshot_command.h.
    let streaming =
        unsafe { fc.func::<extern "C" fn() -> bool>("dshotStreamingCommandsAreEnabled") };
    let write = unsafe { fc.func::<extern "C" fn(u8, u8, u8, u8)>("dshotCommandWrite") };
    let empty = unsafe { fc.func::<extern "C" fn() -> bool>("dshotCommandQueueEmpty") };
    let current = unsafe { fc.func::<extern "C" fn(u32) -> u8>("dshotCommandGetCurrent") };
    assert!(!streaming(), "C: direkt nach dem Start noch nicht bereit");
    write(0, 8, 7, 0);
    assert!(empty(), "C: nimmt den Befehl nicht an");

    let mut rust = CommandQueue::new(125);
    assert!(!rust.write(0, 8, 7, false, false), "Rust: nicht bereit");
    assert!(rust.is_empty());

    // Nach 5 s ist die Pause abgelaufen.
    fc.set_time(5_000_000);
    assert!(streaming(), "C: jetzt bereit");
    write(0, 8, 7, 0);
    assert!(!empty(), "C: nimmt den Befehl an");
    assert!(rust.write(0, 8, 7, true, false));
    assert!(!rust.is_empty());
    for m in 0..8u32 {
        assert_eq!(rust.current(m as usize), current(m), "Motor {m}");
    }
}

#[test]
fn write_rejects_command_above_max() {
    let c = CSide::new(125);
    let mut rust = CommandQueue::new(125);
    assert!(!rust.write(0, 8, DSHOT_MAX_COMMAND + 1, true, false));
    (c.write)(0, 8, DSHOT_MAX_COMMAND + 1, 0);
    assert!(rust.is_empty());
    assert!((c.empty)(), "C: Befehl über 47 abgelehnt");

    assert!(rust.write(0, 8, DSHOT_MAX_COMMAND, true, false));
    (c.write)(0, 8, DSHOT_MAX_COMMAND, 0);
    assert!(!rust.is_empty());
    assert!(!(c.empty)(), "C: Befehl 47 angenommen");
}

#[test]
fn write_clamps_motor_count_and_index() {
    // Nur Rust: C schreibt ab motorCount 8 über das Befehlsfeld hinaus (dort
    // undefiniert), deshalb gibt es hier keinen Vergleich gegen C.
    let mut rust = CommandQueue::new(125);
    assert!(rust.write(ALL_MOTORS, 12, 7, true, false));
    for m in 0..8usize {
        assert_eq!(rust.current(m), 7, "Motor {m}");
    }
    assert_eq!(rust.current(8), 0, "Index ab 8 liefert MOTOR_STOP");
    assert_eq!(rust.current(100), 0, "Index ab 8 liefert MOTOR_STOP");
}

#[test]
fn output_enabled_with_empty_queue() {
    // C ruft dshotCommandOutputIsEnabled nur bei nicht leerer Warteschlange auf;
    // Rust legt den Wächter in die Funktion: true, keine Änderung.
    let mut rust = CommandQueue::new(125);
    assert!(rust.output_enabled(false));
    assert!(rust.output_enabled(true));
    assert!(rust.is_empty());
    assert!(!rust.is_processing());
    assert_eq!(rust.current(0), 0);
}

#[test]
fn streaming_ready_matches_c() {
    let fc = fc_with_dshot300();
    // SAFETY: Signaturen wie in motor.h und dshot_command.h.
    let streaming =
        unsafe { fc.func::<extern "C" fn() -> bool>("dshotStreamingCommandsAreEnabled") };
    let enable_time = unsafe { fc.func::<extern "C" fn() -> u32>("motorGetMotorEnableTimeMs") };
    let mut ready = StreamingReady::default();

    // Die Pause läuft ab dem Einschalten beim Start.
    let e0 = enable_time();
    assert_ne!(e0, 0, "Motoren wurden beim Start eingeschaltet");
    let mut falses = 0;
    let mut trues = 0;
    for elapsed in [0u32, 1_000, 2_999, 3_000, 3_001, 10_000] {
        let now = e0 + elapsed;
        fc.set_time(u64::from(now) * 1000);
        let c = streaming();
        let r = ready.check(now, e0, true);
        assert_eq!(r, c, "Bereitschaft {elapsed} ms nach dem Einschalten");
        if c {
            trues += 1;
        } else {
            falses += 1;
        }
    }
    assert!(falses > 0 && trues > 0, "Beide Zweige: {falses}/{trues}");

    // Ausschalten sperrt, Wiedereinschalten bleibt bereit: die Pause gilt nur einmal.
    fc.call("motorDisable");
    let now = (fc.time() / 1000) as u32;
    assert!(!streaming(), "C: Motoren aus");
    assert!(!ready.check(now, e0, false), "Rust: Motoren aus");
    fc.set_time(u64::from(now + 500) * 1000);
    fc.call("motorEnable");
    let e1 = enable_time();
    assert_eq!(e1, now + 500, "Neue Einschaltzeit");
    let now2 = (fc.time() / 1000) as u32;
    assert!(
        streaming(),
        "C: nach Wiedereinschalten sofort bereit, obwohl keine 3 s vergangen sind"
    );
    assert!(ready.check(now2, e1, true), "Rust: dto.");
}

#[test]
fn streaming_ready_time_wrap_matches_c() {
    // cmpTimeMs rechnet mit dem Überlauf von millis() (u32); die Grenze liegt bei
    // genau 3000 ms verstrichener Zeit.
    let fc = fc_with_dshot300();
    // SAFETY: Signaturen wie in motor.h und dshot_command.h.
    let streaming =
        unsafe { fc.func::<extern "C" fn() -> bool>("dshotStreamingCommandsAreEnabled") };
    let enable_time = unsafe { fc.func::<extern "C" fn() -> u32>("motorGetMotorEnableTimeMs") };
    fc.call("motorDisable");
    let e: u32 = u32::MAX - 1999; // 2^32 - 2000, kurz vor dem Überlauf
    fc.set_time(u64::from(e) * 1000);
    fc.call("motorEnable");
    assert_eq!(enable_time(), e);

    let mut ready = StreamingReady::default();
    let mut falses = 0;
    let mut trues = 0;
    for elapsed in [2_999u32, 3_000, 3_001] {
        let now = e.wrapping_add(elapsed); // millis() läuft über 2^32 über
                                           // bf_now so wählen, dass millis() = now (mod 2^32) ergibt.
        fc.set_time((u64::from(now) + (1u64 << 32)) * 1000);
        let c = streaming();
        let r = ready.check(now, e, true);
        assert_eq!(r, c, "Überlauf bei {elapsed} ms verstrichener Zeit");
        if c {
            trues += 1;
        } else {
            falses += 1;
        }
    }
    assert!(falses > 0 && trues > 0, "Beide Zweige: {falses}/{trues}");

    // Einmal bereit bleibt bereit, auch mit widersprüchlichen Zeiten.
    fc.set_time(0);
    assert!(streaming(), "C: bleibt bereit");
    assert!(ready.check(0, e, true), "Rust: bleibt bereit");
}
