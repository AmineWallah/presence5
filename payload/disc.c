// Movie discs: what is in the drive, its title and the main feature's length.
//
// A Blu-ray's title is in BDMV/META/DL/bdmt_*.xml (<di:name>), and the main
// feature is normally its longest BDMV/PLAYLIST/*.mpls. The files are read
// from wherever the disc is mounted; when it isn't mounted where this process
// can see it, they are read straight off the drive (/dev/cd0), with a small
// UDF reader (Blu-rays are UDF 2.50, with a metadata partition).

#include <errno.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <dirent.h>
#include <sys/types.h>
#include <sys/stat.h>
#include <sys/param.h>
#include <sys/mount.h>
#ifndef HOST_TEST
#include <sys/sysctl.h>
#include <sys/user.h>
#endif

#include "disc.h"

#ifndef MNAMELEN
#define MNAMELEN 1024
#endif

#ifndef HOST_TEST
#include <ps5/kernel.h>
#endif

#define SECTOR 2048
#define MAX_FILE (256 * 1024)
#define MAX_DIR (2 * 1024 * 1024)
#define MAX_FEATURE (5 * 3600)  // longer playlists are decoys on some discs

const char* disc_device = "/dev/cd0";

// ---------------------------------------------------------------------------
// Small helpers

static uint16_t le16(const uint8_t* p) { return (uint16_t)(p[0] | (p[1] << 8)); }
static uint32_t le32(const uint8_t* p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}
static uint64_t le64(const uint8_t* p) { return (uint64_t)le32(p) | ((uint64_t)le32(p + 4) << 32); }
static uint32_t be32(const uint8_t* p) {
    return ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) | ((uint32_t)p[2] << 8) | p[3];
}
static uint16_t be16(const uint8_t* p) { return (uint16_t)((p[0] << 8) | p[1]); }

static void append(char* out, size_t size, const char* fmt, const char* a, long b) {
    size_t len = strlen(out);
    if (len < size) {
        snprintf(out + len, size - len, fmt, a, b);
    }
}

// Copies the text of the first <di:name> element into out.
static bool xml_name(const char* xml, char* out, size_t out_size) {
    const char* start = strstr(xml, "<di:name>");
    if (start == NULL) {
        return false;
    }
    start += strlen("<di:name>");
    const char* end = strstr(start, "</di:name>");
    if (end == NULL || end == start) {
        return false;
    }
    size_t len = (size_t)(end - start);
    if (len >= out_size) {
        len = out_size - 1;
    }
    for (size_t i = 0; i < len; i++) {
        char c = start[i];
        out[i] = (c == '\n' || c == '\r' || c == '\t') ? ' ' : c;
    }
    out[len] = '\0';
    return true;
}

#define MAX_ITEMS 200

typedef struct {
    char clip[6];      // "00800" for BDMV/STREAM/00800.m2ts
    uint32_t in, out;  // 45 kHz
} play_item;

// Length of one .mpls playlist in seconds: the sum of its play items. With
// items, also lists them (up to max).
static long mpls_parse(const uint8_t* buf, size_t n, play_item* items_out, int max, int* count) {
    if (count) {
        *count = 0;
    }
    if (n < 20 || memcmp(buf, "MPLS", 4) != 0) {
        return 0;
    }
    uint32_t pl = be32(buf + 8);  // PlayList() start
    if ((size_t)pl + 10 > n) {
        return 0;
    }
    uint16_t items = be16(buf + pl + 6);
    size_t pos = pl + 10;
    uint64_t ticks = 0;  // 45 kHz
    for (uint16_t i = 0; i < items; i++) {
        if (pos + 22 > n) {
            break;
        }
        uint16_t len = be16(buf + pos);
        uint32_t in = be32(buf + pos + 14);
        uint32_t out = be32(buf + pos + 18);
        if (out > in) {
            ticks += out - in;
        }
        if (items_out && count && *count < max) {
            play_item* it = &items_out[(*count)++];
            memcpy(it->clip, buf + pos + 2, 5);
            it->clip[5] = '\0';
            it->in = in;
            it->out = out;
        }
        pos += 2 + (size_t)len;
    }
    return (long)(ticks / 45000);
}

static bool ends_with(const char* s, const char* suffix) {
    size_t a = strlen(s), b = strlen(suffix);
    return a >= b && strcasecmp(s + a - b, suffix) == 0;
}

// ---------------------------------------------------------------------------
// Reading files: from a mounted disc, or straight off the drive

typedef struct {
    uint32_t len;
    uint32_t lbn;
    uint16_t part;
} long_ad;

typedef struct {
    // Mounted disc
    const char* root;
    // Raw UDF
    int fd;
    uint32_t block;
    int nparts;
    struct {
        bool meta;
        uint16_t number;     // partition number (physical) it lives on
        uint32_t start;      // sector of that physical partition
        // metadata partition: the metadata file's extents, in the physical partition
        int next;
        uint32_t ext_len[64];
        uint32_t ext_pos[64];
    } parts[4];
    long_ad root_icb;
} disc_t;

typedef void (*entry_fn)(disc_t* d, const char* name, long_ad icb, bool is_dir, void* ctx);

static bool read_sector(disc_t* d, uint32_t sector, uint8_t* buf, size_t count) {
    off_t off = (off_t)sector * SECTOR;
    size_t want = count * SECTOR;
    ssize_t got = pread(d->fd, buf, want, off);
    return got == (ssize_t)want;
}

// Sector of a logical block in a partition (by its index in the partition maps).
static bool udf_sector(disc_t* d, uint16_t part, uint32_t lbn, uint32_t* sector) {
    if (part >= d->nparts) {
        return false;
    }
    if (!d->parts[part].meta) {
        *sector = d->parts[part].start + lbn;
        return true;
    }
    uint64_t want = (uint64_t)lbn * d->block, at = 0;
    for (int i = 0; i < d->parts[part].next; i++) {
        uint32_t len = d->parts[part].ext_len[i];
        if (want < at + len) {
            *sector = d->parts[part].start + d->parts[part].ext_pos[i] + (uint32_t)((want - at) / d->block);
            return true;
        }
        at += len;
    }
    return false;
}

static bool read_block(disc_t* d, uint16_t part, uint32_t lbn, uint8_t* buf) {
    uint32_t sector;
    return udf_sector(d, part, lbn, &sector) && read_sector(d, sector, buf, 1);
}

// Reads a file's data (up to max bytes), given its File Entry. Returns the size read, or -1.
static long udf_read(disc_t* d, long_ad icb, uint8_t* out, size_t max) {
    uint8_t fe[SECTOR];
    if (!read_block(d, icb.part, icb.lbn, fe)) {
        return -1;
    }
    uint16_t tag = le16(fe);
    size_t ad_off, l_ad;
    if (tag == 261) {         // File Entry
        ad_off = 176 + le32(fe + 168);
        l_ad = le32(fe + 172);
    } else if (tag == 266) {  // Extended File Entry
        ad_off = 216 + le32(fe + 208);
        l_ad = le32(fe + 212);
    } else {
        return -1;
    }
    if (ad_off + l_ad > SECTOR) {
        return -1;
    }
    uint64_t size = le64(fe + 56);
    if (size > max) {
        size = max;
    }
    int ad_type = le16(fe + 34) & 7;
    if (ad_type == 3) {  // data embedded in the entry
        size_t n = l_ad < size ? l_ad : (size_t)size;
        memcpy(out, fe + ad_off, n);
        return (long)n;
    }
    size_t step = ad_type == 0 ? 8 : 16;
    if (ad_type != 0 && ad_type != 1) {
        return -1;
    }
    uint64_t done = 0;
    uint8_t blk[SECTOR];
    for (size_t p = ad_off; p + step <= ad_off + l_ad && done < size; p += step) {
        uint32_t len = le32(fe + p) & 0x3FFFFFFF;
        uint32_t kind = le32(fe + p) >> 30;
        uint32_t lbn = le32(fe + p + 4);
        uint16_t part = ad_type == 0 ? icb.part : le16(fe + p + 8);
        if (len == 0) {
            break;
        }
        if (kind == 3) {
            break;  // continuation of the descriptors elsewhere: rare for these small files
        }
        for (uint32_t off = 0; off < len && done < size; off += d->block, lbn++) {
            size_t n = len - off < d->block ? len - off : d->block;
            if (n > size - done) {
                n = (size_t)(size - done);
            }
            if (kind == 0) {
                if (!read_block(d, part, lbn, blk)) {
                    return -1;
                }
                memcpy(out + done, blk, n);
            } else {
                memset(out + done, 0, n);  // allocated but not recorded
            }
            done += n;
        }
    }
    return (long)done;
}

// File identifier (d-string) to ASCII.
static void udf_name(const uint8_t* id, size_t len, char* out, size_t out_size) {
    size_t o = 0;
    if (len == 0) {
        out[0] = '\0';
        return;
    }
    if (id[0] == 16) {
        for (size_t i = 1; i + 1 < len && o + 1 < out_size; i += 2) {
            out[o++] = id[i] == 0 ? (char)id[i + 1] : '?';
        }
    } else {
        for (size_t i = 1; i < len && o + 1 < out_size; i++) {
            out[o++] = (char)id[i];
        }
    }
    out[o] = '\0';
}

static bool udf_list(disc_t* d, long_ad dir, entry_fn fn, void* ctx) {
    uint8_t* buf = malloc(MAX_DIR);
    if (buf == NULL) {
        return false;
    }
    long n = udf_read(d, dir, buf, MAX_DIR);
    for (long p = 0; n > 0 && p + 38 <= n;) {
        uint8_t* f = buf + p;
        if (le16(f) != 257) {
            break;
        }
        uint8_t chars = f[18];
        uint8_t l_fi = f[19];
        uint16_t l_iu = le16(f + 36);
        long total = (38 + l_iu + l_fi + 3) & ~3L;
        if (p + total > n) {
            break;
        }
        if (!(chars & 0x08) && !(chars & 0x04)) {  // not the parent entry, not deleted
            char name[256];
            udf_name(f + 38 + l_iu, l_fi, name, sizeof(name));
            long_ad icb = {le32(f + 20) & 0x3FFFFFFF, le32(f + 24), le16(f + 28)};
            fn(d, name, icb, (chars & 0x02) != 0, ctx);
        }
        p += total;
    }
    free(buf);
    return n >= 0;
}

typedef struct {
    const char* want;
    bool found;
    long_ad icb;
} find_ctx;

static void find_entry(disc_t* d, const char* name, long_ad icb, bool is_dir, void* ctx) {
    (void)d;
    (void)is_dir;
    find_ctx* f = ctx;
    if (!f->found && strcasecmp(name, f->want) == 0) {
        f->found = true;
        f->icb = icb;
    }
}

// Finds a path such as "BDMV/PLAYLIST" from the root directory.
static bool udf_find(disc_t* d, const char* path, long_ad* out) {
    long_ad at = d->root_icb;
    char part[64];
    while (*path) {
        size_t len = strcspn(path, "/");
        if (len >= sizeof(part)) {
            return false;
        }
        memcpy(part, path, len);
        part[len] = '\0';
        find_ctx f = {part, false, {0}};
        if (!udf_list(d, at, find_entry, &f) || !f.found) {
            return false;
        }
        at = f.icb;
        path += len + (path[len] == '/');
    }
    *out = at;
    return true;
}

static bool udf_open(disc_t* d, int fd) {
    memset(d, 0, sizeof(*d));
    d->fd = fd;
    d->block = SECTOR;
    uint8_t s[SECTOR];
    if (!read_sector(d, 256, s, 1) || le16(s) != 2) {  // Anchor Volume Descriptor Pointer
        return false;
    }
    uint32_t vds_len = le32(s + 16) / SECTOR, vds_loc = le32(s + 20);
    if (vds_len > 64) {
        vds_len = 64;
    }

    struct { uint16_t number; uint32_t start; } phys[4];
    int nphys = 0;
    uint8_t lvd[SECTOR];
    bool have_lvd = false;
    for (uint32_t i = 0; i < vds_len; i++) {
        if (!read_sector(d, vds_loc + i, s, 1)) {
            return false;
        }
        uint16_t tag = le16(s);
        if (tag == 5 && nphys < 4) {  // Partition Descriptor
            phys[nphys].number = le16(s + 22);
            phys[nphys].start = le32(s + 188);
            nphys++;
        } else if (tag == 6) {        // Logical Volume Descriptor
            memcpy(lvd, s, SECTOR);
            have_lvd = true;
        } else if (tag == 8) {        // Terminator
            break;
        }
    }
    if (!have_lvd || nphys == 0) {
        return false;
    }
    d->block = le32(lvd + 212);
    if (d->block != SECTOR) {
        return false;
    }
    uint32_t nmaps = le32(lvd + 268);
    const uint8_t* m = lvd + 440;
    for (uint32_t i = 0; i < nmaps && i < 4 && m + 2 <= lvd + SECTOR; i++) {
        uint8_t type = m[0], len = m[1];
        uint16_t number = 0;
        bool meta = false;
        uint32_t meta_file = 0;
        if (type == 1) {
            number = le16(m + 4);
        } else if (type == 2) {
            number = le16(m + 38);
            meta = memcmp(m + 5, "*UDF Metadata Partition", 23) == 0;
            meta_file = le32(m + 40);
        }
        d->parts[i].meta = meta;
        d->parts[i].number = number;
        for (int p = 0; p < nphys; p++) {
            if (phys[p].number == number) {
                d->parts[i].start = phys[p].start;
            }
        }
        d->nparts = (int)i + 1;
        if (meta) {
            // The metadata file lives in the physical partition: read its extents.
            uint8_t fe[SECTOR];
            if (!read_sector(d, d->parts[i].start + meta_file, fe, 1)) {
                return false;
            }
            size_t ad_off, l_ad;
            if (le16(fe) == 266) {
                ad_off = 216 + le32(fe + 208);
                l_ad = le32(fe + 212);
            } else if (le16(fe) == 261) {
                ad_off = 176 + le32(fe + 168);
                l_ad = le32(fe + 172);
            } else {
                return false;
            }
            int ad_type = le16(fe + 34) & 7;
            size_t step = ad_type == 0 ? 8 : 16;
            for (size_t p = ad_off; p + step <= ad_off + l_ad && p + step <= SECTOR &&
                                    d->parts[i].next < 64; p += step) {
                uint32_t elen = le32(fe + p) & 0x3FFFFFFF;
                if (elen == 0) {
                    break;
                }
                d->parts[i].ext_len[d->parts[i].next] = elen;
                d->parts[i].ext_pos[d->parts[i].next] = le32(fe + p + 4);
                d->parts[i].next++;
            }
        }
        m += len ? len : 6;
    }

    // File Set Descriptor -> root directory.
    long_ad fsd = {le32(lvd + 248), le32(lvd + 252), le16(lvd + 256)};
    if (!read_block(d, fsd.part, fsd.lbn, s) || le16(s) != 256) {
        return false;
    }
    d->root_icb = (long_ad){le32(s + 400), le32(s + 404), le16(s + 408)};
    return true;
}

// Volume name from the Logical Volume Descriptor (a 128-byte d-string at offset 84).
static bool udf_label(int fd, char* out, size_t out_size) {
    disc_t d = {.fd = fd};
    uint8_t s[SECTOR];
    if (!read_sector(&d, 256, s, 1) || le16(s) != 2) {
        return false;
    }
    uint32_t vds_len = le32(s + 16) / SECTOR, vds_loc = le32(s + 20);
    for (uint32_t i = 0; i < vds_len && i < 64; i++) {
        if (!read_sector(&d, vds_loc + i, s, 1)) {
            return false;
        }
        if (le16(s) == 6) {
            uint8_t len = s[84 + 127];
            if (len == 0 || len > 127) {
                return false;
            }
            udf_name(s + 84, len, out, out_size);
            return out[0] != '\0';
        }
        if (le16(s) == 8) {
            break;
        }
    }
    return false;
}

// ---------------------------------------------------------------------------
// The same questions, asked of a mounted disc or of the raw UDF

static long read_file(disc_t* d, const char* path, uint8_t* buf, size_t max) {
    if (d->root) {
        char full[512];
        snprintf(full, sizeof(full), "%s/%s", d->root, path);
        FILE* f = fopen(full, "rb");
        if (f == NULL) {
            return -1;
        }
        size_t n = fread(buf, 1, max, f);
        fclose(f);
        return (long)n;
    }
    long_ad icb;
    return udf_find(d, path, &icb) ? udf_read(d, icb, buf, max) : -1;
}

typedef struct {
    const char* dir;
    const char* prefix;
    const char* suffix;
    void (*fn)(disc_t* d, const char* path, void* ctx);
    void* ctx;
} each_ctx;

static void each_udf(disc_t* d, const char* name, long_ad icb, bool is_dir, void* ctx) {
    (void)icb;
    each_ctx* e = ctx;
    if (!is_dir && strncasecmp(name, e->prefix, strlen(e->prefix)) == 0 && ends_with(name, e->suffix)) {
        char path[512];
        snprintf(path, sizeof(path), "%s/%s", e->dir, name);
        e->fn(d, path, e->ctx);
    }
}

// Calls fn for each file in dir whose name starts with prefix and ends with suffix.
static void each_file(disc_t* d, const char* dir, const char* prefix, const char* suffix,
                      void (*fn)(disc_t*, const char*, void*), void* ctx) {
    each_ctx e = {dir, prefix, suffix, fn, ctx};
    if (d->root) {
        char full[512];
        snprintf(full, sizeof(full), "%s/%s", d->root, dir);
        DIR* dh = opendir(full);
        if (dh == NULL) {
            return;
        }
        struct dirent* ent;
        while ((ent = readdir(dh)) != NULL) {
            each_udf(d, ent->d_name, (long_ad){0}, false, &e);
        }
        closedir(dh);
        return;
    }
    long_ad icb;
    if (udf_find(d, dir, &icb)) {
        udf_list(d, icb, each_udf, &e);
    }
}

typedef struct {
    uint8_t* buf;
    char* name;
    size_t name_size;
    bool found;
    long best;
    char best_name[64];
    play_item items[MAX_ITEMS];
    int nitems;
} scan_ctx;

static void try_bdmt(disc_t* d, const char* path, void* ctx) {
    scan_ctx* s = ctx;
    if (s->found) {
        return;
    }
    long n = read_file(d, path, s->buf, MAX_FILE - 1);
    if (n > 0) {
        s->buf[n] = '\0';
        s->found = xml_name((const char*)s->buf, s->name, s->name_size);
    }
}

static void try_mpls(disc_t* d, const char* path, void* ctx) {
    scan_ctx* s = ctx;
    long n = read_file(d, path, s->buf, MAX_FILE);
    long secs = n > 0 ? mpls_parse(s->buf, (size_t)n, NULL, 0, NULL) : 0;
    if (secs > s->best && secs <= MAX_FEATURE) {
        s->best = secs;
        mpls_parse(s->buf, (size_t)n, s->items, MAX_ITEMS, &s->nitems);
        const char* slash = strrchr(path, '/');
        snprintf(s->best_name, sizeof(s->best_name), "%s", slash ? slash + 1 : path);
    }
}

static void describe_bd(disc_t* d, char* out, size_t out_size) {
    static scan_ctx s;
    memset(&s, 0, sizeof(s));
    s.buf = malloc(MAX_FILE);
    if (s.buf == NULL) {
        append(out, out_size, "TYPE BD%s\n", "", 0);
        return;
    }
    char name[256] = "";
    s.name = name;
    s.name_size = sizeof(name);
    try_bdmt(d, "BDMV/META/DL/bdmt_eng.xml", &s);
    if (!s.found) {
        each_file(d, "BDMV/META/DL", "bdmt_", ".xml", try_bdmt, &s);
    }
    each_file(d, "BDMV/PLAYLIST", "", ".mpls", try_mpls, &s);
    free(s.buf);

    append(out, out_size, "TYPE BD%s\n", "", 0);
    if (s.found) {
        append(out, out_size, "NAME %s\n", name, 0);
    }
    if (s.best > 0) {
        append(out, out_size, "DURATION%s %ld\n", "", s.best);
        append(out, out_size, "PLAYLIST %s\n", s.best_name, 0);
        // The main feature's clips, for working out where playback is.
        for (int i = 0; i < s.nitems; i++) {
            char line[64];
            snprintf(line, sizeof(line), "%s %u %u", s.items[i].clip, s.items[i].in, s.items[i].out);
            append(out, out_size, "ITEM %s\n", line, 0);
        }
    }
}

// ---------------------------------------------------------------------------
// Finding the disc

static bool is_dir(const char* path) {
    struct stat st;
    return stat(path, &st) == 0 && S_ISDIR(st.st_mode);
}

static bool has(const char* root, const char* sub) {
    char path[512];
    snprintf(path, sizeof(path), "%s/%s", root, sub);
    return is_dir(path);
}

static int open_device(const char* path) {
    int fd = open(path, O_RDONLY);
#ifndef HOST_TEST
    if (fd < 0 && (errno == EPERM || errno == EACCES)) {
        // Borrow the shell's credentials for the open, as PS5SX2 does for the drive.
        pid_t pid = getpid();
        uint64_t authid = kernel_get_ucred_authid(pid);
        uint8_t caps[16], all[16];
        memset(all, 0xff, sizeof(all));
        kernel_get_ucred_caps(pid, caps);
        kernel_set_ucred_authid(pid, 0x4800000000010003ull);
        kernel_set_ucred_caps(pid, all);
        fd = open(path, O_RDONLY);
        int e = errno;
        kernel_set_ucred_authid(pid, authid);
        kernel_set_ucred_caps(pid, caps);
        errno = e;
    }
#endif
    return fd;
}

void disc_info(char* out, size_t out_size, bool debug) {
    out[0] = '\0';
    char roots[8][MNAMELEN];
    int nroots = 0;
    snprintf(roots[nroots++], MNAMELEN, "/mnt/disc");
    snprintf(roots[nroots++], MNAMELEN, "/mnt/sandbox/NPXS40140_000/disc");

#ifndef HOST_TEST
    // Anything mounted from the drive or with a disc file system, wherever it is.
    static struct statfs mounts[128];
    int n = getfsstat(mounts, sizeof(mounts), MNT_NOWAIT);
    for (int i = 0; i < n; i++) {
        const char* type = mounts[i].f_fstypename;
        const char* from = mounts[i].f_mntfromname;
        const char* on = mounts[i].f_mntonname;
        bool discy = strcmp(type, "udf") == 0 || strcmp(type, "udf2") == 0 ||
                     strcmp(type, "cd9660") == 0 || strstr(from, "cd0") || strstr(on, "disc") ||
                     strstr(from, "bd") || strstr(on, "bdj");
        if (!discy) {
            continue;
        }
        if (debug) {
            char line[MNAMELEN * 2 + 32];
            snprintf(line, sizeof(line), "%s %s %s", type, from, on);
            append(out, out_size, "MOUNT %s%.0ld\n", line, 0);
        }
        if (nroots < 8) {
            snprintf(roots[nroots++], MNAMELEN, "%s", on);
        }
    }
#endif

    for (int i = 0; i < nroots; i++) {
        if (has(roots[i], "BDMV")) {
            if (debug) {
                append(out, out_size, "ROOT %s%.0ld\n", roots[i], 0);
            }
            disc_t d = {.root = roots[i], .fd = -1};
            describe_bd(&d, out, out_size);
            return;
        }
        if (has(roots[i], "VIDEO_TS")) {
            append(out, out_size, "TYPE DVD%s\n", "", 0);
            return;
        }
    }

    // Not mounted where we can see it: read the drive itself.
    int fd = open_device(disc_device);
    if (fd < 0) {
        if (debug) {
            append(out, out_size, "DEVICE %s", disc_device, 0);
            append(out, out_size, " open errno %ld\n", "", errno);
        }
        append(out, out_size, "TYPE NONE%s\n", "", 0);
        return;
    }
    disc_t d;
    if (udf_open(&d, fd)) {
        long_ad bdmv;
        if (udf_find(&d, "BDMV", &bdmv)) {
            if (debug) {
                append(out, out_size, "ROOT %s (raw UDF)%.0ld\n", disc_device, 0);
            }
            describe_bd(&d, out, out_size);
            char label[128];
            if (udf_label(fd, label, sizeof(label))) {
                append(out, out_size, "LABEL %s\n", label, 0);
            }
            close(fd);
            return;
        }
        long_ad vts;
        if (udf_find(&d, "VIDEO_TS", &vts)) {
            append(out, out_size, "TYPE DVD%s\n", "", 0);
            close(fd);
            return;
        }
    }
    char label[128];
    if (udf_label(fd, label, sizeof(label))) {
        append(out, out_size, "TYPE DISC%s\n", "", 0);
        append(out, out_size, "LABEL %s\n", label, 0);
    } else {
        if (debug) {
            append(out, out_size, "DEVICE %s opened, no UDF volume read%.0ld\n", disc_device, 0);
        }
        append(out, out_size, "TYPE NONE%s\n", "", 0);
    }
    close(fd);
}

// ---------------------------------------------------------------------------
// Where playback is: which stream file the player is reading, and how far in.
//
// The kernel lists each process's open files with their read offsets
// (kern.proc.filedesc). The Blu-ray player reads BDMV/STREAM/<clip>.m2ts, so
// its offset in that file says roughly how far into the clip it is.

typedef struct {
    char clip[6];
    uint64_t size;
} stream_file;

static int stream_sizes(stream_file* out, int max) {
    const char* roots[] = {"/mnt/disc", "/mnt/sandbox/NPXS40140_000/disc"};
    for (size_t r = 0; r < sizeof(roots) / sizeof(roots[0]); r++) {
        char dir[256];
        snprintf(dir, sizeof(dir), "%s/BDMV/STREAM", roots[r]);
        DIR* dh = opendir(dir);
        if (dh == NULL) {
            continue;
        }
        int n = 0;
        struct dirent* e;
        while (n < max && (e = readdir(dh)) != NULL) {
            if (!ends_with(e->d_name, ".m2ts") || strlen(e->d_name) < 10) {
                continue;
            }
            char path[512];
            struct stat st;
            snprintf(path, sizeof(path), "%s/%s", dir, e->d_name);
            if (stat(path, &st) == 0 && st.st_size > 0) {
                memcpy(out[n].clip, e->d_name, 5);
                out[n].clip[5] = '\0';
                out[n].size = (uint64_t)st.st_size;
                n++;
            }
        }
        closedir(dh);
        return n;
    }
    return 0;
}

#ifndef HOST_TEST
static void* sysctl_alloc(int* mib, u_int len_mib, size_t* len) {
    *len = 0;
    if (sysctl(mib, len_mib, NULL, len, NULL, 0) != 0 || *len == 0) {
        return NULL;
    }
    *len += *len / 4 + 4096;
    void* buf = malloc(*len);
    if (buf && sysctl(mib, len_mib, buf, len, NULL, 0) != 0) {
        free(buf);
        return NULL;
    }
    return buf;
}

// The console has no sysctl for another process's open files, so they are read
// from the kernel's own tables: proc -> filedesc -> file table -> struct file.
// The layout of struct file is not assumed: it is worked out from a file this
// process opens itself (seek to a known offset, then look for that number).

#define FILE_WORDS 32
#define FDE_SIZE 0x30  // struct filedescent
#define MAX_FDS 4096

static bool is_kptr(uint64_t p) {
    return (p >> 48) == 0xffff && (p & 7) == 0;
}

static struct {
    bool tried, ok;
    bool fast;        // the file table can be read in one go
    int w_offset;     // word index of f_offset
    int w_nextoff;    // word index of f_nextoff, or -1
    int w_vnode;
    char why[160];
} lay;

static uint64_t proc_table(pid_t pid, int* nfiles) {
    intptr_t fdp = kernel_get_proc_filedesc(pid);
    if (!is_kptr((uint64_t)fdp)) {
        return 0;
    }
    uint64_t tbl = kernel_getlong(fdp);
    if (!is_kptr(tbl)) {
        return 0;
    }
    int n = (int)kernel_getint((intptr_t)tbl);
    if (n <= 0 || n > MAX_FDS) {
        return 0;
    }
    *nfiles = n;
    return tbl;
}

static bool read_file_words(uint64_t file, uint64_t w[FILE_WORDS]) {
    return is_kptr(file) && kernel_copyout((intptr_t)file, w, 8 * FILE_WORDS) == 0;
}

static const char* stream_root(void) {
    static const char* roots[] = {"/mnt/disc", "/mnt/sandbox/NPXS40140_000/disc"};
    for (size_t r = 0; r < 2; r++) {
        if (has(roots[r], "BDMV/STREAM")) {
            return roots[r];
        }
    }
    return NULL;
}

static char cal_words[4096];  // the raw struct file words, for the diagnostic

static void note_words(const char* label, const uint64_t* w) {
    size_t at = strlen(cal_words);
    at += (size_t)snprintf(cal_words + at, sizeof(cal_words) - at, "WORDS %s", label);
    for (int i = 0; i < FILE_WORDS && at + 20 < sizeof(cal_words); i++) {
        at += (size_t)snprintf(cal_words + at, sizeof(cal_words) - at, " %llx", (unsigned long long)w[i]);
    }
    if (at + 2 < sizeof(cal_words)) {
        strcpy(cal_words + at, "\n");
    }
}

static void calibrate(const stream_file* streams, int nstreams) {
    if (lay.tried && lay.ok) {
        return;
    }
    memset(&lay, 0, sizeof(lay));
    cal_words[0] = '\0';
    lay.tried = true;
    lay.w_nextoff = lay.w_offset = lay.w_vnode = -1;
    const char* root = stream_root();
    const stream_file *a = NULL, *b = NULL;
    for (int i = 0; i < nstreams; i++) {
        if (streams[i].size > (8u << 20)) {
            if (a == NULL) {
                a = &streams[i];
            } else if (b == NULL) {
                b = &streams[i];
            }
        }
    }
    if (root == NULL || a == NULL || b == NULL) {
        snprintf(lay.why, sizeof(lay.why), "no stream files to test with");
        return;
    }
    char path[512];
    snprintf(path, sizeof(path), "%s/BDMV/STREAM/%s.m2ts", root, a->clip);
    int fd1 = open(path, O_RDONLY);
    int fd2 = open(path, O_RDONLY);
    snprintf(path, sizeof(path), "%s/BDMV/STREAM/%s.m2ts", root, b->clip);
    int fd3 = open(path, O_RDONLY);
    if (fd1 < 0 || fd2 < 0 || fd3 < 0) {
        snprintf(lay.why, sizeof(lay.why), "open test files errno %d", errno);
        goto done;
    }
    pid_t self = getpid();
    const uint64_t mark = 0x345000;
    uint64_t w1[FILE_WORDS], w2[FILE_WORDS], w3[FILE_WORDS], r1[FILE_WORDS], r2[FILE_WORDS];
    int nfiles = 0;
    uint64_t tbl = proc_table(self, &nfiles);
    uint64_t f1 = (uint64_t)kernel_get_proc_file(self, fd1);
    uint64_t f2 = (uint64_t)kernel_get_proc_file(self, fd2);
    uint64_t f3 = (uint64_t)kernel_get_proc_file(self, fd3);
    if (tbl == 0 || nfiles <= fd3 || !is_kptr(f1) || !is_kptr(f2) || !is_kptr(f3)) {
        snprintf(lay.why, sizeof(lay.why), "own file table not understood (tbl %d nfiles %d)", tbl != 0, nfiles);
        goto done;
    }
    lay.fast = kernel_getlong((intptr_t)(tbl + 8 + (uint64_t)fd1 * FDE_SIZE)) == f1;
    off_t sought = lseek(fd1, (off_t)mark, SEEK_SET);
    if (!read_file_words(f1, w1) || !read_file_words(f2, w2) || !read_file_words(f3, w3)) {
        snprintf(lay.why, sizeof(lay.why), "can't read own struct file");
        goto done;
    }
    note_words("A-sought", w1);
    note_words("A-again", w2);
    note_words("B", w3);
    for (int i = 0; i < FILE_WORDS; i++) {
        if (lay.w_offset < 0 && w1[i] == mark && w2[i] != mark) {
            lay.w_offset = i;
        }
        // The vnode: the same for two opens of one file, different for another file.
        if (lay.w_vnode < 0 && is_kptr(w1[i]) && w1[i] == w2[i] && is_kptr(w3[i]) && w3[i] != w1[i]) {
            lay.w_vnode = i;
        }
    }
    if (lay.w_offset < 0 || lay.w_vnode < 0) {
        snprintf(lay.why, sizeof(lay.why), "struct file layout not recognised (offset@%d vnode@%d lseek %lld)",
                 lay.w_offset, lay.w_vnode, (long long)sought);
        goto done;
    }
    static uint8_t buf[SECTOR];
    ssize_t got = read(fd1, buf, sizeof(buf));
    if (got == (ssize_t)sizeof(buf) && read_file_words(f1, r1)) {
        note_words("A-read", r1);
        lseek(fd1, 0, SEEK_SET);
        if (read_file_words(f1, r2)) {
            for (int i = 0; i < FILE_WORDS; i++) {
                if (i != lay.w_offset && r1[i] == mark + SECTOR && r2[i] == mark + SECTOR) {
                    lay.w_nextoff = i;
                    break;
                }
            }
        }
    }
    lay.ok = true;
    snprintf(lay.why, sizeof(lay.why), "ok offset@%d nextoff@%d vnode@%d fast=%d read=%d", lay.w_offset * 8,
             lay.w_nextoff * 8, lay.w_vnode * 8, lay.fast, (int)got);
done:
    if (fd1 >= 0) close(fd1);
    if (fd2 >= 0) close(fd2);
    if (fd3 >= 0) close(fd3);
}

typedef struct {
    uint64_t vnode;
    char clip[6];
    uint64_t size;
} known_vnode;

// The kernel's vnode for each stream file, as seen through each place the disc is mounted.
static int known_vnodes(const stream_file* streams, int nstreams, known_vnode* out, int max) {
    static const char* roots[] = {"/mnt/disc", "/mnt/sandbox/NPXS40140_000/disc"};
    pid_t self = getpid();
    int n = 0;
    for (size_t r = 0; r < 2; r++) {
        for (int i = 0; i < nstreams && n < max; i++) {
            char path[512];
            snprintf(path, sizeof(path), "%s/BDMV/STREAM/%s.m2ts", roots[r], streams[i].clip);
            int fd = open(path, O_RDONLY);
            if (fd < 0) {
                continue;
            }
            uint64_t w[FILE_WORDS];
            if (read_file_words((uint64_t)kernel_get_proc_file(self, fd), w) && is_kptr(w[lay.w_vnode])) {
                out[n].vnode = w[lay.w_vnode];
                memcpy(out[n].clip, streams[i].clip, 6);
                out[n].size = streams[i].size;
                n++;
            }
            close(fd);
        }
    }
    return n;
}

static bool player_process(const char* name) {
    return strstr(name, "PlayerCore") || strstr(name, "DiscPlayer") || strstr(name, "bdj") ||
           strstr(name, "SceAIO") || strstr(name, "MediaCore") || strstr(name, "VideoCore");
}

// Walks the open files of the disc player's processes. Each file on disk is
// given to fn with its struct file words.
typedef void (*file_fn)(pid_t pid, const char* name, int fd, const uint64_t* w, void* ctx);

static int scan_players(file_fn fn, void* ctx, int* nprocs) {
    int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PROC, 0};
    size_t len;
    uint8_t* procs = sysctl_alloc(mib, 4, &len);
    int scanned = 0;
    *nprocs = 0;
    static uint8_t table[MAX_FDS * FDE_SIZE];
    for (size_t p = 0; procs && p + sizeof(int) <= len;) {
        struct kinfo_proc* kp = (struct kinfo_proc*)(procs + p);
        if (kp->ki_structsize <= 0) {
            break;
        }
        p += (size_t)kp->ki_structsize;
        (*nprocs)++;
        if (kp->ki_pid == getpid() || !player_process(kp->ki_comm)) {
            continue;
        }
        int nfiles = 0;
        uint64_t tbl = proc_table(kp->ki_pid, &nfiles);
        if (tbl == 0) {
            continue;
        }
        bool whole = lay.fast &&
                     kernel_copyout((intptr_t)(tbl + 8), table, (size_t)nfiles * FDE_SIZE) == 0;
        scanned++;
        for (int fd = 0; fd < nfiles; fd++) {
            uint64_t file;
            if (whole) {
                memcpy(&file, table + (size_t)fd * FDE_SIZE, 8);
            } else {
                file = (uint64_t)kernel_get_proc_file(kp->ki_pid, fd);
            }
            uint64_t w[FILE_WORDS];
            if (file == 0 || !read_file_words(file, w)) {
                continue;
            }
            fn(kp->ki_pid, kp->ki_comm, fd, w, ctx);
        }
    }
    free(procs);
    return scanned;
}

typedef struct {
    char* out;
    size_t size;
    known_vnode* known;
    int nknown;
    int found;
    bool dump;
} pos_ctx;

static void pos_file(pid_t pid, const char* name, int fd, const uint64_t* w, void* vctx) {
    pos_ctx* c = vctx;
    uint64_t vnode = w[lay.w_vnode];
    uint64_t offset = w[lay.w_offset];
    uint64_t nextoff = lay.w_nextoff >= 0 ? w[lay.w_nextoff] : offset;
    const known_vnode* k = NULL;
    for (int i = 0; i < c->nknown; i++) {
        if (c->known[i].vnode == vnode) {
            k = &c->known[i];
            break;
        }
    }
    char line[160];
    if (c->dump) {
        if (!is_kptr(vnode)) {
            return;
        }
        snprintf(line, sizeof(line), "%d %.19s fd=%d vnode=%llx off=%llu next=%llu clip=%s", (int)pid,
                 name, fd, (unsigned long long)vnode, (unsigned long long)offset,
                 (unsigned long long)nextoff, k ? k->clip : "-");
        append(c->out, c->size, "FD %s\n", line, 0);
        return;
    }
    if (k == NULL) {
        return;
    }
    uint64_t pos = nextoff > offset && nextoff <= k->size ? nextoff : offset;
    snprintf(line, sizeof(line), "%s %llu %llu %d", k->clip, (unsigned long long)pos,
             (unsigned long long)k->size, (int)pid);
    append(c->out, c->size, "STREAM %s\n", line, 0);
    c->found++;
}

static void probe(char* out, size_t out_size, bool debug, bool dump) {
    out[0] = '\0';
    static stream_file streams[512];
    static known_vnode known[1024];
    int nstreams = stream_sizes(streams, 512);

    pid_t self = getpid();
    uint64_t authid = kernel_get_ucred_authid(self);
    uint8_t caps[16], all[16];
    memset(all, 0xff, sizeof(all));
    kernel_get_ucred_caps(self, caps);
    kernel_set_ucred_authid(self, 0x4800000000010003ull);
    kernel_set_ucred_caps(self, all);

    calibrate(streams, nstreams);
    int nprocs = 0, scanned = 0;
    pos_ctx c = {out, out_size, known, 0, 0, dump};
    if (lay.ok) {
        c.nknown = known_vnodes(streams, nstreams, known, 1024);
        scanned = scan_players(pos_file, &c, &nprocs);
    }

    kernel_set_ucred_authid(self, authid);
    kernel_set_ucred_caps(self, caps);

    if (debug || dump) {
        char line[400];
        snprintf(line, sizeof(line), "procs %d readable %d streams-on-disc %d known-vnodes %d found %d layout: %s",
                 nprocs, scanned, nstreams, c.nknown, c.found, lay.why);
        append(out, out_size, "PROBE %s\n", line, 0);
        if (dump) {
            append(out, out_size, "%s", cal_words, 0);
        }
    }
}

void disc_position(char* out, size_t out_size, bool debug) {
    probe(out, out_size, debug, false);
}

void disc_dump(char* out, size_t out_size) {
    probe(out, out_size, true, true);
    append(out, out_size, "END%s\n", "", 0);
}
#else
void disc_position(char* out, size_t out_size, bool debug) {
    (void)debug;
    snprintf(out, out_size, "STREAM %s", getenv("FAKE_STREAM") ? getenv("FAKE_STREAM") : "");
    (void)stream_sizes;
}

void disc_dump(char* out, size_t out_size) {
    snprintf(out, out_size, "END\n");
}
#endif
