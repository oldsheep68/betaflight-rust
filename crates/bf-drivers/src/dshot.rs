// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/drivers/dshot.c und src/platform/common/stm32/dshot_dpwm.c

//! DShot: 16-Bit-Datenpaket aus Motorwert und Telemetriebit sowie die Bitmuster
//! für die DMA-Puffer, einzeln je Motor und als Burst über vier Kanäle eines Timers.

/// Motor aus (C: `DSHOT_CMD_MOTOR_STOP`).
///
/// C: src/main/drivers/dshot_command.h:35
pub const MOTOR_STOP: u16 = 0;

/// Kleinster DShot-Motorwert (C: `DSHOT_MIN_THROTTLE`).
///
/// C: src/main/drivers/dshot.h:34
pub const MIN_THROTTLE: u16 = 48;

/// Grösster DShot-Motorwert (C: `DSHOT_MAX_THROTTLE`).
///
/// C: src/main/drivers/dshot.h:35
pub const MAX_THROTTLE: u16 = 2047;

/// Erzeugt das 16-Bit-Paket aus Motorwert, Telemetriebit und Prüfsumme.
///
/// `value` über 2047 wird auf 2047 begrenzt; in C kann das nicht vorkommen,
/// hier ist es die letzte Sicherung. `inverted` steht für bidirektionales DShot
/// und kehrt die Prüfsumme um (C: `useDshotTelemetry`). Die Telemetrie-Anforderung
/// gilt nur für ein Paket; das Zurücknehmen obliegt dem Aufrufer (C setzt
/// `requestTelemetry` im Kontrollblock zurück).
///
/// C: src/main/drivers/dshot.c:123 (prepareDshotPacket)
pub fn packet(value: u16, telemetry: bool, inverted: bool) -> u16 {
    let value = value.min(MAX_THROTTLE);
    let packet = (value << 1) | u16::from(telemetry);

    // Prüfsumme: Daten nibbleweise XOR-verknüpfen
    let mut csum: u32 = 0;
    let mut csum_data = u32::from(packet);
    for _ in 0..3 {
        csum ^= csum_data;
        csum_data >>= 4;
    }
    if inverted {
        csum = !csum;
    }
    let csum = (csum & 0xf) as u16;

    (packet << 4) | csum
}

/// Schreibt das Paket in einen DMA-Puffer: 16 Vergleichswerte, höchstes Bit zuerst,
/// danach zwei Nullen, die den letzten Puls beenden (C: `DSHOT_DMA_BUFFER_SIZE` 18).
///
/// C: src/platform/common/stm32/dshot_dpwm.c:57 (loadDmaBufferDshot mit stride 1)
pub fn load_dma(packet: u16, bit0: u32, bit1: u32, out: &mut [u32; 18]) {
    let mut packet = packet;
    for slot in out.iter_mut().take(16) {
        *slot = if packet & 0x8000 != 0 { bit1 } else { bit0 }; // MSB first
        packet <<= 1;
    }
    out[16] = 0;
    out[17] = 0;
}

/// Burst über vier Kanäle eines Timers: 72 Einträge, je Bitperiode vier aufeinanderfolgende
/// Wörter mit je einem Kanal. Schreibt nur die Plätze von `channel` (0..=3); die Plätze der
/// anderen Kanäle bleiben unverändert. Ausserhalb 0..=3 wird nichts geschrieben (in C undefiniert).
///
/// C: src/platform/common/stm32/dshot_dpwm.c:57 (loadDmaBufferDshot mit stride 4, Puffer um den
/// Kanal versetzt: src/platform/common/stm32/pwm_output_dshot_shared.c:135)
pub fn load_dmar(packet: u16, channel: usize, bit0: u32, bit1: u32, out: &mut [u32; 72]) {
    if channel > 3 {
        return;
    }
    let mut packet = packet;
    for i in 0..16usize {
        if let Some(slot) = out.get_mut(i * 4 + channel) {
            *slot = if packet & 0x8000 != 0 { bit1 } else { bit0 }; // MSB first
        }
        packet <<= 1;
    }
    for i in 16..18usize {
        if let Some(slot) = out.get_mut(i * 4 + channel) {
            *slot = 0;
        }
    }
}

/// Prüft eine Motorreihenfolge und repariert sie: Werte ab 8 oder doppelte Werte machen
/// sie ungültig; dann wird sie auf 0,1,…,7 zurückgesetzt. Gültige Reihenfolgen bleiben
/// unverändert.
///
/// C: src/main/drivers/dshot.c:443 (validateAndfixMotorOutputReordering)
pub fn fix_reordering(order: &mut [u8; 8]) {
    let mut invalid = order.iter().any(|&v| v >= 8);

    if !invalid {
        // C markiert mit valuesAsIndexes, welcher Wert schon vorkam (-1 = noch nicht)
        let mut seen = [false; 8];
        for &v in order.iter() {
            match seen.get_mut(usize::from(v)) {
                Some(slot) if !*slot => *slot = true,
                _ => {
                    invalid = true;
                    break;
                }
            }
        }
    }

    if invalid {
        for (i, slot) in order.iter_mut().enumerate() {
            *slot = i as u8;
        }
    }
}
