#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Vorgaben eines Boards aus der C-Firmware: führt `pgResetAll` der fertigen ELF-Datei in einem Emulator aus.

Aufruf: c_defaults.py <firmware.elf>              gibt je Gruppe "pgn hex" aus
Braucht das Python-Paket `unicorn` (am besten in einer eigenen Umgebung).
"""
import struct
import sys

from unicorn import UC_ARCH_ARM, UC_MODE_MCLASS, UC_MODE_THUMB, Uc, UcError
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_MSP, UC_ARM_REG_PC, UC_ARM_REG_SP,
                               UC_CPU_ARM_CORTEX_M4)

STOP = 0x08FF_FF00
REGIONS = [(0x0800_0000, 0x0100_0000), (0x1000_0000, 0x10000), (0x1FFF_0000, 0x10000), (0x2000_0000, 0x80000),
           (0x4000_0000, 0x0008_0000), (0x5000_0000, 0x80000), (0xE000_0000, 0x100000)]


class Elf:
    def __init__(self, path):
        self.raw = raw = open(path, "rb").read()
        assert raw[:4] == b"\x7fELF" and raw[4] == 1, "keine 32-Bit-ELF-Datei"
        shoff, shentsize, shnum = struct.unpack_from("<I", raw, 32)[0], *struct.unpack_from("<HH", raw, 46)
        self.sections = [struct.unpack_from("<10I", raw, shoff + i * shentsize) for i in range(shnum)]
        self.symbols = {}
        for s in self.sections:
            if s[1] == 2:  # SHT_SYMTAB
                names = self.sections[s[6]][4]
                for at in range(s[4], s[4] + s[5], 16):
                    name, value = struct.unpack_from("<II", raw, at)
                    end = raw.index(b"\0", names + name)
                    self.symbols[raw[names + name:end].decode()] = value

    def loaded(self):
        """Abschnitte mit Inhalt an ihrer Laufadresse, damit auch `.data` und Code im RAM stimmen."""
        for s in self.sections:
            if s[1] in (1, 14, 15) and s[2] & 2 and s[5]:  # PROGBITS, INIT_ARRAY, FINI_ARRAY; SHF_ALLOC
                yield s[3], self.raw[s[4]:s[4] + s[5]]


def defaults(path):
    elf = Elf(path)
    uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    uc.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M4)
    for base, size in REGIONS:
        uc.mem_map(base, size)
    for address, data in elf.loaded():
        uc.mem_write(address, data)
    uc.mem_write(0xE000_ED88, struct.pack("<I", 0xF << 20))  # FPU einschalten
    uc.reg_write(UC_ARM_REG_SP, 0x2007_F000)
    uc.reg_write(UC_ARM_REG_MSP, 0x2007_F000)
    uc.reg_write(UC_ARM_REG_LR, STOP | 1)
    try:
        uc.emu_start(elf.symbols["pgResetAll"] | 1, STOP, timeout=20_000_000, count=50_000_000)
    except UcError as e:
        sys.exit(f"{path}: {e} bei {uc.reg_read(UC_ARM_REG_PC):#x}")
    assert uc.reg_read(UC_ARM_REG_PC) == STOP, "pgResetAll ist nicht zurückgekehrt"
    groups = {}
    for at in range(elf.symbols["__pg_registry_start"], elf.symbols["__pg_registry_end"], 28):
        pgn, _, size, address = struct.unpack("<HBxHxxI", uc.mem_read(at, 12))
        groups[pgn & 0x0FFF] = bytes(uc.mem_read(address, size & 0x0FFF))
    return groups


if __name__ == "__main__":
    for pgn, data in sorted(defaults(sys.argv[1]).items()):
        print(pgn, data.hex())
