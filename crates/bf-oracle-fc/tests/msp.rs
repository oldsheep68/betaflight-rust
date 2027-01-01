// SPDX-License-Identifier: GPL-3.0-or-later
//! MSP-Zugang des Orakels: bekannte Antworten und eine Übersicht aller Lesebefehle.
use bf_oracle_fc::{flight::test_config, Fc};

#[test]
fn replies_and_errors() {
    let fc = Fc::full();
    fc.boot(&test_config());
    // MSP_API_VERSION: Protokoll 0, Version 1.49
    assert_eq!(fc.msp(1, &[]), (1, vec![0, 1, 49]));
    assert_eq!(fc.msp(2, &[]), (1, b"BTFL".to_vec()));
    // unbekannte Nummer
    assert_eq!(fc.msp(0x2FFF, &[]).0, -1);
}

/// `cargo test -p bf-oracle-fc --test msp overview -- --ignored --nocapture`
#[test]
#[ignore = "Übersicht, kein Test"]
fn overview() {
    let fc = Fc::full();
    fc.boot(&test_config());
    let header = [
        "msp_protocol.h",
        "msp_protocol_v2_betaflight.h",
        "msp_protocol_v2_common.h",
    ]
    .map(|f| std::fs::read_to_string(format!("../../ref/betaflight/src/main/msp/{f}")).unwrap())
    .concat();
    for line in header.lines() {
        let mut w = line.split_whitespace();
        let (Some("#define"), Some(name), Some(num)) = (w.next(), w.next(), w.next()) else {
            continue;
        };
        let num = match num.strip_prefix("0x") {
            Some(h) => u16::from_str_radix(h, 16),
            None => num.parse(),
        };
        let skip = [
            "SET_", "REBOOT", "RESET", "ERASE", "WRITE", "CALIB", "SEND", "BIND", "COPY", "SELECT",
            "CLI",
        ];
        if let (Ok(num), false) = (num, skip.iter().any(|s| name.contains(s))) {
            let (result, data) = fc.msp(num, &[]);
            println!("{num} {name} {result} {}", data.len());
        }
    }
}
