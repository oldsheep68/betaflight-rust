// SPDX-License-Identifier: GPL-3.0-or-later
//! Antworten auf MSP_DATAFLASH_SUMMARY und MSP_DATAFLASH_READ: Übersicht gegen das
//! C-Original, Lesen in altem und neuem Format, mit und ohne Kompression.
//!
//! Der C-Bau in `bf-oracle-fc` hat kein `USE_FLASHFS` (siehe spec/oracle-fc.md,
//! shim-full/target.h): `serializeDataflashSummaryReply` schreibt dort immer den
//! Zweig "nicht unterstützt", und `serializeDataflashReadReply` /
//! `mspFcDataFlashReadCommand` sind nicht übersetzt. Darum vergleicht dieser Test
//! die Übersicht ohne Speicher Byte für Byte gegen C und die Leseantworten gegen
//! die Bytereihen aus msp.c:550-672; die komprimierte Nutzlast zusätzlich gegen
//! das laufende C-Original (`huffmanEncodeBufStreaming` mit derselben Stückfolge).
mod common;

use std::ffi::c_void;

use bf_common::sbuf::{Reader, Writer};
use bf_io::blackbox::download::{read, summary, LogStore, MSP_DATAFLASH_ERASE, MSP_DATAFLASH_READ};
use bf_io::huffman::TABLE;
use bf_oracle::Rng;
use bf_oracle_fc::Fc;
use common::assert_bytes;

/// Speicher nach dem Vorbild von `flashfsReadAbs` (io/flashfs.c:573): `max_read`
/// erzwingt kurze Antworten. Jeder Zugriff wird mit Adresse und gelesenen Daten
/// protokolliert; ein Zugriff, der ganz oder teilweise ausserhalb des Speichers
/// liegt, lässt den Test fehlschlagen. Die Schicht darf nie ausserhalb des
/// Volumens lesen (Aufgabe T-1800); C klemmt in `flashfsReadAbs` zwar selbst
/// (io/flashfs.c:575), ein Aufruf mit einem Bereich über dem Ende wäre hier
/// trotzdem ein Fehler und soll nicht still geklemmt werden.
struct Store {
    mem: Vec<u8>,
    supported: bool,
    ready: bool,
    sectors: u32,
    offset: u32,
    max_read: usize,
    reads: Vec<(u32, Vec<u8>)>,
}

impl Store {
    fn new(mem: Vec<u8>) -> Self {
        Self {
            mem,
            supported: true,
            ready: true,
            sectors: 16,
            offset: 0,
            max_read: usize::MAX,
            reads: Vec::new(),
        }
    }
}

impl LogStore for Store {
    fn supported(&self) -> bool {
        self.supported
    }
    fn ready(&mut self) -> bool {
        self.ready
    }
    fn sectors(&self) -> u32 {
        self.sectors
    }
    fn size(&self) -> u32 {
        self.mem.len() as u32
    }
    fn offset(&self) -> u32 {
        self.offset
    }
    fn read(&mut self, address: u32, buf: &mut [u8]) -> usize {
        let size = self.mem.len() as u64;
        assert!(
            u64::from(address) + buf.len() as u64 <= size,
            "Lesezugriff ausserhalb des Speichers: {address:#x} + {} Byte bei Grösse {size:#x}",
            buf.len()
        );
        let n = buf.len().min(self.max_read);
        let data = self.mem[address as usize..address as usize + n].to_vec();
        buf[..n].copy_from_slice(&data);
        self.reads.push((address, data));
        n
    }
}

/// Stellt die Anfrage und liefert die Antwortbytes; `out` ist die Grösse des
/// Antwortpuffers.
fn ask(store: &mut Store, request: &[u8], out: usize) -> Vec<u8> {
    let mut r = Reader::new(request);
    let mut buf = vec![0u8; out];
    let mut w = Writer::new(&mut buf);
    read(store, &mut r, &mut w);
    w.as_slice().to_vec()
}

/// Altes Format: nur die Adresse.
fn req_legacy(address: u32) -> Vec<u8> {
    address.to_le_bytes().to_vec()
}

/// Neues Format: Adresse, Länge, optional die Kompressionserlaubnis.
fn req_new(address: u32, len: u16, allow: Option<u8>) -> Vec<u8> {
    let mut r = address.to_le_bytes().to_vec();
    r.extend_from_slice(&len.to_le_bytes());
    if let Some(a) = allow {
        r.push(a);
    }
    r
}

/// Muster, das sich schlecht komprimieren lässt und jede Stelle erkennbar macht.
fn pattern(n: usize) -> Vec<u8> {
    (0..n as u32).map(|i| (i * 37 + 11) as u8).collect()
}

/// C: sbuf_t (src/main/common/streambuf.h:29)
#[repr(C)]
struct CSbuf {
    ptr: *mut u8,
    end: *mut u8,
}

/// C: huffmanState_t (src/main/common/huffman.h:31)
#[repr(C)]
struct CState {
    out_byte: *mut u8,
    bytes_written: u16,
    out_buf_len: u16,
    out_bit: u8,
}

#[test]
fn command_numbers() {
    // C: src/main/msp/msp_protocol.h:141-142
    assert_eq!(MSP_DATAFLASH_READ, 71);
    assert_eq!(MSP_DATAFLASH_ERASE, 72);
}

/// Übersicht ohne Speicher gegen das laufende C-Original.
#[test]
fn summary_without_store_matches_c() {
    let fc = Fc::full();
    let mut c_buf = [0xAAu8; 32];
    let mut sbuf = CSbuf {
        ptr: c_buf.as_mut_ptr(),
        // SAFETY: `c_buf` lebt während des Aufrufs und hat 32 Byte.
        end: unsafe { c_buf.as_mut_ptr().add(c_buf.len()) },
    };
    // SAFETY: Signatur aus msp.c:550 (`static void …(sbuf_t *dst)`); `sbuf`
    // zeigt in `c_buf`.
    let f = unsafe { fc.func::<extern "C" fn(*mut CSbuf)>("msp.c:serializeDataflashSummaryReply") };
    f(&mut sbuf);
    let written = sbuf.ptr as usize - c_buf.as_ptr() as usize;
    // Der C-Bau hat kein USE_FLASHFS: die Funktion nimmt immer den Zweig
    // "nicht unterstützt". Das muss vor dem Vergleich sichtbar sein.
    assert_eq!(&c_buf[..written], &[0u8; 13], "C-Zweig ohne FlashFS");

    let mut store = Store::new(vec![0xFF; 1000]);
    store.supported = false;
    let mut out = [0u8; 64];
    let mut w = Writer::new(&mut out);
    summary(&mut store, &mut w);
    assert_bytes(
        w.as_slice(),
        &c_buf[..written],
        "Übersicht ohne Speicher gegen C",
    );
}

/// Übersicht mit Speicher: leer, teilweise beschrieben, voll, beschäftigt.
/// Erwartete Bytes nach msp.c:550-567 (Flags: READY = 1, SUPPORTED = 2).
#[test]
fn summary_with_store() {
    for (offset, ready, what) in [
        (0, true, "leer"),
        (500, true, "teilweise beschrieben"),
        (1000, true, "voll"),
        (500, false, "beschäftigt"),
    ] {
        let mut store = Store::new(vec![0xFF; 1000]);
        store.offset = offset;
        store.ready = ready;
        let mut out = [0u8; 64];
        let mut w = Writer::new(&mut out);
        summary(&mut store, &mut w);
        let flags = 2 | if ready { 1 } else { 0 };
        let mut expected = vec![flags];
        expected.extend_from_slice(&16u32.to_le_bytes()); // Sektoren
        expected.extend_from_slice(&1000u32.to_le_bytes()); // Grösse
        expected.extend_from_slice(&offset.to_le_bytes()); // Offset
        assert_bytes(w.as_slice(), &expected, what);
    }
    // Ohne Speicher meldet auch Rust "nicht unterstützt".
    let mut store = Store::new(vec![0xFF; 1000]);
    store.supported = false;
    let mut out = [0u8; 64];
    let mut w = Writer::new(&mut out);
    summary(&mut store, &mut w);
    assert_bytes(w.as_slice(), &[0u8; 13], "Übersicht ohne Speicher");
    // Reicht der Platz nicht für die 13 Byte, bleibt die Antwort leer.
    let mut out = [0u8; 12];
    let mut w = Writer::new(&mut out);
    summary(&mut store, &mut w);
    assert!(w.as_slice().is_empty(), "12 Byte Platz für 13 Byte Antwort");
}

/// Altes Format (Anfrage nur mit Adresse): Adresse, Nutzdaten, Nullen bis 128.
#[test]
fn read_legacy_format() {
    let mem = pattern(1000);
    // Adresse 0: volle 128 Bytes, keine Auffüllung
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_legacy(0), 4112);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&mem[..128]);
    assert_bytes(&reply, &expected, "altes Format, Adresse 0");

    // Ungerade Adresse
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_legacy(3), 4112);
    let mut expected = 3u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&mem[3..131]);
    assert_bytes(&reply, &expected, "altes Format, ungerade Adresse");

    // Kurz vor dem Ende: 50 Datenbytes, dann 78 Nullen
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_legacy(950), 4112);
    let mut expected = 950u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&mem[950..1000]);
    expected.extend_from_slice(&[0u8; 78]);
    assert_bytes(&reply, &expected, "altes Format, kurz vor dem Ende");

    // Am Ende, dahinter und bei u32::MAX: nur Nullen, kein Lesezugriff
    for address in [1000u32, 1001, u32::MAX] {
        let mut store = Store::new(mem.clone());
        let reply = ask(&mut store, &req_legacy(address), 4112);
        let mut expected = address.to_le_bytes().to_vec();
        expected.extend_from_slice(&[0u8; 128]);
        assert_bytes(&reply, &expected, "altes Format am Ende");
        assert!(
            store.reads.is_empty(),
            "Lesezugriff bei Adresse {address:#x}"
        );
    }

    // Anfrage mit weniger als 4 Bytes: die Adresse wird mit Nullen aufgefüllt
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &[5], 4112);
    let mut expected = 5u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&mem[5..133]);
    assert_bytes(&reply, &expected, "altes Format, 1-Byte-Anfrage");

    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &[], 4112);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&mem[..128]);
    assert_bytes(&reply, &expected, "altes Format, leere Anfrage");

    // 5 Bytes: erst ab 6 Bytes gilt das neue Format (msp.c:3042), das fünfte
    // Byte bleibt ungelesen
    let mut store = Store::new(mem.clone());
    let mut req = 10u32.to_le_bytes().to_vec();
    req.push(0x99);
    let reply = ask(&mut store, &req, 4112);
    let mut expected = 10u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&mem[10..138]);
    assert_bytes(&reply, &expected, "altes Format, 5-Byte-Anfrage");

    // Kleiner Antwortpuffer: C schriebe über das Ende hinaus (C-Fund), hier
    // endet die Auffüllung am freien Platz
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_legacy(0), 100);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&mem[..84]);
    expected.extend_from_slice(&[0u8; 12]);
    assert_bytes(&reply, &expected, "altes Format, 100 Byte Puffer");
    assert_eq!(reply.len(), 100);

    // Nicht einmal der Kopf passt: leere Antwort
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_legacy(0), 3);
    assert!(reply.is_empty(), "3 Byte Platz für den Kopf");
}

/// Neues Format ohne Kompression: Adresse, gelesene Länge, Art 0, Nutzdaten.
#[test]
fn read_new_format_uncompressed() {
    let mem = pattern(8192);
    // Länge 0
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(0, 0, None), 4112);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&[0, 0, 0]);
    assert_bytes(&reply, &expected, "neues Format, Länge 0");

    // Länge 1
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(0, 1, None), 4112);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&[1, 0, 0]);
    expected.extend_from_slice(&mem[..1]);
    assert_bytes(&reply, &expected, "neues Format, Länge 1");

    // Länge 128 an ungerader Adresse, Erlaubnisbyte 0
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(3, 128, Some(0)), 4112);
    let mut expected = 3u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&128u16.to_le_bytes());
    expected.push(0);
    expected.extend_from_slice(&mem[3..131]);
    assert_bytes(&reply, &expected, "neues Format, Länge 128 ungerade");

    // Länge 4096 im vollen C-Antwortpuffer (4112 Byte, msp_serial.h:109)
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(0, 4096, None), 4112);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&4096u16.to_le_bytes());
    expected.push(0);
    expected.extend_from_slice(&mem[..4096]);
    assert_bytes(&reply, &expected, "neues Format, Länge 4096");

    // Länge über 4096 hinaus wird auf den Platz begrenzt (msp.c:586-590)
    for len in [5000u16, u16::MAX] {
        let mut store = Store::new(mem.clone());
        let reply = ask(&mut store, &req_new(0, len, None), 4112);
        assert_bytes(&reply, &expected, "neues Format, Länge über dem Platz");
    }

    // Kurzer Antwortpuffer: 128 angefragt, 84 passen hinter den Kopf (msp.c:586)
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(0, 128, None), 100);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&84u16.to_le_bytes());
    expected.push(0);
    expected.extend_from_slice(&mem[..84]);
    assert_bytes(&reply, &expected, "neues Format, 100 Byte Puffer");

    // Nicht einmal der Kopf passt: leere Antwort
    for out in [0usize, 3, 6] {
        let mut store = Store::new(mem.clone());
        let reply = ask(&mut store, &req_new(0, 128, None), out);
        assert!(reply.is_empty(), "{out} Byte Platz für den Kopf");
    }
    // Genau der Kopf passt: Adresse, Länge 0, Art 0
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(0, 128, None), 7);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&[0, 0, 0]);
    assert_bytes(&reply, &expected, "neues Format, genau der Kopf");

    // Kurze Antwort des Speichers: C macht einen Aufruf und trägt die tatsächliche
    // Zahl nach (msp.c:603-612)
    let mut store = Store::new(mem.clone());
    store.max_read = 100;
    let reply = ask(&mut store, &req_new(0, 128, None), 4112);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&100u16.to_le_bytes());
    expected.push(0);
    expected.extend_from_slice(&mem[..100]);
    assert_bytes(
        &reply,
        &expected,
        "neues Format, kurze Antwort des Speichers",
    );

    // Über mehrere Stücke gelesen (256-Byte-Puffer)
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(0, 1000, None), 4112);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&1000u16.to_le_bytes());
    expected.push(0);
    expected.extend_from_slice(&mem[..1000]);
    assert_bytes(&reply, &expected, "neues Format, über Stücke");
    assert_eq!(store.reads.len(), 1, "1000 Byte in einem Zugriff wie in C");

    // Am Ende, dahinter und bei u32::MAX: Länge 0, kein Lesezugriff
    for address in [8192u32, 8193, u32::MAX] {
        let mut store = Store::new(mem.clone());
        let reply = ask(&mut store, &req_new(address, 128, None), 4112);
        let mut expected = address.to_le_bytes().to_vec();
        expected.extend_from_slice(&[0, 0, 0]);
        assert_bytes(&reply, &expected, "neues Format am Ende");
        assert!(
            store.reads.is_empty(),
            "Lesezugriff bei Adresse {address:#x}"
        );
    }

    // Bytes hinter der Kompressionserlaubnis bleiben ungelesen
    let mut store = Store::new(mem.clone());
    let mut req = req_new(0, 128, Some(0));
    req.extend_from_slice(&[0x55, 0x66]);
    let reply = ask(&mut store, &req, 4112);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&128u16.to_le_bytes());
    expected.push(0);
    expected.extend_from_slice(&mem[..128]);
    assert_bytes(&reply, &expected, "neues Format, angehängte Bytes");
}

/// Entpackt `payload` zu `count` Bytes; Testgegenstück zur Kodierung in
/// `bf_io::huffman` (Codes aus `TABLE`, MSB zuerst).
fn huffman_decode(payload: &[u8], count: usize) -> Vec<u8> {
    let mut book = std::collections::HashMap::new();
    for (byte, &(len, code)) in TABLE.iter().enumerate().take(256) {
        book.insert((len, code), byte as u8);
    }
    let mut out = Vec::with_capacity(count);
    let mut acc = 0u32;
    let mut nbits = 0u8;
    'bits: for &b in payload {
        for shift in (0..8).rev() {
            acc = (acc << 1) | u32::from((b >> shift) & 1);
            nbits += 1;
            let code = (acc << (16 - nbits)) as u16;
            if let Some(&byte) = book.get(&(nbits, code)) {
                out.push(byte);
                if out.len() == count {
                    break 'bits;
                }
                acc = 0;
                nbits = 0;
            }
            assert!(nbits < 16, "kein Huffman-Code gefunden");
        }
    }
    out
}

/// Komprimierte Antwort wieder entpacken und mit dem Speicher vergleichen.
#[test]
fn compressed_roundtrip() {
    let mut rng = Rng::new(2);
    let mut random = vec![0u8; 4096];
    rng.bytes(&mut random);
    for (mem, what) in [
        (vec![0u8; 4096], "Nullen"),
        (vec![0xFFu8; 4096], "0xFF"),
        (random, "Zufall"),
        (pattern(4096), "Muster"),
    ] {
        let mut store = Store::new(mem.clone());
        let reply = ask(&mut store, &req_new(0, 4096, Some(1)), 4112);
        assert_eq!(&reply[..4], &0u32.to_le_bytes(), "{what}: Adresse");
        assert_eq!(reply[6], 1, "{what}: Kompressionsart HUFFMAN");
        let info = u16::from_le_bytes([reply[4], reply[5]]);
        let total_read = u16::from_le_bytes([reply[7], reply[8]]) as usize;
        let payload = &reply[9..];
        assert_eq!(
            usize::from(info),
            2 + payload.len(),
            "{what}: Längenfeld = HUFFMAN_INFO_SIZE + Nutzdaten"
        );
        let back = huffman_decode(payload, total_read);
        assert_eq!(back.len(), total_read, "{what}: entpackte Länge");
        assert_bytes(&back, &mem[..total_read], what);
    }
}

/// Spielt die protokollierte Stückfolge durch das C-Original
/// (`huffmanEncodeBufStreaming`, Aufruf wie msp.c:655-666) und liefert die
/// komprimierte Nutzlast und die Zahl der unkomprimierten Bytes.
fn c_compress(fc: &Fc, store: &Store, read_len: u32) -> (Vec<u8>, u16) {
    // SAFETY: Signatur aus huffman.h:47; die Tabelle ist `huffmanTable` aus
    // derselben Bibliothek.
    let encode = unsafe {
        fc.func::<extern "C" fn(*mut CState, *const u8, i32, *const c_void) -> i32>(
            "huffmanEncodeBufStreaming",
        )
    };
    let table = fc.addr("huffmanTable").cast_const();
    // Reserve hinter read_len: C setzt beim Weiterschalten auch das erste Byte
    // hinter dem Ende auf 0 (wie im Huffman-Test).
    let mut c_buf = vec![0xAAu8; read_len as usize + 8];
    c_buf[0] = 0; // C: *state.outByte = 0 (msp.c:642)
    let mut state = CState {
        out_byte: c_buf.as_mut_ptr(),
        bytes_written: 0,
        out_buf_len: read_len as u16,
        out_bit: 0x80,
    };
    let mut total_read = 0u16;
    for (_, data) in &store.reads {
        if data.is_empty() {
            // Rust bricht hier ab, C liefe endlos (C-Fund, siehe Bericht)
            break;
        }
        // `state` zeigt in `c_buf` (mit Reserve), `data` lebt während des
        // Aufrufs, `table` ist `huffmanTable`; die Sicherheit liegt in der
        // Signatur bei `fc.func` oben.
        let status = encode(&mut state, data.as_ptr(), data.len() as i32, table);
        if status == -1 {
            break;
        }
        total_read = total_read.wrapping_add(data.len() as u16);
    }
    let mut written = usize::from(state.bytes_written);
    if state.out_bit != 0x80 {
        written += 1;
    }
    (c_buf[..written].to_vec(), total_read)
}

/// Komprimierte Nutzlast Byte für Byte gegen das laufende C-Original.
#[test]
fn compressed_payload_matches_c() {
    let fc = Fc::full();
    let mut rng = Rng::new(1);
    let mut random = vec![0u8; 8192];
    rng.bytes(&mut random);
    let mut random_short = vec![0u8; 4096];
    rng.bytes(&mut random_short);
    // (Speicher, Adresse, Länge, Antwortpuffer, max_read je Zugriff)
    let cases: [(Vec<u8>, u32, u16, usize, usize); 8] = [
        (vec![0u8; 4096], 0, 128, 4112, usize::MAX), // Nullen, gut komprimierbar
        (vec![0xFFu8; 4096], 0, 4096, 4112, usize::MAX), // 0xFF
        (random, 0, 4096, 4112, usize::MAX),         // Zufall: Ausgabe läuft über
        (vec![0u8; 4096], 4000, 4096, 4112, usize::MAX), // kurz vor dem Ende
        (random_short.clone(), 3, 1000, 4112, usize::MAX), // ungerade Adresse
        (random_short, 0, 4096, 4112, 100),          // kurze Antworten des Speichers
        (pattern(1000), 999, 128, 4112, usize::MAX), // letztes Byte: Zugriff über 1 Byte
        (vec![0u8; 1000], 0, 128, 4112, 1),          // jeder Zugriff über 1 Byte
    ];
    for (mem, address, len, out, max_read) in cases {
        let mut store = Store::new(mem.clone());
        store.max_read = max_read;
        let reply = ask(&mut store, &req_new(address, len, Some(1)), out);
        assert_eq!(&reply[..4], &address.to_le_bytes(), "Adresse");
        assert_eq!(reply[6], 1, "Kompressionsart HUFFMAN");
        let info = u16::from_le_bytes([reply[4], reply[5]]);
        let total_read = u16::from_le_bytes([reply[7], reply[8]]);
        let payload = &reply[9..];
        assert_eq!(
            usize::from(info),
            2 + payload.len(),
            "Längenfeld = HUFFMAN_INFO_SIZE + Nutzdaten"
        );
        // read_len wie in read_reply (msp.c:586-592); die Fälle nutzen Puffer
        // von 16 bis 4112 Byte, darum greift die Bühne (4096) nicht ein.
        let read_len = u32::from(len)
            .min(out as u32 - 16)
            .min(mem.len() as u32 - address);
        let (c_payload, c_total) = c_compress(&fc, &store, read_len);
        assert_bytes(payload, &c_payload, "komprimierte Nutzlast gegen C");
        assert_eq!(total_read, c_total, "unkomprimierte Bytezahl gegen C");
    }
}

/// Komprimiertes Lesen an den Rändern: Länge 0, Ende des Speichers, u32::MAX,
/// zu kleiner Puffer.
#[test]
fn compressed_edges() {
    let mem = pattern(1000);
    // Länge 0: Kopf mit leerer Nutzlast
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(0, 0, Some(1)), 4112);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&2u16.to_le_bytes()); // HUFFMAN_INFO_SIZE + 0
    expected.push(1);
    expected.extend_from_slice(&0u16.to_le_bytes());
    assert_bytes(&reply, &expected, "komprimiert, Länge 0");
    assert!(store.reads.is_empty(), "Lesezugriff bei Länge 0");

    // Am Ende, dahinter und bei u32::MAX: wie Länge 0, kein Lesezugriff
    for address in [1000u32, 1001, u32::MAX] {
        let mut store = Store::new(mem.clone());
        let reply = ask(&mut store, &req_new(address, 128, Some(1)), 4112);
        let mut expected = address.to_le_bytes().to_vec();
        expected.extend_from_slice(&2u16.to_le_bytes());
        expected.push(1);
        expected.extend_from_slice(&0u16.to_le_bytes());
        assert_bytes(&reply, &expected, "komprimiert am Ende");
        assert!(
            store.reads.is_empty(),
            "Lesezugriff bei Adresse {address:#x}"
        );
    }

    // Nicht einmal der Kopf (9 Byte) passt: leere Antwort
    for out in [0usize, 4, 8] {
        let mut store = Store::new(mem.clone());
        let reply = ask(&mut store, &req_new(0, 128, Some(1)), out);
        assert!(reply.is_empty(), "{out} Byte Platz für den Kopf");
    }
}

/// Beliebige kurze Anfragen und Adressen bis u32::MAX: kein Absturz, kein
/// Lesezugriff ausserhalb des Speichers (das prüft der Mock bei jedem Zugriff).
#[test]
fn wild_requests() {
    let mem = pattern(256);
    let mut rng = Rng::new(3);
    for req_len in 0..8usize {
        for _ in 0..50 {
            let mut req = vec![0u8; req_len];
            rng.bytes(&mut req);
            let out = (rng.next_u32() % 71) as usize;
            let mut store = Store::new(mem.clone());
            let _reply = ask(&mut store, &req, out);
        }
    }
    for address in [0u32, 1, 255, 256, 1000, u32::MAX - 1, u32::MAX] {
        for allow in [None, Some(0), Some(1)] {
            let mut store = Store::new(mem.clone());
            let _reply = ask(&mut store, &req_new(address, 128, allow), 4112);
        }
        let mut store = Store::new(mem.clone());
        let _reply = ask(&mut store, &req_legacy(address), 4112);
    }
}

/// Übersicht: die Antwort ist 13 Byte lang (1 + 3 * 4, msp.c:558-563). Ab genau
/// 13 Byte Platz muss sie vollständig dastehen, darunter bleibt sie leer.
#[test]
fn summary_reply_length_boundaries() {
    for out in [13usize, 14, 16, 17] {
        let mut store = Store::new(vec![0xFF; 1000]);
        store.offset = 500;
        let mut buf = vec![0u8; out];
        let mut w = Writer::new(&mut buf);
        summary(&mut store, &mut w);
        let mut expected = vec![3u8]; // SUPPORTED | READY
        expected.extend_from_slice(&16u32.to_le_bytes()); // Sektoren
        expected.extend_from_slice(&1000u32.to_le_bytes()); // Grösse
        expected.extend_from_slice(&500u32.to_le_bytes()); // Offset
        assert_bytes(
            w.as_slice(),
            &expected,
            &format!("Übersicht bei {out} Byte Platz"),
        );
        assert_eq!(w.as_slice().len(), 13, "Übersicht bei {out} Byte Platz");
    }
    // Ohne Speicher ebenso: 13 Nullbytes ab 13 Byte Platz.
    let mut store = Store::new(vec![0xFF; 1000]);
    store.supported = false;
    let mut buf = vec![0u8; 13];
    let mut w = Writer::new(&mut buf);
    summary(&mut store, &mut w);
    assert_bytes(
        w.as_slice(),
        &[0u8; 13],
        "Übersicht ohne Speicher bei 13 Byte Platz",
    );
}

/// Altes Format: der Kopf ist nur die Adresse (4 Byte, msp.c:595). Passt genau
/// der Kopf, steht nur er in der Antwort; passt ein Byte mehr, folgt ein
/// Nutzdatenbyte statt einer Auffüllnull.
#[test]
fn legacy_header_boundaries() {
    let mem = pattern(1000);
    // 4 Byte Platz: genau die Adresse, kein Lesezugriff (readLen = 0).
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_legacy(7), 4);
    assert_bytes(&reply, &7u32.to_le_bytes(), "altes Format, 4 Byte Platz");
    assert!(store.reads.is_empty(), "Lesezugriff bei 4 Byte Platz");
    // 5 Byte Platz: Adresse plus ein Nutzdatenbyte.
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_legacy(0), 5);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.push(mem[0]);
    assert_bytes(&reply, &expected, "altes Format, 5 Byte Platz");
    // 3 Byte Platz: nicht einmal der Kopf, leere Antwort.
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_legacy(0), 3);
    assert!(reply.is_empty(), "altes Format, 3 Byte Platz");
}

/// Komprimiertes Lesen: der Kopf ist 4 + 2 + 1 + 2 = 9 Byte (msp.c:663-667).
/// Ab 9 Byte Platz steht der Kopf mit leerer Nutzlast; ab 10 Byte Platz folgt
/// ein Nutzdatenbyte, hier 0, weil der Encoder bei Überlauf das angefangene
/// Byte zurücksetzt (huffman.c:92) und der Abbruch vor dem ersten Chunk steht.
#[test]
fn compressed_header_boundaries() {
    let mem = pattern(1000);
    // 9 Byte Platz: genau der Kopf, kein Lesezugriff.
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(5, 128, Some(1)), 9);
    let mut expected = 5u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&2u16.to_le_bytes()); // HUFFMAN_INFO_SIZE + 0
    expected.push(1); // HUFFMAN
    expected.extend_from_slice(&0u16.to_le_bytes()); // 0 unkomprimierte Bytes
    assert_bytes(&reply, &expected, "komprimiert, 9 Byte Platz");
    assert!(store.reads.is_empty(), "Lesezugriff bei 9 Byte Platz");
    // 10 Byte Platz: Kopf plus ein Nutzdatenbyte; der eine Lesezugriff über
    // 256 Byte läuft über, bevor ein Ausgabebyte abgeschlossen ist.
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(5, 128, Some(1)), 10);
    let mut expected = 5u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&3u16.to_le_bytes()); // HUFFMAN_INFO_SIZE + 1
    expected.push(1);
    expected.extend_from_slice(&0u16.to_le_bytes()); // Abbruch vor dem ersten Chunk
    expected.push(0); // zurückgesetztes angefangenes Byte
    assert_bytes(&reply, &expected, "komprimiert, 10 Byte Platz");
    assert_eq!(store.reads.len(), 1, "ein Lesezugriff bei 10 Byte Platz");
    assert_eq!(store.reads[0].0, 5, "Zugriffsadresse bei 10 Byte Platz");
    assert_eq!(
        store.reads[0].1.len(),
        256,
        "Zugriffslänge bei 10 Byte Platz"
    );
    // 8 Byte Platz: nicht einmal der Kopf, leere Antwort.
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(5, 128, Some(1)), 8);
    assert!(reply.is_empty(), "komprimiert, 8 Byte Platz");
}

/// Grenze `MSP_PORT_DATAFLASH_INFO_SIZE` (16 Byte, msp_serial.h:108): C rechnet
/// `bytesRemainingInBuf = frei - 16` (msp.c:585); bei genau 16 Byte frei ist das
/// 0, also readLen 0 — darum stehen hier nur die Köpfe beziehungsweise beim
/// alten Format die Auffüllnullen, und C stimmt in diesen Fällen überein.
/// Darunter und darüber gilt der freie Platz hinter dem Kopf.
#[test]
fn info_size_boundary() {
    let mem = pattern(8192);
    // Neues Format ohne Kompression, Kopf 7 Byte: 15 -> 8, 16 -> 0, 17 -> 1 Byte.
    for (out, read_len) in [(15usize, 8u16), (16, 0), (17, 1)] {
        let mut store = Store::new(mem.clone());
        let reply = ask(&mut store, &req_new(0, 128, None), out);
        let mut expected = 0u32.to_le_bytes().to_vec();
        expected.extend_from_slice(&read_len.to_le_bytes());
        expected.push(0);
        expected.extend_from_slice(&mem[..usize::from(read_len)]);
        assert_bytes(
            &reply,
            &expected,
            &format!("unkomprimiert bei {out} Byte Platz"),
        );
    }
    // Altes Format: bei 16 Byte Platz keine Nutzdaten, dafür 12 Auffüllnullen.
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_legacy(0), 16);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&[0u8; 12]);
    assert_bytes(&reply, &expected, "altes Format bei 16 Byte Platz");
    // Komprimiert: bei 16 Byte Platz nur der 9-Byte-Kopf, kein Lesezugriff.
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(0, 128, Some(1)), 16);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&2u16.to_le_bytes());
    expected.push(1);
    expected.extend_from_slice(&0u16.to_le_bytes());
    assert_bytes(&reply, &expected, "komprimiert bei 16 Byte Platz");
    assert!(store.reads.is_empty(), "Lesezugriff bei 16 Byte Platz");
}

/// Ein Antwortpuffer über 4112 Byte wird wie in C voll ausgenutzt.
#[test]
fn large_buffer_is_used() {
    let mem = pattern(8192);
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(0, 8000, None), 8192);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&8000u16.to_le_bytes());
    expected.push(0);
    expected.extend_from_slice(&mem[..8000]);
    assert_bytes(&reply, &expected, "8000 Byte");
    assert_eq!(
        reply.len(),
        4 + 2 + 1 + 8000,
        "Antwortlänge mit grossem Puffer"
    );
    assert_eq!(store.reads.len(), 1, "ein Zugriff");
}

/// Komprimiert wird in Stücken von höchstens 256 Byte (msp.c:628 und 651), sonst in einem Zug gelesen: Zugriffsadressen und -längen müssen dazu passen.
#[test]
fn read_chunk_boundaries() {
    let mem = pattern(8192);
    // Unkomprimiert liest C in einem Zug (msp.c:607).
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(0, 513, None), 4112);
    let mut expected = 0u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&513u16.to_le_bytes());
    expected.push(0);
    expected.extend_from_slice(&mem[..513]);
    assert_bytes(&reply, &expected, "513 Byte in Stücken");
    let addresses: Vec<u32> = store.reads.iter().map(|(a, _)| *a).collect();
    let lengths: Vec<usize> = store.reads.iter().map(|(_, d)| d.len()).collect();
    assert_eq!(addresses, [0], "Zugriffsadressen");
    assert_eq!(lengths, [513], "Zugriffslängen");
    // Komprimiert: 300 Nullen in zwei Zugriffen über 256 und 44 Byte.
    let mut store = Store::new(vec![0u8; 300]);
    let _reply = ask(&mut store, &req_new(0, 300, Some(1)), 4112);
    let addresses: Vec<u32> = store.reads.iter().map(|(a, _)| *a).collect();
    let lengths: Vec<usize> = store.reads.iter().map(|(_, d)| d.len()).collect();
    assert_eq!(addresses, [0, 256], "komprimierte Zugriffsadressen");
    assert_eq!(lengths, [256, 44], "komprimierte Zugriffslängen");
}

/// Am Volumenende begrenzt `flashfsReadLength` die Leselänge (io/flashfs.h:32),
/// angefragt wird nie über das Ende hinaus; das prüft der Speicher-Mock bei
/// jedem Zugriff. Hier stehen die erwarteten Antworten dazu.
#[test]
fn read_near_volume_end() {
    let mem = pattern(1000);
    // 50 Byte bis zum Ende: nur die werden gelesen und gemeldet.
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(950, 128, None), 4112);
    let mut expected = 950u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&50u16.to_le_bytes());
    expected.push(0);
    expected.extend_from_slice(&mem[950..]);
    assert_bytes(&reply, &expected, "neues Format, 50 Byte vor dem Ende");
    assert_eq!(store.reads.len(), 1, "ein Zugriff 50 Byte vor dem Ende");
    assert_eq!(store.reads[0].1.len(), 50, "Zugriffslänge vor dem Ende");
    // Letztes Byte des Volumens.
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(999, 128, None), 4112);
    let mut expected = 999u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&1u16.to_le_bytes());
    expected.push(0);
    expected.extend_from_slice(&mem[999..]);
    assert_bytes(&reply, &expected, "neues Format, letztes Byte");
    // Adresse genau am Ende: Länge 0, kein Zugriff.
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(1000, 128, None), 4112);
    let mut expected = 1000u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&[0, 0, 0]);
    assert_bytes(&reply, &expected, "neues Format, Adresse am Ende");
    assert!(store.reads.is_empty(), "Lesezugriff an der Volumengrenze");
}

/// Wenig Platz im Antwortpuffer (frei < 16, msp.c:586-588): `bytesRemainingInBuf`
/// ist negativ, der Vergleich `readLen > bytesRemainingInBuf` ist darum wahr,
/// und `readLen` übernimmt den negativen Wert; als `uint16_t` läuft er über.
/// `flashfsReadLength` begrenzt danach auf das Volumenende. Passt das noch in
/// den Puffer, ist das definiertes C-Verhalten: C liest bis zum Volumenende,
/// auch über die angefragte Länge hinaus. Reicht der Platz nicht, schreibt C
/// über den Puffer hinaus (C-Fund); hier endet die Antwort am freien Platz.
#[test]
fn small_buffer_reads_to_volume_end_like_c() {
    let mem = pattern(1000);
    // Unkomprimiert: 15 Byte Platz, Kopf 7 Byte, an Adresse 995 bleiben 5 Byte
    // bis zum Volumenende. C liest alle 5, obwohl nur 2 angefragt sind.
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(995, 2, None), 15);
    let mut expected = 995u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&5u16.to_le_bytes());
    expected.push(0);
    expected.extend_from_slice(&mem[995..]);
    assert_bytes(
        &reply,
        &expected,
        "wenig Platz: C liest bis zum Volumenende",
    );
    assert_eq!(reply.len(), 12, "Antwortlänge wie in C");

    // Komprimiert: Kopf 9 Byte, an Adresse 997 bleiben 3 Byte. C setzt
    // outBufLen auf 3 (msp.c:639), nicht auf die angefragte Länge 2.
    let fc = Fc::full();
    let mut store = Store::new(mem.clone());
    let reply = ask(&mut store, &req_new(997, 2, Some(1)), 15);
    assert_eq!(&reply[..4], &997u32.to_le_bytes(), "Adresse");
    assert_eq!(reply[6], 1, "Kompressionsart HUFFMAN");
    // Dieselbe Stückfolge durch das laufende C-Original mit outBufLen 3.
    let (c_payload, c_total) = c_compress(&fc, &store, 3);
    let mut expected = 997u32.to_le_bytes().to_vec();
    expected.extend_from_slice(&(2u16 + c_payload.len() as u16).to_le_bytes());
    expected.push(1);
    expected.extend_from_slice(&c_total.to_le_bytes());
    expected.extend_from_slice(&c_payload);
    assert_bytes(&reply, &expected, "komprimiert mit outBufLen wie in C");
}
