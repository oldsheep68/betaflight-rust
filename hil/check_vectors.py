#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüft, ob die Vektortabelle einer F4- oder G4-Firmware (ELF) alle benutzten Interrupts bedient.

Aufruf: check_vectors.py <elf> f405|f411|g474
"""
import struct
import subprocess
import sys

COMMON = {
    "EXTI0": 6, "EXTI1": 7, "EXTI2": 8, "EXTI3": 9, "EXTI4": 10, "DMA1_STREAM0": 11, "DMA1_STREAM1": 12,
    "DMA1_STREAM2": 13, "DMA1_STREAM3": 14, "DMA1_STREAM4": 15, "DMA1_STREAM5": 16, "DMA1_STREAM6": 17,
    "EXTI9_5": 23, "I2C1_EV": 31, "I2C1_ER": 32, "USART1": 37, "USART2": 38, "EXTI15_10": 40, "DMA1_STREAM7": 47,
    "DMA2_STREAM1": 57, "DMA2_STREAM2": 58, "DMA2_STREAM3": 59, "DMA2_STREAM4": 60, "OTG_FS": 67,
    "DMA2_STREAM5": 68, "DMA2_STREAM6": 69, "DMA2_STREAM7": 70, "USART6": 71,
}
# C: stm32g474xx.h (`IRQn_Type`)
G474 = {
    "EXTI0": 6, "EXTI1": 7, "EXTI2": 8, "EXTI3": 9, "EXTI4": 10, "DMA1_CHANNEL1": 11, "DMA1_CHANNEL2": 12,
    "DMA1_CHANNEL3": 13, "DMA1_CHANNEL4": 14, "USB_LP": 20, "EXTI9_5": 23, "USART1": 37, "USART2": 38, "USART3": 39,
    "EXTI15_10": 40, "UART4": 52, "UART5": 53, "DMA2_CHANNEL6": 97,
}
F405 = {"USART3": 39, "UART4": 52, "UART5": 53}


def main(elf, chip):
    raw = subprocess.run(
        ["arm-none-eabi-objcopy", "-O", "binary", "-j", ".vector_table", elf, "/dev/stdout"],
        capture_output=True, check=True).stdout
    table = struct.unpack(f"<{len(raw) // 4}I", raw)
    nm = subprocess.run(["arm-none-eabi-nm", elf], capture_output=True, text=True, check=True).stdout
    default = next(int(l.split()[0], 16) for l in nm.splitlines() if l.endswith((" DefaultHandler", " DefaultHandler_")))
    wanted = G474 if chip == "g474" else COMMON | (F405 if chip == "f405" else {})
    missing = [n for n, i in wanted.items() if table[16 + i] & ~1 == default & ~1]
    print(f"{elf}: {len(wanted) - len(missing)} von {len(wanted)} bedient", *(["fehlen:"] + missing if missing else []))
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
