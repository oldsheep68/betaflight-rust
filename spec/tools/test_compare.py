#!/usr/bin/env python3
"""Tests fuer compare.py: kuenstliche MSP- und CLI-Dateien mit eingebauten Abweichungen."""
import subprocess
import sys
import unittest
from pathlib import Path

COMPARE = Path(__file__).resolve().parent / "compare.py"


def run(*args):
    return subprocess.run(
        [sys.executable, str(COMPARE), *args], text=True, capture_output=True
    )


def write(path, text):
    path.write_text(text, encoding="utf-8")
    return path


def msp_toml(entries):
    parts = []
    for mid, status, hex_text in entries:
        parts.append(
            f'[[reply]]\nid = {mid}\nname = "ID{mid}"\nstatus = "{status}"\nhex = "{hex_text}"\n'
        )
    return "\n".join(parts)


def last_line(result):
    return result.stdout.strip().splitlines()[-1]


class MspTests(unittest.TestCase):
    def setUp(self):
        import tempfile

        self.dir = tempfile.TemporaryDirectory()
        self.soll = Path(self.dir.name) / "soll.toml"
        self.ist = Path(self.dir.name) / "ist.toml"

    def tearDown(self):
        self.dir.cleanup()

    def check(self, soll_entries, ist_entries, ids, masks=(), expect_rc=0, expect_line=None):
        write(self.soll, msp_toml(soll_entries))
        write(self.ist, msp_toml(ist_entries))
        args = ["msp", str(self.soll), str(self.ist), "--ids", ids]
        for mask in masks:
            args += ["--mask", mask]
        result = run(*args)
        self.assertEqual(result.returncode, expect_rc, result.stdout + result.stderr)
        if expect_line is not None:
            self.assertEqual(last_line(result), expect_line, result.stdout)
        return result

    def test_equal(self):
        self.check(
            [(1, "ok", "000131"), (2, "ok", "4254464c"), (3, "ok", "1a0c02")],
            [(1, "ok", "000131"), (2, "ok", "4254464c"), (3, "ok", "1a0c02")],
            "1,2,3", expect_line="gleich 3, abweichend 0, nur im Ist 0",
        )

    def test_status_diff(self):
        result = self.check(
            [(1, "ok", "000131"), (2, "ok", "4254464c")],
            [(1, "ok", "000131"), (2, "error", "4254464c")],
            "1,2", expect_rc=1, expect_line="gleich 1, abweichend 1, nur im Ist 0",
        )
        self.assertIn("ABWEICHEND id 2", result.stdout)

    def test_hex_diff(self):
        result = self.check(
            [(1, "ok", "000131"), (2, "ok", "4254464c")],
            [(1, "ok", "000131"), (2, "ok", "4254464d")],
            "1,2", expect_rc=1, expect_line="gleich 1, abweichend 1, nur im Ist 0",
        )
        self.assertIn("ABWEICHEND id 2", result.stdout)

    def test_masked_byte_equal(self):
        # Bytes 0..19; Mask 0-18 blendet Byte 0 und Byte 18 aus (Ende eingeschlossen).
        soll_hex = bytes(range(20)).hex()
        for byte_index in (0, 18):
            changed = bytearray(range(20))
            changed[byte_index] ^= 0xFF
            self.check(
                [(5, "ok", soll_hex)],
                [(5, "ok", bytes(changed).hex())],
                "5", masks=["5:0-18"],
                expect_line="gleich 1, abweichend 0, nur im Ist 0",
            )

    def test_unmasked_byte_after_mask_diff(self):
        # Byte 19 liegt nach der Maske 0-18 und muss gemeldet werden.
        changed = bytearray(range(20))
        changed[19] ^= 0xFF
        result = self.check(
            [(5, "ok", bytes(range(20)).hex())],
            [(5, "ok", bytes(changed).hex())],
            "5", masks=["5:0-18"], expect_rc=1,
            expect_line="gleich 0, abweichend 1, nur im Ist 0",
        )
        self.assertIn("ABWEICHEND id 5", result.stdout)

    def test_unmasked_byte_before_mask_diff(self):
        # Byte 1 liegt vor der Maske 2-18 und muss gemeldet werden.
        changed = bytearray(range(20))
        changed[1] ^= 0xFF
        self.check(
            [(5, "ok", bytes(range(20)).hex())],
            [(5, "ok", bytes(changed).hex())],
            "5", masks=["5:2-18"], expect_rc=1,
            expect_line="gleich 0, abweichend 1, nur im Ist 0",
        )

    def test_status_diff_not_masked(self):
        self.check(
            [(5, "ok", "0001")],
            [(5, "error", "0001")],
            "5", masks=["5:0-18"], expect_rc=1,
            expect_line="gleich 0, abweichend 1, nur im Ist 0",
        )

    def test_masked_length_diff(self):
        # Ist hat ein Byte weniger; das fehlende Byte 19 ist maskiert.
        self.check(
            [(5, "ok", bytes(range(20)).hex())],
            [(5, "ok", bytes(range(19)).hex())],
            "5", masks=["5:19-19"],
            expect_line="gleich 1, abweichend 0, nur im Ist 0",
        )
        # Ohne Maske fuer Byte 19 ist die Laenge eine Abweichung.
        self.check(
            [(5, "ok", bytes(range(20)).hex())],
            [(5, "ok", bytes(range(19)).hex())],
            "5", masks=["5:0-18"], expect_rc=1,
            expect_line="gleich 0, abweichend 1, nur im Ist 0",
        )

    def test_missing_in_soll(self):
        self.check(
            [(1, "ok", "000131")],
            [(1, "ok", "000131"), (2, "ok", "4254464c")],
            "1,2", expect_rc=1,
            expect_line="gleich 1, abweichend 1, nur im Ist 0",
        )

    def test_missing_in_ist(self):
        self.check(
            [(1, "ok", "000131"), (2, "ok", "4254464c")],
            [(1, "ok", "000131")],
            "1,2", expect_rc=1,
            expect_line="gleich 1, abweichend 1, nur im Ist 0",
        )

    def test_missing_in_both(self):
        self.check(
            [(1, "ok", "000131")],
            [(1, "ok", "000131")],
            "1,2", expect_rc=1,
            expect_line="gleich 1, abweichend 1, nur im Ist 0",
        )

    def test_duplicate_ids_counted_once(self):
        self.check(
            [(1, "ok", "000131"), (2, "ok", "4254464c")],
            [(1, "ok", "000131"), (2, "ok", "4254464c")],
            "1,1,2", expect_line="gleich 2, abweichend 0, nur im Ist 0",
        )

    def test_unrequested_ids_ignored(self):
        self.check(
            [(1, "ok", "000131"), (99, "ok", "00")],
            [(1, "ok", "000131"), (99, "ok", "01")],
            "1", expect_line="gleich 1, abweichend 0, nur im Ist 0",
        )

    def test_unreadable_files(self):
        write(self.soll, msp_toml([(1, "ok", "000131")]))
        self.assertEqual(run("msp", str(self.soll), str(self.ist), "--ids", "1").returncode, 3)
        self.assertEqual(run("msp", str(Path(self.dir.name) / "fehlt.toml"), str(self.soll), "--ids", "1").returncode, 3)
        write(self.ist, "[[reply]\n")
        self.assertEqual(run("msp", str(self.soll), str(self.ist), "--ids", "1").returncode, 3)
        write(self.ist, msp_toml([(1, "ok", "zz")]))
        self.assertEqual(run("msp", str(self.soll), str(self.ist), "--ids", "1").returncode, 3)
        write(self.ist, '[[reply]]\nid = 1\nstatus = "ok"\n')
        self.assertEqual(run("msp", str(self.soll), str(self.ist), "--ids", "1").returncode, 3)

    def test_invalid_ids_and_masks(self):
        write(self.soll, msp_toml([(1, "ok", "000131")]))
        write(self.ist, msp_toml([(1, "ok", "000131")]))
        for ids in ("1,x", "", "-1", "1,,2"):
            self.assertEqual(run("msp", str(self.soll), str(self.ist), "--ids", ids).returncode, 3, ids)
        for mask in ("5", "5:18-0", "x:0-1", "5:0", "5:-1-2", "5:0-1:2"):
            self.assertEqual(
                run("msp", str(self.soll), str(self.ist), "--ids", "1", "--mask", mask).returncode,
                3, mask,
            )


class CliTests(unittest.TestCase):
    BASE_SOLL = (
        "set gyro_hardware_lpf = NORMAL\n"
        "set gyro_lpf1_type = PT1\n"
        "set gyro_lpf1_static_hz = 250\n"
        "set debug_mode = NONE\n"
        "set failsafe_delay = 10\n"
        "feature RX_UDP\n"
    )

    def setUp(self):
        import tempfile

        self.dir = tempfile.TemporaryDirectory()
        self.soll = Path(self.dir.name) / "soll.txt"
        self.ist = Path(self.dir.name) / "ist.txt"
        self.ported = Path(self.dir.name) / "ported.txt"
        write(self.ported, "gyroConfig\nsystemConfig\n")

    def tearDown(self):
        self.dir.cleanup()

    def check(self, soll_text, ist_text, expect_rc=0, expect_line=None, ported_text="gyroConfig\nsystemConfig\n"):
        write(self.soll, soll_text)
        write(self.ist, ist_text)
        if ported_text is not None:
            write(self.ported, ported_text)
        result = run("cli", str(self.soll), str(self.ist), "--pgs-ported", str(self.ported))
        self.assertEqual(result.returncode, expect_rc, result.stdout + result.stderr)
        if expect_line is not None:
            self.assertEqual(last_line(result), expect_line, result.stdout)
        return result

    def test_equal(self):
        self.check(
            self.BASE_SOLL, self.BASE_SOLL,
            expect_line="gleich 4, abweichend 0, nur im Ist 0",
        )

    def test_value_diff(self):
        result = self.check(
            self.BASE_SOLL,
            self.BASE_SOLL.replace("gyro_lpf1_static_hz = 250", "gyro_lpf1_static_hz = 251"),
            expect_rc=1, expect_line="gleich 3, abweichend 1, nur im Ist 0",
        )
        self.assertIn("ABWEICHEND gyro_lpf1_static_hz", result.stdout)

    def test_unported_diff_ignored(self):
        self.check(
            self.BASE_SOLL,
            self.BASE_SOLL.replace("failsafe_delay = 10", "failsafe_delay = 11"),
            expect_line="gleich 4, abweichend 0, nur im Ist 0",
        )

    def test_unported_missing_ignored(self):
        self.check(
            self.BASE_SOLL,
            self.BASE_SOLL.replace("set failsafe_delay = 10\n", ""),
            expect_line="gleich 4, abweichend 0, nur im Ist 0",
        )

    def test_non_set_lines_ignored(self):
        self.check(
            self.BASE_SOLL,
            self.BASE_SOLL.replace("feature RX_UDP", "feature GPS") + "aux 0 0 0\n",
            expect_line="gleich 4, abweichend 0, nur im Ist 0",
        )

    def test_unknown_name_ignored(self):
        self.check(
            self.BASE_SOLL,
            self.BASE_SOLL + "set some_unknown = 1\n",
            expect_line="gleich 4, abweichend 0, nur im Ist 0",
        )

    def test_ist_only_in_middle(self):
        result = self.check(
            self.BASE_SOLL,
            self.BASE_SOLL.replace(
                "set gyro_lpf1_type = PT1\n",
                "set gyro_lpf1_type = PT1\nset gyro_notch1_hz = 0\n",
            ),
            expect_line="gleich 4, abweichend 0, nur im Ist 1",
        )
        self.assertIn("nur im Ist gyro_notch1_hz", result.stdout)

    def test_ist_only_duplicate(self):
        self.check(
            self.BASE_SOLL,
            self.BASE_SOLL + "set gyro_hardware_lpf = NORMAL\n",
            expect_line="gleich 4, abweichend 0, nur im Ist 1",
        )

    def test_soll_only(self):
        result = self.check(
            self.BASE_SOLL,
            self.BASE_SOLL.replace("set gyro_lpf1_type = PT1\n", ""),
            expect_rc=1, expect_line="gleich 3, abweichend 1, nur im Ist 0",
        )
        self.assertIn("ABWEICHEND gyro_lpf1_type", result.stdout)

    def test_soll_only_duplicate(self):
        soll = self.BASE_SOLL + "set gyro_hardware_lpf = NORMAL\n"
        self.check(soll, self.BASE_SOLL, expect_rc=1,
                   expect_line="gleich 4, abweichend 1, nur im Ist 0")

    def test_second_duplicate_value_diff(self):
        soll = self.BASE_SOLL + "set gyro_hardware_lpf = NORMAL\n"
        ist = self.BASE_SOLL + "set gyro_hardware_lpf = ON\n"
        self.check(soll, ist, expect_rc=1,
                   expect_line="gleich 4, abweichend 1, nur im Ist 0")

    def test_order_swap(self):
        ist = self.BASE_SOLL.replace(
            "set gyro_hardware_lpf = NORMAL\nset gyro_lpf1_type = PT1\n",
            "set gyro_lpf1_type = PT1\nset gyro_hardware_lpf = NORMAL\n",
        )
        result = self.check(self.BASE_SOLL, ist, expect_rc=1,
                           expect_line="gleich 4, abweichend 1, nur im Ist 0")
        self.assertIn("Reihenfolge", result.stdout)

    def test_gleich_zero_is_error(self):
        text = "set failsafe_delay = 10\nfeature RX_UDP\n"
        self.check(text, text, expect_rc=1,
                   expect_line="gleich 0, abweichend 0, nur im Ist 0")
        self.check(self.BASE_SOLL, self.BASE_SOLL, expect_rc=1,
                   expect_line="gleich 0, abweichend 0, nur im Ist 0",
                   ported_text="")

    def test_ported_by_pgn(self):
        self.check(self.BASE_SOLL, self.BASE_SOLL,
                   expect_line="gleich 4, abweichend 0, nur im Ist 0",
                   ported_text="10\n18\n")

    def test_unreadable_files(self):
        write(self.soll, self.BASE_SOLL)
        write(self.ist, self.BASE_SOLL)
        self.assertEqual(run("cli", str(self.soll), str(Path(self.dir.name) / "fehlt.txt"),
                             "--pgs-ported", str(self.ported)).returncode, 3)
        self.assertEqual(run("cli", str(Path(self.dir.name) / "fehlt.txt"), str(self.ist),
                             "--pgs-ported", str(self.ported)).returncode, 3)
        self.assertEqual(run("cli", str(self.soll), str(self.ist),
                             "--pgs-ported", str(Path(self.dir.name) / "fehlt.txt")).returncode, 3)
        self.check(self.BASE_SOLL, self.BASE_SOLL, expect_rc=3, ported_text="unbekanntConfig\n")

    def test_ported_list_comments_and_blank_lines(self):
        self.check(
            self.BASE_SOLL, self.BASE_SOLL,
            expect_line="gleich 4, abweichend 0, nur im Ist 0",
            ported_text="# ported\n\ngyroConfig\nsystemConfig\n",
        )

    def test_indented_set_line(self):
        self.check(
            "  set gyro_hardware_lpf = NORMAL\nset debug_mode = NONE\n",
            "set gyro_hardware_lpf = NORMAL\n  set debug_mode = NONE\n",
            expect_line="gleich 2, abweichend 0, nur im Ist 0",
        )

    def test_trailing_space_in_value(self):
        self.check(
            self.BASE_SOLL,
            self.BASE_SOLL.replace("gyro_lpf1_static_hz = 250", "gyro_lpf1_static_hz = 250   "),
            expect_line="gleich 4, abweichend 0, nur im Ist 0",
        )


if __name__ == "__main__":
    unittest.main()
