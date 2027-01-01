// SPDX-License-Identifier: GPL-3.0-or-later
//! Prüft die simulierte Karte mit dem C-Treiber: Einrichtung, Lesen, Schreiben, mehrere Blöcke, Fehler.
use bf_hal_api::sdcard::CardStatus;
use bf_oracle_fc::sd::{CSd, SdCard};

fn until(c: &mut CSd, what: &str, mut done: impl FnMut(&CSd) -> bool) {
    for _ in 0..20_000 {
        if done(c) {
            return;
        }
        c.complete();
        c.card_mut().now_us += 100;
    }
    panic!("{what}: {:?}", c.state());
}

#[test]
fn read_and_write() {
    for (version, high) in [(1, false), (2, false), (2, true)] {
        let mut card = SdCard::new(16);
        (card.version, card.high_capacity) = (version, high);
        let mut c = CSd::new(card);
        until(&mut c, "Einrichtung", CSd::poll);
        let s = c.state();
        assert_eq!(
            (s.version, s.high_capacity, s.blocks, s.working),
            (u32::from(version), high, 16 * 1024, true)
        );
        let i = c.info();
        assert_eq!((i.manufacturer, i.oem, &i.product), (3, 0x5344, b"SU08G"));
        assert_eq!((i.serial, i.year, i.month), (0x1234_5678, 2016, 10));
        let data: [u8; 512] = std::array::from_fn(|i| i as u8 ^ 0x5A);
        assert_eq!(c.write(700, &data), CardStatus::InProgress);
        until(&mut c, "Schreiben", |c| c.poll());
        assert!(c
            .completion()
            .is_some_and(|d| d.ok && d.write && d.sector == 700));
        assert_eq!(c.card().block(700), data);
        assert!(c.read(700));
        until(&mut c, "Lesen", |c| c.poll());
        assert!(c.completion().is_some_and(|d| d.ok && !d.write));
        assert_eq!(c.block(), data);
        assert_eq!(c.begin_write(800, 5), CardStatus::Done);
        for n in 800..805 {
            assert_eq!(c.write(n, &[n as u8; 512]), CardStatus::InProgress);
            until(&mut c, "mehrere", |c| c.poll());
            assert!(c.completion().is_some_and(|d| d.ok));
        }
        assert_eq!(c.state().state, 4);
        assert!((800..805).all(|n| c.card().block(n) == [n as u8; 512]));
        c.card_mut().reject_writes = 1;
        assert_eq!(c.write(1, &data), CardStatus::InProgress);
        until(&mut c, "abgelehnt", |c| {
            c.poll();
            c.completion().is_some_and(|d| !d.ok)
        });
        until(&mut c, "neu eingerichtet", CSd::poll);
        c.card_mut().fail_reads = 1;
        assert!(c.read(700));
        until(&mut c, "Lesefehler", |c| {
            c.poll();
            c.completion().is_some_and(|d| !d.ok)
        });
    }
}
