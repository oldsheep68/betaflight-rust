+++
id = "T-1652"
title = "Dateisystem: Dateien öffnen, schliessen, kürzen, löschen"
status = "done"
layer = "core"
depends = ["T-1650"]
requirements = ["REQ-SD-001"]
targets = []
paths = ["crates/bf-fat/src/open.rs", "crates/bf-fat/tests/open.rs"]
context = [
  "crates/bf-fat/src/lib.rs:187-254",
  "crates/bf-fat/src/lib.rs:254-282",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:2435-2533",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:2542-2576",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:2581-2587",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:2589-2761",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:2773-2819",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:2831-2872",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:2874-2944",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:2953-2964",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:2973-3006",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:3034-3075",
  "crates/bf-fat/tests/common/mod.rs:28-64",
]

[[test]]
id = "T-1652-1"
level = "host"
command = 'cargo test -p bf-fat --test open'
measure = 'Zustand und Karte gegen das C-Original über 3000 zufällige Dateibefehle'
expect = 'gleich, F-111 behoben'
verifies = ["REQ-SD-001"]
+++

# Dateisystem: Dateien öffnen, schliessen, kürzen, löschen

## Ziel
Dateien und Ordner öffnen, anlegen, schliessen, kürzen und löschen sowie den aktuellen Ordner wechseln.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
impl<C: Card> Fs<C> {
    /// Nummer der Datei, `None`: alle in Gebrauch. Das Ergebnis steht später in `files[n].opened`. C: afatfs_fopen
    pub fn open(&mut self, name: &str, mode: &str) -> Option<usize>;
    /// C: afatfs_mkdir
    pub fn mkdir(&mut self, name: &str) -> Option<usize>;
    /// Für `open`, `mkdir` und den freien Bereich (T-1654). C: afatfs_createFile
    pub fn create(&mut self, file: usize, name: &str, attrib: u8, mode: u8);
    /// C: afatfs_createFileContinue
    pub fn create_continue(&mut self, file: usize);
    /// `None`: Stammordner. C: afatfs_chdir
    pub fn chdir(&mut self, folder: Option<usize>) -> bool;
    /// `true`: angenommen oder nichts zu tun. C: afatfs_fclose
    pub fn close(&mut self, file: usize) -> bool;
    pub fn close_continue(&mut self, file: usize);
    /// C: afatfs_ftruncate
    pub fn truncate(&mut self, file: usize, opening: bool) -> bool;
    /// Setzt `Op::Truncate` fort. C: afatfs_ftruncateContinue(file, false)
    pub fn truncate_continue(&mut self, file: usize) -> Step;
    /// C: afatfs_funlink
    pub fn unlink(&mut self, file: usize) -> bool;
    pub fn unlink_continue(&mut self, file: usize);
}
```

## Vorgaben
- Vorhanden: `find_first`, `find_next`, `find_last`, `allocate_entry`, `save_entry`, `fill`, `next_cluster`, `set_next`, `seek`, `seek_forward`, `unlock`, `update_size`, `cached`, `sector`, `ensure`; in `format`: `short_name`, `new_entry`, `first_cluster`, `size`, `round_up`, `attrib`.
- Statt eines Rückrufs gilt `opened`: beim Anlegen `Pending`, bei Erfolg `Yes`, bei Fehlschlag `No`. Bei Fehlschlag ist `kind` danach `Kind::None` wie in C, der Griff also frei. `opening` in `Op::Seek` und `Op::Truncate` heisst, dass am Ende `opened = Opened::Yes` wird.
- Der Sucher ist wie in C `files[file].entry`: herauskopieren, nach jedem Aufruf zurückschreiben, auch bei `Busy`.
- `op` wie in T-1646: herauskopieren, neuer Zustand zurück. Vorsicht bei Erfolg von `create_continue`: Vor `seek_forward` und `truncate` steht `op` auf `None`, danach darf es nicht überschrieben werden.
- In der Phase `Success` bleibt die Datei bei wartendem Ordnersektor oder besetztem freien Bereich in dieser Phase und versucht es beim nächsten Aufruf von vorn, auch `seek(0, Set)`.
- `Datum und Zeit`: `self.stamp` statt der Uhr; der Aufrufer hält den Wert aktuell.
- `C-FIX(F-111)`: War die Datei leer (`start == 0`), geht es nach dem Speichern des Eintrags direkt zu `Success`; die FAT bleibt unverändert, auch bei fortlaufenden Dateien.
- `unlink`: erst `truncate(file, false)`, dann den Zustand als `Op::Unlink` weiterführen und den Eintrag als gelöscht speichern (`Save::Deleted`); danach `op = None` und `close`.
- `chdir(Some(n))` kopiert die ganze Datei. Der Stammordner hat `entry.sector` 0 und Attribut `DIRECTORY`.
- `close`: Den gemerkten Ordnersektor freigeben, falls er noch im Zwischenspeicher liegt. Bei fortlaufenden Dateien `ensure(files[FREE].op == Op::Locked)`, dann `None`.
- `last_allocated.min(current.wrapping_sub(1))` beim Freigeben. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
`Pair::ready(F32, &F32.disk(seed))` startet C bis zum fertigen Dateisystem, danach übernimmt Rust Karte und Zustand. Jeder Schritt geht an beide Seiten (`p.c`, `p.r`), dann vergleicht `p.check("…")` Zustand, Zwischenspeicher und Befehle an die Karte. Auf der C-Seite sind Dateien Nummern (`i32`), Platz -1 heisst keiner, Status 0 läuft, 1 fertig, 2 misslungen; `status(&schritt)` übersetzt. Eine Karte mit `disk.max_delay = 3` antwortet verzögert, mit `disk.failures = 50` misslingen 5 % der Vorgänge. Weil `poll` erst T-1654 bringt, schreibt der Test für Rust: `poll_card`, wenn `true` dann `flush` und für `CWD` und die Dateien 0 bis 2 je nach `op` die passende Fortsetzung (`Create`, `Seek`, `Close`, `Truncate`, `Unlink`, `AppendCluster`/`AppendSuper` mit `append_continue`, `Extend` mit `extend_continue`), in dieser Reihenfolge; Griffe mit `Kind::None` auslassen. C: `p.c.poll()`.
- 3000 zufällige Befehle je auf `F32` und `F16`: `open` mit 12 Namen und den Modi `r`, `r+`, `w`, `w+`, `a`, `a+`, `as`, `mkdir` und `chdir` mit 3 Ordnern und zurück zum Stammordner, `write` mit 0 bis 5000 Bytes, `close`, `unlink`, `truncate`; zwischen den Befehlen 0 bis 5 Mal pollen, nach jedem `check`; `opened` mit `p.c.opened(n)` (0, 1, 2) vergleichen
- Kein Befehl auf eine Datei, die ein anderer Griff offen hat. Alle 300 Befehle alles schliessen, pollen bis `synced`, dann `check_disks`: keine Datei zeigt auf fremde Cluster
- `max_delay` 3; ein zweiter Lauf mit `failures` 20, dort ohne `check_disks`
- F-111: leere Datei im Modus `as` und `w` öffnen und löschen, danach ist die Karte ausser dem Ordner unverändert
- Datum: `p.c.clock(2026, 12, 30, 23, 59, 58)` und `p.r.stamp = (date(2026, 12, 30), time(23, 59, 58))`

## Nicht im Umfang
- Start und regelmässiger Aufruf (T-1654)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-fat --all-targets -- -D warnings` ohne Meldung
