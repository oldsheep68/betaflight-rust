# SPDX-License-Identifier: GPL-3.0-or-later
"""Auswertung von motor_loopback.py mit erfundenen Aufnahmen."""

import motor_loopback as ml


def packet(value, inverted):
    p = value << 1
    c = (p ^ p >> 4 ^ p >> 8) & 15
    return p << 4 | (c ^ 15 if inverted else c)


def window(protocol, inverted, values=ml.VALUES, swap=False, stretch=1.0):
    bit = ml.RATE / (protocol * 1000) * stretch
    buf = bytearray()
    for n in range(ml.SAMPLES):
        pos = (n - 200) / bit
        byte = 0
        for ch, value in enumerate(values[::-1] if swap else values):
            i = int(pos)
            active = 0 <= pos < 16 and pos - i < (2 if packet(value, inverted) >> (15 - i) & 1 else 1) / 3
            byte |= (active != inverted) << ch
        buf.append(byte)
    return ml.CYCLES + 300, bytes(buf)


def failed(w, protocol, inverted):
    return [name for name, ok, _, _ in ml.judge([w], protocol, inverted) if not ok]


def test_good():
    for protocol, inverted, _ in ml.MODES:
        assert failed(window(protocol, inverted), protocol, inverted) == [], (protocol, inverted)


def test_unpowered_esc_pulls_the_line_low():
    for protocol in (150, 300, 600):
        cycles, buf = window(protocol, True)
        end = 200 + round(16 * ml.RATE / (protocol * 1000)) + 30
        low = bytes(180) + buf[180:end] + bytes(len(buf) - end)
        assert failed((cycles, low), protocol, True) == [], protocol
        # dauernd low ist kein Paket
        assert "M1 Wert" in failed((cycles, bytes(len(buf))), protocol, True)


def test_faults_are_noticed():
    assert [n for n in failed(window(600, False, swap=True), 600, False)] == [f"M{i} Wert" for i in (1, 2, 3, 4)]
    assert "M1 Bitdauer Mittel" in failed(window(300, False, stretch=1.05), 300, False)
    assert failed(window(600, True), 600, False)
    cycles, buf = window(600, False)
    assert failed((cycles + 5000, buf), 600, False) == ["Dauer der Aufnahme"]
    assert failed((0, buf), 600, False) == ["Dauer der Aufnahme"]
    dead = bytes(b & 0b0111 for b in buf)
    assert all(n.startswith("M4") or n == "Gleichzeitig" for n in failed((cycles, dead), 600, False))
    assert "M4 Wert" in failed((cycles, dead), 600, False)


def test_parse():
    assert ml.parse("W      42000 " + "f0" * 1000)[1][:2] == b"\x0f\x00"
    try:
        ml.parse("W 1 ff")
    except ValueError:
        return
    raise AssertionError


if __name__ == "__main__":
    for name, test in list(globals().items()):
        if name.startswith("test_"):
            test()
            print("ok", name)
