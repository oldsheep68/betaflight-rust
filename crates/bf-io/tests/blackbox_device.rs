// SPDX-License-Identifier: GPL-3.0-or-later
mod common;

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use bf_config::gen_pg::BlackboxConfig;
use bf_hal_api::serial::Serial;
use bf_io::blackbox::device::{
    header_bytes_per_iteration, two_stop_bits, FlashLog, FlashLogStore, SerialLog,
};
use bf_io::blackbox::encoding::Sink;
use bf_io::blackbox::{Budget, Device};
use bf_oracle::Rng;
use common::blackbox::{boot, open};
use common::{Pipe, PORT};

/// Baudraten nach Index. C: `baudRates` (src/main/io/serial.c:258)
const BAUD_RATES: [u32; 16] = [
    0, 9600, 19200, 38400, 57600, 115200, 230400, 250000, 400000, 460800, 500000, 921600,
    1_000_000, 1_500_000, 2_000_000, 2_470_000,
];

/// C: `MODE_TX` (src/main/drivers/serial.h:32)
const MODE_TX: u32 = 1 << 1;
/// C: `SERIAL_STOPBITS_2` (src/main/drivers/serial.h:40)
const SERIAL_STOPBITS_2: u32 = 1 << 1;

#[test]
fn header_bytes_like_c() {
    let (fc, mut cfg) = boot(|_| {});
    for baud in 0..BAUD_RATES.len() as u8 {
        for looptime in [0u32, 31, 62, 125, 250, 500, 1000, 10000, 100000] {
            cfg.get_mut::<BlackboxConfig>().blackbox_baud = baud;
            fc.set_config(&cfg);
            fc.write("targetPidLooptime", looptime);
            // SAFETY: Signatur aus blackbox_io.h.
            assert!(
                unsafe { fc.func::<extern "C" fn() -> bool>("blackboxDeviceOpen")() },
                "C öffnet UART3 nicht (Baudindex {baud})"
            );
            let c = fc.read::<u8>("blackbox_io.c:blackboxMaxHeaderBytesPerIteration");
            assert_eq!(
                header_bytes_per_iteration(baud, looptime),
                c,
                "Baudindex {baud}, Looptime {looptime} µs"
            );
            match fc.uart_settings(PORT) {
                Some((rate, mode, options)) => {
                    assert_eq!(rate, BAUD_RATES[usize::from(baud)], "Baudrate");
                    assert_eq!(mode, MODE_TX, "Modus");
                    assert_eq!(
                        options & SERIAL_STOPBITS_2 != 0,
                        two_stop_bits(baud),
                        "Stoppbits bei Baudindex {baud}"
                    );
                }
                // BAUD_AUTO überträgt mit Baudrate 0, die der Shim als "nicht offen" meldet
                None => assert_eq!(baud, 0, "nur BAUD_AUTO hat die Baudrate 0"),
            }
            // SAFETY: Signatur aus blackbox_io.h.
            unsafe { fc.func::<extern "C" fn()>("blackboxDeviceClose")() };
        }
    }
}

/// Serielle Schnittstelle, die die freien Plätze von C an `blackboxPort` nachbildet;
/// die geschriebenen Bytes sammelt sie wie `common::Pipe`.
struct CSerial {
    /// C: `blackboxPort`
    port: *const c_void,
    /// C: `serialTxBytesFree` (src/main/drivers/serial.h:142)
    tx_free: extern "C" fn(*const c_void) -> u32,
    pipe: Pipe,
}

impl Serial for CSerial {
    fn read(&mut self) -> Option<u8> {
        self.pipe.read()
    }
    fn available(&self) -> usize {
        self.pipe.available()
    }
    fn write(&mut self, data: &[u8]) -> usize {
        self.pipe.write(data)
    }
    fn write_all(&mut self, data: &[u8]) {
        self.pipe.write_all(data)
    }
    fn tx_free(&self) -> usize {
        // `port` ist der von C geöffnete Port und bleibt es für die Testdauer.
        (self.tx_free)(self.port) as usize
    }
    fn is_drained(&self) -> bool {
        self.pipe.is_drained()
    }
    fn is_connected(&self) -> bool {
        self.pipe.is_connected()
    }
}

#[test]
fn budget_like_c() {
    let (fc, _cfg) = boot(|_| {});
    open(&fc);
    let port = fc.read::<*const c_void>("blackbox_io.c:blackboxPort");
    assert!(!port.is_null(), "C hat keinen Port geöffnet");
    // SAFETY: Signaturen aus drivers/serial.h und blackbox_io.h.
    let (tx_free, replenish, reserve, write) = unsafe {
        (
            fc.func::<extern "C" fn(*const c_void) -> u32>("serialTxBytesFree"),
            fc.func::<extern "C" fn()>("blackboxReplenishHeaderBudget"),
            fc.func::<extern "C" fn(i32) -> u8>("blackboxDeviceReserveBufferSpace"),
            fc.func::<extern "C" fn(u8)>("blackboxWrite"),
        )
    };
    let header_bytes = fc.read::<u8>("blackbox_io.c:blackboxMaxHeaderBytesPerIteration");
    // Beide Seiten starten mit leerem Budget.
    fc.write("blackboxHeaderBudget", 0i32);

    let mut serial = CSerial {
        port,
        tx_free,
        pipe: Pipe::default(),
    };
    let mut budget = Budget(0);
    let rng = &mut Rng::new(1368);
    let mut c_bytes = Vec::new();
    let mut since_drain = 0usize;
    for tick in 0..5000 {
        {
            let mut log = SerialLog::new(&mut serial, header_bytes);
            // Ein Takt: Budget auffüllen, Platz anfragen, Bytes schreiben
            replenish();
            budget.replenish(&mut log);
            assert_eq!(
                budget.0,
                fc.read::<i32>("blackboxHeaderBudget"),
                "Budget in Takt {tick}"
            );
            let free = tx_free(port);
            assert_eq!(log.free_space(), free as i32, "freier Platz in Takt {tick}");
            let bytes = (rng.next_u32() % 2200) as i32 - 100;
            let c_reserve = reserve(bytes);
            assert_eq!(
                budget.reserve(&mut log, bytes),
                c_reserve == 0,
                "Reserve von {bytes} Bytes in Takt {tick} (C meldet {c_reserve})"
            );
            for _ in 0..rng.next_u32() % 70 {
                let byte = rng.next_u32() as u8;
                write(byte);
                log.write(byte);
                since_drain += 1;
            }
        }
        if since_drain >= 1000 {
            c_bytes.extend(fc.serial_tx(PORT));
            since_drain = 0;
            assert_eq!(serial.pipe.tx, c_bytes, "Bytes bis Takt {tick}");
        }
    }
    c_bytes.extend(fc.serial_tx(PORT));
    assert_eq!(serial.pipe.tx, c_bytes, "Bytes insgesamt");
}

/// Serielle Schnittstelle mit einstellbar freiem Platz; sammelt die geschriebenen Bytes.
struct FixedSerial {
    free: usize,
    drained: bool,
    tx: Vec<u8>,
}

impl Serial for FixedSerial {
    fn read(&mut self) -> Option<u8> {
        None
    }
    fn available(&self) -> usize {
        0
    }
    fn write(&mut self, data: &[u8]) -> usize {
        self.tx.extend_from_slice(data);
        data.len()
    }
    fn write_all(&mut self, data: &[u8]) {
        self.tx.extend_from_slice(data);
    }
    fn tx_free(&self) -> usize {
        self.free
    }
    fn is_drained(&self) -> bool {
        self.drained
    }
    fn is_connected(&self) -> bool {
        true
    }
}

#[test]
fn serial_methods() {
    // Voller Sendepuffer: die Bytes gehen still verloren, wie in C.
    let mut port = FixedSerial {
        free: 0,
        drained: true,
        tx: Vec::new(),
    };
    {
        let mut log = SerialLog::new(&mut port, 7);
        log.write(0x11);
        log.write(0x22);
        assert!(log.open());
        assert!(log.begin_log());
        assert!(log.end_log(true));
        assert!(log.end_log(false));
        assert!(!log.is_full());
        assert_eq!(log.free_space(), 0);
        assert_eq!(log.header_bytes_per_iteration(), 7);
        assert!(log.flush_force());
        assert!(log.flush_complete());
        log.flush();
        log.close();
        log.erase_all();
        assert!(log.is_erased());
    }
    assert!(
        port.tx.is_empty(),
        "bei vollem Puffer geht das Byte verloren"
    );

    // Platz im Puffer: die Bytes kommen an.
    let mut port = FixedSerial {
        free: 8,
        drained: false,
        tx: Vec::new(),
    };
    {
        let mut log = SerialLog::new(&mut port, 7);
        log.write(0x11);
        log.write(0x22);
        assert_eq!(log.free_space(), 8);
        assert!(!log.flush_force());
        assert!(!log.flush_complete());
    }
    assert_eq!(port.tx, [0x11, 0x22]);
}

/// Aufrufe an den Flash-Speicher. C: die Funktionen aus io/flashfs.c
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Call {
    IsSupported,
    IsEof,
    IsReady,
    BufferFree,
    WriteByte(u8),
    FlushAsync(bool),
    EraseAll,
    Close,
}

type Calls = Rc<RefCell<Vec<Call>>>;

/// Flash-Speicher, der jeden Aufruf mitschreibt.
#[derive(Default)]
struct Store {
    calls: Calls,
    supported: bool,
    eof: bool,
    ready: bool,
    free: u32,
    flush_result: bool,
}

impl FlashLogStore for Store {
    fn is_supported(&self) -> bool {
        self.calls.borrow_mut().push(Call::IsSupported);
        self.supported
    }
    fn is_eof(&self) -> bool {
        self.calls.borrow_mut().push(Call::IsEof);
        self.eof
    }
    fn is_ready(&mut self) -> bool {
        self.calls.borrow_mut().push(Call::IsReady);
        self.ready
    }
    fn buffer_free(&self) -> u32 {
        self.calls.borrow_mut().push(Call::BufferFree);
        self.free
    }
    fn write_byte(&mut self, byte: u8) {
        self.calls.borrow_mut().push(Call::WriteByte(byte));
    }
    fn flush_async(&mut self, force: bool) -> bool {
        self.calls.borrow_mut().push(Call::FlushAsync(force));
        self.flush_result
    }
    fn erase_all(&mut self) {
        self.calls.borrow_mut().push(Call::EraseAll);
    }
    fn close(&mut self) {
        self.calls.borrow_mut().push(Call::Close);
    }
}

/// Prüft die seit der letzten Leerung aufgeschriebenen Aufrufe.
fn expect(calls: &Calls, expected: &[Call]) {
    assert_eq!(calls.borrow().as_slice(), expected);
    calls.borrow_mut().clear();
}

#[test]
fn flash_methods() {
    let mut store = Store {
        supported: true,
        ready: true,
        free: 100,
        flush_result: true,
        ..Default::default()
    };
    let calls = store.calls.clone();

    {
        let mut log = FlashLog::new(&mut store);
        assert!(log.open());
    }
    expect(&calls, &[Call::IsSupported, Call::IsEof]);
    {
        let mut log = FlashLog::new(&mut store);
        assert!(log.begin_log());
        assert!(log.end_log(true));
        assert!(log.end_log(false));
    }
    expect(&calls, &[]);
    {
        let log = FlashLog::new(&mut store);
        assert!(!log.is_full());
    }
    expect(&calls, &[Call::IsEof]);
    {
        let mut log = FlashLog::new(&mut store);
        assert_eq!(log.free_space(), 100);
        assert_eq!(log.header_bytes_per_iteration(), 64);
    }
    expect(&calls, &[Call::BufferFree]);
    {
        let mut log = FlashLog::new(&mut store);
        assert!(log.flush_force());
        assert!(log.flush_complete());
        log.flush();
    }
    expect(
        &calls,
        &[
            Call::FlushAsync(true),
            Call::FlushAsync(true),
            Call::FlushAsync(false),
        ],
    );
    {
        let mut log = FlashLog::new(&mut store);
        log.erase_all();
        assert!(log.is_erased());
        log.close();
        log.write(0xAB);
    }
    expect(
        &calls,
        &[
            Call::EraseAll,
            Call::IsReady,
            Call::Close,
            Call::WriteByte(0xAB),
        ],
    );
    // Meldet der Speicher, dass noch nicht alles geschrieben ist
    store.flush_result = false;
    {
        let mut log = FlashLog::new(&mut store);
        assert!(!log.flush_force());
    }
    expect(&calls, &[Call::FlushAsync(true)]);
}

#[test]
fn flash_open_and_erased() {
    // Nicht vorhanden: open bricht ab, bevor nach dem Ende gefragt wird
    let mut store = Store::default();
    let calls = store.calls.clone();
    {
        let mut log = FlashLog::new(&mut store);
        assert!(!log.open());
    }
    expect(&calls, &[Call::IsSupported]);

    // Speicher voll
    let mut store = Store {
        supported: true,
        eof: true,
        ..Default::default()
    };
    let calls = store.calls.clone();
    {
        let mut log = FlashLog::new(&mut store);
        assert!(!log.open());
        assert!(log.is_full());
    }
    expect(&calls, &[Call::IsSupported, Call::IsEof, Call::IsEof]);

    // Noch beschäftigt: das Löschen läuft, also ist noch nichts gelöscht
    let mut store = Store {
        supported: true,
        ..Default::default()
    };
    let calls = store.calls.clone();
    {
        let mut log = FlashLog::new(&mut store);
        assert!(log.open());
        assert!(!log.is_erased());
    }
    expect(&calls, &[Call::IsSupported, Call::IsEof, Call::IsReady]);
    // Löschen fertig
    store.ready = true;
    {
        let mut log = FlashLog::new(&mut store);
        assert!(log.is_erased());
    }
    expect(&calls, &[Call::IsReady]);
}

#[test]
fn flash_reserve_flushes_once() {
    let mut store = Store {
        supported: true,
        free: 10,
        ..Default::default()
    };
    let calls = store.calls.clone();
    let mut log = FlashLog::new(&mut store);
    let budget = Budget(4);
    // Passt nicht ins Budget, wohl aber in den freien Platz: kein Flush
    assert!(!budget.reserve(&mut log, 8));
    expect(&calls, &[Call::BufferFree]);
    // Passt weder ins Budget noch in den freien Platz: genau ein Flush
    assert!(!budget.reserve(&mut log, 20));
    expect(&calls, &[Call::BufferFree, Call::FlushAsync(true)]);
    // Passt ins Budget: gar keine Aufrufe
    assert!(budget.reserve(&mut log, 4));
    expect(&calls, &[]);
}
