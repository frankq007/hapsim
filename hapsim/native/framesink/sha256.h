/*
 * sha256.h — a small, dependency-free SHA-256 for the P5-D1 frame sink.
 *
 * The frame event must carry a hash of exactly the bytes written to disk, so
 * the same input can be checked in two places (the event and `sha256sum` of
 * the file).  The engine has no crypto library and must not add one, so this
 * is the standard FIPS 180-4 algorithm in ~100 lines.
 */
#ifndef HAPSIM_SHA256_H
#define HAPSIM_SHA256_H

#include <stddef.h>
#include <stdint.h>

typedef struct {
    uint32_t state[8];
    uint64_t bits;
    unsigned char block[64];
    size_t block_len;
} HapsimSha256;

void hapsim_sha256_init(HapsimSha256 *ctx);
void hapsim_sha256_update(HapsimSha256 *ctx, const void *data, size_t len);
/* Writes 64 lowercase hex digits plus a NUL into out (needs 65 bytes). */
void hapsim_sha256_hex(HapsimSha256 *ctx, char out[65]);

#endif /* HAPSIM_SHA256_H */
