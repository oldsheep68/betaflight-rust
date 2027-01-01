// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/asyncfatfs/fat_standard.c und fat_standard.h
//! Aufbau von FAT16 und FAT32.

/// C: `FAT_SMALLEST_LEGAL_CLUSTER_NUMBER`
pub const FIRST_CLUSTER: u32 = 2;
/// 1. Dezember 2015, 0 Uhr. C: `AFATFS_DEFAULT_FILE_DATE`, `AFATFS_DEFAULT_FILE_TIME`
pub const DEFAULT_STAMP: (u16, u16) = (1 | 12 << 5 | (2015 - 1980) << 9, 0);

/// C: `fatFilesystemType_e`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FatKind {
    #[default]
    Invalid,
    /// Zu kleine Karte, nicht unterstützt
    Fat12,
    Fat16,
    Fat32,
}

/// Aufteilung der Partition, alle Sektoren ab dem Anfang der Karte. C: Felder von `afatfs_t`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Volume {
    pub kind: FatKind,
    /// C: `fatStartSector`
    pub fat_start: u32,
    /// Grösse einer FAT. C: `fatSectors`
    pub fat_sectors: u32,
    /// Anzahl; der letzte Cluster ist `clusters + 1`. 0, solange nichts gelesen ist. C: `numClusters`
    pub clusters: u32,
    /// C: `clusterStartSector`
    pub data_start: u32,
    pub sectors_per_cluster: u32,
    /// 0 bei FAT16. C: `rootDirectoryCluster`
    pub root_cluster: u32,
    /// 0 bei FAT32. C: `rootDirectorySectors`
    pub root_sectors: u32,
}

impl Volume {
    pub const NONE: Self = Self {
        kind: FatKind::Invalid,
        fat_start: 0,
        fat_sectors: 0,
        clusters: 0,
        data_start: 0,
        sectors_per_cluster: 0,
        root_cluster: 0,
        root_sectors: 0,
    };
}

/// Einträge je Sektor eines Ordners. C: src/main/io/asyncfatfs/asyncfatfs.c:82 `AFATFS_FILES_PER_DIRECTORY_SECTOR`
pub const ENTRIES: i16 = 16;

/// Dateiattribute. C: src/main/io/asyncfatfs/fat_standard.h:43 `FAT_FILE_ATTRIBUTE_…`
pub mod attrib {
    /// C: `FAT_FILE_ATTRIBUTE_READ_ONLY`
    pub const READ_ONLY: u8 = 1;
    /// C: `FAT_FILE_ATTRIBUTE_SYSTEM`
    pub const SYSTEM: u8 = 4;
    /// C: `FAT_FILE_ATTRIBUTE_VOLUME_ID`
    pub const VOLUME_ID: u8 = 8;
    /// C: `FAT_FILE_ATTRIBUTE_DIRECTORY`
    pub const DIRECTORY: u8 = 0x10;
    /// C: `FAT_FILE_ATTRIBUTE_ARCHIVE`
    pub const ARCHIVE: u8 = 0x20;
}

/// Partitionarten mit FAT. C: src/main/io/asyncfatfs/fat_standard.h:26 `MBR_PARTITION_TYPE_FAT16` bis `…_FAT16_LBA`
const PARTITION_TYPES: [u8; 4] = [0x06, 0x0B, 0x0C, 0x0E];
/// C: src/main/io/asyncfatfs/asyncfatfs.c:68 `AFATFS_SECTOR_SIZE`
const SECTOR_SIZE: u32 = 512;
/// C: src/main/io/asyncfatfs/asyncfatfs.c:69 `AFATFS_NUM_FATS`
const NUM_FATS: u32 = 2;
/// C: src/main/io/asyncfatfs/fat_standard.h:35 `FAT_DIRECTORY_ENTRY_SIZE`
const ENTRY_BYTES: u32 = 32;
/// C: src/main/io/asyncfatfs/fat_standard.h:40 `FAT12_MAX_CLUSTERS`
const FAT12_MAX_CLUSTERS: u32 = 4084;
/// C: src/main/io/asyncfatfs/fat_standard.h:41 `FAT16_MAX_CLUSTERS`
const FAT16_MAX_CLUSTERS: u32 = 65524;
/// C: src/main/io/asyncfatfs/fat_standard.h:51 `FAT_DELETED_FILE_MARKER`
const DELETED: u8 = 0xE5;

/// Anfang der ersten FAT-Partition. C: src/main/io/asyncfatfs/asyncfatfs.c:1020 `afatfs_parseMBR`
pub fn partition_start(sector: &[u8; 512]) -> Option<u32> {
    // Signatur am Ende des Sektors
    if sector[510] != 0x55 || sector[511] != 0xAA {
        return None;
    }
    for part in sector[446..510].chunks_exact(16) {
        let start = u32::from_le_bytes([part[8], part[9], part[10], part[11]]);
        if start > 0 && PARTITION_TYPES.contains(&part[4]) {
            return Some(start);
        }
    }
    None
}

/// C: src/main/io/asyncfatfs/asyncfatfs.c:533 `roundUpTo`
pub fn round_up(value: u32, rounding: u32) -> u32 {
    // C rechnet bei `rounding == 0` undefiniert; hier bleibt `value` dann unverändert.
    let remainder = value.checked_rem(rounding).unwrap_or(0);
    if remainder > 0 {
        value.wrapping_add(rounding - remainder)
    } else {
        value
    }
}

/// C: src/main/io/asyncfatfs/asyncfatfs.c:544 `isPowerOfTwo`
fn is_power_of_two(x: u32) -> bool {
    x != 0 && (x & x.wrapping_neg()) == x
}

/// Liest `N` Bytes little-endian; liegt der Bereich ausserhalb der Slice, ergibt das Lesen 0.
fn read_array<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    let end = at.checked_add(N)?;
    bytes.get(at..end)?.try_into().ok()
}

/// Liest ein Wort little-endian, ausserhalb der Slice 0.
fn read16(bytes: &[u8], at: usize) -> u16 {
    read_array(bytes, at).map_or(0, u16::from_le_bytes)
}

/// Liest ein Doppelwort little-endian, ausserhalb der Slice 0.
fn read32(bytes: &[u8], at: usize) -> u32 {
    read_array(bytes, at).map_or(0, u32::from_le_bytes)
}

/// Schreibt `N` Bytes; liegt der Bereich ausserhalb der Slice, geschieht nichts.
fn write_array<const N: usize>(bytes: &mut [u8], at: usize, value: [u8; N]) {
    let Some(end) = at.checked_add(N) else {
        return;
    };
    let Some(to) = bytes.get_mut(at..end) else {
        return;
    };
    to.copy_from_slice(&value);
}

/// Schreibt ein Wort little-endian, ausserhalb der Slice nichts.
fn write16(bytes: &mut [u8], at: usize, value: u16) {
    write_array(bytes, at, value.to_le_bytes());
}

/// Schreibt ein Doppelwort little-endian, ausserhalb der Slice nichts.
fn write32(bytes: &mut [u8], at: usize, value: u32) {
    write_array(bytes, at, value.to_le_bytes());
}

impl Volume {
    /// `None`: kein FAT16 oder FAT32. C: src/main/io/asyncfatfs/asyncfatfs.c:1047 `afatfs_parseVolumeID`
    pub fn parse(sector: &[u8; 512], partition: u32) -> Option<Volume> {
        let bytes_per_sector = read16(sector, 11);
        if bytes_per_sector != SECTOR_SIZE as u16
            || u32::from(sector[16]) != NUM_FATS
            || sector[510] != 0x55
            || sector[511] != 0xAA
        {
            return None;
        }
        let sectors_per_cluster = u32::from(sector[13]);
        if !(1..=128).contains(&sectors_per_cluster) || !is_power_of_two(sectors_per_cluster) {
            return None;
        }
        let reserved = u32::from(read16(sector, 14));
        let fat_start = partition.wrapping_add(reserved);
        let fat_sectors = match read16(sector, 22) {
            0 => read32(sector, 36),
            n => u32::from(n),
        };
        // Bei FAT32 ist die Eintragszahl im Stammordner immer 0, bei FAT16 ungleich 0
        let root_sectors = u32::from(read16(sector, 17))
            .wrapping_mul(ENTRY_BYTES)
            .wrapping_add(u32::from(bytes_per_sector).wrapping_sub(1))
            / u32::from(bytes_per_sector);
        let total = match read16(sector, 19) {
            0 => read32(sector, 32),
            n => u32::from(n),
        };
        let data_sectors = total.wrapping_sub(
            reserved
                .wrapping_add(NUM_FATS.wrapping_mul(fat_sectors))
                .wrapping_add(root_sectors),
        );
        let clusters = data_sectors / sectors_per_cluster;
        let kind = if clusters <= FAT12_MAX_CLUSTERS {
            // FAT12 wird nicht unterstützt; C bricht hier mit `false` ab.
            return None;
        } else if clusters <= FAT16_MAX_CLUSTERS {
            FatKind::Fat16
        } else {
            FatKind::Fat32
        };
        let root_cluster = if kind == FatKind::Fat32 {
            read32(sector, 44)
        } else {
            // FAT16 legt den Stammordner nicht in Clustern ab
            0
        };
        let data_start = fat_start
            .wrapping_add(NUM_FATS.wrapping_mul(fat_sectors))
            .wrapping_add(root_sectors);
        Some(Self {
            kind,
            fat_start,
            fat_sectors,
            clusters,
            data_start,
            sectors_per_cluster,
            root_cluster,
            root_sectors,
        })
    }

    /// 256 bei FAT16, sonst 128. C: src/main/io/asyncfatfs/asyncfatfs.c:581 `afatfs_fatEntriesPerSector`
    pub fn entries_per_sector(&self) -> u32 {
        if self.kind == FatKind::Fat16 {
            SECTOR_SIZE / 2
        } else {
            SECTOR_SIZE / 4
        }
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:590 `afatfs_clusterSize`
    pub fn cluster_bytes(&self) -> u32 {
        self.sectors_per_cluster.wrapping_mul(SECTOR_SIZE)
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:1672 `afatfs_superClusterSize`
    pub fn super_bytes(&self) -> u32 {
        self.entries_per_sector().wrapping_mul(self.cluster_bytes())
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:598 `afatfs_byteIndexInCluster`
    pub fn byte_in_cluster(&self, offset: u32) -> u32 {
        // C: `byteInClusterMask` = Sektorgröße * Sektoren je Cluster - 1
        self.cluster_bytes().wrapping_sub(1) & offset
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:606 `afatfs_sectorIndexInCluster`
    pub fn sector_in_cluster(&self, offset: u32) -> u32 {
        self.byte_in_cluster(offset) / SECTOR_SIZE
    }

    /// Sektor der FAT und Eintrag darin. C: src/main/io/asyncfatfs/asyncfatfs.c:1103 `afatfs_getFATPositionForCluster`
    pub fn fat_position(&self, cluster: u32) -> (u32, u32) {
        let entries = self.entries_per_sector();
        let sector = if self.kind == FatKind::Fat16 {
            cluster / entries
        } else {
            // C: fat32_decodeClusterNumber(cluster) / entriesPerFATSector
            (cluster & 0x0FFF_FFFF) / entries
        };
        (sector, cluster & (entries - 1))
    }

    /// Sektor auf der Karte, erste FAT. C: src/main/io/asyncfatfs/asyncfatfs.c:899 `afatfs_fatSectorToPhysical(0, …)`
    pub fn fat_sector(&self, index: u32) -> u32 {
        self.fat_start.wrapping_add(index)
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:904 `afatfs_fileClusterToPhysical`
    pub fn cluster_sector(&self, cluster: u32, sector: u32) -> u32 {
        self.data_start
            .wrapping_add(
                cluster
                    .wrapping_sub(FIRST_CLUSTER)
                    .wrapping_mul(self.sectors_per_cluster),
            )
            .wrapping_add(sector)
    }

    /// Erster Sektor des Stammordners bei FAT16: fat_start + 2 * fat_sectors.
    /// C: src/main/io/asyncfatfs/asyncfatfs.c:912
    pub fn root_start(&self) -> u32 {
        self.fat_start
            .wrapping_add(NUM_FATS.wrapping_mul(self.fat_sectors))
    }

    /// Einer hinter dem letzten Cluster: clusters + 2.
    /// C: `afatfs.numClusters + FAT_SMALLEST_LEGAL_CLUSTER_NUMBER`, asyncfatfs.c:1554
    pub fn end(&self) -> u32 {
        self.clusters.wrapping_add(FIRST_CLUSTER)
    }

    /// C: src/main/io/asyncfatfs/asyncfatfs.c:1118 `afatfs_FATIsEndOfChainMarker`
    pub fn is_end(&self, cluster: u32) -> bool {
        if self.kind == FatKind::Fat32 {
            // C: fat32_isEndOfChainMarker, fat_standard.c:33
            cluster >= 0x0FFF_FFF8
        } else {
            // C: fat16_isEndOfChainMarker nimmt ein uint16_t, die oberen Bits fallen weg
            cluster as u16 >= 0xFFF8
        }
    }

    /// Eintrag `index` eines Sektors der FAT, bei FAT32 ohne die oberen vier Bits.
    /// C: Lesen in src/main/io/asyncfatfs/asyncfatfs.c:1140 `afatfs_FATGetNextCluster`
    pub fn entry(&self, sector: &[u8; 512], index: u32) -> u32 {
        if self.kind == FatKind::Fat16 {
            u32::from(read16(sector, index.wrapping_mul(2) as usize))
        } else {
            // C: fat32_decodeClusterNumber(sector.fat32[…])
            read32(sector, index.wrapping_mul(4) as usize) & 0x0FFF_FFFF
        }
    }

    /// Schreibt alle 16 oder 32 Bits.
    /// C: src/main/io/asyncfatfs/asyncfatfs.c:1168 `afatfs_FATSetNextCluster`
    pub fn set_entry(&self, sector: &mut [u8; 512], index: u32, value: u32) {
        if self.kind == FatKind::Fat16 {
            write16(sector, index.wrapping_mul(2) as usize, value as u16);
        } else {
            write32(sector, index.wrapping_mul(4) as usize, value);
        }
    }
}

// Ordnereinträge zu 32 Bytes; C: `fatDirectoryEntry_t`, fat_standard.h:118
/// Name in FAT-Schreibweise. C: src/main/io/asyncfatfs/fat_standard.c:69 `fat_convertFilenameToFATStyle`
pub fn short_name(name: &str) -> [u8; 11] {
    let source = name.as_bytes();
    let mut fat = [b' '; 11];
    let mut at = 0;
    // Name: 8 Zeichen; '.' und Ende werden zu Leerzeichen, ohne weiterzurücken
    for to in fat.iter_mut().take(8) {
        match source.get(at) {
            None | Some(b'.') => {}
            Some(c) => {
                *to = c.to_ascii_uppercase();
                at += 1;
            }
        }
    }
    if source.get(at) == Some(&b'.') {
        at += 1;
    }
    // Endung: 3 Zeichen; nur das Ende wird zum Leerzeichen, ein '.' bleibt stehen
    for to in fat.iter_mut().skip(8) {
        if let Some(c) = source.get(at) {
            *to = c.to_ascii_uppercase();
            at += 1;
        }
    }
    fat
}

/// Neuer Ordnereintrag: Name, Attribut und beide Zeiten und Daten, der Rest ist 0.
/// C: src/main/io/asyncfatfs/asyncfatfs.c:2659 (Erzeugen in `afatfs_createFileContinue`)
pub fn new_entry(name: &[u8; 11], attrib: u8, stamp: (u16, u16)) -> [u8; 32] {
    let mut entry = [0; 32];
    entry[..11].copy_from_slice(name);
    entry[11] = attrib;
    entry[14..16].copy_from_slice(&stamp.1.to_le_bytes()); // Erstellzeit
    entry[16..18].copy_from_slice(&stamp.0.to_le_bytes()); // Erstelldatum
    entry[22..24].copy_from_slice(&stamp.1.to_le_bytes()); // Schreibzeit
    entry[24..26].copy_from_slice(&stamp.0.to_le_bytes()); // Schreibdatum
    entry
}

/// C: src/main/io/asyncfatfs/fat_standard.c:54 `fat_isDirectoryEntryTerminator`
pub fn is_terminator(entry: &[u8]) -> bool {
    entry.first().copied().unwrap_or(0) == 0
}

/// C: src/main/io/asyncfatfs/fat_standard.c:59 `fat_isDirectoryEntryEmpty`
pub fn is_deleted(entry: &[u8]) -> bool {
    entry.first().copied().unwrap_or(0) == DELETED
}

/// C: src/main/io/asyncfatfs/asyncfatfs.c:2583 (Lesen von `firstClusterHigh` und `firstClusterLow`)
pub fn first_cluster(entry: &[u8]) -> u32 {
    (u32::from(read16(entry, 20)) << 16) | u32::from(read16(entry, 26))
}

/// C: src/main/io/asyncfatfs/asyncfatfs.c:1521 (Schreiben von `firstClusterHigh` und `firstClusterLow`)
pub fn set_first_cluster(entry: &mut [u8], cluster: u32) {
    write16(entry, 20, (cluster >> 16) as u16);
    write16(entry, 26, cluster as u16);
}

/// C: src/main/io/asyncfatfs/asyncfatfs.c:2584 (Lesen von `fileSize`)
pub fn size(entry: &[u8]) -> u32 {
    read32(entry, 28)
}

/// C: src/main/io/asyncfatfs/asyncfatfs.c:1505 (Schreiben von `fileSize`)
pub fn set_size(entry: &mut [u8], size: u32) {
    write32(entry, 28, size);
}

/// C: src/main/io/asyncfatfs/fat_standard.h:53 `FAT_MAKE_DATE`
pub fn date(year: u16, month: u8, day: u8) -> u16 {
    (u32::from(day) | (u32::from(month) << 5) | (u32::from(year).wrapping_sub(1980) << 9)) as u16
}

/// C: src/main/io/asyncfatfs/fat_standard.h:54 `FAT_MAKE_TIME`
pub fn time(hours: u8, minutes: u8, seconds: u8) -> u16 {
    (u32::from(seconds / 2) | (u32::from(minutes) << 5) | (u32::from(hours) << 11)) as u16
}
