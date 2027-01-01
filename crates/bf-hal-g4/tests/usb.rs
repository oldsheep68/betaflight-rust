// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/vcp_hal/usbd_conf_stm32g4xx.c

mod common;

use bf_hal_g4::regs::{RCC_APB1ENR1, RCC_APB1RSTR1, RCC_APB1_USB, USB_EP0R, USB_ISTR};
use bf_hal_g4::usb::{enable_usb, irq_action, rx_pending, IrqAction, RxPacket};
use common::{Model, Op};

#[test]
fn enable_usb_sequenz() {
    let m = Model::new();
    enable_usb(&m);
    // Takt an, Reset an, Reset aus — in dieser Reihenfolge.
    assert_eq!(
        m.writes(),
        vec![
            (RCC_APB1ENR1, RCC_APB1_USB),
            (RCC_APB1RSTR1, RCC_APB1_USB),
            (RCC_APB1RSTR1, 0),
        ]
    );
    assert_eq!(m.get(RCC_APB1ENR1) & RCC_APB1_USB, RCC_APB1_USB);
    assert_eq!(m.get(RCC_APB1RSTR1) & RCC_APB1_USB, 0);
    // Zuruecklesen nach Takt und nach Reset setzen.
    let log = m.log();
    assert!(log.contains(&Op::Read(RCC_APB1ENR1)));
    assert!(log.contains(&Op::Read(RCC_APB1RSTR1)));
}

#[test]
fn enable_usb_zugriffsfolge_exakt() {
    let m = Model::new();
    enable_usb(&m);
    // Wie C: Takt setzen (Lesen+Schreiben), einmal zurücklesen; Reset setzen
    // und löschen (je Lesen+Schreiben) ohne weiteres Rücklesen.
    // C: __HAL_RCC_USB_CLK_ENABLE (stm32g4xx_hal_rcc.h:944-950) liest genau
    // einmal zurück; __HAL_RCC_USB_FORCE_RESET/RELEASE_RESET
    // (stm32g4xx_hal_rcc.h:1784/1842) lesen nicht zurück.
    assert_eq!(
        m.log(),
        vec![
            Op::Read(RCC_APB1ENR1),
            Op::Write(RCC_APB1ENR1, RCC_APB1_USB),
            Op::Read(RCC_APB1ENR1),
            Op::Read(RCC_APB1RSTR1),
            Op::Write(RCC_APB1RSTR1, RCC_APB1_USB),
            Op::Read(RCC_APB1RSTR1),
            Op::Write(RCC_APB1RSTR1, 0),
        ]
    );
}

#[test]
fn enable_usb_laesst_andere_bits() {
    let m = Model::new();
    m.set(RCC_APB1ENR1, 0xFFFF_FFFF);
    m.set(RCC_APB1RSTR1, 0xFFFF_FFFF);
    enable_usb(&m);
    // Alle anderen Bits bleiben unveraendert.
    assert_eq!(
        m.writes(),
        vec![
            (RCC_APB1ENR1, 0xFFFF_FFFF),
            (RCC_APB1RSTR1, 0xFFFF_FFFF),
            (RCC_APB1RSTR1, !RCC_APB1_USB),
        ]
    );
    assert_eq!(m.get(RCC_APB1ENR1), 0xFFFF_FFFF);
    // USB-Bit am Ende geloescht, alles andere gesetzt.
    assert_eq!(m.get(RCC_APB1RSTR1), !RCC_APB1_USB);
}

#[test]
fn irq_action_wartet_genau_bei_fertiger_uebertragung() {
    let m = Model::new();
    for bit in 0..16 {
        m.set(USB_ISTR, 1 << bit);
        let expected = match bit {
            15 => IrqAction::DelayThenPoll,
            10..=12 => IrqAction::Poll,
            _ => IrqAction::Skip,
        };
        assert_eq!(irq_action(&m), expected, "Bit {bit}");
    }
    m.set(USB_ISTR, 0xFFFF);
    assert_eq!(irq_action(&m), IrqAction::DelayThenPoll);
    m.set(USB_ISTR, 0);
    assert_eq!(irq_action(&m), IrqAction::Skip);
    assert!(m.writes().is_empty());
}

#[test]
fn rx_pending_sieht_nur_datenendpunkte() {
    for ep in 0..8 {
        let m = Model::new();
        m.set(USB_EP0R + 4 * ep, 1 << 15);
        assert_eq!(rx_pending(&m), ep != 0, "Endpunkt {ep}");
        m.set(USB_EP0R + 4 * ep, !(1 << 15) & 0xFFFF);
        assert!(!rx_pending(&m));
    }
    // Hinter dem letzten Endpunkt liegt kein Endpunktregister mehr.
    let m = Model::new();
    m.set(USB_EP0R + 32, 1 << 15);
    assert!(!rx_pending(&m));
}

#[test]
fn rx_packet_holt_erst_nach_dem_letzten_byte_neu() {
    let mut packet = RxPacket::new();
    let mut out = [0u8; 5];
    let first = |data: &mut [u8; 64]| {
        data[..12].copy_from_slice(b"abcdefghijkl");
        12
    };
    assert_eq!(packet.read(&mut out, first), 5);
    assert_eq!(&out, b"abcde");
    assert_eq!(packet.read(&mut out, |_| panic!("zu früh")), 5);
    assert_eq!(&out, b"fghij");
    assert_eq!(packet.read(&mut out, |_| panic!("zu früh")), 2);
    assert_eq!(&out[..2], b"kl");
    assert_eq!(packet.read(&mut out, |_| 0), 0);
    // Volles Paket, danach ein kürzeres: keine alten Bytes.
    let mut big = [0u8; 100];
    let full = |data: &mut [u8; 64]| {
        data.fill(7);
        64
    };
    assert_eq!(packet.read(&mut big, full), 64);
    let short = |data: &mut [u8; 64]| {
        data[0] = 9;
        1
    };
    assert_eq!(packet.read(&mut big, short), 1);
    assert_eq!(big[0], 9);
}
