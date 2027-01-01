#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests für hil/dfu_flash.py gegen ein nachgebildetes dfu-util.

Jeder Fall startet das Skript als eigenen Prozess. `PATH` enthält
nur einen temporären Ordner mit einem nachgebildeten `dfu-util`
(Python-Skript, erste Zeile `#!` + `sys.executable`), das seine
Argumente in eine Datei schreibt und bei `-l` einen vorgegebenen
Text ausgibt. Echte Hardware wird so nie erreicht.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "dfu_flash.py"

F405_LAYOUT = "04*016Kg,01*064Kg,07*128Kg"
F411_LAYOUT = "04*016Kg,01*064Kg,03*128Kg"
G431_LAYOUT = "64*02Kg"


def listing(path="1-2", layout=F411_LAYOUT, alt=0,
            name=None, serial="123456789012"):
    if name is None:
        name = f"@Internal Flash  /0x08000000/{layout}"
    return (
        f'Found DFU: [0483:df11] ver=2200, devnum=12, cfg=1, intf=0, '
        f'path="{path}", alt={alt}, name="{name}", serial="{serial}"\n'
    )


def make_hex(path, ranges):
    """Schreibt eine Intel-HEX-Datei für (Adresse, Daten)-Bereiche."""
    lines = []
    base_upper = None
    for addr, data in ranges:
        upper = addr >> 16
        low = addr & 0xFFFF
        if upper != base_upper:
            base_upper = upper
            raw = bytes([2, 0, 0, 4]) + upper.to_bytes(2, "big")
            checksum = (-sum(raw)) & 0xFF
            lines.append(":" + (raw + bytes([checksum])).hex().upper())
        offset = 0
        while offset < len(data):
            chunk = data[offset:offset + 16]
            raw = bytes([len(chunk), (low + offset) >> 8,
                         (low + offset) & 0xFF, 0]) + chunk
            checksum = (-sum(raw)) & 0xFF
            lines.append(":" + (raw + bytes([checksum])).hex().upper())
            offset += len(chunk)
        if not data:
            pass
    raw = bytes([0, 0, 0, 1])
    checksum = (-sum(raw)) & 0xFF
    lines.append(":" + (raw + bytes([checksum])).hex().upper())
    Path(path).write_text("\n".join(lines) + "\n", encoding="ascii")


def make_fake_util(bin_dir, log_path):
    """Erzeugt ein nachgebildetes dfu-util im `bin_dir`."""
    script = f"""#!{sys.executable}
import json
import os
import sys

log = os.environ.get("DFU_FAKE_LOG")
if log:
    with open(log, "a", encoding="utf-8") as fh:
        fh.write(json.dumps(sys.argv[1:]) + "\\n")

if "-l" in sys.argv:
    count_file = os.environ.get("DFU_FAKE_COUNT_FILE")
    count = 0
    if count_file and os.path.exists(count_file):
        try:
            count = int(open(count_file, encoding="utf-8").read().strip())
        except Exception:
            count = 0
    if count_file:
        with open(count_file, "w", encoding="utf-8") as fh:
            fh.write(str(count + 1))
    files = [p for p in os.environ.get("DFU_FAKE_LISTING_FILES", "")
             .split(os.pathsep) if p]
    if files:
        idx = min(count, len(files) - 1)
        try:
            sys.stdout.write(open(files[idx], encoding="utf-8").read())
        except Exception:
            pass
    else:
        sys.stdout.write(os.environ.get("DFU_FAKE_LISTING", ""))
    sys.exit(0)

if os.environ.get("DFU_FAKE_FAIL_FIRST") == "1":
    op_file = os.environ.get("DFU_FAKE_OP_COUNT")
    op = 0
    if op_file and os.path.exists(op_file):
        try:
            op = int(open(op_file, encoding="utf-8").read().strip())
        except Exception:
            op = 0
    if op_file:
        with open(op_file, "w", encoding="utf-8") as fh:
            fh.write(str(op + 1))
    if op == 0:
        sys.exit(1)

# Nachgebildeter Flash: Datei mit 512 KiB, sobald etwas geschrieben wurde.
mem_file = os.environ["DFU_FAKE_MEM"]
size = 0x80000
target = sys.argv[sys.argv.index("-s") + 1].split(":")
addr = int(target[0], 0) - 0x08000000
if "-D" in sys.argv:
    mem = bytearray(open(mem_file, "rb").read() if os.path.exists(mem_file) else b"\\x00" * size)
    protected = os.environ.get("DFU_FAKE_PROTECTED")
    if "mass-erase" in target and not protected:
        mem = bytearray(b"\\xff" * size)
    data = open(sys.argv[sys.argv.index("-D") + 1], "rb").read()
    if not (protected and addr >= int(protected, 0) - 0x08000000):
        # Wie das echte dfu-util: erst alle berührten Sektoren löschen.
        pos = 0
        for kib in (16, 16, 16, 16, 64, 128, 128, 128):
            if pos < addr + len(data) and addr < pos + kib * 1024:
                mem[pos:pos + kib * 1024] = b"\\xff" * (kib * 1024)
            pos += kib * 1024
        mem[addr:addr + len(data)] = data
    open(mem_file, "wb").write(mem)
elif os.path.exists(mem_file):
    data = open(mem_file, "rb").read()[addr:addr + int(target[1], 0)]
    open(sys.argv[sys.argv.index("-U") + 1], "wb").write(data)
    sys.exit(0)

if "-U" in sys.argv:
    dest = sys.argv[sys.argv.index("-U") + 1]
    try:
        with open(dest, "wb") as fh:
            fh.write(b"fake-data")
    except Exception:
        pass
sys.exit(0)
"""
    path = Path(bin_dir) / "dfu-util"
    path.write_text(script, encoding="utf-8")
    path.chmod(0o755)
    return path


class DfuFlashTestCase(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        # Kopie des Skripts: Wurzel für die Sicherung ist der Temp-Ordner.
        self.hil = self.root / "hil"
        self.hil.mkdir()
        self.script = self.hil / "dfu_flash.py"
        shutil.copy(SCRIPT, self.script)
        self.bin_dir = self.root / "bin"
        self.bin_dir.mkdir()
        self.log = self.root / "log.jsonl"
        make_fake_util(self.bin_dir, self.log)
        self._listing_counter = 0

    def tearDown(self):
        self._tmp.cleanup()

    def listing_file(self, text):
        self._listing_counter += 1
        path = self.root / f"listing{self._listing_counter}.txt"
        path.write_text(text, encoding="utf-8")
        return str(path)

    def create_backup(self):
        path = self.root / "spec" / "evidence" / "T-005" / "flash1.bin"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"fake-backup")
        return path

    def run_script(self, args, listing_text=None, listing_files=None,
                   fail_first=False, protected=""):
        files = []
        if listing_files is not None:
            files = list(listing_files)
        elif listing_text is not None:
            files = [self.listing_file(listing_text)]
        env = {
            "PATH": str(self.bin_dir),
            "DFU_FAKE_LOG": str(self.log),
            "DFU_FAKE_MEM": str(self.root / "mem.bin"),
            "DFU_FAKE_PROTECTED": protected,
            "DFU_FAKE_COUNT_FILE": str(self.root / "count.txt"),
            "DFU_FAKE_OP_COUNT": str(self.root / "op_count.txt"),
            "DFU_FAKE_LISTING_FILES": os.pathsep.join(files),
            "DFU_FAKE_FAIL_FIRST": "1" if fail_first else "",
        }
        return subprocess.run(
            [sys.executable, str(self.script), *args],
            env=env, capture_output=True, text=True,
        )

    def calls(self):
        if not self.log.exists():
            return []
        out = []
        for line in self.log.read_text(encoding="utf-8").splitlines():
            if line.strip():
                out.append(json.loads(line))
        return out

    def operation_calls(self):
        return [c for c in self.calls() if "-s" in c]

    def write_calls(self):
        return [c for c in self.calls() if "-D" in c]

    def s_arg(self, call):
        return call[call.index("-s") + 1]

    def p_arg(self, call):
        return call[call.index("-p") + 1]

    def assert_no_write(self):
        self.assertEqual(self.write_calls(), [], self.calls())

    def valid_hex(self, name="test.hex"):
        path = self.root / name
        make_hex(path, [
            (0x08000000, bytes(range(16))),
            (0x08010000, bytes(range(16, 32))),
        ])
        return str(path)

    # -- Tabelle ----------------------------------------------------

    def test_f411_writes_vector_table_last_with_leave(self):
        result = self.run_script(
            ["--board", "STM32F411", self.valid_hex()],
            listing_text=listing(layout=F411_LAYOUT),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        ops = self.operation_calls()
        self.assertEqual(["-D" in c for c in ops],
                         [True, True, False, False, False])
        for call in ops:
            self.assertIn("0483:df11", call)
            self.assertEqual(self.p_arg(call), "1-2")
            self.assertEqual(call[call.index("-a") + 1], "0")
        self.assertIn(":leave", self.s_arg(ops[-1]))
        for call in ops[:-1]:
            self.assertNotIn(":leave", self.s_arg(call))
        self.assertTrue(self.s_arg(ops[1]).startswith("0x08000000"))

    def test_gap_inside_sector_is_written_in_one_call(self):
        # 4 Byte Lücke im 64-KiB-Sektor: getrennt geschrieben, löscht der
        # zweite Aufruf den ersten Teil (Befund am JHEF405PRO, T-650).
        hex_path = self.valid_hex("gap.hex")
        make_hex(hex_path, [(0x08000000, b"\x11" * 16),
                            (0x08008000, b"\x22" * 0x8000),
                            (0x08010000, b"\x22" * 0xAC),
                            (0x080100B0, b"\x33" * 64)])
        result = self.run_script(["--board", "STM32F411", hex_path],
                                 listing_text=listing(layout=F411_LAYOUT))
        self.assertEqual(result.returncode, 0, result.stderr)
        writes = [self.s_arg(c) for c in self.write_calls()]
        self.assertEqual(len(writes), 2)
        self.assertTrue(writes[0].startswith("0x08008000"))
        self.assertTrue(writes[1].startswith("0x08000000"))

    def test_protected_sector_detected_no_leave(self):
        for extra in ([], ["--mass-erase"]):
            self.log.unlink(missing_ok=True)
            result = self.run_script(
                ["--board", "STM32F411", self.valid_hex(), *extra],
                listing_text=listing(layout=F411_LAYOUT),
                protected="0x08010000")
            self.assertEqual(result.returncode, 1)
            self.assertIn("Vergleich fehlgeschlagen", result.stderr)
            self.assertFalse(any(":leave" in self.s_arg(c)
                                 for c in self.operation_calls()))

    def test_mass_erase_without_effect_detected(self):
        # Alles Neue geschrieben, aber alte Reste stehen noch im Flash.
        result = self.run_script(
            ["--board", "STM32F411", self.valid_hex(), "--mass-erase"],
            listing_text=listing(layout=F411_LAYOUT), protected="0x08040000")
        self.assertEqual(result.returncode, 1)
        self.assertIn("Vergleich fehlgeschlagen", result.stderr)

    def test_g431_refused(self):
        result = self.run_script(
            ["--board", "STM32F411", self.valid_hex()],
            listing_text=listing(
                layout=G431_LAYOUT,
                name="@Internal Flash   /0x08000000/64*02Kg"),
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn(G431_LAYOUT, result.stderr)
        self.assert_no_write()

    def test_f405_layout_with_f411_board_refused(self):
        result = self.run_script(
            ["--board", "STM32F411", self.valid_hex()],
            listing_text=listing(layout=F405_LAYOUT),
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn(F405_LAYOUT, result.stderr)
        self.assert_no_write()

    def test_f411_layout_with_f405_board_refused(self):
        self.create_backup()
        result = self.run_script(
            ["--board", "STM32F405", self.valid_hex()],
            listing_text=listing(layout=F411_LAYOUT),
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn(F411_LAYOUT, result.stderr)
        self.assert_no_write()

    def test_two_devices_refused_both_orders(self):
        f411 = listing(path="1-2", layout=F411_LAYOUT)
        g431 = listing(path="1-3", layout=G431_LAYOUT)
        for text in (f411 + g431, g431 + f411):
            self.log.unlink(missing_ok=True)
            result = self.run_script(
                ["--board", "STM32F411", self.valid_hex()],
                listing_text=text,
            )
            self.assertEqual(result.returncode, 1, text)
            self.assert_no_write()

    def test_plan_only_prefix_refused(self):
        result = self.run_script(
            ["--board", "STM32F411", self.valid_hex()],
            listing_text=listing(
                layout="04*016Kg,01*064Kg,03*128Kg,01*016Kg"),
        )
        self.assertEqual(result.returncode, 1)
        self.assert_no_write()

    def test_no_device_exit_3(self):
        result = self.run_script(
            ["--board", "STM32F411", self.valid_hex()],
            listing_text="",
        )
        self.assertEqual(result.returncode, 3)
        self.assert_no_write()

    def test_device_after_second_search_with_wait(self):
        empty = self.listing_file("")
        device = self.listing_file(listing(layout=F411_LAYOUT))
        result = self.run_script(
            ["--board", "STM32F411", self.valid_hex(), "--wait", "5"],
            listing_files=[empty, device],
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.write_calls()), 2)
        self.assertEqual(len([c for c in self.calls() if "-l" in c]), 2)

    def test_hex_in_config_sector_refused_no_dfu_util(self):
        path = self.root / "bad.hex"
        make_hex(path, [(0x08004000, bytes(range(16)))])
        result = self.run_script(
            ["--board", "STM32F411", str(path)],
            listing_text=listing(layout=F411_LAYOUT),
        )
        self.assertEqual(result.returncode, 1)
        self.assertEqual(self.calls(), [])

    def test_hex_at_flash_end_refused_no_dfu_util(self):
        path = self.root / "bad.hex"
        make_hex(path, [(0x08080000, bytes(range(16)))])
        result = self.run_script(
            ["--board", "STM32F411", str(path)],
            listing_text=listing(layout=F411_LAYOUT),
        )
        self.assertEqual(result.returncode, 1)
        self.assertEqual(self.calls(), [])

    def test_f405_without_backup_refused(self):
        result = self.run_script(
            ["--board", "STM32F405", self.valid_hex()],
            listing_text=listing(layout=F405_LAYOUT),
        )
        self.assertEqual(result.returncode, 1)
        self.assert_no_write()

    def test_mass_erase_f411_first_call_only(self):
        result = self.run_script(
            ["--board", "STM32F411", self.valid_hex(), "--mass-erase"],
            listing_text=listing(layout=F411_LAYOUT),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        ops = self.operation_calls()
        self.assertEqual(len(ops), 4)
        self.assertEqual(self.s_arg(ops[2]), "0x08000000:524288")
        self.assertIn("mass-erase:force", self.s_arg(ops[0]))
        self.assertNotIn("mass-erase", self.s_arg(ops[1]))
        self.assertIn(":leave", self.s_arg(ops[-1]))

    def test_mass_erase_f405_refused(self):
        self.create_backup()
        result = self.run_script(
            ["--board", "STM32F405", self.valid_hex(), "--mass-erase"],
            listing_text=listing(layout=F405_LAYOUT),
        )
        self.assertEqual(result.returncode, 1)
        self.assertEqual(self.calls(), [])

    def test_first_write_failure_stops(self):
        result = self.run_script(
            ["--board", "STM32F411", self.valid_hex()],
            listing_text=listing(layout=F411_LAYOUT), fail_first=True,
        )
        self.assertEqual(result.returncode, 1)
        self.assertEqual(len(self.operation_calls()), 1)
        self.assertNotIn(":leave", self.s_arg(self.operation_calls()[0]))

    def test_read_into_existing_file_refused(self):
        dest = self.root / "out.bin"
        dest.write_bytes(b"vorher")
        result = self.run_script(
            ["--board", "STM32F411", "--read", "0x08000000:16", str(dest)],
            listing_text=listing(layout=F411_LAYOUT),
        )
        self.assertEqual(result.returncode, 1)
        self.assertEqual(dest.read_bytes(), b"vorher")
        self.assertEqual(self.operation_calls(), [])

    def test_read_success(self):
        dest = self.root / "out.bin"
        result = self.run_script(
            ["--board", "STM32F411", "--read", "0x08000000:16", str(dest)],
            listing_text=listing(layout=F411_LAYOUT),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        ops = self.operation_calls()
        self.assertEqual(len(ops), 1)
        self.assertEqual(self.s_arg(ops[0]), "0x08000000:16")
        self.assertEqual(ops[0][ops[0].index("-U") + 1], str(dest))
        self.assertEqual(self.p_arg(ops[0]), "1-2")
        self.assertEqual(dest.read_bytes(), b"fake-data")

    def test_leave(self):
        result = self.run_script(
            ["--board", "STM32F411", "--leave"],
            listing_text=listing(layout=F411_LAYOUT),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        ops = self.operation_calls()
        self.assertEqual(len(ops), 1)
        self.assertEqual(self.s_arg(ops[0]), "0x08000000:4:leave")
        self.assertIn("-U", ops[0])
        self.assertEqual(self.p_arg(ops[0]), "1-2")

    def _backup_bin(self, size=0x80000, reset=0x08008101):
        path = self.root / "sicherung.bin"
        image = bytearray(b"\xff" * size)
        image[0:8] = (0x20020000).to_bytes(4, "little") + reset.to_bytes(4, "little")
        image[0x4000:0x4004] = b"\xb2\xbe\x01\x02"
        path.write_bytes(image)
        return path

    def test_restore_writes_whole_flash_and_verifies(self):
        path = self._backup_bin()
        result = self.run_script(
            ["--board", "STM32F411", "--restore", str(path)],
            listing_text=listing(layout=F411_LAYOUT))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.root / "mem.bin").read_bytes(), path.read_bytes())
        self.assertEqual([self.s_arg(c) for c in self.operation_calls()],
                         ["0x08000000", "0x08000000:524288",
                          "0x08000000:4:leave"])

    def test_restore_refuses_wrong_files_without_dfu_util(self):
        for kwargs in ({"size": 0x100000}, {"reset": 0xFFFFFFFF}):
            path = self._backup_bin(**kwargs)
            result = self.run_script(
                ["--board", "STM32F411", "--restore", str(path)],
                listing_text=listing(layout=F411_LAYOUT))
            self.assertEqual(result.returncode, 1)
            self.assertEqual(self.calls(), [])

    def test_restore_mismatch_no_leave(self):
        result = self.run_script(
            ["--board", "STM32F411", "--restore", str(self._backup_bin())],
            listing_text=listing(layout=F411_LAYOUT), protected="0x08000000")
        self.assertEqual(result.returncode, 1)
        self.assertFalse(any(":leave" in self.s_arg(c)
                             for c in self.operation_calls()))

    def test_dry_run_never_calls_dfu_util(self):
        result = self.run_script(
            ["--board", "STM32F411", self.valid_hex(), "--dry-run"],
            listing_text=listing(layout=F411_LAYOUT),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("geplant:", result.stdout)
        self.assertEqual(self.calls(), [])

    def test_at32_needs_own_id_and_backup(self):
        text = listing(layout="512*002Kg")
        at32 = text.replace("0483:df11", "2e3c:df11")
        args = ["--board", "AT32F435G", self.valid_hex()]
        self.assertEqual(self.run_script(args, listing_text=at32).returncode, 1)
        self.assertEqual(self.calls(), [])
        backup = self.root / "spec/evidence/dakefpvf435/flash.bin"
        backup.parent.mkdir(parents=True)
        backup.write_bytes(b"x")
        self.assertEqual(self.run_script(args, listing_text=text).returncode, 3)
        self.assertEqual(self.operation_calls(), [])
        result = self.run_script(args, listing_text=at32)
        self.assertEqual(result.returncode, 0, result.stderr)
        for call in self.operation_calls():
            self.assertIn("2e3c:df11", call)

    def test_default_board_is_f405(self):
        self.create_backup()
        result = self.run_script(
            [self.valid_hex()],
            listing_text=listing(layout=F405_LAYOUT),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.write_calls()), 2)


class SerialTestCase(unittest.TestCase):
    """`--serial`: fremde DFU-Geräte bleiben unberührt."""

    def setUp(self):
        sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
        import dfu_flash
        self.dfu = dfu_flash
        self.addCleanup(setattr, dfu_flash, "DFU_SERIAL", None)

    def test_picks_only_the_named_board(self):
        both = listing("1-2", serial="AAA") + listing("1-3", serial="BBB")
        self.dfu.DFU_SERIAL = "BBB"
        self.assertEqual(self.dfu.find_device(both, F411_LAYOUT), "1-3")
        self.dfu.DFU_SERIAL = None
        with self.assertRaises(self.dfu.Refused):
            self.dfu.find_device(both, F411_LAYOUT)

    def test_other_board_alone_is_refused(self):
        self.dfu.DFU_SERIAL = "BBB"
        with self.assertRaises(self.dfu.Refused):
            self.dfu.find_device(listing("1-2", serial="AAA"), F411_LAYOUT)


if __name__ == "__main__":
    unittest.main()
