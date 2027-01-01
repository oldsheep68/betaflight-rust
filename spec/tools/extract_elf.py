#!/usr/bin/env python3
"""Liest Parametergruppen (PG) und CLI-Tabelle aus einer Betaflight-ELF mit Debug-Infos.

Aufruf: extract_elf.py <elf> <contracts-ordner>
Schreibt pg/<NNN>-<name>.toml, pg/index.toml, cli/<pg-name>.toml, cli/lookup.toml.
Benötigt pyelftools. Die ELF entsteht mit: make TARGET=STM32F405 DEBUG=INFO
"""
import json
import struct
import sys
from pathlib import Path

from elftools.elf.elffile import ELFFile

elf = ELFFile(open(sys.argv[1], "rb"))
out = Path(sys.argv[2])
secs = [(s["sh_addr"], s["sh_size"], s) for s in elf.iter_sections()
        if s["sh_flags"] & 2 and s["sh_type"] == "SHT_PROGBITS"]
data = {id(s): s.data() for _, _, s in secs}


def mem(addr, n):
    for a, size, s in secs:
        if a <= addr and addr + n <= a + size:
            return data[id(s)][addr - a:addr - a + n]
    raise KeyError(hex(addr))


def cstr(addr):
    if not addr:
        return None
    b = b""
    while (c := mem(addr + len(b), 1)) != b"\0":
        b += c
    return b.decode("latin-1")


syms = {}
for s in elf.get_section_by_name(".symtab").iter_symbols():
    if s.name:
        syms.setdefault(s.name.split(".lto_priv")[0], (s["st_value"], s["st_size"]))
by_addr = {}
for n, (a, _) in syms.items():
    if a & ~1 not in by_addr or n.endswith("_Registry") or n.startswith(("pgReset", "lookupTable")):
        by_addr[a & ~1] = n

dw = elf.get_dwarf_info()
var_type = {}
for cu in dw.iter_CUs():
    for die in cu.iter_DIEs():
        if die.tag == "DW_TAG_variable":
            d = die
            if "DW_AT_name" not in d.attributes and "DW_AT_abstract_origin" in d.attributes:
                d = d.get_DIE_from_attribute("DW_AT_abstract_origin")
            if "DW_AT_specification" in d.attributes and "DW_AT_name" not in d.attributes:
                d = d.get_DIE_from_attribute("DW_AT_specification")
            nm = d.attributes.get("DW_AT_name")
            if nm and "DW_AT_type" in d.attributes:
                n = nm.value.decode()
                if n.endswith(("_System", "_SystemArray")) or n in ("valueTable", "lookupTables"):
                    t = d.get_DIE_from_attribute("DW_AT_type")
                    if n not in var_type or t.tag != "DW_TAG_array_type":
                        var_type[n] = t


def name(d):
    a = d.attributes.get("DW_AT_name")
    return a.value.decode() if a else None


def strip(d):
    alias = None
    while d.tag in ("DW_TAG_typedef", "DW_TAG_const_type", "DW_TAG_volatile_type"):
        if d.tag == "DW_TAG_typedef" and alias is None:
            alias = name(d)
        d = d.get_DIE_from_attribute("DW_AT_type")
    return d, alias


def dims(d):
    return [(c.attributes["DW_AT_upper_bound"].value + 1) if "DW_AT_upper_bound" in c.attributes else 0
            for c in d.iter_children() if c.tag == "DW_TAG_subrange_type"]


def size(d):
    d, _ = strip(d)
    if d.tag == "DW_TAG_array_type":
        n = size(d.get_DIE_from_attribute("DW_AT_type"))
        for x in dims(d):
            n *= x
        return n
    if d.tag == "DW_TAG_pointer_type":
        return 4
    return d.attributes["DW_AT_byte_size"].value


ENC = {2: "bool", 4: "f", 5: "i", 6: "i", 7: "u", 8: "u"}
enums = {}


def flat(d, off=0, path=""):
    """Zerlegt einen Typ in skalare Felder (offset, name, typ, dimensionen, enum)."""
    d, alias = strip(d)
    if d.tag == "DW_TAG_array_type":
        el = d.get_DIE_from_attribute("DW_AT_type")
        e, _ = strip(el)
        ds = dims(d)
        if e.tag in ("DW_TAG_structure_type", "DW_TAG_union_type", "DW_TAG_array_type"):
            n = 1
            for x in ds:
                n *= x
            for i in range(n):
                yield from flat(el, off + i * size(el), f"{path}[{i}]")
        else:
            for o, p, t, _, en in flat(el, off, path):
                yield o, p, t, ds, en
        return
    if d.tag in ("DW_TAG_structure_type", "DW_TAG_union_type"):
        for m in d.iter_children():
            if m.tag != "DW_TAG_member":
                continue
            o = off + (m.attributes["DW_AT_data_member_location"].value
                       if "DW_AT_data_member_location" in m.attributes else 0)
            t = m.get_DIE_from_attribute("DW_AT_type")
            nm = name(m)
            p = f"{path}.{nm}" if path and nm else (nm or path)
            if "DW_AT_bit_size" in m.attributes:
                bo = m.attributes.get("DW_AT_data_bit_offset")
                bits = (bo.value if bo else 0)
                yield off + bits // 8, p, f"bits@{bits % 8}+{m.attributes['DW_AT_bit_size'].value}", [], None
            else:
                yield from flat(t, o, p)
        return
    n = d.attributes["DW_AT_byte_size"].value if "DW_AT_byte_size" in d.attributes else 4
    if d.tag == "DW_TAG_enumeration_type":
        en = alias or name(d) or "anon"
        enums[en] = {name(c): c.attributes["DW_AT_const_value"].value for c in d.iter_children()
                     if c.tag == "DW_TAG_enumerator"}
        yield off, path, f"u{8 * n}", [], en
    elif d.tag == "DW_TAG_pointer_type":
        yield off, path, "ptr", [], None
    else:
        k = ENC.get(d.attributes["DW_AT_encoding"].value, "u")
        yield off, path, k if k == "bool" else f"{k}{8 * n}", [], None


q = json.dumps
(out / "pg").mkdir(parents=True, exist_ok=True)
(out / "cli").mkdir(parents=True, exist_ok=True)
for f in [*(out / "pg").glob("*.toml"), *(out / "cli").glob("*.toml")]:
    f.unlink()
names, fields, index = {}, {}, []
start, end = syms["__pg_registry_start"][0], syms["__pg_registry_end"][0]
rec = next(sz for n, (a, sz) in syms.items() if n.endswith("_Registry") and a == start)
for order, a in enumerate(range(start, end, rec)):
    pgn, length, sz, addr, copy, ptr, reset, fnv = struct.unpack("<HBxHxxIIIII", mem(a, 28))
    nm = by_addr[a][:-len("_Registry")]
    pid, ver = pgn & 0xFFF, pgn >> 12
    vt = var_type.get(nm + "_System") or var_type[nm + "_SystemArray"]
    et = vt
    if length > 1 or (nm + "_SystemArray") in syms:
        t, _ = strip(vt)
        if t.tag == "DW_TAG_array_type":
            et = t.get_DIE_from_attribute("DW_AT_type")
    _, alias = strip(et)
    fl = list(flat(et))
    es = size(et)
    assert es * length == sz & 0xFFF, (nm, es, length, sz)
    names[pid], fields[pid] = nm, (fl, es)
    kind, tmpl = "zero", None
    if reset:
        rs = by_addr.get(reset & ~1, "")
        if rs.startswith("pgResetTemplate"):
            kind, tmpl = "template", mem(reset, es).hex()
        else:
            kind = "function"
    index.append((pid, nm, ver, length, es, kind))
    lines = [f"# Automatisch erzeugt aus der C-ELF (STM32F405). Nicht von Hand ändern.",
             f"name = {q(nm)}", f"pgn = {pid}", f"version = {ver}", f"registry_order = {order}",
             f"c_type = {q(alias or '')}", f"length = {length}", f"element_size = {es}",
             f"total_size = {sz & 0xFFF}", f"reset = {q(kind)}"]
    if kind == "function":
        lines.append(f"reset_fn = {q(by_addr.get(reset & ~1, '?'))}")
    if tmpl:
        lines.append(f"reset_bytes = {q(tmpl)}")
    lines.append("fields = [")
    for o, p, t, ds, en in fl:
        extra = (f", dim = {ds}" if ds else "") + (f", enum = {q(en)}" if en else "")
        lines.append(f"  {{ offset = {o}, name = {q(p)}, type = {q(t)}{extra} }},")
    lines.append("]")
    used = sorted({en for *_, en in fl if en})
    for en in used:
        lines.append(f"[enums.{en}]")
        lines += [f"{k} = {v}" for k, v in enums[en].items()]
    (out / "pg" / f"{pid:04d}-{nm}.toml").write_text("\n".join(lines) + "\n")
(out / "pg" / "index.toml").write_text(
    "# Automatisch erzeugt. Reihenfolge = Reihenfolge im EEPROM-Abbild.\npg = [\n" + "".join(
        f"  {{ pgn = {p}, name = {q(n)}, version = {v}, length = {l}, element_size = {e}, reset = {q(k)} }},\n"
        for p, n, v, l, e, k in index) + "]\n")

# CLI-Werte
TY = ["u8", "i8", "u16", "i16", "u32", "i32"]
SEC = ["master", "profile", "rateprofile", "hardware", "battery_profile"]
MODE = ["direct", "lookup", "array", "bitset", "string", "identifier"]
vt_addr, vt_size = syms["valueTable"]
el, _ = strip(var_type["valueTable"])
est = size(el.get_DIE_from_attribute("DW_AT_type"))
mo = {}
sd, _ = strip(el.get_DIE_from_attribute("DW_AT_type"))
for m in sd.iter_children():
    if m.tag == "DW_TAG_member":
        mo[name(m)] = m.attributes["DW_AT_data_member_location"].value
lt_addr, lt_size = syms["lookupTables"]
lookups = []
for i in range(lt_size // 8):
    p, cnt = struct.unpack("<IB3x", mem(lt_addr + 8 * i, 8))
    vals = [cstr(struct.unpack("<I", mem(p + 4 * k, 4))[0]) for k in range(cnt)]
    lookups.append((by_addr.get(p, "?"), vals))
(out / "cli" / "lookup.toml").write_text(
    "# Automatisch erzeugt. Index = tableIndex der CLI-Werte.\ntables = [\n" + "".join(
        f"  {{ index = {i}, name = {q(n)}, values = {q([x or "" for x in v])} }},\n" for i, (n, v) in enumerate(lookups)) + "]\n")
groups, total = {}, vt_size // est
for i in range(total):
    b = mem(vt_addr + i * est, est)
    nm = cstr(struct.unpack_from("<I", b, mo["name"])[0])
    ty = struct.unpack_from("<H", b, mo["type"])[0]
    pgn, off = struct.unpack_from("<H", b, mo["pgn"])[0], struct.unpack_from("<H", b, mo["offset"])[0]
    c = b[mo["config"]:mo["config"] + 4]
    t, sec, mode = TY[ty & 7], SEC[ty >> 3 & 7], MODE[ty >> 6 & 7]
    if mode == "lookup":
        cfg = f"table = {c[0]}"
    elif mode == "array":
        cfg = f"length = {c[0]}"
    elif mode == "bitset":
        cfg = f"bit = {c[0]}"
    elif mode == "string":
        mn, mx, fl = c[0], c[1], c[2]
        cfg = f"min_len = {mn}, max_len = {mx}, flags = {fl}"
    elif mode == "identifier":
        cfg = f"identifier_kind = {c[0]}"
    elif t == "u32":
        cfg = f"min = 0, max = {struct.unpack('<I', c)[0]}"
    elif t == "i32":
        mx = struct.unpack('<i', c)[0]
        cfg = f"min = {-mx}, max = {mx}"
    else:
        mn, mx = struct.unpack("<HH" if t[0] == "u" else "<hh", c)
        cfg = f"min = {mn}, max = {mx}"
    fl, es = fields.get(pgn, ([], 0))
    fld = next((p for o, p, _, ds, _ in fl if o == off % es), "") if es else ""
    groups.setdefault(pgn, []).append(
        f"  {{ index = {i}, name = {q(nm)}, type = {q(t)}, section = {q(sec)}, mode = {q(mode)}, "
        f"offset = {off}, field = {q(fld)}, {cfg} }},")
for pgn, rows in groups.items():
    n = names.get(pgn, f"pgn{pgn}")
    (out / "cli" / f"{pgn:04d}-{n}.toml").write_text(
        f"# Automatisch erzeugt. index = Position in 'get'/'dump'.\npgn = {pgn}\npg = {q(n)}\nvalues = [\n" +
        "\n".join(rows) + "\n]\n")
print(f"{len(index)} PGs, {sum(e * l for _, _, _, l, e, _ in index)} Byte Nutzdaten, "
      f"{total} CLI-Werte in {len(groups)} PGs, {len(lookups)} Lookup-Tabellen, grösste PG "
      f"{max(e * l for _, _, _, l, e, _ in index)} Byte")
