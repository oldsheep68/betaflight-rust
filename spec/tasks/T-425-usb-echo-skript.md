+++
id = "T-425"
title = "PC-Seite: Schnittstelle finden und Echo prüfen"
status = "done"
layer = "infra"
depends = ["T-050"]
requirements = []
targets = []
paths = ["hil/fcport.py", "hil/usb_echo.py", "hil/test_usb_echo.py"]
context = ["spec/tools/fcio.py:1-45"]

[[test]]
id = "T-425-T1"
level = "host"
command = 'python3 -m unittest discover -s hil -p "test_usb_echo.py"'
measure = 'Fälle nach der Tabelle unter Vorgaben, ohne echte Schnittstelle'
expect = 'alle bestanden'
+++

# PC-Seite: Schnittstelle finden und Echo prüfen

## Ziel
Ein Skript findet das Betaflight-Board sicher und misst, ob beim Echo Bytes verloren gehen oder sich ändern.

## Kontext
Am PC hängen weitere Boards, deren serielle Schnittstellen ebenfalls `/dev/ttyACM…` heissen, zum Beispiel ein ST-Link mit `0483:374b`. Darum wird nie nach dem Gerätenamen gewählt. `pyserial` ist installiert.

## Schnittstelle
```python
# fcport.py
class NoPort(Exception): ...
def choose(ports, product=None) -> str        # Liste aus serial.tools.list_ports.comports(); liefert .device
def find(product=None, wait=0.0) -> str       # ruft comports() alle 0,2 s auf, bis zu wait Sekunden
# usb_echo.py
def run_echo(link, total, seed, stall=2.0) -> dict   # {"sent", "received", "errors", "seconds"}
```
`link` hat `write(bytes) -> int` und `read(n) -> bytes` mit kurzer Zeitgrenze, wie `serial.Serial`.
Aufruf: `usb_echo.py --bytes 1000000 [--product BLACKPILLF411] [--wait 10] [--evidence <Test-ID>]`. Exitcode 0 bestanden, 1 Fehler im Echo, 3 kein passendes Gerät.

## Vorgaben
- `choose`: nur `vid == 0x0483`, `pid == 0x5740` und `manufacturer == "Betaflight"`; mit `product` muss dieser Text in `product` vorkommen. Attribute können `None` sein. Kein Treffer oder mehr als einer: `NoPort`, die Meldung zählt die gesehenen Geräte mit VID:PID auf.
- `find` wartet nur, solange kein Gerät passt. Bei mehreren sofort `NoPort`.
- `run_echo`: Zufallsbytes aus `random.Random(seed)`, Blöcke von 1 bis 512 Byte. **Senden und Empfangen gleichzeitig** (Senden in einem Thread), sonst staut sich das Echo, bis das Board steht. Höchstens 4096 Byte unterwegs.
- `errors` = falsche Bytes an ihrer Stelle + fehlende + überzählige. Kommt `stall` Sekunden lang nichts, wird abgebrochen und der Rest gilt als fehlend. Der Sende-Thread endet auch dann, und das Skript hängt nie.
- Nach dem letzten Byte noch 0,2 s auf überzählige Bytes warten.
- Öffnen mit `serial.Serial(port, 115200, timeout=0.05, write_timeout=1, exclusive=True)`; `usb_echo.py` importiert `serial` erst beim Öffnen.
- Ergebnis als eine Zeile ausgeben. Mit `--evidence` zusätzlich als JSON nach `spec/evidence/<Test-ID>/echo.json`, mit Datum, Gerät, VID, PID, Hersteller, Produkt.

| Fall | Erwartung |
|---|---|
| `choose`: Betaflight neben ST-Link 0483:374b, beide Reihenfolgen | Betaflight |
| nur ST-Link; Liste leer | `NoPort` |
| 0483:5740 mit anderem Hersteller oder `None` | `NoPort` |
| zwei Betaflight-Boards; mit `product` eindeutig | `NoPort`; richtiges Gerät |
| Echo fehlerfrei, 200 000 Byte | `errors` 0, `received` 200 000 |
| Attrappe verschluckt Byte 1000 | `errors` ≥ 1 |
| Attrappe kippt ein Bit | `errors` 1 |
| Attrappe hängt ein Byte an | `errors` 1 |
| Attrappe verstummt nach 5000 Byte, `stall=0.3` | Ende nach höchstens 3 s, `errors` = fehlende Bytes |
| Attrappe nimmt je Aufruf nur 10 Byte an | `errors` 0 |

## Nicht im Umfang
- Echte Schnittstellen öffnen

## Fertig wenn
- Test bestanden
