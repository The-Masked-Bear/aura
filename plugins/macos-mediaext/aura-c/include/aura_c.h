#ifndef AURA_C_H
#define AURA_C_H

#include <stdint.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct AuraHandle AuraHandle;

typedef struct AuraCInfo {
    uint32_t sample_rate;
    uint16_t channels;
    uint16_t bits_per_sample;
    uint32_t is_float;
    uint64_t total_frames;
    double duration_sec;
} AuraCInfo;

/* Open and decode a BLAKE3-verified PCM/Float .aura buffer (or unverified WAV/RF64 fallback).
 * DSD1 1-bit .aura files are not supported by libaura_c. */
AuraHandle *aura_c_open(const uint8_t *data, size_t len, char *err_buf, size_t err_cap);

/* Fill stream format info for an open handle. Returns 0 on success, -1 on null input. */
int aura_c_info(const AuraHandle *handle, AuraCInfo *out_info);

/* Read up to max_frames of interleaved little-endian PCM/Float32 samples starting at start_frame.
 * Returns number of frames written, or -1 on error. */
int64_t aura_c_read_pcm(
    const AuraHandle *handle,
    uint64_t start_frame,
    uint64_t max_frames,
    uint8_t *out_buf,
    size_t out_buf_bytes
);

/* Free an AuraHandle allocated by aura_c_open. */
void aura_c_close(AuraHandle *handle);

#ifdef __cplusplus
}
#endif

#endif /* AURA_C_H */
