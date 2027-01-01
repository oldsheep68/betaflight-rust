# SPDX-License-Identifier: GPL-3.0-or-later
# Portiert aus Betaflight 2026.12.2, hil-Test fuer T-350:
# Rust-SITL gegen C-SITL (Golden-Dateien in spec/contracts/golden/).
#
# Aufruf: sh hil/sitl_compare.sh msp | cli
#
# msp: MSP-IDs 1, 2, 3, 4, 160 gegen sitl-msp.toml.
#      Erwartung: gleich 5, abweichend 0.
# cli: `dump all` (`set`-Zeilen) gegen sitl-dump-all.txt, nur fuer
#      die 49 Gruppen ohne Reset-Funktion (ResetKind != Function).
#      Erwartung: abweichend 0, gleich >= 100.
#
# SITL-spezifische Default-Unterschiede (Rust-Template aus dem
# F405-ELF vs. C-SITL-Reset), einzeln mit C-Beleg:
#   - cpu_overclock: C-SITL druckt sie nicht, weil settings.c:1878
#     `cpu_overclock` mit `#ifdef USE_OVERCLOCK` gate; SITL definiert
#     USE_OVERCLOCK nicht. Rust `gen_cli.rs` enthaelt sie, Wert 1
#     aus DEFAULT_CPU_OVERCLOCK (target.h:44). Nur im Ist.
#   - system_hse_mhz: C-SITL druckt sie nicht, weil settings.c:1872
#     `system_hse_mhz` mit `#if PLATFORM_TRAIT_CONFIG_HSE` gate.
#     Rust `gen_cli.rs` enthaelt sie nicht. Fehlt in Ist.
#   - featureConfig: Reset-Template `feature.c:33`
#     (DEFAULT_FEATURES | DEFAULT_RX_FEATURE | FEATURE_ANTI_GRAVITY
#     | FEATURE_AIRMODE); SITL hat ENABLE_RX_UDP (target.h:111) und
#     DEFAULT_FEATURES = FEATURE_GPS | FEATURE_TELEMETRY
#     (target.h:116), also FEATURE_RX_UDP im Reset. Das
#     F405-Template in PG_META ist identisch (0x82004010), daher
#     kein Unterschied in den `set`-Zeilen; MSP_FEATURE_CONFIG
#     (id 36) wird in T-350-T1 nicht verglichen.
#   - gps_provider: C-Reset-Template `pg/gps.c` setzt unter
#     `USE_VIRTUAL_GPS` (target.h:119) `.provider = GPS_VIRTUAL`
#     (3, io/gps.h:182); das F405-Template in PG_META hat Byte 0
#     = 0x01 (GPS_UBLOX). Rust setzt den SITL-Wert in
#     `apply_sitl_resets` (main.rs).
#   - boardIdentifier / configurationState: nicht `set`-Zeilen;
#     BoardData-Werte aus target.h / config.c:812 (siehe main.rs).
# Uebrige `set`-Zeilen muessen mit dem Golden uebereinstimmen;
# `nur im Ist`-Eintraege (z. B. cpu_overclock) sind kein Fehler
# im compare.py-cli-Modus.

set -eu

MODE="${1:?usage: sh hil/sitl_compare.sh msp|cli}"
ROOT="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
WORK="$(mktemp -d)"
PID=""
trap 'rm -rf "$WORK"; if [ -n "$PID" ]; then kill "$PID" 2>/dev/null || true; fi' EXIT INT TERM

cd "$ROOT"
cargo build -p bf-sitl >/dev/null

# Eigener, freier Port: Auf 5761 koennte schon ein anderes SITL laufen,
# dann wuerde das falsche Programm geprueft.
PORT="$(python3 -c "import socket; s = socket.socket(); s.bind(('127.0.0.1', 0)); print(s.getsockname()[1])")"
"${CARGO_TARGET_DIR:-$ROOT/target}/debug/bf-sitl" --port "$PORT" --eeprom "$WORK/eeprom_rs.bin" >/dev/null &
PID=$!
for _ in $(seq 50); do
    kill -0 "$PID" 2>/dev/null || { echo "bf-sitl beendet sich beim Start" >&2; exit 3; }
    if python3 -c "import socket, sys; socket.create_connection(('127.0.0.1', int(sys.argv[1])), 1)" "$PORT" 2>/dev/null; then
        break
    fi
    sleep 0.1
done

case "$MODE" in
    msp)
        cat > "$WORK/messages.toml" <<'EOF'
[[msg]]
id = 1
name = "MSP_API_VERSION"
probe = true

[[msg]]
id = 2
name = "MSP_FC_VARIANT"
probe = true

[[msg]]
id = 3
name = "MSP_FC_VERSION"
probe = true

[[msg]]
id = 4
name = "MSP_BOARD_INFO"
probe = true

[[msg]]
id = 160
name = "MSP_UID"
probe = true
EOF
        python3 "$ROOT/spec/tools/fcio.py" "127.0.0.1:$PORT" msp "$WORK/messages.toml" "$WORK/ist.toml"
        python3 "$ROOT/spec/tools/compare.py" msp "$ROOT/spec/contracts/golden/sitl-msp.toml" "$WORK/ist.toml" --ids 1,2,3,4,160
        ;;
    cli)
        python3 "$ROOT/spec/tools/fcio.py" "127.0.0.1:$PORT" cli "$WORK/ist.txt" "dump all"
        # Portierte Gruppen: ResetKind != Function in gen_pg.rs,
        # begrenzt auf Gruppen mit CLI-Vertrag.
        python3 - "$ROOT" "$WORK/ported.txt" <<'PY'
import re, sys, tomllib
root, out = sys.argv[1], sys.argv[2]
src = open(f"{root}/crates/bf-config/src/gen_pg.rs").read()
ported = set()
for m in re.finditer(r'PgMeta \{([^}]*)\}', src[src.index('pub static PG_META'):]):
    body = m.group(1)
    if 'ResetKind::Function' in body:
        continue
    name = re.search(r'name: "([^"]+)"', body).group(1)
    ported.add(name)
known = set()
import pathlib
for f in pathlib.Path(f"{root}/spec/contracts/cli").glob("*.toml"):
    if f.name == "lookup.toml":
        continue
    try:
        known.add(tomllib.load(open(f, 'rb'))['pg'])
    except Exception:
        pass
open(out, 'w').write("\n".join(sorted(ported & known)) + "\n")
PY
        python3 "$ROOT/spec/tools/compare.py" cli "$ROOT/spec/contracts/golden/sitl-dump-all.txt" "$WORK/ist.txt" --pgs-ported "$WORK/ported.txt"
        ;;
    *)
        echo "unknown mode: $MODE" >&2
        exit 2
        ;;
esac
