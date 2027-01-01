// SPDX-License-Identifier: GPL-3.0-or-later
//! OSD-Baustein MAX7456 und AT7456E gegen das C-Original.
mod common_flash;

use bf_drivers::max7456::{Background, Config, Max7456, VideoSystem};
use bf_oracle::Rng;
use bf_oracle_fc::spi::{CSpi, Chip, OsdChip, SimSpi, SpiOp};
use common_flash::same_log;

/// Rust- und C-Treiber an je einem gleichen Baustein.
struct Pair {
    rust: SimSpi<OsdChip>,
    c: CSpi<OsdChip>,
    driver: Max7456,
}

fn video_nr(video: VideoSystem) -> u8 {
    match video {
        VideoSystem::Auto => 0,
        VideoSystem::Pal => 1,
        VideoSystem::Ntsc => 2,
    }
}

/// Stellt beide Seiten gleich ein. `None`: keiner kennt den Baustein.
/// Der Vergleich gilt nur bei Takt 1, weil C im Vergleich immer 10 MHz benutzt.
fn pair(chip: &OsdChip, dma: bool, tick_us: u32, cfg: &Config) -> Option<Pair> {
    let mut rust = SimSpi::new(chip.clone(), dma);
    rust.tick_us = tick_us;
    let mut c = CSpi::new(SimSpi::new(chip.clone(), dma));
    c.sim.tick_us = tick_us;
    let found = c.osd_init(1, video_nr(cfg.video), cfg.h_offset, cfg.v_offset);
    let driver = Max7456::init(&mut rust, cfg);
    assert_eq!(
        driver.is_some(),
        found == 0,
        "erkannt (Rust, C), C meldet {found}"
    );
    same_log(&mut rust, &mut c.sim, "Einrichtung");
    let driver = driver?;
    assert_eq!(driver.is_at(), chip.at, "Bausteintyp");
    Some(Pair { rust, c, driver })
}

// C-Aufrufe aus drivers/max7456.h, sofort aufrufen (der Bus gilt nur bis zum nächsten Zugriff).

fn c_rows(c: &mut CSpi<OsdChip>) -> u8 {
    let f: extern "C" fn() -> u8 = unsafe { c.call("max7456GetRowsCount") };
    f()
}

fn c_invert(c: &mut CSpi<OsdChip>, invert: bool) {
    let f: extern "C" fn(bool) = unsafe { c.call("max7456Invert") };
    f(invert)
}

fn c_brightness(c: &mut CSpi<OsdChip>, black: u8, white: u8) {
    let f: extern "C" fn(u8, u8) = unsafe { c.call("max7456Brightness") };
    f(black, white)
}

fn c_background(c: &mut CSpi<OsdChip>, kind: u8) {
    let f: extern "C" fn(u8) = unsafe { c.call("max7456SetBackgroundType") };
    f(kind)
}

fn c_clear(c: &mut CSpi<OsdChip>) {
    let f: extern "C" fn() = unsafe { c.call("max7456ClearScreen") };
    f()
}

fn c_write_char(c: &mut CSpi<OsdChip>, x: u8, y: u8, ch: u8) {
    let f: extern "C" fn(u8, u8, u8) = unsafe { c.call("max7456WriteChar") };
    f(x, y, ch)
}

fn c_write(c: &mut CSpi<OsdChip>, x: u8, y: u8, text: &[u8]) {
    let mut buf = text.to_vec();
    buf.push(0); // C liest bis zum Ende-Byte
    let f: extern "C" fn(u8, u8, *const u8) = unsafe { c.call("max7456Write") };
    f(x, y, buf.as_ptr())
}

fn c_synced(c: &mut CSpi<OsdChip>) -> bool {
    let f: extern "C" fn() -> bool = unsafe { c.call("max7456BuffersSynced") };
    f()
}

fn c_reinit(c: &mut CSpi<OsdChip>, force: bool) -> bool {
    let f: extern "C" fn(bool) -> bool = unsafe { c.call("max7456ReInitIfRequired") };
    f(force)
}

fn c_draw(c: &mut CSpi<OsdChip>) -> bool {
    let f: extern "C" fn() -> bool = unsafe { c.call("max7456DrawScreen") };
    f()
}

fn c_refresh(c: &mut CSpi<OsdChip>) {
    let f: extern "C" fn() = unsafe { c.call("max7456RefreshAll") };
    f()
}

fn c_write_nvm(c: &mut CSpi<OsdChip>, ch: u8, data: &[u8; 54]) -> bool {
    let f: extern "C" fn(u8, *const u8) -> bool = unsafe { c.call("max7456WriteNvm") };
    f(ch, data.as_ptr())
}

/// Beendet laufende Vorgänge auf beiden Seiten und vergleicht die Protokolle.
fn complete(p: &mut Pair, what: &str) {
    p.rust.complete();
    p.c.complete();
    same_log(&mut p.rust, &mut p.c.sim, what);
}

/// Vergleicht Protokolle und Baustein.
fn check(p: &mut Pair, what: &str) {
    same_log(&mut p.rust, &mut p.c.sim, what);
    assert_eq!(p.rust.chip.screen, p.c.sim.chip.screen, "{what}: Bild");
    assert_eq!(p.rust.chip.regs, p.c.sim.chip.regs, "{what}: Register");
    assert_eq!(
        p.rust.chip.font, p.c.sim.chip.font,
        "{what}: Zeichenspeicher"
    );
}

fn cfg(video: VideoSystem, h: i8, v: i8) -> Config {
    Config {
        clock: 1,
        video,
        h_offset: h,
        v_offset: v,
    }
}

/// Hält das letzte Zeichen (x 29, y 15) auf beiden Seiten leer.
///
/// C liest bei einer Änderung dort hinter das Ende der Puffer (F-060) und entscheidet
/// undeterministisch über das Auto-Increment; Rust gilt dort „keine Änderung". Darum
/// bleibt das Zeichen in Vergleichstests immer gleich dem Schatten: Nach der Einrichtung
/// und nach jedem Schreiben steht dort eine 0 wie im Schatten.
fn guard_last(p: &mut Pair) {
    p.driver.write_char(29, 15, 0);
    c_write_char(&mut p.c, 29, 15, 0);
}

#[test]
fn setup_matches_c() {
    // MAX und AT, alle Bildnormen, alle Verschiebungen
    for at in [false, true] {
        for video in [VideoSystem::Auto, VideoSystem::Pal, VideoSystem::Ntsc] {
            for h in -32..=31 {
                for v in -16..=15 {
                    let mut chip = OsdChip::new();
                    chip.at = at;
                    let p = pair(&chip, false, 0, &cfg(video, h, v));
                    assert!(p.is_some(), "gefunden bei at={at} h={h} v={v}");
                }
            }
        }
    }
}

#[test]
fn not_found_when_osdm_differs() {
    // regs[0x0C] != 0x1B: keiner findet den Baustein
    let mut chip = OsdChip::new();
    chip.regs[0x0C] = 0x00;
    assert!(pair(&chip, false, 0, &cfg(VideoSystem::Pal, 0, 0)).is_none());
    chip.regs[0x0C] = 0xFF;
    assert!(pair(&chip, true, 3, &cfg(VideoSystem::Auto, 0, 0)).is_none());
}

#[test]
fn refresh_all_matches_c() {
    for video in [VideoSystem::Pal, VideoSystem::Ntsc] {
        for dma in [false, true] {
            let chip = OsdChip::new();
            let mut p = pair(&chip, dma, 0, &cfg(video, 0, 0)).expect("gefunden");
            guard_last(&mut p);
            same_log(&mut p.rust, &mut p.c.sim, "letztes Zeichen");
            // Text auf das ganze Bild, das letzte Zeichen bleibt im Vergleich leer
            for i in 0..479u16 {
                let (x, y) = ((i % 30) as u8, (i / 30) as u8);
                let ch = b'A' + (i % 26) as u8;
                p.driver.write_char(x, y, ch);
                c_write_char(&mut p.c, x, y, ch);
            }
            same_log(&mut p.rust, &mut p.c.sim, "schreiben");
            p.driver.refresh_all(&mut p.rust);
            c_refresh(&mut p.c);
            complete(&mut p, "refresh_all");
            check(&mut p, "refresh_all");
            assert!(p.driver.buffers_synced());
            assert!(c_synced(&mut p.c));
            assert_eq!(p.driver.rows(), c_rows(&mut p.c), "Zeilen");
            // Bild nach refresh_all: Bildschirm gleich dem geschriebenen Text
            let n = if video == VideoSystem::Pal { 480 } else { 390 };
            for i in 0..n - 1 {
                let wanted = b'A' + (i % 26) as u8;
                assert_eq!(p.rust.chip.screen[i], wanted, "Bild Position {i}");
                assert_eq!(p.rust.chip.screen[i], p.c.sim.chip.screen[i]);
            }
        }
    }
}

#[test]
fn refresh_all_polled_tick3_matches_c() {
    // refresh_all mit laufender Uhr (tick_us 3) ohne DMA
    for video in [VideoSystem::Pal, VideoSystem::Ntsc] {
        let chip = OsdChip::new();
        let mut p = pair(&chip, false, 3, &cfg(video, 0, 0)).expect("gefunden");
        guard_last(&mut p);
        same_log(&mut p.rust, &mut p.c.sim, "letztes Zeichen");
        for i in 0..479u16 {
            let (x, y) = ((i % 30) as u8, (i / 30) as u8);
            let ch = b'a' + (i % 26) as u8;
            p.driver.write_char(x, y, ch);
            c_write_char(&mut p.c, x, y, ch);
        }
        same_log(&mut p.rust, &mut p.c.sim, "schreiben");
        p.driver.refresh_all(&mut p.rust);
        c_refresh(&mut p.c);
        complete(&mut p, "refresh_all");
        check(&mut p, "refresh_all");
        assert!(p.driver.buffers_synced());
        assert!(c_synced(&mut p.c));
        assert_eq!(p.driver.rows(), c_rows(&mut p.c), "Zeilen");
    }
}

/// 60 zufaellige Folgen zu 300 Schritten aus allen Aufrufen, mit und ohne DMA,
/// tick_us 0 und 3. Dazwischen endet jeder laufende Vorgang und die Zeit vergeht
/// um höchstens 400 ms. Das letzte Zeichen (x 29, y 15) bleibt im Vergleich leer.
#[test]
fn random_sequences_match_c() {
    for (dma, tick_us) in [(false, 0u32), (false, 3), (true, 0), (true, 3)] {
        for seed in 0..15u32 {
            let mut rng = Rng::new(seed + 1 + 100 * u32::from(dma) + 1000 * tick_us);
            let mut chip = OsdChip::new();
            chip.at = rng.next_u32().is_multiple_of(2);
            let video = match rng.next_u32() % 3 {
                0 => VideoSystem::Auto,
                1 => VideoSystem::Pal,
                _ => VideoSystem::Ntsc,
            };
            let h = (rng.next_u32() % 64) as i8 - 32;
            let v = (rng.next_u32() % 32) as i8 - 16;
            let mut p = pair(&chip, dma, tick_us, &cfg(video, h, v)).expect("gefunden");
            guard_last(&mut p);
            same_log(&mut p.rust, &mut p.c.sim, "letztes Zeichen");
            // Nach write_nvm bleibt fontIsLoading gesetzt (F-060): Cs refresh_all
            // wiederholt dann ohne Ende, weil draw_screen unveraendert pos != 0 meldet.
            let mut font_loading = false;
            for _ in 0..300 {
                // Zeit bis 400 ms vergehen lassen und laufende Vorgaenge beenden
                let dt = rng.next_u32() % 401;
                p.rust.now_us += u64::from(dt) * 1000;
                p.c.sim.now_us += u64::from(dt) * 1000;
                complete(&mut p, "schritt");
                match rng.next_u32() % 100 {
                    0..=9 => {
                        let invert = rng.next_u32().is_multiple_of(2);
                        p.driver.invert(&mut p.rust, invert);
                        c_invert(&mut p.c, invert);
                    }
                    10..=19 => {
                        let (black, white) = (rng.next_u32() as u8, rng.next_u32() as u8);
                        p.driver.brightness(&mut p.rust, black, white);
                        c_brightness(&mut p.c, black, white);
                    }
                    20..=29 => {
                        let kind = rng.next_u32() % 4;
                        let background = match kind {
                            0 => Background::Transparent,
                            1 => Background::Black,
                            2 => Background::Gray,
                            _ => Background::LightGray,
                        };
                        p.driver.set_background(&mut p.rust, background);
                        c_background(&mut p.c, kind as u8);
                    }
                    30..=39 => {
                        p.driver.clear();
                        c_clear(&mut p.c);
                    }
                    40..=49 => {
                        // Schreibpositionen auch ausserhalb des Bildes
                        let (x, y, c) = (
                            rng.next_u32() as u8,
                            rng.next_u32() as u8,
                            rng.next_u32() as u8,
                        );
                        p.driver.write_char(x, y, c);
                        c_write_char(&mut p.c, x, y, c);
                    }
                    50..=59 => {
                        let (x, y) = (rng.next_u32() as u8, rng.next_u32() as u8);
                        let len = (rng.next_u32() % 40) as usize;
                        let mut text = vec![0u8; len];
                        rng.bytes(&mut text);
                        if len > 0 {
                            // Texte mit 0 und 0xFF
                            text[(rng.next_u32() as usize) % len] = 0;
                            text[(rng.next_u32() as usize) % len] = 0xFF;
                        }
                        p.driver.write(x, y, &text);
                        c_write(&mut p.c, x, y, &text);
                    }
                    60..=64 => {
                        assert_eq!(p.driver.buffers_synced(), c_synced(&mut p.c), "synced");
                    }
                    65..=74 => {
                        let force = rng.next_u32().is_multiple_of(2);
                        assert_eq!(
                            p.driver.reinit_if_required(&mut p.rust, force),
                            c_reinit(&mut p.c, force),
                            "reinit"
                        );
                    }
                    75..=94 => {
                        assert_eq!(p.driver.draw_screen(&mut p.rust), c_draw(&mut p.c), "draw");
                    }
                    95..=98 => {
                        if font_loading || (dma && tick_us == 3) {
                            // refresh_all ist hier nicht gegen C vergleichbars: Mit DMA und
                            // tick_us 3 braucht C mehr Runden, als Rust nach F-060 zulassen
                            // darf (1000); nach write_nvm wiederholt C ohne Ende, weil
                            // draw_screen bei fontIsLoading unveraendert pos != 0 meldet.
                            assert_eq!(p.driver.draw_screen(&mut p.rust), c_draw(&mut p.c), "draw");
                        } else {
                            p.driver.refresh_all(&mut p.rust);
                            c_refresh(&mut p.c);
                        }
                    }
                    _ => {
                        // write_nvm wartet im Baustein 12 ms, darum nur selten
                        let ch = rng.next_u32() as u8;
                        let mut data = [0u8; 54];
                        rng.bytes(&mut data);
                        assert_eq!(
                            p.driver.write_nvm(&mut p.rust, ch, &data),
                            c_write_nvm(&mut p.c, ch, &data),
                            "write_nvm"
                        );
                        font_loading = true;
                    }
                }
                // Das letzte Zeichen (x 29, y 15) bleibt im Vergleich leer (F-060)
                guard_last(&mut p);
                same_log(&mut p.rust, &mut p.c.sim, "schritt");
            }
            complete(&mut p, "ende");
            check(&mut p, "ende");
        }
    }
}

#[test]
fn signal_change_matches_c() {
    // Automatische Bildnorm: stat wechselt der Reihe nach durch 0..7, je 2 s standing,
    // in Schritten von 40 ms ueber mehrere Sekunden. Beide Seiten muessen gleich
    // zwischen PAL und NTSC umschalten.
    for dma in [false, true] {
        let chip = OsdChip::new();
        let mut p = pair(&chip, dma, 0, &cfg(VideoSystem::Auto, 0, 0)).expect("gefunden");
        guard_last(&mut p);
        same_log(&mut p.rust, &mut p.c.sim, "letztes Zeichen");
        let mut last_rows = p.driver.rows();
        let mut switches = 0;
        for step in 0..400u32 {
            let stat = ((step / 50) % 8) as u8;
            p.rust.chip.stat = stat;
            p.c.sim.chip.stat = stat;
            p.rust.now_us += 40_000;
            p.c.sim.now_us += 40_000;
            assert_eq!(
                p.driver.reinit_if_required(&mut p.rust, false),
                c_reinit(&mut p.c, false),
                "reinit bei stat {stat}"
            );
            complete(&mut p, "signal");
            let rows = p.driver.rows();
            assert_eq!(rows, c_rows(&mut p.c), "Zeilen bei stat {stat}");
            if rows != last_rows {
                switches += 1;
                last_rows = rows;
            }
            check(&mut p, "signal");
        }
        assert!(switches > 0, "kein Umschalten PAL/NTSC bei dma={dma}");
    }
}

#[test]
fn reinit_restores_forgotten_registers() {
    // Der Baustein vergisst seine Register (regs[0] = 0): reinit_if_required
    // stellt alles wieder her.
    for video in [VideoSystem::Pal, VideoSystem::Ntsc] {
        let chip = OsdChip::new();
        let mut p = pair(&chip, false, 0, &cfg(video, 7, 5)).expect("gefunden");
        guard_last(&mut p);
        p.driver.refresh_all(&mut p.rust);
        c_refresh(&mut p.c);
        complete(&mut p, "refresh");
        check(&mut p, "refresh");
        p.rust.chip.regs[0] = 0;
        p.c.sim.chip.regs[0] = 0;
        let rust = p.driver.reinit_if_required(&mut p.rust, true);
        let c = c_reinit(&mut p.c, true);
        assert_eq!(rust, c, "reinit");
        assert!(rust, "verstimmter VM0 wird erkannt");
        complete(&mut p, "reinit");
        check(&mut p, "reinit");
        assert_ne!(p.rust.chip.regs[0], 0, "VM0 wiederhergestellt");
        assert_eq!(p.rust.chip.regs[2], 32 - 7, "HOS wiederhergestellt");
        assert_eq!(p.rust.chip.regs[3], 16 - 5, "VOS wiederhergestellt");
    }
}

#[test]
fn write_nvm_all_chars_matches_c() {
    // Alle 256 Zeichen in den Zeichenspeicher schreiben
    for at in [false, true] {
        let mut chip = OsdChip::new();
        chip.at = at;
        let mut p = pair(&chip, false, 0, &cfg(VideoSystem::Pal, 0, 0)).expect("gefunden");
        guard_last(&mut p);
        same_log(&mut p.rust, &mut p.c.sim, "letztes Zeichen");
        for ch in 0..=255u8 {
            let mut data = [0u8; 54];
            for (i, b) in data.iter_mut().enumerate() {
                *b = ch.wrapping_add(i as u8);
            }
            let rust = p.driver.write_nvm(&mut p.rust, ch, &data);
            let c = c_write_nvm(&mut p.c, ch, &data);
            assert_eq!(rust, c, "write_nvm {ch}");
            assert!(rust, "write_nvm {ch} abgelehnt");
            same_log(&mut p.rust, &mut p.c.sim, "write_nvm");
        }
        check(&mut p, "write_nvm");
        // Zeichenspeicher: 256 Zeichen zu 64 Bytes, die ersten 54 beschrieben
        for ch in 0..256usize {
            for i in 0..54 {
                let wanted = (ch as u8).wrapping_add(i as u8);
                assert_eq!(p.rust.chip.font[ch * 64 + i], wanted, "Font {ch}:{i}");
                assert_eq!(
                    p.rust.chip.font[ch * 64 + i],
                    p.c.sim.chip.font[ch * 64 + i],
                    "Font {ch}:{i} gegen C"
                );
            }
        }
    }
}

/// Baustein, der auf jedes Byte mit 0xFF antwortet (Datenleitung liegt auf 1, F-060).
struct FFChip;

impl Chip for FFChip {
    fn exchange(&mut self, _now: u64, tx: &[u8]) -> Vec<u8> {
        vec![0xFF; tx.len()]
    }
}

/// Baustein, dessen Soft-Reset nie endet: VM0 liefert dauernd das Reset-Bit.
struct ResetStuckChip;

impl Chip for ResetStuckChip {
    fn exchange(&mut self, _now: u64, tx: &[u8]) -> Vec<u8> {
        let mut rx = vec![0; tx.len()];
        if tx.len() == 2 {
            match tx[0] {
                0x8C => rx[1] = 0x1B, // OSDM wie ein echter Baustein
                0x80 => rx[1] = 0x02, // VM0: Reset-Bit bleibt gesetzt
                _ => {}
            }
        }
        rx
    }
}

/// Baustein, dessen Zeichenspeicher nie fertig wird: STAT meldet dauernd NVR_BUSY.
struct NvmStuckChip(OsdChip);

impl Chip for NvmStuckChip {
    fn exchange(&mut self, now: u64, tx: &[u8]) -> Vec<u8> {
        let mut rx = self.0.exchange(now, tx);
        if tx.len() == 2 && tx[0] == 0xA0 {
            rx[1] |= 0x20; // STAT: NVR_BUSY bleibt gesetzt
        }
        rx
    }
}

#[test]
fn f060_stuck_chips_terminate() {
    // Ohne C-Vergleich (F-060): die Wartezeiten sind auf 100 ms begrenzt.
    // Datenleitung auf 1: der Baustein wird nicht gefunden, init endet mit None.
    let mut bus = SimSpi::new(FFChip, false);
    assert!(Max7456::init(&mut bus, &cfg(VideoSystem::Pal, 0, 0)).is_none());

    // Reset endet nie: init wartet höchstens 100 ms und endet mit None.
    let mut bus = SimSpi::new(ResetStuckChip, false);
    assert!(Max7456::init(&mut bus, &cfg(VideoSystem::Pal, 0, 0)).is_none());

    // Zeichenspeicher wird nie fertig: write_nvm wartet höchstens 100 ms, dann false.
    let mut bus = SimSpi::new(NvmStuckChip(OsdChip::new()), false);
    let mut driver = Max7456::init(&mut bus, &cfg(VideoSystem::Pal, 0, 0)).expect("gefunden");
    assert!(!driver.write_nvm(&mut bus, 3, &[0x55; 54]));
}

#[test]
fn f060_last_char_draw_terminates() {
    // Ohne C-Vergleich (F-060): das letzte Zeichen aendern und zeichnen. C liest
    // dort hinter den Puffer; Rust kennt dahinter keine Aenderung mehr.
    for dma in [false, true] {
        let mut bus = SimSpi::new(OsdChip::new(), dma);
        let mut driver = Max7456::init(&mut bus, &cfg(VideoSystem::Pal, 0, 0)).expect("gefunden");
        driver.refresh_all(&mut bus);
        bus.complete();
        driver.write_char(29, 15, b'X');
        let mut rounds = 0;
        while driver.draw_screen(&mut bus) {
            bus.complete();
            rounds += 1;
            assert!(rounds < 2000, "draw_screen endet nicht");
        }
        bus.complete();
        assert!(driver.buffers_synced(), "Puffer synchron");
        assert_eq!(bus.chip.screen[479], b'X', "letztes Zeichen gezeichnet");
    }
}

/// Längster Schreibvorgang im Protokoll.
fn longest(log: &[SpiOp]) -> usize {
    log.iter()
        .map(|op| match op {
            SpiOp::Phase(tx) => tx.len(),
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn f073_full_buffer_ends_auto_increment() {
    // Zwei geänderte Zeichen, dann ein gleiches: je 12 Bytes, nach 20 Gruppen steht der Puffer bei 240.
    // C beginnt noch eine Gruppe und schreibt samt Abschluss 252 Bytes in `spiBuf[250]`.
    let mut p = pair(&OsdChip::new(), true, 0, &cfg(VideoSystem::Pal, 0, 0)).expect("gefunden");
    guard_last(&mut p);
    p.driver.refresh_all(&mut p.rust);
    c_refresh(&mut p.c);
    complete(&mut p, "Anfang");
    p.rust.log.clear();
    p.c.sim.log.clear();
    for i in (0..240u16).filter(|i| i % 3 != 2) {
        let (x, y) = ((i % 30) as u8, (i / 30) as u8);
        p.driver.write_char(x, y, b'A');
        c_write_char(&mut p.c, x, y, b'A');
    }
    c_draw(&mut p.c);
    p.c.complete();
    assert_eq!(longest(&p.c.sim.log), 252, "C läuft über");
    p.driver.draw_screen(&mut p.rust);
    p.rust.complete();
    assert_eq!(longest(&p.rust.log), 242);
    // Der Baustein ist nicht mehr im Autoinkrement-Modus
    assert_eq!(p.rust.chip.regs[4] & 1, 0);
    p.driver.refresh_all(&mut p.rust);
    p.rust.complete();
    assert!(p.driver.buffers_synced());
    assert!((0..240).all(|i| (p.rust.chip.screen[i] == b'A') == (i % 3 != 2)));
}

#[test]
fn f073_random_patterns_fit() {
    let mut rng = Rng::new(73);
    let mut bus = SimSpi::new(OsdChip::new(), true);
    let mut driver = Max7456::init(&mut bus, &cfg(VideoSystem::Pal, 0, 0)).expect("gefunden");
    driver.refresh_all(&mut bus);
    let mut expected = [b' '; 480];
    for _ in 0..500 {
        let density = rng.next_u32() % 8 + 1;
        for (i, want) in expected.iter_mut().enumerate() {
            if rng.next_u32() % 9 < density {
                *want = (rng.next_u32() % 255) as u8; // ohne 0xFF
                driver.write_char((i % 30) as u8, (i / 30) as u8, *want);
            }
        }
        bus.log.clear();
        driver.refresh_all(&mut bus);
        bus.complete();
        assert!(longest(&bus.log) <= 250);
        assert_eq!(bus.chip.screen[..480], expected);
        assert_eq!(bus.chip.regs[4] & 1, 0);
    }
}
