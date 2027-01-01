// SPDX-License-Identifier: GPL-3.0-or-later
// Dateisystem des C-Originals mit einer Karte, die in Rust simuliert wird (src/fat.rs). Dateien heissen hier nach
// Nummern: 0 bis 2 offene Dateien, 3 aktueller Ordner, 4 freier Bereich (FREESPAC.E). Kein portierter Code.
#include "io/asyncfatfs/asyncfatfs.c"

typedef struct {
    bool (*poll)(void *ctx);
    // 0 nichts, 1 gelesen, 2 geschrieben; Sektor und Erfolg in den Zeigern
    int (*completion)(void *ctx, uint32_t *sector, bool *ok);
    void (*block)(void *ctx, uint8_t *to);
    bool (*read)(void *ctx, uint32_t sector);
    int (*begin)(void *ctx, uint32_t sector, uint32_t count);
    int (*write)(void *ctx, uint32_t sector, const uint8_t *data);
} bfCard_t;

static bfCard_t card;
static void *ctx;
static uint8_t *buffer;
static sdcard_operationCompleteCallback_c complete;
static uint16_t year;
static uint8_t month, day, hours, minutes, seconds;

bool rtcGetDateTime(dateTime_t *dt)
{
    memset(dt, 0, sizeof(*dt));
    dt->year = year;
    dt->month = month;
    dt->day = day;
    dt->hours = hours;
    dt->minutes = minutes;
    dt->seconds = seconds;
    return year != 0;
}
void dateTimeUTCToLocal(dateTime_t *utc, dateTime_t *local) { *local = *utc; }

bool sdcard_poll(void)
{
    const bool ready = card.poll(ctx);
    uint32_t sector;
    bool ok;
    const int kind = card.completion(ctx, &sector, &ok);
    if (kind) {
        if (kind == 1 && ok) {
            card.block(ctx, buffer);
        }
        complete(kind == 1 ? SDCARD_BLOCK_OPERATION_READ : SDCARD_BLOCK_OPERATION_WRITE, sector, ok ? buffer : NULL, 0);
    }
    return ready;
}
bool sdcard_readBlock(uint32_t sector, uint8_t *to, sdcard_operationCompleteCallback_c callback, uint32_t data)
{
    UNUSED(data);
    if (!card.read(ctx, sector)) {
        return false;
    }
    buffer = to;
    complete = callback;
    return true;
}
sdcardOperationStatus_e sdcard_beginWriteBlocks(uint32_t sector, uint32_t count) { return card.begin(ctx, sector, count); }
sdcardOperationStatus_e sdcard_writeBlock(uint32_t sector, uint8_t *from, sdcard_operationCompleteCallback_c callback, uint32_t data)
{
    UNUSED(data);
    const sdcardOperationStatus_e status = card.write(ctx, sector, from);
    if (status == SDCARD_OPERATION_IN_PROGRESS) {
        buffer = from;
        complete = callback;
    }
    return status;
}

void bf_fat_start(void *context, const bfCard_t *functions)
{
    card = *functions;
    ctx = context;
    memset(&afatfs, 0, sizeof(afatfs));
    afatfs_init();
}
void bf_fat_clock(uint16_t y, uint8_t mo, uint8_t d, uint8_t h, uint8_t mi, uint8_t s)
{
    year = y; month = mo; day = d; hours = h; minutes = mi; seconds = s;
}

static afatfsFile_t *file(int i) { return i < AFATFS_MAX_OPEN_FILES ? &afatfs.openFiles[i] : i == 3 ? &afatfs.currentDirectory : &afatfs.freeFile; }

// Ergebnis des Öffnens je Datei: 0 offen, 1 gelungen, 2 misslungen. C meldet einen Fehlschlag ohne Datei, darum
// gilt er für die Datei, die gerade bearbeitet wurde.
static uint8_t opened[5];
static void onOpen(afatfsFilePtr_t f)
{
    if (f) {
        opened[f - afatfs.openFiles] = 1;
        return;
    }
    for (int i = 0; i < AFATFS_MAX_OPEN_FILES; i++) {
        if (opened[i] == 0 && afatfs.openFiles[i].type == AFATFS_FILE_TYPE_NONE) {
            opened[i] = 2;
        }
    }
}
int bf_fat_opened(int i) { return opened[i]; }
static int freeSlot(void)
{
    afatfsFilePtr_t f = afatfs_allocateFileHandle();
    if (!f) {
        return -1;
    }
    opened[f - afatfs.openFiles] = 0;
    return f - afatfs.openFiles;
}
int bf_fat_open(const char *name, const char *mode) { const int i = freeSlot(); if (i >= 0) { afatfs_fopen(name, mode, onOpen); } return i; }
int bf_fat_mkdir(const char *name) { const int i = freeSlot(); if (i >= 0) { afatfs_mkdir(name, onOpen); } return i; }
bool bf_fat_chdir(int i) { return afatfs_chdir(i < 0 ? NULL : file(i)); }
bool bf_fat_close(int i) { return afatfs_fclose(file(i), NULL); }
bool bf_fat_unlink(int i) { return afatfs_funlink(file(i), NULL); }
bool bf_fat_truncate(int i) { return afatfs_ftruncate(file(i), NULL); }
uint32_t bf_fat_write(int i, const uint8_t *d, uint32_t n) { return afatfs_fwrite(file(i), d, n); }
uint32_t bf_fat_read(int i, uint8_t *d, uint32_t n) { return afatfs_fread(file(i), d, n); }
void bf_fat_put(int i, uint8_t c) { afatfs_fputc(file(i), c); }
bool bf_fat_eof(int i) { return afatfs_feof(file(i)); }
int bf_fat_seek(int i, int32_t o, int whence) { return afatfs_fseek(file(i), o, whence); }
int64_t bf_fat_tell(int i) { uint32_t p; return afatfs_ftell(file(i), &p) ? (int64_t)p : -1; }
void bf_fat_find_first(int i, afatfsFinder_t *f) { afatfs_findFirst(file(i), f); }
void bf_fat_find_last(int i) { afatfs_findLast(file(i)); }
// Status; bei Erfolg steht der Eintrag in `entry`, `*some` ist 0 am Ende
int bf_fat_find_next(int i, afatfsFinder_t *f, uint8_t *entry, int *some)
{
    fatDirectoryEntry_t *e = NULL;
    const int status = afatfs_findNext(file(i), f, &e);
    *some = e != NULL;
    if (e) {
        memcpy(entry, e, sizeof(*e));
    }
    return status;
}

// Innere Funktionen
bool bf_fat_parse_mbr(const uint8_t *s) { return afatfs_parseMBR(s); }
bool bf_fat_parse_volume(const uint8_t *s) { return afatfs_parseVolumeID(s); }
int bf_fat_sector(uint32_t sector, uint8_t flags, uint32_t erase, int *index)
{
    uint8_t *p = NULL;
    const int status = afatfs_cacheSector(sector, &p, flags, erase);
    *index = p ? (p - afatfs.cache) / AFATFS_SECTOR_SIZE : -1;
    return status;
}
void bf_fat_sector_release(int i) { afatfs.cacheDescriptor[i].locked = 0; afatfs.cacheDescriptor[i].retainCount = 0; }
uint8_t *bf_fat_data(int i) { return afatfs_cacheSectorGetMemory(i); }
bool bf_fat_poll_card(void) { return sdcard_poll(); }
int bf_fat_next_cluster(uint32_t c, uint32_t *next) { return afatfs_FATGetNextCluster(0, c, next); }
int bf_fat_set_next(uint32_t c, uint32_t next) { return afatfs_FATSetNextCluster(c, next); }
int bf_fat_find_cluster(int condition, uint32_t *c, uint32_t limit) { return afatfs_findClusterWithCondition(condition, c, limit); }
int bf_fat_fill(int pattern, uint32_t *start, uint32_t end) { return afatfs_FATFillWithPattern(pattern, start, end); }
int bf_fat_save_entry(int i, int mode) { return afatfs_saveDirectoryEntry(file(i), mode); }
int bf_fat_append(int i) { return afatfs_appendFreeCluster(file(i)); }
bool bf_fat_at_end(int i) { return afatfs_isEndOfAllocatedFile(file(i)); }
uint32_t bf_fat_cursor_sector(int i) { return afatfs_fileGetCursorPhysicalSector(file(i)); }
int bf_fat_file_next(int i, uint32_t c, uint32_t *next) { return afatfs_fileGetNextCluster(file(i), c, next); }
bool bf_fat_seek_atomic(int i, int32_t o) { return afatfs_fseekAtomic(file(i), o); }
void bf_fat_unlock(int i) { afatfs_fileUnlockCacheSector(file(i)); }
int bf_fat_extend(int i, int parent) { return afatfs_extendSubdirectory(file(i), parent < 0 ? NULL : file(parent), NULL); }
int bf_fat_allocate_entry(int i, afatfsFinder_t *f)
{
    fatDirectoryEntry_t *e = NULL;
    return afatfs_allocateDirectoryEntry(file(i), &e, f);
}
void bf_fat_continue(int i) { afatfs_fileOperationContinue(file(i)); }

// Nur für den Aufbau einzelner Fälle
void bf_fat_set_file(int i, int type, uint8_t mode, uint32_t first, uint32_t size, uint32_t entrySector, int entryIndex)
{
    afatfsFile_t *f = file(i);
    afatfs_initFileHandle(f);
    f->type = type;
    f->mode = mode;
    f->firstCluster = first;
    f->cursorCluster = first;
    f->logicalSize = size;
    f->physicalSize = roundUpTo(size, afatfs_clusterSize());
    f->directoryEntryPos.sectorNumberPhysical = entrySector;
    f->directoryEntryPos.entryIndex = entryIndex;
}

// Der ganze Zustand, Feld für Feld mit Namen
void bf_fat_dump(void (*emit)(void *to, const char *name, int index, uint32_t value), void *to)
{
#define E(name, value) emit(to, name, i, (uint32_t)(value))
    int i = 0;
    E("state", afatfs.filesystemState);
    E("error", afatfs.lastError);
    E("full", afatfs.filesystemFull);
    E("partition", afatfs.partitionStartSector);
    E("volume.kind", afatfs.filesystemType);
    E("volume.fat_start", afatfs.fatStartSector);
    E("volume.fat_sectors", afatfs.fatSectors);
    E("volume.clusters", afatfs.numClusters);
    E("volume.data_start", afatfs.clusterStartSector);
    E("volume.sectors_per_cluster", afatfs.sectorsPerCluster);
    E("volume.root_cluster", afatfs.rootDirectoryCluster);
    E("volume.root_sectors", afatfs.rootDirectorySectors);
    E("last_allocated", afatfs.lastClusterAllocated);
    E("timer", afatfs.cacheTimer);
    E("dirty", afatfs.cacheDirtyEntries);
    E("flushing", afatfs.cacheFlushInProgress);
    for (i = 0; i < AFATFS_NUM_CACHE_SECTORS; i++) {
        const afatfsCacheBlockDescriptor_t *d = &afatfs.cacheDescriptor[i];
        E("cache.sector", d->sectorIndex);
        E("cache.written", d->writeTimestamp);
        E("cache.used", d->accessTimestamp);
        E("cache.erase", d->consecutiveEraseBlockCount);
        E("cache.state", d->state);
        E("cache.locked", d->locked);
        E("cache.retain", d->retainCount);
        E("cache.discardable", d->discardable);
    }
    for (i = 0; i < 5; i++) {
        const afatfsFile_t *f = file(i);
        E("file.kind", f->type);
        if (f->type == AFATFS_FILE_TYPE_NONE) {
            continue; // der Rest eines geschlossenen Griffs bedeutet nichts
        }
        E("file.cursor", f->cursorOffset);
        E("file.size", f->logicalSize);
        E("file.allocated", f->physicalSize);
        E("file.cluster", f->cursorCluster);
        E("file.previous", f->cursorPreviousCluster);
        E("file.mode", f->mode);
        E("file.attrib", f->attrib);
        E("file.locked", f->writeLockedCacheIndex);
        E("file.retained", f->readRetainCacheIndex);
        E("file.entry_sector", f->directoryEntryPos.sectorNumberPhysical);
        E("file.entry_index", f->directoryEntryPos.entryIndex);
        E("file.first", f->firstCluster);
        E("file.op", f->operation.operation);
    }
#undef E
}
void bf_fat_name(const char *name, uint8_t *to) { fat_convertFilenameToFATStyle(name, to); }
