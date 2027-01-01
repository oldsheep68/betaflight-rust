+++
id = "T-1654"
title = "Dateisystem: Start, freier Bereich, regelmässiger Aufruf"
status = "done"
layer = "core"
depends = ["T-1652"]
requirements = ["REQ-SD-001"]
targets = []
paths = ["crates/bf-fat/src/init.rs", "crates/bf-fat/tests/init.rs"]
context = [
  "crates/bf-fat/src/lib.rs:308-338",
  "crates/bf-fat/src/lib.rs:339-364",
  "crates/bf-fat/src/lib.rs:368-388",
  "crates/bf-fat/src/lib.rs:254-282",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:3247-3302",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:3309-3423",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:3441-3547",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:3571-3588",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:3663-3724",
  "ref/betaflight/src/main/io/asyncfatfs/asyncfatfs.c:112-124",
  "crates/bf-fat/tests/common/mod.rs:28-133",
]

[[test]]
id = "T-1654-1"
level = "host"
command = 'cargo test -p bf-fat --test init'
measure = 'Zustand und Karte gegen das C-Original vom ersten Aufruf an, auch bei beschädigten Karten'
expect = 'gleich'
verifies = ["REQ-SD-001"]
+++

# Dateisystem: Start, freier Bereich, regelmässiger Aufruf

## Ziel
Karte beim Start erkennen, den grössten freien Bereich für `FREESPAC.E` belegen und alle Vorgänge regelmässig weiterführen.

## Kontext
Die nötigen Ausschnitte stehen unter `context`; `tools/context.py` fügt sie an.

## Schnittstelle
```rust
impl<C: Card> Fs<C> {
    /// Regelmässig aufrufen. C: afatfs_poll
    pub fn poll(&mut self);
    /// C: afatfs_fileOperationContinue
    pub fn proceed(&mut self, file: usize);
    /// `false`: später nochmals aufrufen. `dirty`: ohne zu speichern. C: afatfs_destroy
    pub fn destroy(&mut self, dirty: bool) -> bool;
    /// Neu beginnen, etwa mit einer anderen Karte. C: afatfs_init
    pub fn restart(&mut self);
    /// Platz für fortlaufende Dateien in Bytes. C: afatfs_getContiguousFreeSpace
    pub fn free_space(&self) -> u32;
}
```

## Vorgaben
- Vorhanden: alle Fortsetzungen aus T-1646 bis T-1652, `create`, `chdir`, `fill`, `find_cluster`, `save_entry`; `format::partition_start`, `Volume::parse`.
- `Init` ersetzt `initPhase` und `initState`. Der Zustand wird herauskopiert und bei `Busy` zurückgeschrieben. Reihenfolge und Stellen, an denen C mit `break` bis zum nächsten Aufruf wartet und wo es mit `goto doMore` weitermacht, genau übernehmen; davon hängt ab, wann welcher Befehl an die Karte geht.
- Rückruf `afatfs_freeFileCreated`: nach `create` und nach `proceed(FREE)` in der Phase `CreatingFree` prüfen, ob `files[FREE].opened` jetzt `Yes` oder `No` ist, und dann sofort das tun, was der Rückruf tut.
- `AFATFS_FREEFILE_LEAVE_CLUSTERS` = 100, `AFATFS_FREESPACE_FILENAME` = `FREESPAC.E`. Grenze der Suche mit `u64` rechnen wie C.
- Meldet die Suche `Failed`, bleibt C in dieser Phase; ebenso Rust.
- `destroy` mit Erfolg: alles ausser `card` und `stamp` auf den Anfang, `state = State::Unknown`, `last_allocated = 0`. `restart` setzt danach `state`, `init` und `last_allocated` wie `Fs::new`.
- `proceed`: Griffe mit `Kind::None` auslassen; `Op::Locked` tut nichts. no_std, kein `unwrap`, kein `panic`, kein Heap, kein `unsafe`.

## Tests
`Pair::ready(F32, &F32.disk(seed))` startet C bis zum fertigen Dateisystem, danach übernimmt Rust Karte und Zustand. Jeder Schritt geht an beide Seiten (`p.c`, `p.r`), dann vergleicht `p.check("…")` Zustand, Zwischenspeicher und Befehle an die Karte. Auf der C-Seite sind Dateien Nummern (`i32`), Platz -1 heisst keiner, Status 0 läuft, 1 fertig, 2 misslungen; `status(&schritt)` übersetzt. Eine Karte mit `disk.max_delay = 3` antwortet verzögert, mit `disk.failures = 50` misslingen 5 % der Vorgänge. Hier beginnt der Vergleich vorn: `Pair::new(F32, &disk)`, dann beide `poll()` und nach jedem Schritt `check`.
- Start bis `State::Ready` und 50 Aufrufe weiter, mit `F32`, `F16` und `F32_BIG`, `max_delay` 0 und 3; danach `check_disks`
- Karten mit mehreren belegten Bereichen (`occupy`), grösster freier Bereich vorn, in der Mitte, hinten; fast volle Karte ohne Platz für `FREESPAC.E` (Länge 0); Karte, auf der `FREESPAC.E` schon liegt (Karte aus dem ersten Lauf nochmals benutzen)
- Falsche Signatur, keine Partition, falsche Sektorgrösse, zu kleine Karte (FAT12): `state` und `error` gleich, mehr nicht (dort nicht `check`)
- Ganzer Ablauf mit `poll` auf beiden Seiten: `mkdir`, `chdir`, zwei Logdateien im Modus `as` mit je 300 kB in Stücken zu 1 bis 200 Bytes, `close`, dazwischen immer `check`, am Ende `destroy(false)` bis `true`; `check_disks` und der Inhalt beider Dateien mit `F32.content` gleich dem geschriebenen
- Nach `destroy(true)` und `restart` beginnt Rust neu und wird wieder bereit
- `failures` 20 beim Start: Beide werden gleichzeitig bereit

## Nicht im Umfang
- Flugschreiber (T-1656), Kartentreiber (T-1658)

## Fertig wenn
- Test bestanden, `cargo clippy -p bf-fat --all-targets -- -D warnings` ohne Meldung
