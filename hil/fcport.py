#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Findet die serielle Schnittstelle des Betaflight-Boards.

Die Auswahl erfolgt nie nach dem Gerätenamen: Am PC hängen weitere
Boards, deren Schnittstellen ebenfalls ``/dev/ttyACM...`` heissen.
Passend ist nur ein Gerät mit VID ``0x0483`` oder ``0x2e3c`` (AT32), PID ``0x5740`` und
Hersteller ``Betaflight``; mit ``product`` muss dieser Text in
``product`` des Geräts vorkommen.
"""

import time
from serial.tools import list_ports

VID = 0x0483
# AT32 meldet sich wie im Original mit der Kennung von Artery.
VIDS = (VID, 0x2E3C)
PID = 0x5740
MANUFACTURER = "Betaflight"


class NoPort(Exception):
    """Kein oder mehrere passende Geräte gefunden."""


def _hex(value):
    return f"{value:04x}" if isinstance(value, int) else "????"


def _seen(ports):
    """Zählt die gesehenen Geräte mit VID:PID auf."""
    entries = []
    for port in ports:
        vid_pid = f"{_hex(getattr(port, 'vid', None))}:"
        vid_pid += _hex(getattr(port, 'pid', None))
        device = getattr(port, 'device', None)
        entries.append(f"{device} ({vid_pid})" if device else vid_pid)
    return ", ".join(entries) if entries else "keine Geräte"


def _matches(ports, product):
    matches = []
    for port in ports:
        if getattr(port, 'vid', None) not in VIDS:
            continue
        if getattr(port, 'pid', None) != PID:
            continue
        if getattr(port, 'manufacturer', None) != MANUFACTURER:
            continue
        if product is not None:
            port_product = getattr(port, 'product', None)
            if not isinstance(port_product, str) or product not in port_product:
                continue
        matches.append(port)
    return matches


def _raise_noport(ports, matches, product):
    detail = f" ({MANUFACTURER} {_hex(VID)}:{_hex(PID)})"
    if product is not None:
        detail += f" mit product={product!r}"
    if matches:
        raise NoPort(
            f"mehrere passende Geräte{detail}; gesehen: {_seen(ports)}"
        )
    raise NoPort(
        f"kein passendes Gerät{detail}; gesehen: {_seen(ports)}"
    )


def choose(ports, product=None) -> str:
    """Gibt ``.device`` des einzigen passenden Geräts zurück.

    ``ports`` ist eine Liste wie von
    ``serial.tools.list_ports.comports()``. Kein Treffer oder mehr
    als einer löst ``NoPort`` aus; die Meldung zählt die gesehenen
    Geräte mit VID:PID auf.
    """
    ports = list(ports)
    matches = _matches(ports, product)
    if len(matches) == 1:
        return matches[0].device
    _raise_noport(ports, matches, product)


def find(product=None, wait=0.0) -> str:
    """Sucht ``comports()`` alle 0,2 s neu, bis zu ``wait`` Sekunden.

    Gewartet wird nur, solange kein Gerät passt. Bei mehreren
    passenden Geräten wird sofort ``NoPort`` ausgelöst.
    """
    deadline = time.monotonic() + max(float(wait), 0.0)
    while True:
        ports = list(list_ports.comports())
        matches = _matches(ports, product)
        if len(matches) == 1:
            return matches[0].device
        if len(matches) > 1:
            _raise_noport(ports, matches, product)
        if time.monotonic() >= deadline:
            _raise_noport(ports, matches, product)
        time.sleep(min(0.2, deadline - time.monotonic()))
