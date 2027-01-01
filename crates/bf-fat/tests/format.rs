// SPDX-License-Identifier: GPL-3.0-or-later
//! Aufbau von FAT16 und FAT32 gegen das C-Original (T-1640): Kopfsektoren, Partitionstabellen,
//! Stellen in der FAT und Dateinamen.
mod common;
use common::*;

use bf_fat::format::{self, FatKind, Volume};

const FORMATS: [Format; 3] = [F32, F16, F32_BIG];

/// `fat_position`, `is_end` und `cluster_sector` gegen die Rechnung hier im Test.
fn check_cluster(v: &Volume, rng: &mut Rng) {
    let cluster = rng.next_u32();
    let sector = rng.next_u32();
    let position = if v.kind == FatKind::Fat16 {
        (cluster / 256, cluster % 256)
    } else {
        // Wie in C: die oberen vier Bits gelten nicht als Teil der Cluster-Nummer
        ((cluster & 0x0FFF_FFFF) / 128, cluster % 128)
    };
    assert_eq!(
        v.fat_position(cluster),
        position,
        "fat_position({cluster}) bei {v:?}"
    );
    let end = if v.kind == FatKind::Fat32 {
        cluster >= 0x0FFF_FFF8
    } else {
        // Wie in C: fat16_isEndOfChainMarker nimmt ein uint16_t
        (cluster as u16) >= 0xFFF8
    };
    assert_eq!(v.is_end(cluster), end, "is_end({cluster}) bei {v:?}");
    let physical = v
        .data_start
        .wrapping_add(cluster.wrapping_sub(2).wrapping_mul(v.sectors_per_cluster))
        .wrapping_add(sector);
    assert_eq!(
        v.cluster_sector(cluster, sector),
        physical,
        "cluster_sector({cluster}, {sector}) bei {v:?}"
    );
}

#[test]
fn head_sectors_match_c() {
    // C-Seite: je Format ein Dateisystem, dessen Partition aus der MBR steht
    let mut c = Vec::new();
    let mut partition = Vec::new();
    for f in FORMATS {
        let fat = CFat::new(f.disk(1));
        assert!(fat.parse_mbr(&f.mbr()), "MBR von {f:?}");
        c.push(fat);
        partition.push(format::partition_start(&f.mbr()).expect("Partition in der MBR"));
    }
    let mut rng = Rng::new(1);
    let mut good = 0;
    let mut bad = 0;
    for i in 0..20_000 {
        let n = (rng.next_u32() % 3) as usize;
        let mut sector = FORMATS[n].volume();
        for _ in 0..rng.next_u32() % 4 {
            let at = (rng.next_u32() % 512) as usize;
            sector[at] = rng.next_u32() as u8;
        }
        let parsed = Volume::parse(&sector, partition[n]);
        let ok = c[n].parse_volume(&sector);
        assert_eq!(
            parsed.is_some(),
            ok,
            "Kopfsektor {i} (Format {n}): C {ok}, Rust {parsed:?}"
        );
        if let Some(v) = parsed {
            good += 1;
            let c = &c[n];
            assert_eq!(
                v.kind as u32,
                c.get("volume.kind", 0),
                "Kopfsektor {i}: Art"
            );
            assert_eq!(
                v.fat_start,
                c.get("volume.fat_start", 0),
                "Kopfsektor {i}: fat_start"
            );
            assert_eq!(
                v.fat_sectors,
                c.get("volume.fat_sectors", 0),
                "Kopfsektor {i}: fat_sectors"
            );
            assert_eq!(
                v.clusters,
                c.get("volume.clusters", 0),
                "Kopfsektor {i}: clusters"
            );
            assert_eq!(
                v.data_start,
                c.get("volume.data_start", 0),
                "Kopfsektor {i}: data_start"
            );
            assert_eq!(
                v.sectors_per_cluster,
                c.get("volume.sectors_per_cluster", 0),
                "Kopfsektor {i}: sectors_per_cluster"
            );
            assert_eq!(
                v.root_cluster,
                c.get("volume.root_cluster", 0),
                "Kopfsektor {i}: root_cluster"
            );
            assert_eq!(
                v.root_sectors,
                c.get("volume.root_sectors", 0),
                "Kopfsektor {i}: root_sectors"
            );
            for _ in 0..20 {
                check_cluster(&v, &mut rng);
            }
        } else {
            bad += 1;
        }
    }
    assert!(good > 0, "keine gelungene Aufteilung");
    assert!(bad > 0, "kein verworfener Kopfsektor");
}

#[test]
fn partition_tables_match_c() {
    let c = CFat::new(F32.disk(1));
    let mut rng = Rng::new(1);
    let mut found = 0;
    let mut missing = 0;
    for i in 0..5000 {
        let mut sector = FORMATS[(rng.next_u32() % 3) as usize].mbr();
        for _ in 0..1 + rng.next_u32() % 4 {
            let at = 446 + (rng.next_u32() % 66) as usize;
            sector[at] = rng.next_u32() as u8;
        }
        if i % 3 == 0 {
            // Die gesuchte Partition an zweiter bis vierter Stelle
            sector[446..510].fill(0);
            let place = 1 + (rng.next_u32() % 3) as usize;
            let at = 446 + place * 16;
            sector[at + 4] = [0x06, 0x0B, 0x0C, 0x0E][(rng.next_u32() % 4) as usize];
            let start = 2 + rng.next_u32() % 1_000_000;
            sector[at + 8..at + 12].copy_from_slice(&start.to_le_bytes());
            sector[at + 12..at + 16].copy_from_slice(&1000u32.to_le_bytes());
            sector[510] = 0x55;
            sector[511] = 0xAA;
        }
        let want = format::partition_start(&sector);
        let ok = c.parse_mbr(&sector);
        assert_eq!(
            want.is_some(),
            ok,
            "Partitionstabelle {i}: C {ok}, Rust {want:?}"
        );
        if let Some(start) = want {
            found += 1;
            assert_eq!(
                start,
                c.get("partition", 0),
                "Partitionstabelle {i}: Anfang"
            );
        } else {
            missing += 1;
        }
    }
    assert!(found > 0, "keine Partition gefunden");
    assert!(missing > 0, "keine Partitionstabelle ohne Partition");
}

#[test]
fn fat_entries_write_then_read() {
    for f in [F32, F16] {
        let v = Volume::parse(&f.volume(), 64).expect("Aufteilung");
        let mut sector = [0u8; 512];
        for index in [0, 1, v.entries_per_sector() / 2, v.entries_per_sector() - 1] {
            let value = 0xABCD_EF01u32.wrapping_add(index);
            v.set_entry(&mut sector, index, value);
            // Beim Schreiben stehen alle Bits, beim Lesen fehlen bei FAT32 die oberen vier
            let read = if v.kind == FatKind::Fat16 {
                value & 0xFFFF
            } else {
                value & 0x0FFF_FFFF
            };
            assert_eq!(v.entry(&sector, index), read, "Eintrag {index} bei {v:?}");
            if v.kind == FatKind::Fat16 {
                let at = (index * 2) as usize;
                assert_eq!(&sector[at..at + 2], &(value as u16).to_le_bytes());
            } else {
                let at = (index * 4) as usize;
                assert_eq!(&sector[at..at + 4], &value.to_le_bytes());
            }
        }
    }
}

#[test]
fn names_match_c() {
    let c = CFat::new(F32.disk(1));
    for name in [
        "log00012.bfl",
        "FREESPAC.E",
        "logs",
        "a.b.c",
        "abcdefghijk",
        "abcdefghi.txt",
        "",
    ] {
        assert_eq!(
            format::short_name(name),
            c.short_name(name),
            "Name {name:?}"
        );
    }
}

#[test]
fn directory_entries() {
    assert_eq!(format::date(2015, 12, 1), 0x4781);
    assert_eq!(format::time(23, 59, 58), 0xBF7D);

    // Von Hand geschriebenes Feld: Name, Attribut, beide Zeiten und Daten, Rest 0
    let mut want = [0u8; 32];
    want[..11].copy_from_slice(b"LOG00012BFL");
    want[11] = format::attrib::ARCHIVE;
    want[14] = 0x7D;
    want[15] = 0xBF; // Erstellzeit 0xBF7D
    want[16] = 0x81;
    want[17] = 0x47; // Erstelldatum 0x4781
    want[22] = 0x7D;
    want[23] = 0xBF; // Schreibzeit 0xBF7D
    want[24] = 0x81;
    want[25] = 0x47; // Schreibdatum 0x4781
    let entry = format::new_entry(b"LOG00012BFL", format::attrib::ARCHIVE, (0x4781, 0xBF7D));
    assert_eq!(entry, want);

    assert!(!format::is_terminator(&want));
    assert!(!format::is_deleted(&want));
    assert!(format::is_terminator(&[0; 32]));
    let mut deleted = want;
    deleted[0] = 0xE5;
    assert!(format::is_deleted(&deleted));
    assert!(!format::is_terminator(&deleted));

    let mut e = [0u8; 32];
    format::set_first_cluster(&mut e, 0x1234_5678);
    assert_eq!(format::first_cluster(&e), 0x1234_5678);
    assert_eq!(&e[20..22], &0x1234u16.to_le_bytes());
    assert_eq!(&e[26..28], &0x5678u16.to_le_bytes());
    format::set_size(&mut e, 0xDEAD_BEEF);
    assert_eq!(format::size(&e), 0xDEAD_BEEF);
    assert_eq!(&e[28..32], &0xDEAD_BEEFu32.to_le_bytes());

    // Zu kurze Slices: lesen ergibt 0, schreiben tut nichts
    assert!(format::is_terminator(&[]));
    assert!(!format::is_deleted(&[]));
    assert_eq!(format::first_cluster(&[]), 0);
    assert_eq!(format::size(&[]), 0);
    let mut short = [0u8; 22];
    short[20] = 0x34;
    short[21] = 0x12;
    assert_eq!(format::first_cluster(&short), 0x1234_0000);
    let mut tiny = [0u8; 4];
    format::set_first_cluster(&mut tiny, 7);
    format::set_size(&mut tiny, 9);
    assert_eq!(tiny, [0; 4]);
}

#[test]
fn pristine_formats() {
    for f in FORMATS {
        let partition = format::partition_start(&f.mbr()).expect("Partition");
        let v = Volume::parse(&f.volume(), partition).expect("Aufteilung");
        assert_eq!(
            v.kind,
            if f.fat32 {
                FatKind::Fat32
            } else {
                FatKind::Fat16
            }
        );
        assert_eq!(v.fat_start, f.fat_start());
        assert_eq!(v.fat_sectors, f.fat_sectors());
        assert_eq!(v.clusters, f.clusters);
        assert_eq!(v.data_start, f.data_start());
        assert_eq!(v.sectors_per_cluster, f.sectors_per_cluster);
        assert_eq!(v.root_cluster, if f.fat32 { 2 } else { 0 });
        assert_eq!(
            v.root_sectors,
            f.data_start() - f.fat_start() - 2 * f.fat_sectors()
        );
        assert_eq!(v.entries_per_sector(), f.entries());
        assert_eq!(v.cluster_bytes(), f.cluster_bytes());
        assert_eq!(v.super_bytes(), f.entries() * f.cluster_bytes());
        assert_eq!(v.root_start(), f.fat_start() + 2 * f.fat_sectors());
        assert_eq!(v.end(), f.clusters + 2);
        for i in [0, 1, v.fat_sectors - 1] {
            assert_eq!(v.fat_sector(i), f.fat_start() + i);
        }
        for cluster in [2, 3, f.clusters + 1] {
            assert_eq!(
                v.fat_position(cluster),
                (cluster / f.entries(), cluster % f.entries())
            );
            for sector in [0, f.sectors_per_cluster - 1] {
                assert_eq!(
                    v.cluster_sector(cluster, sector),
                    f.cluster_sector(cluster) + sector
                );
            }
        }
        for offset in [
            0,
            1,
            511,
            512,
            f.cluster_bytes() - 1,
            f.cluster_bytes(),
            100_000,
        ] {
            assert_eq!(v.byte_in_cluster(offset), offset & (f.cluster_bytes() - 1));
            assert_eq!(
                v.sector_in_cluster(offset),
                (offset & (f.cluster_bytes() - 1)) / 512
            );
        }
    }
    assert_eq!(format::round_up(0, 512), 0);
    assert_eq!(format::round_up(1, 512), 512);
    assert_eq!(format::round_up(512, 512), 512);
    assert_eq!(format::round_up(513, 512), 1024);
    assert_eq!(format::round_up(7, 4), 8);
    assert_eq!(format::round_up(8, 4), 8);
}
