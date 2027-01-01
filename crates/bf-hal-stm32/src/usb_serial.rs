// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/platform/STM32/vcp_hal/usbd_desc.c
//! USB-Seriennummer aus der Chip-ID (AT32F43x und alle STM32 ausser F4).

/// Zwölf Hexziffern aus den drei Worten der Chip-ID: acht aus
/// `id[0] + id[2]`, dann die oberen vier von `id[1]`.
///
/// C: `Get_SerialNum` und `IntToUnicode`
/// (`src/platform/STM32/vcp_hal/usbd_desc.c:316-360`), gleich in
/// `lib/main/AT32F43x/middlewares/usbd_class/cdc/cdc_desc.c`.
pub fn serial_from_uid(id: [u32; 3]) -> [u8; 12] {
    let sum = id[0].wrapping_add(id[2]);
    core::array::from_fn(|i| {
        let digit = if i < 8 {
            sum >> (28 - 4 * i)
        } else {
            id[1] >> (28 - 4 * (i - 8))
        };
        match (digit & 0xF) as u8 {
            d @ 0..=9 => b'0' + d,
            d => b'A' + d - 10,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::serial_from_uid;

    /// Am DAKEFPVF435 mit C-Firmware 2026.6.1 bestätigt (MSP_UID gegen USB-Seriennummer, 2026-12-30).
    /// Die Kennung hier ist erfunden, damit keine echte im Quelltext steht.
    #[test]
    fn matches_rule_confirmed_on_at32() {
        let id = [0x1020_3040, 0x5678_8000, 0x0A0B_0C0D];
        assert_eq!(&serial_from_uid(id), b"1A2B3C4D5678");
    }

    /// Wie oben, am BETAFPVG473 mit C-Firmware 2026.12.2 (2026-12-30).
    #[test]
    fn matches_rule_confirmed_on_g474() {
        let id = [0x0011_0022, 0x1234_5002, 0x2030_4050];
        assert_eq!(&serial_from_uid(id), b"204140721234");
    }

    #[test]
    fn sum_wraps_and_low_half_of_second_word_is_ignored() {
        assert_eq!(
            &serial_from_uid([0xFFFF_FFFF, 0xABCD_1234, 2]),
            b"00000001ABCD"
        );
    }
}
