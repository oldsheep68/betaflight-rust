#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prüft das Echo eines Betaflight-Boards per serieller Schnittstelle.

Aufruf:
``python3 hil/usb_echo.py --bytes 1000000 [--product BLACKPILLF411]``
``[--wait 10] [--evidence <Test-ID>]``

Exitcode 0: Echo fehlerfrei, 1: Fehler im Echo, 3: kein
passendes Gerät. Das Ergebnis wird als eine Zeile ausgegeben.
Mit ``--evidence`` wird zusätzlich
``spec/evidence/<Test-ID>/echo.json`` geschrieben.
"""

import argparse
import json
import random
import sys
import threading
import time
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fcport

MAX_IN_FLIGHT = 4096
MAX_BLOCK = 512
DRAIN_SECONDS = 0.2


def _make_chunks(total, seed):
    rng = random.Random(seed)
    chunks = []
    remaining = total
    while remaining > 0:
        size = rng.randint(1, MAX_BLOCK)
        if size > remaining:
            size = remaining
        chunks.append(rng.randbytes(size))
        remaining -= size
    return chunks


def run_echo(link, total, seed, stall=2.0) -> dict:
    """Sendet ``total`` Zufallsbytes und prüft das Echo.

    Senden läuft in einem Thread, Empfangen im Haupt-Thread.
    Höchstens ``MAX_IN_FLIGHT`` Bytes sind unterwegs. ``errors``
    zählt falsche Bytes an ihrer Stelle, fehlende und überzählige
    Bytes. Kommt ``stall`` Sekunden lang nichts, wird abgebrochen;
    der Rest gilt als fehlend. Nach dem letzten Byte werden noch
    ``DRAIN_SECONDS`` Sekunden auf überzählige Bytes gewartet.
    """
    if total < 0:
        raise ValueError("total muss nicht-negativ sein")
    chunks = _make_chunks(total, seed)
    expected = b"".join(chunks)
    state = {"sent": 0}
    stop = threading.Event()
    done = threading.Event()
    sender_errors = []

    def sender():
        try:
            for chunk in chunks:
                # Ganzes Block nur senden, wenn er ins Fenster passt;
                # sonst warten, bis der Empfänger aufholt.
                while not stop.is_set() and \
                        state["sent"] - received + len(chunk) > MAX_IN_FLIGHT:
                    stop.wait(0.001)
                if stop.is_set():
                    return
                offset = 0
                while offset < len(chunk):
                    if stop.is_set():
                        return
                    try:
                        written = link.write(chunk[offset:])
                    except Exception as exc:
                        sender_errors.append(exc)
                        stop.set()
                        return
                    if written is None:
                        written = len(chunk) - offset
                    if written <= 0:
                        stop.wait(0.001)
                        continue
                    written = min(written, len(chunk) - offset)
                    offset += written
                    state["sent"] += written
        finally:
            done.set()

    start = time.monotonic()
    received = 0
    errors = 0
    last_data = start
    thread = threading.Thread(target=sender, daemon=True)
    thread.start()
    while True:
        try:
            data = link.read(MAX_IN_FLIGHT)
        except Exception:
            stop.set()
            break
        if data:
            last_data = time.monotonic()
            for index, byte in enumerate(data):
                position = received + index
                if position < total and byte != expected[position]:
                    errors += 1
                elif position >= total:
                    errors += 1
            received += len(data)
            continue
        now = time.monotonic()
        if done.is_set() and received >= total \
                and now - last_data >= DRAIN_SECONDS:
            break
        if now - last_data >= stall:
            stop.set()
            break
    stop.set()
    thread.join()
    if received < total:
        errors += total - received
    return {
        "sent": state["sent"],
        "received": received,
        "errors": errors,
        "seconds": time.monotonic() - start,
    }


def open_link(port):
    """Öffnet die Schnittstelle; ``serial`` wird erst hier importiert."""
    import serial
    return serial.Serial(port, 115200, timeout=0.05, write_timeout=1,
                         exclusive=True)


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
            / evidence / "echo.json")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bytes", type=int, required=True,
                        help="Anzahl der zu sendenden Bytes")
    parser.add_argument("--product", default=None,
                        help="Text, der in product des Geräts vorkommen muss")
    parser.add_argument("--wait", type=float, default=0.0,
                        help="bis zu dieser Zeit (s) neu suchen")
    parser.add_argument("--evidence", default=None,
                        help="Test-ID für spec/evidence/<Test-ID>/echo.json")
    parser.add_argument("--seed", type=int, default=1,
                        help="Seed für die Zufallsbytes")
    parser.add_argument("--stall", type=float, default=2.0,
                        help="Sekunden ohne Daten, dann abbrechen")
    args = parser.parse_args(argv)

    if args.bytes <= 0:
        print("verweigert: --bytes muss positiv sein", file=sys.stderr)
        return 1
    try:
        port = fcport.find(product=args.product, wait=args.wait)
    except fcport.NoPort as exc:
        print(f"kein passendes Gerät: {exc}", file=sys.stderr)
        return 3
    try:
        link = open_link(port)
    except Exception as exc:
        print(f"Öffnen von {port} fehlgeschlagen: {exc}", file=sys.stderr)
        return 1
    try:
        result = run_echo(link, args.bytes, args.seed, stall=args.stall)
    finally:
        close = getattr(link, 'close', None)
        if callable(close):
            try:
                close()
            except Exception:
                pass
    print(f"port={port} sent={result['sent']} "
          f"received={result['received']} errors={result['errors']} "
          f"seconds={result['seconds']:.3f}")
    if args.evidence:
        info = _port_info(port)
        payload = {
            "date": datetime.now(timezone.utc).isoformat(),
            "device": port,
            "vid": info["vid"],
            "pid": info["pid"],
            "manufacturer": info["manufacturer"],
            "product": info["product"],
            "bytes": args.bytes,
            "seed": args.seed,
            "sent": result["sent"],
            "received": result["received"],
            "errors": result["errors"],
            "seconds": result["seconds"],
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
    return 0 if result["errors"] == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
