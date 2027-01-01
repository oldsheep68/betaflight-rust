#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Pruefskript fuer die Gyro-Rate eines Betaflight-Boards.

Aufruf:
``python3 hil/gyro_rate.py --seconds 60 --rate 8000``
``[--product JHEF405PRO] [--wait 10] [--evidence <Test-ID>]``

Exitcode 0: bestanden, 1: nicht bestanden, 3: Aufbau unvollstaendig
(kein passendes Geraet, unbekannter Befehl, keine Antwort).
Eine Zeile je Bedingung mit Soll und Ist, danach ``BESTANDEN`` oder
``NICHT BESTANDEN``. Mit ``--evidence`` wird zusaetzlich
``spec/evidence/<Test-ID>/gyro.json`` mit allen Rohwerten geschrieben.

Ablauf: CLI mit ``#`` oeffnen, ``gyro_stats`` lesen und warten, bis
``mode`` nicht mehr ``INIT`` ist (hoechstens 5 s), ``gyro_stats reset``,
erster Stand (fuenf Abfragen), ``--seconds`` warten, zweiter Stand,
CLI mit ``exit noreboot`` verlassen. Zeit nur mit ``time.monotonic()``,
Mitte zwischen Senden und Antwort. Zaehlerumlauf bei 2**32 beachten.
"""

import argparse
import errno
import json
import re
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fcport

MODULUS = 2 ** 32
REQUIRED_FIELDS = {
    "sensor", "mode", "exti", "done", "aborted", "frames",
    "min_us", "max_us", "dma_us", "gyro", "acc", "temp",
}
INT_FIELDS = {
    "exti", "done", "aborted", "frames", "min_us", "max_us", "dma_us",
}


class SetupDefect(Exception):
    """Aufbau unvollstaendig: kein Geraet, unbekannter Befehl, keine Antwort."""


def wrapping_diff(a, b):
    """``(a - b)`` modulo 2**32."""
    return (int(a) - int(b)) % MODULUS


def _check(name, ok, soll, ist):
    return {"name": name, "ok": bool(ok), "soll": soll, "ist": ist}


def judge(first, second, seconds, rate):
    """Reine Auswertung zweier Staende.

    ``first`` und ``second`` sind je eine Liste von Abfragen (fuenf
    ``gyro_stats``), ``seconds`` die Zeit zwischen der ersten Abfrage
    des ersten und der ersten Abfrage des zweiten Standes, ``rate``
    die Soll-Rate in Hz. ``verloren`` wird aus der kleinsten
    Differenz ``exti - done`` je Stand gebildet; Rate und Zeit
    zaehlen die erste Abfrage je Stand. Fuer ``max_us`` zaehlt der
    groesste Wert des zweiten Standes.
    """
    if not first or not second:
        raise ValueError("Stand ist leer")
    if rate <= 0:
        raise ValueError("rate muss positiv sein")
    if seconds <= 0:
        raise ValueError("seconds muss positiv sein")
    first0 = first[0]
    second0 = second[0]
    delta_exti = wrapping_diff(second0["exti"], first0["exti"])
    actual_rate = delta_exti / seconds
    min_first = min(wrapping_diff(q["exti"], q["done"]) for q in first)
    min_second = min(wrapping_diff(q["exti"], q["done"]) for q in second)
    verloren = min_second - min_first
    delta_done = wrapping_diff(second0["done"], first0["done"])
    delta_frames = wrapping_diff(second0["frames"], first0["frames"])
    period_us = 1_000_000.0 / rate
    max_second = max(q["max_us"] for q in second)
    mode = second0.get("mode")
    checks = [
        _check("mode", mode == "INT_DMA", "INT_DMA", mode),
        _check("rate", abs(actual_rate - rate) <= 0.02 * rate,
               f"{rate} Hz +/-2%", f"{actual_rate:.3f} Hz"),
        _check("verloren", verloren == 0, "0", str(verloren)),
        _check("aborted", second0["aborted"] == first0["aborted"],
               str(first0["aborted"]), str(second0["aborted"])),
        _check("max_us", max_second < 1.5 * period_us,
               f"< {1.5 * period_us:.3f} us", f"{max_second} us"),
        _check("frames", delta_frames >= 0.99 * delta_done,
               f">= 99% von {delta_done}", f"{delta_frames}"),
    ]
    passed = all(c["ok"] for c in checks)
    return {
        "passed": passed,
        "checks": checks,
        "mode": mode,
        "rate": actual_rate,
        "rate_expected": rate,
        "seconds": seconds,
        "delta_exti": delta_exti,
        "min_first": min_first,
        "min_second": min_second,
        "verloren": verloren,
        "aborted_first": first0["aborted"],
        "aborted_second": second0["aborted"],
        "max_us": max_second,
        "period_us": period_us,
        "delta_done": delta_done,
        "delta_frames": delta_frames,
    }


class Session:
    """CLI-Sitzung mit Zeilenablesung; Verbindung wird uebergeben."""

    def __init__(self, link):
        self.link = link
        self.buf = bytearray()

    def _read_line(self, timeout=2.0):
        """Liest eine Zeile aus dem Puffer; None bei Zeitueberschreitung."""
        deadline = time.monotonic() + max(float(timeout), 0.0)
        while b"\n" not in self.buf:
            if time.monotonic() >= deadline:
                return None
            try:
                data = self.link.recv()
            except Exception:
                return None
            if data:
                self.buf.extend(data)
            else:
                time.sleep(0.01)
        line, rest = self.buf.split(b"\n", 1)
        self.buf = bytearray(rest)
        return line.decode("utf-8", "replace")

    def _drain_quiet(self, quiet=0.1, limit=1.0):
        """Liest, bis ``quiet`` Sekunden lang keine Daten kommen."""
        deadline = time.monotonic() + max(float(limit), 0.0)
        last_data = time.monotonic()
        while time.monotonic() < deadline:
            try:
                data = self.link.recv()
            except Exception:
                break
            if data:
                self.buf.extend(data)
                last_data = time.monotonic()
            else:
                if time.monotonic() - last_data >= quiet:
                    break
                time.sleep(0.01)
        self.buf = bytearray()

    def enter(self):
        """Öffnet die Befehlszeile. Was vor ihrer Eingabeaufforderung ankommt, verwirft die Firmware."""
        self.link.send(b"#")
        deadline = time.monotonic() + 1.0
        seen = b""
        while not seen.endswith(b"# ") and time.monotonic() < deadline:
            data = self.link.recv()
            seen += data
            if not data:
                time.sleep(0.01)
        self._drain_quiet()

    def exit_noreboot(self):
        try:
            self.link.send(b"exit noreboot\n")
            self._drain_quiet()
        except Exception:
            pass


def _is_error(line):
    return "UNKNOWN COMMAND" in line or "###ERROR" in line


def _query_gyro_stats(session, timeout=2.0):
    """Eine ``gyro_stats``-Abfrage; gibt Feld-Dict mit ``mid``."""
    t0 = time.monotonic()
    session.link.send(b"gyro_stats\n")
    fields = {}
    while len(fields) < len(REQUIRED_FIELDS):
        line = session._read_line(timeout=timeout)
        if line is None:
            raise SetupDefect("keine Antwort auf gyro_stats")
        stripped = line.strip()
        if stripped == "gyro_stats":
            continue  # Echo der Eingabe.
        if _is_error(line):
            raise SetupDefect(
                "Firmware kennt 'gyro_stats' nicht; Diagnose-Hex "
                "mit Feature pilot-diag verwenden"
            )
        match = re.match(r"([A-Za-z_]+)\s*=\s*(.+)", stripped)
        if match and match.group(1) in REQUIRED_FIELDS \
                and match.group(1) not in fields:
            name = match.group(1)
            value = match.group(2).strip()
            if name in INT_FIELDS:
                try:
                    fields[name] = int(value)
                except ValueError:
                    raise SetupDefect(
                        f"gyro_stats: {name} = {value!r} nicht lesbar"
                    ) from None
            else:
                fields[name] = value
        # Prompt/Leerzeilen ueberspringen.
    t1 = time.monotonic()
    fields["mid"] = (t0 + t1) / 2.0
    fields["duration"] = t1 - t0
    return fields


def _reset(session, timeout=2.0):
    """``gyro_stats reset``; erwartet ``reset = OK``."""
    session.link.send(b"gyro_stats reset\n")
    while True:
        line = session._read_line(timeout=timeout)
        if line is None:
            raise SetupDefect("keine Antwort auf 'gyro_stats reset'")
        stripped = line.strip()
        if stripped == "gyro_stats reset":
            continue  # Echo der Eingabe.
        if _is_error(line):
            raise SetupDefect(
                "Firmware kennt 'gyro_stats reset' nicht; "
                "Diagnose-Hex mit Feature pilot-diag verwenden"
            )
        if stripped == "reset = OK":
            return
        # Prompt/Leerzeilen ueberspringen.


def _wait_until_not_init(session, timeout=5.0):
    """Liest ``gyro_stats``, bis ``mode`` nicht mehr ``INIT`` ist."""
    deadline = time.monotonic() + max(float(timeout), 0.0)
    while True:
        query = _query_gyro_stats(session)
        if query.get("mode") != "INIT":
            return query
        if time.monotonic() >= deadline:
            raise SetupDefect("mode bleibt INIT")
        time.sleep(min(0.1, deadline - time.monotonic()))


def _take_stand(session):
    return [_query_gyro_stats(session) for _ in range(5)]


def _wait_seconds(seconds):
    if seconds <= 0:
        return
    deadline = time.monotonic() + float(seconds)
    while time.monotonic() < deadline:
        time.sleep(min(0.05, deadline - time.monotonic()))


def run_measurement(link, seconds, rate):
    """Misst die Gyro-Rate ueber die uebergebene Verbindung."""
    if seconds <= 0 or rate <= 0:
        raise ValueError("seconds und rate muessen positiv sein")
    session = Session(link)
    try:
        session.enter()
        _wait_until_not_init(session, timeout=5.0)
        _reset(session)
        first = _take_stand(session)
        _wait_seconds(seconds)
        second = _take_stand(session)
    finally:
        session.exit_noreboot()
    elapsed = seconds
    if "mid" in first[0] and "mid" in second[0]:
        mid_diff = second[0]["mid"] - first[0]["mid"]
        if mid_diff > 0:
            elapsed = mid_diff
    result = judge(first, second, elapsed, rate)
    result["first"] = first
    result["second"] = second
    result["seconds_requested"] = seconds
    return result


class SerialLink:
    """Wickelt ``serial.Serial`` auf send/recv."""

    def __init__(self, ser):
        self.ser = ser

    def send(self, data):
        offset = 0
        while offset < len(data):
            try:
                written = self.ser.write(data[offset:])
            except Exception:
                raise
            if written is None:
                written = len(data) - offset
            if written <= 0:
                time.sleep(0.01)
                continue
            offset += min(written, len(data) - offset)

    def recv(self):
        return self.ser.read(4096) or b""

    def close(self):
        try:
            self.ser.close()
        except Exception:
            pass


def open_link(port):
    """Oeffnet die Schnittstelle; ``serial`` wird erst hier importiert."""
    import serial
    return SerialLink(serial.Serial(port, 115200, timeout=0.05,
                                   write_timeout=1, exclusive=True))


def open_with_retry(port, opener=None, limit=3.0):
    """Öffnet `port`; kurz nach dem Einstecken fehlen noch die Rechte (udev)."""
    opener = opener or open_link
    deadline = time.monotonic() + limit
    while True:
        try:
            return opener(port)
        except Exception as exc:
            denied = getattr(exc, "errno", None) == errno.EACCES
            if not denied or time.monotonic() >= deadline:
                raise
        time.sleep(0.1)


def _port_info(port):
    info = {"vid": None, "pid": None, "manufacturer": None,
            "product": None}
    try:
        for candidate in fcport.list_ports.comports():
            if getattr(candidate, 'device', None) == port:
                info = {
                    "vid": getattr(candidate, 'vid', None),
                    "pid": getattr(candidate, 'pid', None),
                    "manufacturer": getattr(candidate, 'manufacturer', None),
                    "product": getattr(candidate, 'product', None),
                }
                break
    except Exception:
        pass
    return info


def evidence_path(evidence):
    return (Path(__file__).resolve().parent.parent / "spec" / "evidence"
            / evidence / "gyro.json")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=float, required=True,
                        help="Wartezeit zwischen den Staenden (s)")
    parser.add_argument("--rate", type=float, required=True,
                        help="Soll-Rate des Gyros (Hz)")
    parser.add_argument("--product", default=None,
                        help="Text, der in product des Geräts vorkommen muss")
    parser.add_argument("--wait", type=float, default=0.0,
                        help="bis zu dieser Zeit (s) neu suchen")
    parser.add_argument("--evidence", default=None,
                        help="Test-ID für spec/evidence/<Test-ID>/gyro.json")
    args = parser.parse_args(argv)

    if args.seconds <= 0 or args.rate <= 0:
        print("verweigert: --seconds und --rate muessen positiv sein",
              file=sys.stderr)
        return 1
    try:
        port = fcport.find(product=args.product, wait=args.wait)
    except fcport.NoPort as exc:
        print(f"kein passendes Gerät: {exc}", file=sys.stderr)
        return 3
    try:
        link = open_with_retry(port)
    except Exception as exc:
        print(f"Öffnen von {port} fehlgeschlagen: {exc}", file=sys.stderr)
        return 3
    try:
        result = run_measurement(link, args.seconds, args.rate)
    except SetupDefect as exc:
        print(f"Aufbau unvollständig: {exc}", file=sys.stderr)
        return 3
    except OSError as exc:
        print(f"Aufbau unvollständig: {exc}", file=sys.stderr)
        return 3
    finally:
        close = getattr(link, 'close', None)
        if callable(close):
            try:
                close()
            except Exception:
                pass
    for check in result["checks"]:
        print(f"{check['name']}: Soll={check['soll']} "
              f"Ist={check['ist']} "
              f"{'OK' if check['ok'] else 'FEHLER'}")
    print("BESTANDEN" if result["passed"] else "NICHT BESTANDEN")
    if args.evidence:
        info = _port_info(port)
        payload = {
            "date": datetime.now(timezone.utc).isoformat(),
            "device": port,
            "vid": info["vid"],
            "pid": info["pid"],
            "manufacturer": info["manufacturer"],
            "product": info["product"],
            "seconds_requested": args.seconds,
            "seconds": result["seconds"],
            "rate_expected": args.rate,
            "rate": result["rate"],
            "passed": result["passed"],
            "checks": result["checks"],
            "first": result["first"],
            "second": result["second"],
        }
        try:
            path = evidence_path(args.evidence)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps(payload, indent=2, sort_keys=True)
                            + "\n", encoding="utf-8")
        except OSError as exc:
            print(f"Evidence schreiben fehlgeschlagen: {exc}",
                  file=sys.stderr)
            return 1
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
