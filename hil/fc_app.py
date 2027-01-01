#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Pruefskript fuer die Pilotfirmware (T-445).

Befehle: ident, clock, config, reboot, bootloader.
Jede Funktion bekommt die Verbindung ueber eine uebergebene Funktion
``connect()``; Tests koennen damit Mocks einsetzen. Zeit wird nur
mit ``time.monotonic()`` gemessen.

Exit-Codes: 0 = bestanden, 1 = nicht bestanden, 3 = Setup
defekt (kein/falsches Geraet, keine Antwort beim Verbinden).
"""

import argparse
import json
import os
import re
import struct
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
for _extra in (ROOT / "spec" / "tools", ROOT / "hil"):
    if str(_extra) not in sys.path:
        sys.path.insert(0, str(_extra))

import fcio  # noqa: E402
import fcport  # noqa: E402
import dfu_flash  # noqa: E402


class SetupDefect(Exception):
    """Setup defekt: kein/falsches Geraet oder keine Antwort."""


class LinkAdapter:
    """Wickelt ``fcio.Link`` auf die gemeinsame Schnittstelle."""

    def __init__(self, target):
        self.link = fcio.Link(target)

    def send(self, data):
        return self.link.send(data)

    def recv(self):
        return self.link.recv()

    def request(self, cmd, payload=b"", timeout=1.5):
        return fcio.request(self.link, cmd, payload, timeout)

    def close(self):
        try:
            if hasattr(self.link, "ser") and self.link.ser is not None:
                self.link.ser.close()
            elif hasattr(self.link, "sock") and self.link.sock is not None:
                self.link.sock.close()
        except Exception:
            pass


def make_connect(board, target=None):
    """Erzeugt eine ``connect()``-Funktion fuer den echten Aufbau."""

    def connect():
        if target:
            resolved = target
        else:
            product = "BLACKPILLF411" if board == "STM32F411" else None
            try:
                resolved = fcport.find(product=product)
            except fcport.NoPort as exc:
                raise SetupDefect(str(exc)) from exc
        try:
            return LinkAdapter(resolved)
        except OSError as exc:
            raise SetupDefect(f"Verbindung zu {resolved} fehlgeschlagen: {exc}") from exc

    return connect


def connect_checked(connect, timeout=5.0):
    """Verbindet und verlangt eine Antwort auf MSP 1 innerhalb von 5 s."""
    deadline = time.monotonic() + max(float(timeout), 0.0)
    while True:
        link = None
        try:
            link = connect()
            result = link.request(1, b"", timeout=1.0)
            if result and result[0] and len(result[1]) >= 1:
                return link
            if link is not None:
                link.close()
        except Exception:
            if link is not None:
                try:
                    link.close()
                except Exception:
                    pass
        if time.monotonic() >= deadline:
            raise SetupDefect("keine Antwort auf MSP 1 beim Verbinden")
        time.sleep(min(0.1, deadline - time.monotonic()))


def reconnect(connect, seconds=10.0):
    """Verbindet neu, bis zu ``seconds`` Sekunden, sonst SetupDefect."""
    deadline = time.monotonic() + max(float(seconds), 0.0)
    while True:
        try:
            return connect_checked(connect, timeout=min(5.0, max(deadline - time.monotonic(), 0.1)))
        except SetupDefect:
            if time.monotonic() >= deadline:
                raise
            time.sleep(min(0.2, deadline - time.monotonic()))


def _read_until_quiet(link, quiet=0.2, limit=2.0):
    """Liest, bis ``quiet`` Sekunden lang keine Daten kommen."""
    deadline = time.monotonic() + max(float(limit), 0.0)
    chunks = []
    last_data = time.monotonic()
    while time.monotonic() < deadline:
        try:
            data = link.recv()
        except Exception:
            break
        if data:
            chunks.append(data)
            last_data = time.monotonic()
        else:
            if time.monotonic() - last_data >= quiet:
                break
            time.sleep(0.01)
    return b"".join(chunks)


class CliSession:
    """CLI-Sitzung mit Zeilenablesung (kein ``fcio.cli``)."""

    def __init__(self, link):
        self.link = link
        self.buf = bytearray()

    def enter(self):
        self.link.send(b"#")
        _read_until_quiet(self.link)

    def send_line(self, text, quiet=0.2, limit=2.0):
        self.link.send(text.encode("utf-8") + b"\n")
        return _read_until_quiet(self.link, quiet=quiet, limit=limit).decode("utf-8", "replace")

    def exit_noreboot(self):
        try:
            self.send_line("exit noreboot")
        except Exception:
            pass

    def close(self):
        try:
            self.link.close()
        except Exception:
            pass


def _msp(link, cmd, payload=b"", timeout=1.5):
    """Gibt ``(ok, payload)`` oder ``None`` bei Zeitueberschreitung."""
    try:
        return link.request(cmd, payload, timeout=timeout)
    except Exception:
        return None


# ---------------------------------------------------------------- ident

MSP_CHECKS = [
    ("MSP 1 API-Version", 1),
    ("MSP 2 FC-Variante", 2),
    ("MSP 3 FC-Version", 3),
    ("MSP 4 Board-Info", 4),
    ("MSP 160 UID", 160),
]

EXPECTED_GETS = [
    ("failsafe_delay", "15"),
    ("failsafe_landing_time", "60"),
    ("failsafe_throttle", "1000"),
    ("failsafe_switch_mode", "STAGE1"),
    ("failsafe_throttle_low_delay", "100"),
    ("failsafe_procedure", "DROP"),
    ("failsafe_recovery_delay", "5"),
    ("imu_dcm_kp", "2500"),
    ("imu_dcm_ki", "0"),
    ("small_angle", "25"),
    ("imu_process_denom", "2"),
    ("deadband", "0"),
    ("yaw_deadband", "0"),
    ("auto_disarm_delay", "5"),
    ("3d_deadband_low", "1406"),
    ("3d_deadband_high", "1514"),
    ("3d_neutral", "1460"),
    ("3d_limit_low", "1000"),
    ("3d_limit_high", "2000"),
    ("stats_total_flights", "0"),
]


def _check_msp1(result):
    return bool(result and result[0] and result[1] == bytes([0, 1, 0x31]))


def _check_msp2(result):
    return bool(result and result[0] and result[1] == b"BTFL")


def _check_msp3(result):
    return bool(result and result[0] and result[1][:3] == bytes([0x1a, 0x0c, 0x02]))


def _parse_pstrings(payload, offset, count):
    """Liest ``count`` laengen-definierte Texte ab ``offset``; None bei Abbruch.

    Danach folgen in MSP 4 Signatur und Zahlenfelder, keine Texte mehr.
    """
    texts = []
    pos = offset
    for _ in range(count):
        if pos >= len(payload):
            return None
        length = payload[pos]
        pos += 1
        if pos + length > len(payload):
            return None
        texts.append(payload[pos:pos + length].decode("utf-8", "replace"))
        pos += length
    return texts


def _check_msp4(result, board, is_target):
    if is_target:
        return None  # Bei SITL: Texte/Identitaeten in MSP 4 nicht pruefen.
    if not result or not result[0]:
        return False
    payload = result[1]
    if len(payload) < 8:
        return False
    short = board[5:]  # "F411" / "F405"
    if payload[0:4] != short.encode("ascii"):
        return False
    if board == "STM32F411":
        if payload[4] != 0 or payload[5] != 0 or payload[6] != 0:
            return False
    if not (payload[7] & 0x01):
        return False
    texts = _parse_pstrings(payload, 8, 3)
    if texts is None:
        return False
    if board == "STM32F411":
        expected = ["STM32F411", "BLACKPILLF411", "CUST"]
        return len(texts) >= 3 and texts[:3] == expected
    # STM32F405: nur der erste Text ist geprueft.
    return len(texts) >= 1 and texts[0] == "STM32F405"


def _check_msp160(result):
    if not result or not result[0]:
        return False
    payload = result[1]
    return len(payload) == 12 and len(set(payload)) > 1


def run_ident(connect, board, is_target):
    link = connect_checked(connect)
    deviations = []
    raw = {}
    try:
        for name, cmd in MSP_CHECKS:
            result = _msp(link, cmd)
            if result is None:
                raw[str(cmd)] = None
            else:
                raw[str(cmd)] = result[1].hex()
            if cmd == 1:
                ok = _check_msp1(result)
            elif cmd == 2:
                ok = _check_msp2(result)
            elif cmd == 3:
                ok = _check_msp3(result)
            elif cmd == 4:
                ok = _check_msp4(result, board, is_target)
                if ok is None:
                    print(f"OK {name} (SITL: uebersprungen)")
                    continue
            elif cmd == 160:
                ok = _check_msp160(result)
            else:
                ok = False
            print(f"{'OK' if ok else 'ABWEICHUNG'} {name}" + ("" if ok else f": {raw.get(str(cmd))}"))
            if not ok:
                deviations.append(name)
        commands = ["version"] + [f"get {name}" for name, _value in EXPECTED_GETS]
        try:
            text = fcio.cli(link, commands)
        except Exception as exc:
            deviations.append("CLI")
            print(f"ABWEICHUNG CLI: {exc}")
            text = ""
        raw["cli"] = text
        if not is_target:
            short = board[5:]
            needle = f"# Betaflight / {board} ({short}) 2026.12.2"
            if needle not in text:
                deviations.append("CLI version")
                print(f"ABWEICHUNG CLI version: {needle!r} nicht gefunden")
            else:
                print("OK CLI version")
        for name, value in EXPECTED_GETS:
            line = f"{name} = {value}"
            if line in text.splitlines():
                print(f"OK CLI get {name}")
            else:
                deviations.append(f"CLI get {name}")
                print(f"ABWEICHUNG CLI get {name}: {line!r} nicht gefunden")
    finally:
        try:
            link.close()
        except Exception:
            pass
    print(f"Abweichungen: {len(deviations)}")
    return {
        "deviations": deviations,
        "count": len(deviations),
        "passed": len(deviations) == 0,
        "raw": raw,
    }


# ---------------------------------------------------------------- clock


def _read_line(session, timeout=2.0):
    """Liest eine Zeile aus dem Puffer; None bei Zeitueberschreitung."""
    deadline = time.monotonic() + max(float(timeout), 0.0)
    while b"\n" not in session.buf:
        if time.monotonic() >= deadline:
            return None
        try:
            data = session.link.recv()
        except Exception:
            return None
        if data:
            session.buf.extend(data)
        else:
            time.sleep(0.01)
    line, rest = session.buf.split(b"\n", 1)
    session.buf = bytearray(rest)
    return line.decode("utf-8", "replace")


def _query_uptime(session):
    """Eine ``uptime_ms``-Abfrage; gibt ``(wert, pc_mitte, dauer)``."""
    t0 = time.monotonic()
    session.link.send(b"uptime_ms\n")
    while True:
        line = _read_line(session)
        if line is None:
            raise SetupDefect("keine Antwort auf uptime_ms")
        stripped = line.strip()
        if stripped == "uptime_ms":
            continue  # Echo der Eingabe.
        if "UNKNOWN COMMAND" in line or "###ERROR" in line:
            raise SetupDefect(
                "Firmware kennt 'uptime_ms' nicht; Diagnose-Hex "
                "mit Feature pilot-diag verwenden"
            )
        match = re.match(r"uptime_ms\s*=\s*(\d+)", stripped)
        if match:
            t1 = time.monotonic()
            return int(match.group(1)), (t0 + t1) / 2.0, t1 - t0
        # Prompt/Leerzeilen ueberspringen.


def _measure_uptime_best(session, count=10):
    best = None
    for _ in range(count):
        sample = _query_uptime(session)
        if best is None or sample[2] < best[2]:
            best = sample
    return best


def _wait_seconds(seconds):
    if seconds <= 0:
        return
    deadline = time.monotonic() + float(seconds)
    while time.monotonic() < deadline:
        time.sleep(min(0.05, deadline - time.monotonic()))


def _judge_clock(deviations, reference=None):
    """Bewertet die Abweichungen (in %) und liefert die Ergebnisdaten.

    Ohne ``reference``: Mittel hoechstens 0,05 %. Mit ``reference``, dem
    Mittel des C-Originals auf demselben Board: hoechstens 0,02 % Unterschied.
    So zaehlt die Ungenauigkeit des Quarzes nicht als Fehler der Firmware.
    """
    if not deviations:
        raise SetupDefect("keine Messung")
    mean = sum(deviations) / len(deviations)
    data = {"runs": deviations, "mean": mean}
    print(f"Abweichungen (%): {[round(d, 6) for d in deviations]}")
    if reference is None:
        data["passed"] = abs(mean) <= 0.05
        print(f"Mittel: {mean:.6f} % -> {'bestanden' if data['passed'] else 'nicht bestanden'}")
    else:
        data["reference"] = reference
        data["difference"] = mean - reference
        data["passed"] = abs(mean - reference) <= 0.02
        print(f"Mittel: {mean:.6f} %, C-Original {reference:.6f} %, Unterschied "
              f"{mean - reference:.6f} % -> {'bestanden' if data['passed'] else 'nicht bestanden'}")
    return data


def load_clock_reference(path, board):
    """Mittel des C-Originals aus ``clock-c.json`` desselben Boards."""
    try:
        with open(path, encoding="utf-8") as fh:
            data = json.load(fh)
        if data["firmware"] != "c" or data["board"] != board or data["command"] != "clock":
            raise SetupDefect(f"{path} ist keine Uhrmessung des C-Originals auf {board}")
        return float(data["mean"])
    except (OSError, ValueError, KeyError, TypeError) as exc:
        raise SetupDefect(f"Referenz {path} nicht lesbar: {exc}") from exc


def _query_rtc(link):
    """Uhrzeit des C-Originals ueber MSP_RTC (beruht auf ``millis()``)."""
    t0 = time.monotonic()
    result = _msp(link, 247)
    t1 = time.monotonic()
    if not result or not result[0] or len(result[1]) < 9:
        raise SetupDefect("keine Antwort auf MSP_RTC")
    year, month, day, hour, minute, second, millis = struct.unpack("<HBBBBBH", result[1][:9])
    try:
        moment = datetime(year, month, day, hour, minute, second, tzinfo=timezone.utc)
    except ValueError as exc:
        raise SetupDefect("MSP_RTC liefert keine gueltige Zeit") from exc
    return moment.timestamp() + millis / 1000.0, (t0 + t1) / 2.0, t1 - t0


def _measure_rtc_best(link, count=20):
    return min((_query_rtc(link) for _ in range(count)), key=lambda s: s[2])


def run_clock_c(connect, seconds=60, runs=5):
    """Misst die Uhr des C-Originals. Referenz, keine Bewertung der Firmware."""
    link = connect_checked(connect)
    deviations = []
    try:
        if _msp(link, 246, struct.pack("<IH", 1_800_000_000, 0)) is None:
            raise SetupDefect("keine Antwort auf MSP_SET_RTC")
        for _ in range(runs):
            fw_start, pc_start, _ = _measure_rtc_best(link)
            _wait_seconds(seconds)
            fw_end, pc_end, _ = _measure_rtc_best(link)
            pc_elapsed = pc_end - pc_start
            if pc_elapsed <= 0:
                raise SetupDefect("PC-Zeit waehrend der Messung nicht voran")
            deviations.append((fw_end - fw_start - pc_elapsed) / pc_elapsed * 100.0)
    finally:
        link.close()
    mean = sum(deviations) / len(deviations)
    print(f"C-Original (%): {[round(d, 6) for d in deviations]}, Mittel {mean:.6f}")
    # Ueber 0,5 % waere kein Quarz: Dann taugt die Messung nicht als Referenz.
    return {"runs": deviations, "mean": mean, "passed": abs(mean) <= 0.5}


def run_clock(connect, seconds=60, runs=5, reference=None):
    link = connect_checked(connect)
    session = CliSession(link)
    deviations = []
    try:
        session.enter()
        for _ in range(runs):
            fw_start, pc_start, _ = _measure_uptime_best(session)
            _wait_seconds(seconds)
            fw_end, pc_end, _ = _measure_uptime_best(session)
            fw_elapsed = (fw_end - fw_start) % (2 ** 32) / 1000.0
            pc_elapsed = pc_end - pc_start
            if pc_elapsed <= 0:
                raise SetupDefect("PC-Zeit waehrend der Messung nicht voran")
            deviations.append((fw_elapsed - pc_elapsed) / pc_elapsed * 100.0)
    finally:
        try:
            session.exit_noreboot()
        except Exception:
            pass
        session.close()
    return _judge_clock(deviations, reference)


# ---------------------------------------------------------------- config


def _parse_get_failsafe(text):
    for line in text.splitlines():
        match = re.match(r"failsafe_delay\s*=\s*(\d+)", line.strip())
        if match:
            return int(match.group(1))
    return None


def _cli_get_failsafe(session):
    return _parse_get_failsafe(session.send_line("get failsafe_delay"))


def _restore_value(connect, old):
    """Stellt den alten Wert wieder her (best effort)."""
    try:
        link = reconnect(connect, seconds=10.0)
        session = CliSession(link)
        try:
            session.enter()
            session.send_line(f"set failsafe_delay = {old}")
            session.send_line("save")
        finally:
            session.close()
        link2 = reconnect(connect, seconds=10.0)
        session2 = CliSession(link2)
        try:
            session2.enter()
            value = _cli_get_failsafe(session2)
        finally:
            try:
                session2.exit_noreboot()
            except Exception:
                pass
            session2.close()
        return value == old
    except Exception:
        return False


def run_config(connect):
    link = connect_checked(connect)
    session = CliSession(link)
    old = None
    passed = True
    after_set = None
    restored = None
    try:
        session.enter()
        old = _cli_get_failsafe(session)
        if old is None:
            passed = False
        else:
            session.send_line("set failsafe_delay = 17")
            session.send_line("save")
        session.close()
        if old is not None:
            link2 = reconnect(connect, seconds=10.0)
            session2 = CliSession(link2)
            try:
                session2.enter()
                after_set = _cli_get_failsafe(session2)
            finally:
                try:
                    session2.exit_noreboot()
                except Exception:
                    pass
                session2.close()
            if after_set != 17:
                passed = False
            restored = _restore_value(connect, old)
            if not restored:
                passed = False
    except Exception:
        passed = False
        if old is not None and restored is None:
            restored = _restore_value(connect, old)
    return {
        "old": old,
        "after_set": after_set,
        "restored": restored,
        "passed": bool(passed and after_set == 17 and restored),
    }


# ---------------------------------------------------------------- reboot


def run_reboot(connect, count=100, gone=None):
    errors = 0
    for _ in range(count):
        try:
            link = connect_checked(connect, timeout=5.0)
            session = CliSession(link)
            try:
                session.enter()
                session.send_line("exit")
            finally:
                session.close()
            if gone is not None:
                deadline = time.monotonic() + 3.0
                disappeared = False
                while time.monotonic() < deadline:
                    if gone():
                        disappeared = True
                        break
                    time.sleep(0.1)
                if not disappeared:
                    errors += 1
                    continue
            link2 = reconnect(connect, seconds=10.0)
            result = _msp(link2, 2, timeout=1.5)
            try:
                link2.close()
            except Exception:
                pass
            if not (result and result[0]):
                errors += 1
        except Exception:
            errors += 1
    print(f"Fehler: {errors} von {count}")
    return {"errors": errors, "count": count, "passed": errors == 0}


# ---------------------------------------------------------------- bootloader


def _dfu_listing():
    result = subprocess.run(["dfu-util", "-l"], capture_output=True, text=True)
    return result.stdout


def _leave(board):
    return subprocess.run(
        [sys.executable, str(Path(__file__).resolve().parent / "dfu_flash.py"),
         "--leave", "--board", board]
    ).returncode


def run_bootloader(connect, board, count=10, listing_fn=None, leave_fn=None):
    if listing_fn is None:
        listing_fn = _dfu_listing
    if leave_fn is None:
        leave_fn = _leave
    layout = dfu_flash.BOARDS[board]["layout"]
    times = []
    errors = 0
    for index in range(count):
        try:
            t0 = time.monotonic()
            link = connect_checked(connect, timeout=5.0)
            if index % 2 == 0:
                session = CliSession(link)
                try:
                    session.enter()
                    session.send_line("bl")
                finally:
                    session.close()
            else:
                _msp(link, 68, b"\x01", timeout=1.0)
                try:
                    link.close()
                except Exception:
                    pass
            deadline = time.monotonic() + 10.0
            found = False
            while True:
                listing = listing_fn()
                if "[0483:df11]" not in listing:
                    if time.monotonic() >= deadline:
                        break
                    time.sleep(0.2)
                    continue
                try:
                    dfu_flash.find_device(listing, layout)
                except dfu_flash.Refused as exc:
                    raise SetupDefect(f"falsches DFU-Geraet: {exc}") from exc
                found = True
                break
            if not found:
                errors += 1
                continue
            times.append(time.monotonic() - t0)
            if leave_fn(board) != 0:
                errors += 1
                continue
            link2 = reconnect(connect, seconds=10.0)
            result = _msp(link2, 2, timeout=1.5)
            try:
                link2.close()
            except Exception:
                pass
            if not (result and result[0]):
                errors += 1
        except SetupDefect:
            raise
        except Exception:
            errors += 1
    max_seconds = max(times) if times else None
    passed = errors == 0 and max_seconds is not None and max_seconds <= 5.0
    print(f"Zeiten (s): {[round(t, 3) for t in times]}")
    print(f"Maximum: {max_seconds} s, Fehler: {errors}")
    return {"times": times, "max_seconds": max_seconds, "errors": errors,
            "passed": passed}


# ---------------------------------------------------------------- main


def write_evidence(evidence, command, firmware, board, target, data):
    if not evidence:
        return
    path = ROOT / "spec" / "evidence" / evidence / f"{command}-{firmware}.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    payload = {
        "date": datetime.now(timezone.utc).isoformat(),
        "command": command,
        "board": board,
        "firmware": firmware,
        "target": target or "fcport.find",
        **data,
    }
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(payload, fh, indent=2, sort_keys=True)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["ident", "clock", "config", "reboot", "bootloader"])
    parser.add_argument("--board", default="STM32F411", choices=["STM32F411", "STM32F405"])
    parser.add_argument("--target", default=None)
    parser.add_argument("--evidence", default=None)
    parser.add_argument("--firmware", default="rust", choices=["rust", "c"])
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--count", type=int, default=100)
    parser.add_argument("--reference", default=None,
                        help="clock: clock-c.json des C-Originals auf demselben Board")
    args = parser.parse_args(argv)

    connect = make_connect(args.board, args.target)
    is_target = bool(args.target)
    try:
        if args.command == "ident":
            data = run_ident(connect, args.board, is_target)
        elif args.command == "clock":
            if args.firmware == "c":
                data = run_clock_c(connect, seconds=args.seconds, runs=args.runs)
            else:
                reference = (load_clock_reference(args.reference, args.board)
                             if args.reference else None)
                data = run_clock(connect, seconds=args.seconds, runs=args.runs,
                                 reference=reference)
        elif args.command == "config":
            data = run_config(connect)
        elif args.command == "reboot":
            gone = None
            if not is_target:
                product = "BLACKPILLF411" if args.board == "STM32F411" else None

                def gone():
                    try:
                        fcport.find(product=product)
                        return False
                    except fcport.NoPort:
                        return True

            data = run_reboot(connect, count=args.count, gone=gone)
        elif args.command == "bootloader":
            data = run_bootloader(connect, args.board, count=args.count)
    except SetupDefect as exc:
        print(f"Setup defekt: {exc}", file=sys.stderr)
        write_evidence(args.evidence, args.command, args.firmware, args.board,
                       args.target, {"result": "setup_defect", "error": str(exc),
                                     "exit": 3})
        return 3
    write_evidence(args.evidence, args.command, args.firmware, args.board,
                   args.target, data)
    return 0 if data.get("passed") else 1


if __name__ == "__main__":
    raise SystemExit(main())
