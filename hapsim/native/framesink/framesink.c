/* framesink.c — CPU rasterizer and frame file writer (see framesink.h). */
#define _GNU_SOURCE

#include "framesink.h"

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "frame_font8x8.h"
#include "sha256.h"

#ifndef PATH_MAX
#define PATH_MAX 4096
#endif

#define MAX_PRIMS 4096
#define MAX_SOURCE 131072
#define MAX_TEXT_BYTES 65536

typedef struct {
    int is_text;
    int x, y, w, h;      /* rect: x,y,w,h; text: x,y,px in w */
    uint32_t color;      /* 0xRRGGBBAA */
    size_t text_off;     /* offset into the text arena */
    size_t text_len;
} Prim;

typedef struct {
    int width, height;
    uint32_t bg;
    long frame;
    Prim *prims;
    size_t nprims;
    unsigned char *texts;
    size_t texts_len;
} DrawList;

static void set_detail(char *detail, size_t cap, const char *msg)
{
    if (detail != NULL && cap > 0)
        snprintf(detail, cap, "%s", msg);
}

static int is_space(char c)
{
    return c == ' ' || c == '\t' || c == '\r';
}

/* Parse a decimal long, leaving *s after it. */
static int parse_dec(const char **s, long *out)
{
    const char *p = *s;
    while (is_space(*p))
        p++;
    if (*p == '\0')
        return -1;
    errno = 0;
    char *end = NULL;
    long v = strtol(p, &end, 10);
    if (end == p || errno != 0)
        return -1;
    *s = end;
    *out = v;
    return 0;
}

/* Parse exactly 8 hex digits into 0xRRGGBBAA and advance *pp past them. */
static int parse_color8(const char **pp, uint32_t *out)
{
    const char *p = *pp;
    while (is_space(*p))
        p++;
    uint32_t v = 0;
    for (int i = 0; i < 8; i++) {
        char c = p[i];
        int d;
        if (c >= '0' && c <= '9')
            d = c - '0';
        else if (c >= 'a' && c <= 'f')
            d = c - 'a' + 10;
        else if (c >= 'A' && c <= 'F')
            d = c - 'A' + 10;
        else
            return -1;
        v = (v << 4) | (uint32_t)d;
    }
    if (!is_space(p[8]) && p[8] != '\0')
        return -1;
    *pp = p + 8;
    *out = v;
    return 0;
}

static int hexval(char c)
{
    if (c >= '0' && c <= '9')
        return c - '0';
    if (c >= 'a' && c <= 'f')
        return c - 'a' + 10;
    if (c >= 'A' && c <= 'F')
        return c - 'A' + 10;
    return -1;
}

/* Decode the remaining token as lowercase/uppercase hex into dst. */
static int decode_hex(const char *p, unsigned char *dst, size_t cap, size_t *out_len)
{
    while (is_space(*p))
        p++;
    size_t n = strlen(p);
    while (n > 0 && is_space(p[n - 1]))
        n--;
    if (n == 0) {
        *out_len = 0;
        return 0;
    }
    if ((n & 1u) != 0)
        return -1;
    size_t bytes = n / 2;
    if (bytes > cap)
        return -1;
    for (size_t i = 0; i < bytes; i++) {
        int hi = hexval(p[i * 2]);
        int lo = hexval(p[i * 2 + 1]);
        if (hi < 0 || lo < 0)
            return -1;
        dst[i] = (unsigned char)((hi << 4) | lo);
    }
    *out_len = bytes;
    return 0;
}

/* Validate a line prefix "key=" and return the value pointer, or NULL. */
static const char *key_value(const char *line, size_t len, const char *key)
{
    size_t klen = strlen(key);
    if (len < klen || memcmp(line, key, klen) != 0)
        return NULL;
    return line + klen;
}

static int parse_size_value(const char *v, int *w, int *h)
{
    long a, b;
    if (parse_dec(&v, &a) != 0)
        return -1;
    while (is_space(*v))
        v++;
    if (*v != 'x')
        return -1;
    v++;
    if (parse_dec(&v, &b) != 0)
        return -1;
    if (a < 1 || a > HAPSIM_FRAME_MAX_DIM || b < 1 || b > HAPSIM_FRAME_MAX_DIM)
        return -1;
    if ((unsigned long)a * (unsigned long)b > HAPSIM_FRAME_MAX_PIXELS)
        return -1;
    *w = (int)a;
    *h = (int)b;
    return 0;
}

/* Copy the next '\n'-terminated line into buf (NUL-terminated), advance *p,
 * and return its length.  Returns -1 if it does not fit. */
static int next_line(const char **p, char *buf, size_t cap)
{
    const char *nl = strchr(*p, '\n');
    size_t len = nl != NULL ? (size_t)(nl - *p) : strlen(*p);
    if (len >= cap)
        return -1;
    memcpy(buf, *p, len);
    buf[len] = '\0';
    *p = nl != NULL ? nl + 1 : *p + len;
    return (int)len;
}

static int parse_draw_list(const char *src, DrawList *dl, char *detail,
                           size_t detail_cap)
{
    memset(dl, 0, sizeof(*dl));
    dl->frame = 1;
    char line[8192];
    const char *p = src;
    int len;

    /* 1. header */
    len = next_line(&p, line, sizeof(line));
    if (len < 0) {
        set_detail(detail, detail_cap, "draw-line-too-long");
        return -1;
    }
    if (len != 12 || memcmp(line, "HAPSIMDRAW 1", 12) != 0) {
        set_detail(detail, detail_cap, "draw-header");
        return -1;
    }

    /* 2. frame=N */
    if (next_line(&p, line, sizeof(line)) < 0) {
        set_detail(detail, detail_cap, "draw-line-too-long");
        return -1;
    }
    const char *v = key_value(line, strlen(line), "frame=");
    if (v == NULL) {
        set_detail(detail, detail_cap, "draw-frame");
        return -1;
    }
    {
        long f;
        if (parse_dec(&v, &f) != 0 || f < 0 || f > 1000000) {
            set_detail(detail, detail_cap, "draw-frame");
            return -1;
        }
        dl->frame = f;
    }

    /* 3. size=WxH */
    if (next_line(&p, line, sizeof(line)) < 0) {
        set_detail(detail, detail_cap, "draw-line-too-long");
        return -1;
    }
    v = key_value(line, strlen(line), "size=");
    if (v == NULL || parse_size_value(v, &dl->width, &dl->height) != 0) {
        set_detail(detail, detail_cap, "draw-size");
        return -1;
    }

    /* 4. bg=RRGGBBAA */
    if (next_line(&p, line, sizeof(line)) < 0) {
        set_detail(detail, detail_cap, "draw-line-too-long");
        return -1;
    }
    v = key_value(line, strlen(line), "bg=");
    if (v == NULL || parse_color8(&v, &dl->bg) != 0) {
        set_detail(detail, detail_cap, "draw-bg");
        return -1;
    }

    dl->prims = calloc(MAX_PRIMS, sizeof(*dl->prims));
    dl->texts = calloc(1, MAX_TEXT_BYTES);
    if (dl->prims == NULL || dl->texts == NULL) {
        set_detail(detail, detail_cap, "draw-oom");
        return -1;
    }

    while (*p != '\0') {
        len = next_line(&p, line, sizeof(line));
        if (len < 0) {
            set_detail(detail, detail_cap, "draw-line-too-long");
            return -1;
        }
        if (len == 0)
            continue;
        if (dl->nprims >= MAX_PRIMS) {
            set_detail(detail, detail_cap, "draw-too-many-prims");
            return -1;
        }
        Prim *pr = &dl->prims[dl->nprims];
        if (len >= 5 && memcmp(line, "rect ", 5) == 0) {
            const char *q = line + 5;
            long x, y, w, h;
            if (parse_dec(&q, &x) != 0 || parse_dec(&q, &y) != 0 ||
                parse_dec(&q, &w) != 0 || parse_dec(&q, &h) != 0) {
                set_detail(detail, detail_cap, "draw-rect");
                return -1;
            }
            uint32_t c;
            if (parse_color8(&q, &c) != 0) {
                set_detail(detail, detail_cap, "draw-rect-color");
                return -1;
            }
            if (w <= 0 || h <= 0 || x < -HAPSIM_FRAME_MAX_DIM ||
                y < -HAPSIM_FRAME_MAX_DIM || w > HAPSIM_FRAME_MAX_DIM * 2 ||
                h > HAPSIM_FRAME_MAX_DIM * 2) {
                set_detail(detail, detail_cap, "draw-rect-bounds");
                return -1;
            }
            pr->is_text = 0;
            pr->x = (int)x;
            pr->y = (int)y;
            pr->w = (int)w;
            pr->h = (int)h;
            pr->color = c;
        } else if (len >= 5 && memcmp(line, "text ", 5) == 0) {
            const char *q = line + 5;
            long x, y, px;
            if (parse_dec(&q, &x) != 0 || parse_dec(&q, &y) != 0 ||
                parse_dec(&q, &px) != 0) {
                set_detail(detail, detail_cap, "draw-text");
                return -1;
            }
            uint32_t c;
            if (parse_color8(&q, &c) != 0) {
                set_detail(detail, detail_cap, "draw-text-color");
                return -1;
            }
            if (px < 1 || px > 256) {
                set_detail(detail, detail_cap, "draw-text-size");
                return -1;
            }
            size_t tlen = 0;
            if (decode_hex(q, dl->texts + dl->texts_len,
                           MAX_TEXT_BYTES - dl->texts_len, &tlen) != 0) {
                set_detail(detail, detail_cap, "draw-text-hex");
                return -1;
            }
            pr->is_text = 1;
            pr->x = (int)x;
            pr->y = (int)y;
            pr->w = (int)px;
            pr->color = c;
            pr->text_off = dl->texts_len;
            pr->text_len = tlen;
            dl->texts_len += tlen;
        } else {
            set_detail(detail, detail_cap, "draw-op");
            return -1;
        }
        dl->nprims++;
    }
    return 0;
}

static void fill_rect(unsigned char *px, int W, int H, long x, long y, long w,
                      long h, uint32_t c)
{
    long x0 = x < 0 ? 0 : x;
    long y0 = y < 0 ? 0 : y;
    long x1 = x + w;
    long y1 = y + h;
    if (x1 > W)
        x1 = W;
    if (y1 > H)
        y1 = H;
    unsigned char r = (unsigned char)(c >> 24);
    unsigned char g = (unsigned char)(c >> 16);
    unsigned char b = (unsigned char)(c >> 8);
    unsigned char a = (unsigned char)c;
    for (long yy = y0; yy < y1; yy++) {
        unsigned char *row = px + ((size_t)yy * (size_t)W + (size_t)x0) * 4;
        for (long xx = x0; xx < x1; xx++) {
            row[0] = r;
            row[1] = g;
            row[2] = b;
            row[3] = a;
            row += 4;
        }
    }
}

/* Decode one UTF-8 code point; returns bytes consumed (>=1). */
static int utf8_next(const unsigned char *s, size_t n, uint32_t *cp)
{
    if (n == 0) {
        *cp = 0;
        return 0;
    }
    unsigned char c = s[0];
    if (c < 0x80) {
        *cp = c;
        return 1;
    }
    int need;
    uint32_t v;
    if ((c & 0xe0) == 0xc0) {
        need = 1;
        v = c & 0x1fu;
    } else if ((c & 0xf0) == 0xe0) {
        need = 2;
        v = c & 0x0fu;
    } else if ((c & 0xf8) == 0xf0) {
        need = 3;
        v = c & 0x07u;
    } else {
        *cp = 0xFFFDu;
        return 1;
    }
    if ((size_t)need + 1 > n) {
        *cp = 0xFFFDu;
        return 1;
    }
    for (int i = 1; i <= need; i++) {
        if ((s[i] & 0xc0) != 0x80) {
            *cp = 0xFFFDu;
            return 1;
        }
        v = (v << 6) | (s[i] & 0x3fu);
    }
    *cp = v;
    return need + 1;
}

static void draw_glyph(unsigned char *px, int W, int H, int x, int y, int scale,
                       const unsigned char rows[8], uint32_t color)
{
    for (int ry = 0; ry < 8; ry++) {
        const unsigned char bits = rows[ry];
        for (int rx = 0; rx < 8; rx++) {
            if ((bits >> rx) & 1u) {
                fill_rect(px, W, H, (long)x + (long)rx * scale,
                          (long)y + (long)ry * scale, scale, scale, color);
            }
        }
    }
}

static void draw_text(unsigned char *px, int W, int H, const Prim *pr,
                      const unsigned char *text)
{
    int scale = pr->w / 8;
    if (scale < 1)
        scale = 1;
    int cell = 8 * scale;
    long cx = pr->x;
    size_t i = 0;
    while (i < pr->text_len) {
        uint32_t cp = 0;
        int adv = utf8_next(text + i, pr->text_len - i, &cp);
        if (adv <= 0)
            break;
        if (cp >= 0x20 && cp <= 0x7e) {
            draw_glyph(px, W, H, (int)cx, pr->y, scale,
                       kFrameFont8x8[cp - 0x20], pr->color);
        } else {
            /* An explicit, visible placeholder: a filled cell.  The mapping is
             * not silently guessed; callers see the WARN on stderr. */
            fprintf(stderr,
                    "HAPSIM-WARN frame-text-non-ascii codepoint=U+%04X\n",
                    (unsigned)cp);
            fill_rect(px, W, H, cx, pr->y, cell, cell, pr->color);
        }
        cx += cell;
        if (cx >= W)
            break;
        i += (size_t)adv;
    }
}

/* ------------------------------------------------------------------ */
/* PNG (stored deflate, no zlib dependency)                            */

static uint32_t crc32_update(uint32_t crc, const unsigned char *data, size_t n)
{
    static uint32_t table[256];
    static int ready;
    if (!ready) {
        for (uint32_t i = 0; i < 256; i++) {
            uint32_t c = i;
            for (int k = 0; k < 8; k++)
                c = (c & 1u) ? 0xedb88320u ^ (c >> 1) : (c >> 1);
            table[i] = c;
        }
        ready = 1;
    }
    crc = ~crc;
    for (size_t i = 0; i < n; i++)
        crc = table[(crc ^ data[i]) & 0xffu] ^ (crc >> 8);
    return ~crc;
}

static uint32_t adler32(const unsigned char *data, size_t n)
{
    uint32_t a = 1, b = 0;
    for (size_t i = 0; i < n; i++) {
        a = (a + data[i]) % 65521u;
        b = (b + a) % 65521u;
    }
    return (b << 16) | a;
}

static void put_be32(unsigned char *p, uint32_t v)
{
    p[0] = (unsigned char)(v >> 24);
    p[1] = (unsigned char)(v >> 16);
    p[2] = (unsigned char)(v >> 8);
    p[3] = (unsigned char)v;
}

static void put_le16(unsigned char *p, uint32_t v)
{
    p[0] = (unsigned char)v;
    p[1] = (unsigned char)(v >> 8);
}

static size_t png_chunk(unsigned char *out, const char *type,
                        const unsigned char *data, size_t len)
{
    put_be32(out, (uint32_t)len);
    memcpy(out + 4, type, 4);
    if (len > 0 && data != NULL)
        memcpy(out + 8, data, len);
    uint32_t crc = crc32_update(0, out + 4, 4 + len);
    put_be32(out + 8 + len, crc);
    return 12 + len;
}

/* Returns malloc'd PNG, or NULL with detail set. */
static unsigned char *png_encode(const unsigned char *px, int W, int H,
                                 size_t *out_len, char *detail,
                                 size_t detail_cap)
{
    size_t row = (size_t)W * 4;
    /* row + filter byte, no overflow for the validated dimensions */
    size_t raw_len = (size_t)H * (row + 1);
    size_t blocks = (raw_len + 65534) / 65535;
    size_t zlen = 2 + raw_len + blocks * 5 + 4;
    /* Cap the final file, not just the stored-deflate payload: chunk framing
     * (signature, IHDR, IDAT, IEND with CRCs) adds ~70 bytes, so checking
     * raw_len alone would let the file exceed HAPSIM_FRAME_MAX_PNG_BYTES. */
    size_t total = 8 + (12 + 13) + (12 + zlen) + (12 + 0);
    if (total > HAPSIM_FRAME_MAX_PNG_BYTES) {
        set_detail(detail, detail_cap, "output-too-large");
        return NULL;
    }
    unsigned char *raw = malloc(raw_len);
    if (raw == NULL) {
        set_detail(detail, detail_cap, "encode-oom");
        return NULL;
    }
    for (int y = 0; y < H; y++) {
        unsigned char *dst = raw + (size_t)y * (row + 1);
        dst[0] = 0; /* filter: None */
        memcpy(dst + 1, px + (size_t)y * row, row);
    }

    unsigned char *png = malloc(total);
    if (png == NULL) {
        free(raw);
        set_detail(detail, detail_cap, "encode-oom");
        return NULL;
    }
    size_t off = 0;
    static const unsigned char sig[8] = {0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x1a, 0x0a};
    memcpy(png, sig, 8);
    off += 8;

    unsigned char ihdr[13];
    put_be32(ihdr, (uint32_t)W);
    put_be32(ihdr + 4, (uint32_t)H);
    ihdr[8] = 8;  /* bit depth */
    ihdr[9] = 6;  /* colour type RGBA */
    ihdr[10] = 0; /* compression */
    ihdr[11] = 0; /* filter */
    ihdr[12] = 0; /* interlace */
    off += png_chunk(png + off, "IHDR", ihdr, sizeof(ihdr));

    unsigned char *idat = malloc(zlen);
    if (idat == NULL) {
        free(raw);
        free(png);
        set_detail(detail, detail_cap, "encode-oom");
        return NULL;
    }
    size_t z = 0;
    idat[z++] = 0x78; /* zlib CMF: deflate, 32K window */
    idat[z++] = 0x01; /* FLG: no dict, fastest; (0x7801 % 31 == 0) */
    size_t pos = 0;
    while (pos < raw_len) {
        size_t n = raw_len - pos;
        if (n > 65535)
            n = 65535;
        int final = (pos + n == raw_len);
        idat[z++] = (unsigned char)(final ? 1 : 0);
        put_le16(idat + z, (uint32_t)n);
        z += 2;
        put_le16(idat + z, (uint32_t)(~n & 0xffffu));
        z += 2;
        memcpy(idat + z, raw + pos, n);
        z += n;
        pos += n;
    }
    put_be32(idat + z, adler32(raw, raw_len));
    z += 4;
    off += png_chunk(png + off, "IDAT", idat, z);
    off += png_chunk(png + off, "IEND", NULL, 0);
    free(idat);
    free(raw);
    *out_len = off;
    return png;
}

/* ------------------------------------------------------------------ */
/* Path validation                                                     */

static int has_dotdot(const char *path)
{
    const char *p = path;
    while (*p != '\0') {
        while (*p == '/')
            p++;
        const char *start = p;
        while (*p != '\0' && *p != '/')
            p++;
        size_t n = (size_t)(p - start);
        if (n == 2 && start[0] == '.' && start[1] == '.')
            return 1;
    }
    return 0;
}

/* Resolve out_path's parent and require it to be instance_dir or below.
 * Both are realpath'd, so symlinked parents cannot escape.  Writes the
 * realpath'd file path into resolved. */
static int resolve_inside(const char *out_path, const char *instance_dir,
                          char *resolved, size_t cap, char *detail,
                          size_t detail_cap)
{
    if (out_path == NULL || out_path[0] == '\0' || instance_dir == NULL ||
        instance_dir[0] == '\0') {
        set_detail(detail, detail_cap, "empty-path");
        return -1;
    }
    if (strchr(out_path, '\n') != NULL || strchr(out_path, '\r') != NULL) {
        set_detail(detail, detail_cap, "control-char-path");
        return -1;
    }
    if (has_dotdot(out_path)) {
        set_detail(detail, detail_cap, "parent-escape");
        return -1;
    }
    const char *slash = strrchr(out_path, '/');
    const char *base;
    char parent[PATH_MAX];
    if (slash == NULL) {
        snprintf(parent, sizeof(parent), ".");
        base = out_path;
    } else {
        size_t plen = (size_t)(slash - out_path);
        if (plen >= sizeof(parent)) {
            set_detail(detail, detail_cap, "path-too-long");
            return -1;
        }
        if (plen == 0) {
            parent[0] = '/';
            parent[1] = '\0';
        } else {
            memcpy(parent, out_path, plen);
            parent[plen] = '\0';
        }
        base = slash + 1;
    }
    if (base[0] == '\0' || strcmp(base, ".") == 0 || strcmp(base, "..") == 0) {
        set_detail(detail, detail_cap, "bad-basename");
        return -1;
    }
    char rp_parent[PATH_MAX];
    char rp_inst[PATH_MAX];
    if (realpath(parent, rp_parent) == NULL) {
        set_detail(detail, detail_cap, "parent-unresolved");
        return -1;
    }
    if (realpath(instance_dir, rp_inst) == NULL) {
        set_detail(detail, detail_cap, "instance-unresolved");
        return -1;
    }
    size_t ilen = strlen(rp_inst);
    int inside = strcmp(rp_parent, rp_inst) == 0 ||
                 (strncmp(rp_parent, rp_inst, ilen) == 0 && rp_parent[ilen] == '/');
    if (!inside) {
        set_detail(detail, detail_cap, "outside-instance");
        return -1;
    }
    int n = snprintf(resolved, cap, "%s/%s", rp_parent, base);
    if (n < 0 || (size_t)n >= cap) {
        set_detail(detail, detail_cap, "path-too-long");
        return -1;
    }
    return 0;
}

static int write_all(int fd, const unsigned char *buf, size_t len)
{
    size_t off = 0;
    while (off < len) {
        ssize_t n = write(fd, buf + off, len - off);
        if (n < 0) {
            if (errno == EINTR)
                continue;
            return -1;
        }
        off += (size_t)n;
    }
    return 0;
}

static HapsimFrameStatus serialize_and_write(const HapsimFrameConfig *cfg,
                                             const DrawList *dl,
                                             const unsigned char *px,
                                             char hash_hex[65], char *detail,
                                             size_t detail_cap)
{
    const char *format = cfg->format != NULL ? cfg->format : "rgba";
    unsigned char *file = NULL;
    size_t file_len = 0;

    if (strcmp(format, "png") == 0) {
        file = png_encode(px, dl->width, dl->height, &file_len, detail,
                          detail_cap);
        if (file == NULL)
            return HAPSIM_FRAME_PNG_FAILED;
    } else {
        char header[256];
        int hlen;
        if (strcmp(format, "pam") == 0) {
            hlen = snprintf(header, sizeof(header),
                            "P7\nWIDTH %d\nHEIGHT %d\nDEPTH 4\nMAXVAL 255\n"
                            "TUPLTYPE RGB_ALPHA\nENDHDR\n",
                            dl->width, dl->height);
        } else if (strcmp(format, "rgba") == 0) {
            hlen = snprintf(header, sizeof(header),
                            "HAPSIMFRAME 1\nformat=rgba8\nwidth=%d\nheight=%d\n"
                            "stride=%d\nframe=%ld\nENDHDR\n",
                            dl->width, dl->height, dl->width * 4, dl->frame);
        } else {
            set_detail(detail, detail_cap, "unknown-format");
            return HAPSIM_FRAME_RASTER_FAILED;
        }
        if (hlen < 0 || (size_t)hlen >= sizeof(header)) {
            set_detail(detail, detail_cap, "header-too-long");
            return HAPSIM_FRAME_RASTER_FAILED;
        }
        size_t pix = (size_t)dl->width * (size_t)dl->height * 4u;
        file_len = (size_t)hlen + pix;
        file = malloc(file_len);
        if (file == NULL) {
            set_detail(detail, detail_cap, "write-oom");
            return HAPSIM_FRAME_RASTER_FAILED;
        }
        memcpy(file, header, (size_t)hlen);
        memcpy(file + hlen, px, pix);
    }

    HapsimSha256 sha;
    hapsim_sha256_init(&sha);
    hapsim_sha256_update(&sha, file, file_len);
    hapsim_sha256_hex(&sha, hash_hex);

    char resolved[PATH_MAX];
    if (resolve_inside(cfg->out_path, cfg->instance_dir, resolved,
                       sizeof(resolved), detail, detail_cap) != 0) {
        free(file);
        return HAPSIM_FRAME_OPEN_FAILED;
    }

    int flags = O_WRONLY | O_CREAT | O_CLOEXEC | O_NOFOLLOW;
    flags |= cfg->force ? O_TRUNC : O_EXCL;
    int fd = open(resolved, flags, 0600);
    if (fd < 0) {
        set_detail(detail, detail_cap,
                   errno == EEXIST ? "exists" : "open");
        free(file);
        return HAPSIM_FRAME_OPEN_FAILED;
    }
    /* Enforce 0600 regardless of umask. */
    if (fchmod(fd, 0600) != 0) {
        close(fd);
        unlink(resolved);
        set_detail(detail, detail_cap, "chmod");
        free(file);
        return HAPSIM_FRAME_OPEN_FAILED;
    }
    if (write_all(fd, file, file_len) != 0) {
        close(fd);
        unlink(resolved);
        set_detail(detail, detail_cap, "write");
        free(file);
        return HAPSIM_FRAME_OPEN_FAILED;
    }
    free(file);
    if (close(fd) != 0) {
        unlink(resolved);
        set_detail(detail, detail_cap, "close");
        return HAPSIM_FRAME_OPEN_FAILED;
    }
    return HAPSIM_FRAME_OK;
}

HapsimFrameStatus hapsim_frame_sink_write(const HapsimFrameConfig *cfg,
                                          const char *draw_list, char hash_hex[65],
                                          long *frame_out, char *detail,
                                          size_t detail_cap)
{
    if (detail != NULL && detail_cap > 0)
        detail[0] = '\0';
    if (hash_hex != NULL)
        hash_hex[0] = '\0';
    if (frame_out != NULL)
        *frame_out = 0;
    if (cfg == NULL || draw_list == NULL) {
        set_detail(detail, detail_cap, "null-argument");
        return HAPSIM_FRAME_RASTER_FAILED;
    }
    if (strlen(draw_list) > MAX_SOURCE) {
        set_detail(detail, detail_cap, "draw-too-large");
        return HAPSIM_FRAME_RASTER_FAILED;
    }
    if (cfg->width < 1 || cfg->height < 1 ||
        cfg->width > HAPSIM_FRAME_MAX_DIM || cfg->height > HAPSIM_FRAME_MAX_DIM ||
        (unsigned long)cfg->width * (unsigned long)cfg->height >
            HAPSIM_FRAME_MAX_PIXELS) {
        set_detail(detail, detail_cap, "size-out-of-range");
        return HAPSIM_FRAME_SIZE_INVALID;
    }

    DrawList dl;
    if (parse_draw_list(draw_list, &dl, detail, detail_cap) != 0) {
        free(dl.prims);
        free(dl.texts);
        return HAPSIM_FRAME_RASTER_FAILED;
    }
    if (dl.width != cfg->width || dl.height != cfg->height) {
        set_detail(detail, detail_cap, "size-mismatch");
        free(dl.prims);
        free(dl.texts);
        return HAPSIM_FRAME_RASTER_FAILED;
    }
    if (frame_out != NULL)
        *frame_out = dl.frame;

    size_t npix = (size_t)dl.width * (size_t)dl.height;
    unsigned char *px = malloc(npix * 4u);
    if (px == NULL) {
        set_detail(detail, detail_cap, "raster-oom");
        free(dl.prims);
        free(dl.texts);
        return HAPSIM_FRAME_RASTER_FAILED;
    }
    fill_rect(px, dl.width, dl.height, 0, 0, dl.width, dl.height, dl.bg);
    for (size_t i = 0; i < dl.nprims; i++) {
        Prim *pr = &dl.prims[i];
        if (pr->is_text) {
            draw_text(px, dl.width, dl.height, pr, dl.texts + pr->text_off);
        } else {
            fill_rect(px, dl.width, dl.height, pr->x, pr->y, pr->w, pr->h,
                      pr->color);
        }
    }

    HapsimFrameStatus st = serialize_and_write(cfg, &dl, px, hash_hex, detail,
                                               detail_cap);
    free(px);
    free(dl.prims);
    free(dl.texts);
    return st;
}
