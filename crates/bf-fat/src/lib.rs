// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/io/asyncfatfs/asyncfatfs.c
//! Dateisystem FAT16/FAT32 für die Speicherkarte. Kein Aufruf wartet: Was nicht sofort geht, läuft mit
//! [`Fs::poll`] weiter.
//!
//! Ein Supercluster sind alle Cluster, deren Einträge in einem Sektor der FAT liegen. Beim Start belegt das
//! Dateisystem den grössten freien Bereich mit der Datei `FREESPAC.E`, die nur aus ganzen Superclustern besteht. Eine
//! fortlaufend geschriebene Datei (Modus `as`) bekommt daraus vorne je einen Supercluster, ohne in der FAT zu suchen.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod cache;
pub mod cursor;
pub mod dir;
pub mod format;
pub mod init;
pub mod open;
pub mod space;
pub mod table;

pub use bf_hal_api::sdcard::{Card, CardStatus, Completion, BLOCK};
use format::Volume;

/// C: `AFATFS_NUM_CACHE_SECTORS`
pub const CACHE: usize = 11;
/// C: `AFATFS_MAX_OPEN_FILES`
pub const OPEN: usize = 3;
/// Nummer des aktuellen Ordners in [`Fs::files`]. C: `afatfs.currentDirectory`
pub const CWD: usize = 3;
/// Nummer des freien Bereichs in [`Fs::files`]. C: `afatfs.freeFile`
pub const FREE: usize = 4;

/// C: `AFATFS_FILE_MODE_…`
pub mod mode {
    pub const READ: u8 = 1;
    pub const WRITE: u8 = 2;
    pub const APPEND: u8 = 4;
    pub const CONTIGUOUS: u8 = 8;
    pub const CREATE: u8 = 16;
    pub const RETAIN_DIRECTORY: u8 = 32;
}

/// C: `AFATFS_CACHE_…`
pub mod want {
    pub const READ: u8 = 1;
    pub const WRITE: u8 = 2;
    pub const LOCK: u8 = 4;
    pub const DISCARDABLE: u8 = 8;
    pub const RETAIN: u8 = 16;
}

/// Warum ein Schritt nicht fertig ist. C: `AFATFS_OPERATION_IN_PROGRESS`, `AFATFS_OPERATION_FAILURE`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Später nochmals aufrufen
    Busy,
    Failed,
}
/// C: `afatfsOperationStatus_e`, `Ok` ist `AFATFS_OPERATION_SUCCESS`
pub type Step<T = ()> = Result<T, Wait>;

/// C: `afatfsFilesystemState_e`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Unknown,
    Fatal,
    Initialization,
    Ready,
}

/// C: `afatfsError_e`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Error {
    #[default]
    None,
    Generic,
    BadMbr,
    BadFilesystemHeader,
}

/// C: `afatfsCacheBlockState_e`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Block {
    #[default]
    Empty,
    InSync,
    Reading,
    Writing,
    Dirty,
}

/// C: `afatfsCacheBlockDescriptor_t`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    /// C: `sectorIndex`
    pub sector: u32,
    /// C: `writeTimestamp`
    pub written: u32,
    /// C: `accessTimestamp`
    pub used: u32,
    /// C: `consecutiveEraseBlockCount`
    pub erase: u16,
    pub state: Block,
    pub locked: bool,
    /// C: `retainCount`, 6 Bits
    pub retain: u8,
    pub discardable: bool,
}

/// C: `afatfsFileType_e`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Griff ist frei
    #[default]
    None,
    Normal,
    /// Stammordner bei FAT16, liegt ausserhalb der Cluster
    Fat16Root,
    Directory,
}

/// Stelle eines Eintrags in einem Ordner. C: `afatfsDirEntryPointer_t`, `afatfsFinder_t`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntryPos {
    /// C: `sectorNumberPhysical`; 0: kein Eintrag (Stammordner)
    pub sector: u32,
    /// C: `entryIndex`; -1: vor dem ersten
    pub index: i16,
}

/// C: `afatfsAppendFreeCluster_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppendCluster {
    pub previous: u32,
    pub search: u32,
    pub phase: AppendPhase,
}
/// C: `afatfsAppendFreeClusterPhase_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppendPhase {
    FindFreeSpace,
    /// C: `…_UPDATE_FAT1`: neuen Cluster als Ende eintragen
    Terminate,
    /// C: `…_UPDATE_FAT2`: vorherigen Cluster auf den neuen zeigen lassen
    Link,
    UpdateDirectory,
    Complete,
    Failure,
}

/// C: `afatfsAppendSupercluster_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppendSuper {
    pub previous: u32,
    /// C: `fatRewriteStartCluster`, `fatRewriteEndCluster`
    pub start: u32,
    pub end: u32,
    pub phase: SuperPhase,
}
/// C: `afatfsAppendSuperclusterPhase_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuperPhase {
    Init,
    UpdateFreeDirectory,
    UpdateFat,
    UpdateDirectory,
}

/// C: `afatfsExtendSubdirectory_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extend {
    pub append: AppendCluster,
    pub phase: ExtendPhase,
    /// C: `parentDirectoryCluster`
    pub parent: u32,
}
/// C: `afatfsExtendSubdirectoryPhase_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtendPhase {
    AddCluster,
    WriteSectors,
    Success,
    Failure,
}

/// C: `afatfsTruncateFile_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Truncate {
    pub start: u32,
    pub current: u32,
    /// Fortlaufende Datei: einer hinter dem letzten Cluster, sonst 0
    pub end: u32,
    pub phase: TruncatePhase,
}
/// C: `afatfsTruncateFilePhase_e`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TruncatePhase {
    UpdateDirectory,
    EraseChain,
    EraseContiguous,
    PrependToFree,
    Success,
}

/// C: `AFATFS_CREATEFILE_PHASE_…`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreatePhase {
    Initial,
    FindFile,
    CreateNew,
    Success,
    Failure,
}

/// Was an einer Datei gerade läuft. C: `afatfsFileOperation_t`. `opening`: Danach gilt die Datei als geöffnet (in C
/// der Rückruf von `afatfs_fopen`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Op {
    #[default]
    None,
    Create {
        phase: CreatePhase,
        name: [u8; 11],
    },
    Seek {
        offset: u32,
        opening: bool,
    },
    Close,
    Truncate {
        state: Truncate,
        opening: bool,
    },
    Unlink(Truncate),
    AppendSuper(AppendSuper),
    /// Eine fortlaufende Datei benutzt den freien Bereich
    Locked,
    AppendCluster(AppendCluster),
    Extend(Extend),
}

/// Ergebnis des Öffnens. C: Rückruf mit oder ohne Datei
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Opened {
    #[default]
    Pending,
    Yes,
    No,
}

/// Eine Datei oder ein Ordner. C: `afatfsFile_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File {
    pub kind: Kind,
    pub opened: Opened,
    /// C: `cursorOffset`
    pub cursor: u32,
    /// Länge für den Benutzer; nach dem Anhängen erst mit `update_size` richtig. C: `logicalSize`
    pub size: u32,
    /// Belegter Platz, geschätzt. C: `physicalSize`
    pub allocated: u32,
    /// Cluster des Zeigers, 0 am Ende. C: `cursorCluster`
    pub cluster: u32,
    /// C: `cursorPreviousCluster`
    pub previous: u32,
    pub mode: u8,
    pub attrib: u8,
    /// Zum Schreiben gesperrter Platz im Zwischenspeicher. C: `writeLockedCacheIndex`
    pub locked: Option<u8>,
    /// Zum Lesen gehaltener Platz. C: `readRetainCacheIndex`
    pub retained: Option<u8>,
    /// C: `directoryEntryPos`
    pub entry: EntryPos,
    /// C: `firstCluster`
    pub first: u32,
    pub op: Op,
}

impl File {
    /// C: `afatfs_initFileHandle`
    pub const EMPTY: Self = Self {
        kind: Kind::None,
        opened: Opened::Pending,
        cursor: 0,
        size: 0,
        allocated: 0,
        cluster: 0,
        previous: 0,
        mode: 0,
        attrib: 0,
        locked: None,
        retained: None,
        entry: EntryPos {
            sector: 0,
            index: 0,
        },
        first: 0,
        op: Op::None,
    };

    /// C: `afatfs_fileIsBusy`
    pub fn is_busy(&self) -> bool {
        self.op != Op::None
    }
}

/// C: `afatfsInitializationPhase_e`, dazu der Zustand aus `initState`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Init {
    ReadMbr,
    ReadVolume,
    CreateFree,
    CreatingFree,
    Search(FreeSearch),
    /// C: `freeSpaceFAT`
    UpdateFat {
        start: u32,
        end: u32,
    },
    SaveEntry,
    Done,
}

/// C: `afatfsFreeSpaceSearch_t`
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FreeSearch {
    /// C: `candidateStart`, `candidateEnd`
    pub start: u32,
    pub end: u32,
    /// C: `bestGapStart`, `bestGapLength`
    pub best_start: u32,
    pub best_length: u32,
    /// C: Phase `GROW_HOLE`
    pub growing: bool,
}

/// Das Dateisystem. C: `afatfs_t`
pub struct Fs<C: Card> {
    pub card: C,
    pub state: State,
    pub init: Init,
    pub error: Error,
    /// C: `filesystemFull`
    pub full: bool,
    /// C: `partitionStartSector`
    pub partition: u32,
    pub volume: Volume,
    /// C: `lastClusterAllocated`
    pub last_allocated: u32,
    pub data: [[u8; BLOCK]; CACHE],
    /// C: `cacheDescriptor`
    pub cache: [Slot; CACHE],
    /// C: `cacheTimer`
    pub timer: u32,
    /// C: `cacheDirtyEntries`
    pub dirty: u32,
    /// C: `cacheFlushInProgress`
    pub flushing: bool,
    /// 0 bis 2 offene Dateien, dann [`CWD`] und [`FREE`]
    pub files: [File; OPEN + 2],
    /// Datum und Zeit für neue Dateien, siehe [`format::date`] und [`format::time`]
    pub stamp: (u16, u16),
}

impl<C: Card> Fs<C> {
    /// C: `afatfs_init`
    pub fn new(card: C) -> Self {
        Self {
            card,
            state: State::Initialization,
            init: Init::ReadMbr,
            error: Error::None,
            full: false,
            partition: 0,
            volume: Volume::NONE,
            last_allocated: format::FIRST_CLUSTER,
            data: [[0; BLOCK]; CACHE],
            cache: [Slot::default(); CACHE],
            timer: 0,
            dirty: 0,
            flushing: false,
            files: [File::EMPTY; OPEN + 2],
            stamp: format::DEFAULT_STAMP,
        }
    }

    /// Prüft, was immer gelten muss. Sonst ist das Dateisystem nicht mehr benutzbar. C: `afatfs_assert`
    pub fn ensure(&mut self, condition: bool) -> bool {
        if !condition {
            if self.error == Error::None {
                self.error = Error::Generic;
            }
            self.state = State::Fatal;
        }
        condition
    }
}
