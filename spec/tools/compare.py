#!/usr/bin/env python3
"""Vergleicht Antworten zweier Firmwares (C gegen Rust) per MSP oder CLI.

  compare.py msp <soll.toml> <ist.toml> --ids 1,2,3 [--mask 5:0-18]
  compare.py cli <soll.txt> <ist.txt> --pgs-ported <liste.txt>

Exitcode 0 = gleich, 1 = Abweichung, 3 = Datei unlesbar.
Am Ende steht immer eine Zeile: gleich N, abweichend N, nur im Ist N.
"""
import argparse
import re
import sys
import tomllib
from pathlib import Path


class UnreadableError(Exception):
    pass


def parse_ids(text):
    ids = []
    for part in text.split(","):
        part = part.strip()
        if not part:
            raise ValueError("--ids: leeres Element")
        try:
            value = int(part)
        except ValueError:
            raise ValueError(f"--ids: '{part}' ist keine ganze Zahl") from None
        if value < 0:
            raise ValueError(f"--ids: {value} ist negativ")
        if value not in ids:
            ids.append(value)
    return ids


def parse_masks(raw_masks):
    masks = {}
    for raw in raw_masks:
        parts = raw.split(":")
        if len(parts) != 2:
            raise ValueError(f"--mask: '{raw}' hat nicht die Form id:von-bis")
        range_parts = parts[1].split("-")
        if len(range_parts) != 2:
            raise ValueError(f"--mask: '{raw}' hat nicht die Form id:von-bis")
        try:
            mid = int(parts[0])
            lo = int(range_parts[0])
            hi = int(range_parts[1])
        except ValueError:
            raise ValueError(f"--mask: '{raw}' enthaelt keine ganze Zahl") from None
        if mid < 0 or lo < 0 or hi < lo:
            raise ValueError(f"--mask: '{raw}' hat ungültigen Bereich")
        masks.setdefault(mid, []).append((lo, hi))
    return masks


def is_masked(masks, mid, index):
    for lo, hi in masks.get(mid, []):
        if lo <= index <= hi:
            return True
    return False


def load_msp(path):
    try:
        with open(path, "rb") as f:
            data = tomllib.load(f)
    except OSError as e:
        raise UnreadableError(f"{path}: {e}") from None
    except tomllib.TOMLDecodeError as e:
        raise UnreadableError(f"{path}: ungültiges TOML: {e}") from None
    if not isinstance(data, dict) or not isinstance(data.get("reply"), list):
        raise UnreadableError(f"{path}: kein [[reply]]-Abschnitt")
    entries = {}
    for entry in data["reply"]:
        if not isinstance(entry, dict):
            raise UnreadableError(f"{path}: Eintrag ist kein Tabelle")
        mid = entry.get("id")
        status = entry.get("status")
        hex_text = entry.get("hex")
        if not isinstance(mid, int) or isinstance(mid, bool):
            raise UnreadableError(f"{path}: Eintrag ohne gültige id")
        if not isinstance(status, str) or not isinstance(hex_text, str):
            raise UnreadableError(f"{path}: Eintrag {mid} ohne status oder hex")
        try:
            payload = bytes.fromhex(hex_text)
        except ValueError:
            raise UnreadableError(f"{path}: Eintrag {mid} hat ungültiges hex") from None
        entries[mid] = (status, payload)
    return entries


def masked_hex_equal(soll, ist, masks, mid):
    for index in range(max(len(soll), len(ist))):
        if is_masked(masks, mid, index):
            continue
        soll_byte = soll[index] if index < len(soll) else None
        ist_byte = ist[index] if index < len(ist) else None
        if soll_byte != ist_byte:
            return False
    return True


def compare_msp(soll, ist, ids, masks):
    gleich = abweichend = nur_im_ist = 0
    for mid in ids:
        if mid not in soll or mid not in ist:
            print(f"ABWEICHEND id {mid}: fehlt in {'soll' if mid not in soll else 'ist'}")
            abweichend += 1
            continue
        soll_status, soll_payload = soll[mid]
        ist_status, ist_payload = ist[mid]
        if soll_status != ist_status:
            print(f"ABWEICHEND id {mid}: status soll '{soll_status}', ist '{ist_status}'")
            abweichend += 1
        elif not masked_hex_equal(soll_payload, ist_payload, masks, mid):
            print(f"ABWEICHEND id {mid}: hex soll {soll_payload.hex()}, ist {ist_payload.hex()}")
            abweichend += 1
        else:
            gleich += 1
    print(f"gleich {gleich}, abweichend {abweichend}, nur im Ist {nur_im_ist}")
    return 0 if abweichend == 0 and gleich > 0 else 1


def load_cli_mapping():
    contracts_dir = Path(__file__).resolve().parent.parent / "contracts" / "cli"
    if not contracts_dir.is_dir():
        raise UnreadableError(f"Verträge fehlen: {contracts_dir}")
    name_to_pg = {}
    pg_to_pgn = {}
    pgn_to_pg = {}
    for file in sorted(contracts_dir.glob("*.toml")):
        if file.name == "lookup.toml":
            continue
        try:
            with open(file, "rb") as f:
                data = tomllib.load(f)
        except OSError as e:
            raise UnreadableError(f"{file}: {e}") from None
        except tomllib.TOMLDecodeError as e:
            raise UnreadableError(f"{file}: ungültiges TOML: {e}") from None
        pg = data.get("pg")
        pgn = data.get("pgn")
        values = data.get("values")
        if not isinstance(pg, str) or not isinstance(pgn, int) or isinstance(pgn, bool):
            raise UnreadableError(f"{file}: pg oder pgn fehlt")
        if not isinstance(values, list):
            raise UnreadableError(f"{file}: values fehlt")
        pg_to_pgn[pg] = pgn
        pgn_to_pg[pgn] = pg
        for value in values:
            if not isinstance(value, dict) or not isinstance(value.get("name"), str):
                raise UnreadableError(f"{file}: Wert ohne name")
            name = value["name"]
            if name in name_to_pg and name_to_pg[name] != pg:
                raise UnreadableError(f"{file}: {name} gehoert zu {name_to_pg[name]} und {pg}")
            name_to_pg[name] = pg
    return name_to_pg, pg_to_pgn, pgn_to_pg


def parse_ported_list(path, pg_to_pgn, pgn_to_pg):
    try:
        text = Path(path).read_bytes().decode("latin-1")
    except OSError as e:
        raise UnreadableError(f"{path}: {e}") from None
    ported = set()
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        for token in line.split(","):
            token = token.strip()
            if not token:
                continue
            if token in pg_to_pgn:
                ported.add(token)
            elif token.isdigit() and int(token) in pgn_to_pg:
                ported.add(pgn_to_pg[int(token)])
            else:
                raise UnreadableError(f"{path}: unbekannte Gruppe '{token}'")
    return ported


_SET_RE = re.compile(r"^\s*set\s+(\S+)\s*=\s*(.*)$")


def parse_cli_file(path, name_to_pg, ported):
    try:
        text = Path(path).read_bytes().decode("latin-1")
    except OSError as e:
        raise UnreadableError(f"{path}: {e}") from None
    entries = []
    for line in text.splitlines():
        match = _SET_RE.match(line)
        if not match:
            continue
        name, value = match.group(1), match.group(2).strip()
        if name in name_to_pg and name_to_pg[name] in ported:
            entries.append((name, value))
    return entries


def compare_cli(soll_entries, ist_entries):
    def occurrences(entries):
        result = {}
        for name, value in entries:
            result.setdefault(name, []).append(value)
        return result

    soll_by_name = occurrences(soll_entries)
    ist_by_name = occurrences(ist_entries)
    gleich = abweichend = nur_im_ist = 0
    seen_names = []
    for name, _ in soll_entries:
        if name not in seen_names:
            seen_names.append(name)
    for name in seen_names:
        soll_values = soll_by_name[name]
        ist_values = ist_by_name.get(name, [])
        paired = min(len(soll_values), len(ist_values))
        for index in range(paired):
            if soll_values[index] == ist_values[index]:
                gleich += 1
            else:
                print(f"ABWEICHEND {name} #{index}: soll '{soll_values[index]}', ist '{ist_values[index]}'")
                abweichend += 1
        for index in range(paired, len(soll_values)):
            print(f"ABWEICHEND {name} #{index}: fehlt in ist (soll '{soll_values[index]}')")
            abweichend += 1
        for index in range(paired, len(ist_values)):
            print(f"nur im Ist {name} #{index}: '{ist_values[index]}'")
            nur_im_ist += 1
    ist_only_names = []
    for name, _ in ist_entries:
        if name not in soll_by_name and name not in ist_only_names:
            ist_only_names.append(name)
    for name in ist_only_names:
        for index, value in enumerate(ist_by_name[name]):
            print(f"nur im Ist {name} #{index}: '{value}'")
            nur_im_ist += 1

    # Reihenfolge der gekoppelten Eintraege pruefen.
    def paired_entries(entries, other_by_name):
        result = []
        seen = {}
        for name, value in entries:
            index = seen.get(name, 0)
            seen[name] = index + 1
            if index < len(other_by_name.get(name, [])):
                result.append(name)
        return result

    soll_paired = paired_entries(soll_entries, ist_by_name)
    ist_paired = paired_entries(ist_entries, soll_by_name)
    if soll_paired != ist_paired:
        print(f"ABWEICHEND Reihenfolge: soll {soll_paired}, ist {ist_paired}")
        abweichend += 1
    print(f"gleich {gleich}, abweichend {abweichend}, nur im Ist {nur_im_ist}")
    return 0 if abweichend == 0 and gleich > 0 else 1


def main(argv=None):
    parser = argparse.ArgumentParser(prog="compare.py")
    sub = parser.add_subparsers(dest="mode", required=True)
    p_msp = sub.add_parser("msp")
    p_msp.add_argument("soll")
    p_msp.add_argument("ist")
    p_msp.add_argument("--ids", required=True)
    p_msp.add_argument("--mask", action="append", default=[])
    p_cli = sub.add_parser("cli")
    p_cli.add_argument("soll")
    p_cli.add_argument("ist")
    p_cli.add_argument("--pgs-ported", required=True)
    args = parser.parse_args(argv)
    try:
        if args.mode == "msp":
            ids = parse_ids(args.ids)
            masks = parse_masks(args.mask)
            return compare_msp(load_msp(args.soll), load_msp(args.ist), ids, masks)
        name_to_pg, pg_to_pgn, pgn_to_pg = load_cli_mapping()
        ported = parse_ported_list(args.pgs_ported, pg_to_pgn, pgn_to_pg)
        return compare_cli(
            parse_cli_file(args.soll, name_to_pg, ported),
            parse_cli_file(args.ist, name_to_pg, ported),
        )
    except UnreadableError as e:
        print(f"FEHLER: {e}", file=sys.stderr)
        return 3
    except ValueError as e:
        print(f"FEHLER: {e}", file=sys.stderr)
        return 3


if __name__ == "__main__":
    sys.exit(main())
