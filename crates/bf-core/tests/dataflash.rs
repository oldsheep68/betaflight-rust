// SPDX-License-Identifier: GPL-3.0-or-later
// T-1806: Datenspeicher in Befehlszeile und MSP — Befehle und MSP-Rahmen
// über `Port::process` gegen einen Speicher im RAM, einmal mit `None`
// (Board ohne Chip) und einmal mit Speicher.

use bf_cli::flash::Geometry;
use bf_core::app::App;
use bf_core::dataflash::{DataFlash, NoFlash};
use bf_core::port::{Port, Serial, SysRequest};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

/// Druckbares Muster für den Speicherinhalt (32..=126).
fn pattern(index: usize) -> u8 {
    32 + (index % 95) as u8
}

/// Zustand des Speicher-Attrappe; die Tests halten eine Kopie des Rc,
/// um ihn zu prüfen.
struct FlashState {
    data: Vec<u8>,
    /// Konfigurierte Zahl der Schritte bis `ready`.
    erase_steps: u32,
    erase_steps_left: u32,
    /// Zahl der tatsächlich gelaufenen `erase_step`-Aufrufe.
    erase_steps_done: u32,
    erasing: bool,
    offset: u32,
    writes: Vec<(u32, Vec<u8>)>,
    verify_result: bool,
}

/// Speicher im RAM (Attrappe für C `flashfs*`/`flash*`).
struct RamFlash {
    state: Rc<RefCell<FlashState>>,
}

impl RamFlash {
    fn new(size: usize, erase_steps: u32) -> (Self, Rc<RefCell<FlashState>>) {
        let state = Rc::new(RefCell::new(FlashState {
            data: (0..size).map(pattern).collect(),
            erase_steps,
            erase_steps_left: 0,
            erase_steps_done: 0,
            erasing: false,
            offset: 100,
            writes: Vec::new(),
            verify_result: true,
        }));
        (
            Self {
                state: Rc::clone(&state),
            },
            state,
        )
    }
}

impl DataFlash for RamFlash {
    fn supported(&self) -> bool {
        true
    }

    fn ready(&mut self) -> bool {
        !self.state.borrow().erasing
    }

    fn sectors(&self) -> u32 {
        2
    }

    fn size(&self) -> u32 {
        self.state.borrow().data.len() as u32
    }

    fn offset(&self) -> u32 {
        self.state.borrow().offset
    }

    fn read(&mut self, address: u32, buf: &mut [u8]) -> usize {
        let state = self.state.borrow();
        let start = address as usize;
        if start >= state.data.len() {
            return 0;
        }
        let n = buf.len().min(state.data.len() - start);
        if let Some(target) = buf.get_mut(..n) {
            target.copy_from_slice(&state.data[start..start + n]);
        }
        n
    }

    fn geometry(&self) -> Option<Geometry> {
        Some(Geometry {
            type_name: "NOR",
            sectors: 2,
            sector_size: 4096,
            pages_per_sector: 16,
            page_size: 256,
            total_size: self.size(),
            jedec_id: 0x1234_5678,
        })
    }

    fn partition(&self, index: usize) -> Option<(&'static str, u32, u32)> {
        match index {
            0 => Some(("FLASHFS  ", 0, 1)),
            _ => None,
        }
    }

    fn erase_all(&mut self) {
        let mut state = self.state.borrow_mut();
        state.erasing = true;
        state.erase_steps_left = state.erase_steps;
        state.offset = 0;
    }

    fn erase_step(&mut self) {
        let mut state = self.state.borrow_mut();
        state.erase_steps_done += 1;
        state.erase_steps_left = state.erase_steps_left.saturating_sub(1);
        if state.erase_steps_left == 0 {
            state.erasing = false;
        }
    }

    fn write(&mut self, address: u32, data: &[u8]) {
        self.state
            .borrow_mut()
            .writes
            .push((address, data.to_vec()));
    }

    fn verify(&mut self) -> bool {
        self.state.borrow().verify_result
    }
}

/// App mit Speicher im RAM; der Test behält den Zustand über `Rc`.
fn app_with_flash(flash: RamFlash) -> App {
    let mut app = App::new();
    let df: &'static mut dyn DataFlash = Box::leak(Box::new(flash));
    app.data_flash = Some(df);
    app
}

/// Serielle Schnittstelle mit begrenztem Sendepuffer. `write` nimmt so
/// viel an, wie Platz ist; die Gegenstelle liest mit `drain` verzögert.
struct MockSerial {
    input: VecDeque<u8>,
    /// Geschrieben, aber von der Gegenstelle noch nicht gelesen.
    tx_buf: VecDeque<u8>,
    /// Von der Gegenstelle gelesene Bytes.
    output: Vec<u8>,
    /// Angebotene Länge je `write`-Aufruf (C: `serialWriteBuf`).
    write_sizes: Vec<usize>,
    capacity: usize,
    connected: bool,
}

impl MockSerial {
    fn new(capacity: usize) -> Self {
        Self {
            input: VecDeque::new(),
            tx_buf: VecDeque::new(),
            output: Vec::new(),
            write_sizes: Vec::new(),
            capacity,
            connected: true,
        }
    }

    fn feed(&mut self, data: &[u8]) {
        self.input.extend(data.iter().copied());
    }

    /// Gegenstelle liest alles aus dem Sendepuffer.
    fn drain(&mut self) {
        self.output.extend(self.tx_buf.drain(..));
    }

    fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }

    /// Verbindung abreißen lassen: Sendepuffer verfällt mit der Hardware.
    fn disconnect(&mut self) {
        self.connected = false;
        self.tx_buf.clear();
    }
}

impl Serial for MockSerial {
    fn read(&mut self) -> Option<u8> {
        self.input.pop_front()
    }

    fn available(&self) -> usize {
        self.input.len()
    }

    fn write(&mut self, data: &[u8]) -> usize {
        if !self.connected {
            return 0;
        }
        self.write_sizes.push(data.len());
        let free = self.capacity.saturating_sub(self.tx_buf.len());
        let n = data.len().min(free);
        self.tx_buf.extend(data.iter().take(n).copied());
        n
    }

    fn write_all(&mut self, data: &[u8]) {
        // C: `serialWriteBuf` wartet auf Platz; nimmt die Gegenstelle
        // nichts ab, verfällt der Rest. Hier passt, was Platz hat.
        if !self.connected {
            return;
        }
        let free = self.capacity.saturating_sub(self.tx_buf.len());
        let n = data.len().min(free);
        self.tx_buf.extend(data.iter().take(n).copied());
    }

    fn tx_free(&self) -> usize {
        self.capacity.saturating_sub(self.tx_buf.len())
    }

    fn is_drained(&self) -> bool {
        self.tx_buf.is_empty()
    }

    fn is_connected(&self) -> bool {
        self.connected
    }
}

/// MSP-V1-Rahmen, Richtung Befehl (`$M<`).
fn msp_v1(cmd: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![b'$', b'M', b'<', payload.len() as u8, cmd];
    let mut crc = payload.len() as u8 ^ cmd;
    out.extend_from_slice(payload);
    for &b in payload {
        crc ^= b;
    }
    out.push(crc);
    out
}

/// Prüft einen MSP-V1-Antwortrahmen (`$M>`) inklusive Prüfsumme und
/// gibt die Nutzdaten zurück.
fn reply_payload(out: &[u8], cmd: u8) -> &[u8] {
    assert!(out.len() >= 6, "reply missing: {out:?}");
    assert_eq!(&out[..3], b"$M>", "direction: {out:?}");
    let len = out[3] as usize;
    assert_eq!(out[4], cmd, "command: {out:?}");
    assert_eq!(out.len(), 5 + len + 1, "frame length: {out:?}");
    let mut crc = out[3] ^ out[4];
    for &b in &out[5..5 + len] {
        crc ^= b;
    }
    assert_eq!(out[5 + len], crc, "checksum: {out:?}");
    &out[5..5 + len]
}

/// Interaktive CLI öffnen (`#`, erst nach 100 ms), Ausgabe verwerfen.
fn enter_cli(io: &mut MockSerial, port: &mut Port, app: &mut App) {
    io.feed(b"#");
    assert_eq!(port.process(io, app, 0), SysRequest::None);
    assert_eq!(port.process(io, app, 100), SysRequest::None);
    io.drain();
    io.take_output();
}

/// Zeile in der interaktiven CLI ausführen, Ausgabe als Bytes.
fn run_cli(
    io: &mut MockSerial,
    port: &mut Port,
    app: &mut App,
    now_ms: u32,
    line: &str,
) -> Vec<u8> {
    io.feed(line.as_bytes());
    io.feed(b"\n");
    port.process(io, app, now_ms);
    io.drain();
    io.take_output()
}

/// MSP_DATAFLASH_SUMMARY (70): mit `None` lauter Nullen, mit Speicher
/// die echten Werte.
#[test]
fn msp_summary_none_and_with_flash() {
    // None: Board ohne Chip.
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new(4096);
    io.feed(&msp_v1(70, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    io.drain();
    let out = io.take_output();
    assert_eq!(reply_payload(&out, 70), &[0; 13]);

    // Mit Speicher.
    let (flash, state) = RamFlash::new(8192, 0);
    let mut app = app_with_flash(flash);
    let mut port = Port::new();
    let mut io = MockSerial::new(4096);
    io.feed(&msp_v1(70, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    io.drain();
    let out = io.take_output();
    let payload = reply_payload(&out, 70);
    assert_eq!(payload.len(), 13);
    // Flags: SUPPORTED | READY.
    assert_eq!(payload[0], 3);
    assert_eq!(u32::from_le_bytes(payload[1..5].try_into().unwrap()), 2);
    assert_eq!(u32::from_le_bytes(payload[5..9].try_into().unwrap()), 8192);
    assert_eq!(
        u32::from_le_bytes(payload[9..13].try_into().unwrap()),
        state.borrow().offset
    );
}

/// MSP_DATAFLASH_READ (71): mit `None` nur der Kopf, mit Speicher die
/// echten Bytes.
#[test]
fn msp_read_none_and_with_flash() {
    // Anfrage: Adresse 0, Länge 16, keine Kompression.
    let request = [0, 0, 0, 0, 16, 0, 0];

    // None.
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new(4096);
    io.feed(&msp_v1(71, &request));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    io.drain();
    let out = io.take_output();
    let payload = reply_payload(&out, 71);
    // Kopf: Adresse, tatsächlich gelesene 0, Kompression 0.
    assert_eq!(payload, &[0, 0, 0, 0, 0, 0, 0]);

    // Mit Speicher.
    let (flash, _state) = RamFlash::new(8192, 0);
    let mut app = app_with_flash(flash);
    let mut port = Port::new();
    let mut io = MockSerial::new(4096);
    io.feed(&msp_v1(71, &request));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    io.drain();
    let out = io.take_output();
    let payload = reply_payload(&out, 71);
    assert_eq!(payload.len(), 4 + 2 + 1 + 16);
    assert_eq!(&payload[0..4], &[0, 0, 0, 0]);
    assert_eq!(u16::from_le_bytes([payload[4], payload[5]]), 16);
    assert_eq!(payload[6], 0);
    for (i, &b) in payload[7..].iter().enumerate() {
        assert_eq!(b, pattern(i), "byte {i}");
    }
}

/// MSP_DATAFLASH_ERASE (72): antwortet sofort mit ACK; mit `None`
/// startet nichts, mit Speicher läuft das Löschen in `process` weiter.
#[test]
fn msp_erase_none_and_with_flash() {
    // None: ACK mit leerer Nutzlast, kein Löschen.
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new(4096);
    io.feed(&msp_v1(72, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    io.drain();
    let out = io.take_output();
    assert_eq!(reply_payload(&out, 72), &[]);
    // Danach funktioniert die nächste Anfrage.
    io.feed(&msp_v1(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, 10), SysRequest::None);
    io.drain();
    let out = io.take_output();
    assert_eq!(reply_payload(&out, 1).len(), 3);

    // Mit Speicher: ACK sofort, Löschen läuft in Schritten weiter.
    let (flash, state) = RamFlash::new(8192, 3);
    let mut app = app_with_flash(flash);
    let mut port = Port::new();
    let mut io = MockSerial::new(4096);
    io.feed(&msp_v1(72, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    io.drain();
    let out = io.take_output();
    assert_eq!(reply_payload(&out, 72), &[]);
    assert!(state.borrow().erasing, "erase did not start");
    for now in [10, 20, 30, 40] {
        assert_eq!(port.process(&mut io, &mut app, now), SysRequest::None);
    }
    assert!(!state.borrow().erasing, "erase did not finish");
    assert_eq!(state.borrow().erase_steps_done, 3);
}

/// Alle fünf `flash_…`-Befehle, einmal mit `None` und einmal mit
/// Speicher.
#[test]
fn cli_flash_commands_none_and_with_flash() {
    // --- None ---
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new(4096);
    enter_cli(&mut io, &mut port, &mut app);

    let out = run_cli(&mut io, &mut port, &mut app, 200, "flash_info");
    let text = String::from_utf8_lossy(&out);
    assert!(
        text.contains("Flash not available (no flash chip detected)"),
        "{text:?}"
    );

    // `flash_erase` ohne FlashFS: C kehrt ohne jede Ausgabe zurück.
    let out = run_cli(&mut io, &mut port, &mut app, 300, "flash_erase");
    let text = String::from_utf8_lossy(&out);
    assert!(!text.contains("Erasing"), "{text:?}");
    assert!(text.contains("# "), "prompt missing: {text:?}");

    let out = run_cli(&mut io, &mut port, &mut app, 400, "flash_read 0 8");
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Reading 8 bytes at 0:"), "{text:?}");

    let out = run_cli(&mut io, &mut port, &mut app, 500, "flash_scan");
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Verifying"), "{text:?}");

    let out = run_cli(&mut io, &mut port, &mut app, 600, "flash_write 16 hi");
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Wrote 2 bytes at 16."), "{text:?}");

    // --- Mit Speicher ---
    let (flash, state) = RamFlash::new(8192, 0);
    let mut app = app_with_flash(flash);
    let mut port = Port::new();
    let mut io = MockSerial::new(4096);
    enter_cli(&mut io, &mut port, &mut app);

    let out = run_cli(&mut io, &mut port, &mut app, 200, "flash_info");
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Flash type=NOR"), "{text:?}");
    assert!(text.contains("totalSize=8192"), "{text:?}");
    assert!(text.contains("JEDEC ID=0x12345678"), "{text:?}");
    assert!(text.contains("FlashFS size=8192, usedSize=100"), "{text:?}");

    let out = run_cli(&mut io, &mut port, &mut app, 300, "flash_read 0 8");
    let text = String::from_utf8_lossy(&out);
    let expected: String = (0..8).map(pattern).map(char::from).collect();
    assert!(
        text.contains(&format!("Reading 8 bytes at 0:\r\n{expected}\r\n")),
        "{text:?}"
    );

    let out = run_cli(&mut io, &mut port, &mut app, 400, "flash_scan");
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Verifying"), "{text:?}");
    assert!(text.contains("Success"), "{text:?}");

    let out = run_cli(&mut io, &mut port, &mut app, 500, "flash_write 16 hello");
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Wrote 5 bytes at 16."), "{text:?}");
    assert_eq!(
        state.borrow().writes,
        vec![(16u32, b"hello".to_vec())],
        "write not recorded"
    );

    // `flash_erase` mit Speicher läuft (Details im Schritt-Test).
    let out = run_cli(&mut io, &mut port, &mut app, 600, "flash_erase");
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Erasing, please wait ..."), "{text:?}");
}

/// Löschen über MSP mit 1, 5 und 130 Schritten; dazwischen beantwortet
/// MSP weiterhin andere Anfragen.
#[test]
fn erase_via_msp_steps_and_other_requests_continue() {
    for steps in [1u32, 5, 130] {
        let (flash, state) = RamFlash::new(8192, steps);
        let mut app = app_with_flash(flash);
        let mut port = Port::new();
        let mut io = MockSerial::new(4096);

        io.feed(&msp_v1(72, &[]));
        assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
        io.drain();
        let out = io.take_output();
        assert_eq!(reply_payload(&out, 72), &[], "steps={steps}");
        assert!(state.borrow().erasing, "steps={steps}");

        // Solange das Löschen läuft, kommt je Aufruf ein Schritt voran
        // und eine andere MSP-Anfrage wird beantwortet.
        let mut now = 10u32;
        let mut idents: usize = 0;
        while state.borrow().erasing {
            io.feed(&msp_v1(1, &[]));
            assert_eq!(port.process(&mut io, &mut app, now), SysRequest::None);
            io.drain();
            let out = io.take_output();
            assert_eq!(reply_payload(&out, 1).len(), 3, "steps={steps}");
            idents += 1;
            now += 10;
            assert!(
                idents <= steps as usize + 1,
                "erase did not finish: {steps}"
            );
        }
        assert_eq!(idents, steps as usize, "steps={steps}");
        assert_eq!(state.borrow().erase_steps_done, steps, "steps={steps}");
    }
}

/// Löschen über die Befehlszeile mit 1, 5 und 130 Schritten: bis
/// «Done.» nimmt die CLI keine Eingabe an, verwirft aber keine; das
/// Prompt erscheint erst nach «Done.», die wartende Eingabe geht nicht
/// verloren.
#[test]
fn erase_via_cli_steps_and_input_is_not_lost() {
    for steps in [1u32, 5, 130] {
        let (flash, state) = RamFlash::new(8192, steps);
        let mut app = app_with_flash(flash);
        let mut port = Port::new();
        let mut io = MockSerial::new(4096);
        enter_cli(&mut io, &mut port, &mut app);

        let out = run_cli(&mut io, &mut port, &mut app, 200, "flash_erase");
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("Erasing, please wait ..."), "{text:?}");
        // Das Prompt erscheint noch nicht (C: erst nach «Done.»).
        assert!(!text.contains("# "), "steps={steps}: {text:?}");
        assert!(!text.contains("Done."), "steps={steps}: {text:?}");

        // Eingabe während des Löschens: sie bleibt stehen.
        io.feed(b"get\n");

        let mut dots = 0usize;
        let mut now = 300u32;
        let mut done_out = Vec::new();
        for _ in 0..steps + 3 {
            assert_eq!(port.process(&mut io, &mut app, now), SysRequest::None);
            io.drain();
            let out = io.take_output();
            let text = String::from_utf8_lossy(&out);
            if text.contains("Done.") {
                done_out = out;
                break;
            }
            // Während des Löschens kommt keine Eingabe an: nur Punkte.
            assert!(!text.contains('g'), "steps={steps}: {text:?}");
            assert!(!text.contains("# "), "steps={steps}: {text:?}");
            dots += text.matches('.').count();
            now += 100;
        }
        assert_eq!(dots, steps as usize, "steps={steps}");
        assert_eq!(state.borrow().erase_steps_done, steps, "steps={steps}");
        // «Done.» und danach erst das Prompt.
        let done_text = String::from_utf8_lossy(&done_out);
        assert!(
            done_text.ends_with("Done.\r\n\r\n# "),
            "steps={steps}: {done_text:?}"
        );

        // Die wartende Eingabe wird jetzt verarbeitet.
        assert_eq!(port.process(&mut io, &mut app, now), SysRequest::None);
        io.drain();
        let out = io.take_output();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("get"), "steps={steps}: {text:?}");
        assert!(text.contains(" = "), "steps={steps}: {text:?}");
    }
}

/// Lesen von 4096 Bytes über USB mit einem Sendepuffer von nur 64 Bytes,
/// der verzögert geleert wird: Rahmen vollständig, Prüfsumme richtig.
#[test]
fn read_4096_bytes_with_64_byte_tx_buffer_drained_late() {
    let (flash, _state) = RamFlash::new(8192, 0);
    let mut app = app_with_flash(flash);
    let mut port = Port::new();
    let mut io = MockSerial::new(64);

    // Anfrage: Adresse 0, Länge 4096, keine Kompression.
    let request = [0, 0, 0, 0, 0x00, 0x10, 0];
    io.feed(&msp_v1(71, &request));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);

    // Der Rahmen ist 7 Kopf + 4103 Nutzdaten + 1 Prüfsumme = 4111 Byte.
    const TOTAL: usize = 7 + 4103 + 1;
    let mut received = Vec::new();
    let mut now = 10u32;
    for round in 0..300 {
        if received.len() >= TOTAL {
            break;
        }
        // Die Gegenstelle liest verzögert: nicht in jeder Runde.
        if round % 3 != 2 {
            io.drain();
            received.extend(io.take_output());
        }
        assert_eq!(port.process(&mut io, &mut app, now), SysRequest::None);
        now += 10;
    }
    io.drain();
    received.extend(io.take_output());
    assert_eq!(received.len(), TOTAL, "frame incomplete");

    // Kopf: `$M>`, JUMBO (255), Befehl 71, echte Länge 4103.
    assert_eq!(&received[..3], b"$M>");
    assert_eq!(received[3], 255);
    assert_eq!(received[4], 71);
    assert_eq!(
        u16::from_le_bytes([received[5], received[6]]),
        4103,
        "jumbo size"
    );
    // Nutzdaten: Adresse, gelesene Länge, Kompression 0, dann die Bytes.
    assert_eq!(&received[7..11], &[0, 0, 0, 0]);
    assert_eq!(u16::from_le_bytes([received[11], received[12]]), 4096);
    assert_eq!(received[13], 0);
    for i in 0..4096 {
        assert_eq!(received[14 + i], pattern(i), "byte {i}");
    }
    // Prüfsumme über Kopf ab Byte 3 und Nutzdaten.
    let mut crc = 0u8;
    for &b in &received[3..TOTAL - 1] {
        crc ^= b;
    }
    assert_eq!(received[TOTAL - 1], crc, "checksum");
}

/// Abbruch: Die Verbindung bricht während einer langen Antwort ab,
/// danach funktioniert die nächste Anfrage.
#[test]
fn abort_during_long_reply_then_next_request_works() {
    let (flash, _state) = RamFlash::new(8192, 0);
    let mut app = app_with_flash(flash);
    let mut port = Port::new();
    let mut io = MockSerial::new(64);

    // Lange Antwort beginnen (4096 Bytes lesen).
    let request = [0, 0, 0, 0, 0x00, 0x10, 0];
    io.feed(&msp_v1(71, &request));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    io.drain();
    let partial = io.take_output();
    assert!(
        !partial.is_empty() && partial.len() < 4111,
        "no partial frame"
    );

    // Verbindung bricht ab, dann wieder da.
    io.disconnect();
    assert_eq!(port.process(&mut io, &mut app, 10), SysRequest::None);
    io.connected = true;

    // Die nächste Anfrage funktioniert wieder vollständig.
    io.feed(&msp_v1(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, 20), SysRequest::None);
    io.drain();
    let out = io.take_output();
    assert_eq!(out.len(), 9, "stale bytes before reply: {out:?}");
    assert_eq!(reply_payload(&out, 1).len(), 3);
}

/// Grenze des Antwortpuffers wie in C: `mspFcDataFlashReadCommand`
/// begrenzt die Leselänge auf `sbufBytesRemaining(dst) - 16` mit
/// `MSP_PORT_OUTBUF_SIZE` 4112, also auf 4096 Nutzbytes
/// (msp.c:3034-3055, msp_serial.h:108-115). Eine Anfrage über
/// 4096 Byte hinaus liefert genau 4096 Nutzbytes, nicht mehr.
#[test]
fn read_beyond_4096_bytes_is_capped_like_c() {
    let (flash, _state) = RamFlash::new(8192, 0);
    let mut app = app_with_flash(flash);
    let mut port = Port::new();
    let mut io = MockSerial::new(8192);

    // Anfrage: Adresse 0, Länge 5000 (0x1388), keine Kompression.
    let request = [0, 0, 0, 0, 0x88, 0x13, 0];
    io.feed(&msp_v1(71, &request));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    io.drain();
    let out = io.take_output();

    // Rahmen: 7 Kopf + 4103 Nutzdaten + 1 Prüfsumme = 4111 Byte.
    const TOTAL: usize = 7 + 4103 + 1;
    assert_eq!(out.len(), TOTAL, "frame length");
    assert_eq!(&out[..3], b"$M>");
    assert_eq!(out[3], 255, "jumbo marker");
    assert_eq!(out[4], 71, "command");
    assert_eq!(u16::from_le_bytes([out[5], out[6]]), 4103, "jumbo size");
    // Nutzdaten: Adresse, tatsächlich gelesene Länge, Kompression 0.
    assert_eq!(&out[7..11], &[0, 0, 0, 0], "address");
    assert_eq!(
        u16::from_le_bytes([out[11], out[12]]),
        4096,
        "read count must be capped at 4096 like C"
    );
    assert_eq!(out[13], 0, "compression");
    for i in 0..4096 {
        assert_eq!(out[14 + i], pattern(i), "byte {i}");
    }
    let mut crc = 0u8;
    for &b in &out[3..TOTAL - 1] {
        crc ^= b;
    }
    assert_eq!(out[TOTAL - 1], crc, "checksum");
}

/// Ohne Löschauftrag läuft kein Löschschritt — auch nicht, wenn der
/// Speicher zu Beginn nicht bereit ist. C: `flashfsEraseAsync`
/// (flashfs.c:461) läuft nur nach `flashfsEraseCompletely`.
#[test]
fn no_erase_steps_without_erase_order() {
    let (flash, state) = RamFlash::new(8192, 0);
    {
        // Speicher von Anfang an beschäftigt (mitten im Löschen).
        let mut s = state.borrow_mut();
        s.erasing = true;
        s.erase_steps_left = 2;
    }
    let mut app = app_with_flash(flash);
    let mut port = Port::new();
    let mut io = MockSerial::new(4096);

    for now in [0u32, 10, 20, 30] {
        assert_eq!(port.process(&mut io, &mut app, now), SysRequest::None);
    }
    io.drain();
    assert_eq!(
        state.borrow().erase_steps_done,
        0,
        "erase step without erase order"
    );
    assert!(state.borrow().erasing, "erase finished without order");
    assert!(io.take_output().is_empty(), "unexpected output");
}

/// Wird der Speicher während eines MSP-Löschens abgezogen, endet das
/// Löschen (C: ohne Volume ist `flashfsIsReady` falsch, der Async-Zustand
/// wird nicht weitergeführt). Ein danach angekoppelter, beschäftigter
/// Speicher bekommt keine fremden Löschschritte mehr.
#[test]
fn msp_erase_stops_when_flash_is_removed() {
    let (flash_a, state_a) = RamFlash::new(8192, 5);
    let mut app = app_with_flash(flash_a);
    let mut port = Port::new();
    let mut io = MockSerial::new(4096);

    io.feed(&msp_v1(72, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    io.drain();
    let _ = io.take_output();
    assert!(state_a.borrow().erasing, "erase did not start");

    // Ein Schritt läuft, dann wird der Speicher abgezogen.
    assert_eq!(port.process(&mut io, &mut app, 10), SysRequest::None);
    assert_eq!(
        state_a.borrow().erase_steps_done,
        1,
        "no step while erasing"
    );
    app.data_flash = None;
    assert_eq!(port.process(&mut io, &mut app, 20), SysRequest::None);

    // Ein anderer, beschäftigter Speicher wird angekoppelt.
    let (flash_b, state_b) = RamFlash::new(8192, 0);
    {
        let mut s = state_b.borrow_mut();
        s.erasing = true;
        s.erase_steps_left = 3;
    }
    let df: &'static mut dyn DataFlash = Box::leak(Box::new(flash_b));
    app.data_flash = Some(df);
    assert_eq!(port.process(&mut io, &mut app, 30), SysRequest::None);
    assert_eq!(
        state_b.borrow().erase_steps_done,
        0,
        "foreign erase step on re-attached flash"
    );
    assert!(
        state_b.borrow().erasing,
        "foreign erase finished on re-attached flash"
    );
}

/// Der Port reicht der Schnittstelle nie ein leeres Datenstück an:
/// C sendet Kopf, Nutzdaten und Prüfsumme je als nicht-leeres Stück
/// (`mspSerialSendFrame`, msp_serial.c:363; `serialWriteBuf` läuft mit
/// `while (len)`, serial.c). Ein leerer `write`-Aufruf wäre für manche
/// USB-Stapel ein Vertragsbruch.
#[test]
fn frame_send_never_offers_an_empty_chunk() {
    let mut app = App::new();
    let mut port = Port::new();
    let mut io = MockSerial::new(64);

    io.feed(&msp_v1(1, &[]));
    assert_eq!(port.process(&mut io, &mut app, 0), SysRequest::None);
    io.drain();
    let out = io.take_output();
    assert_eq!(out.len(), 9, "{out:?}");
    assert_eq!(reply_payload(&out, 1).len(), 3);
    assert!(
        io.write_sizes.iter().all(|&n| n > 0),
        "empty write offer: {:?}",
        io.write_sizes
    );
    assert_eq!(io.write_sizes.iter().sum::<usize>(), 9);
}

/// Vertrag von [`NoFlash`] (C: Board ohne Chip, `flashfsIsSupported`
/// falsch, `totalSize` 0): jede Methode liefert den Wert «kein Chip» —
/// die Übersicht besteht aus lauter Nullen und `flash_info` meldet
/// «Flash not available (no flash chip detected)». Über `Port` sind
/// diese Werte wegen der Absicherung durch `supported()`/`geometry()`
/// nicht erreichbar; der Vertrag gilt darum direkt an der Schnittstelle.
#[test]
fn no_flash_contract_is_all_zero() {
    let mut nf = NoFlash;
    assert!(!nf.supported());
    assert!(!nf.ready());
    assert_eq!(nf.sectors(), 0, "sectors without chip");
    assert_eq!(nf.size(), 0, "size without chip");
    assert_eq!(nf.offset(), 0, "offset without chip");
    let mut buf = [0xAA; 8];
    assert_eq!(nf.read(0, &mut buf), 0, "read without chip");
    assert_eq!(buf, [0xAA; 8], "read without chip must not write");
    assert!(nf.geometry().is_none(), "geometry without chip");
    assert!(nf.partition(0).is_none(), "partition without chip");
    assert!(!nf.verify(), "verify without chip");
    // Ohne Chip wirkungslos, darf nicht paniken.
    nf.erase_all();
    nf.erase_step();
    nf.write(0, b"x");
}
