/*
 * Native VLC 3.x demux plugin (`libaura_plugin.so` / `libaura_plugin.dll` / `.dylib`)
 * enabling VLC to open, seek, and play `.aura` lossless & 3D spatial audio files directly.
 *
 * Backed by the zero-dependency pure-Rust `libaura_c.a` static library (shared with the
 * macOS MediaExtension & FFmpeg plugins).
 *
 * SPDX-License-Identifier: MIT OR Apache-2.0
 */

#ifdef HAVE_CONFIG_H
# include "config.h"
#endif

#include <limits.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

#include <vlc_common.h>
#include <vlc_plugin.h>
#include <vlc_demux.h>
#include <vlc_aout.h>
#include <vlc_es.h>
#include <vlc_fourcc.h>

#include "aura_c.h"

#define AURA_MAX_INPUT_BYTES (UINT64_C(512) * UINT64_C(1024) * UINT64_C(1024))
#define AURA_CHUNK_FRAMES    UINT64_C(4096)

struct demux_sys_t {
    AuraHandle  *handle;
    AuraCInfo    info;
    uint32_t     frame_bytes;
    uint64_t     cursor_frame;
    es_out_id_t *es;
};

static int Open(vlc_object_t *obj);
static void Close(vlc_object_t *obj);
static int Demux(demux_t *demux);
static int Control(demux_t *demux, int query, va_list args);

vlc_module_begin()
    set_shortname("AURA")
    set_description("AURA lossless & 3D spatial audio demuxer")
    set_category(CAT_INPUT)
    set_subcategory(SUBCAT_INPUT_DEMUX)
    set_capability("demux", 60)
    set_callbacks(Open, Close)
    add_shortcut("aura")
vlc_module_end()

static bool has_aura_extension(const char *path)
{
    size_t n;
    if (!path)
        return false;
    n = strlen(path);
    /* Ignore trailing query/fragment if present in URI locations. */
    const char *q = strpbrk(path, "?#");
    if (q)
        n = (size_t)(q - path);
    return n >= 5 && strncasecmp(path + n - 5, ".aura", 5) == 0;
}

static uint32_t channel_mask_for(uint16_t channels)
{
    switch (channels) {
        case 1: return AOUT_CHAN_CENTER;
        case 2: return AOUT_CHANS_2_0;
        case 3: return AOUT_CHANS_3_0;
        case 4: return AOUT_CHANS_4_0;
        case 5: return AOUT_CHANS_5_0;
        case 6: return AOUT_CHANS_5_1;
        case 8: return AOUT_CHANS_7_1;
        default: return 0;
    }
}

static uint64_t muldiv_u64_sat(uint64_t a, uint64_t b, uint64_t d, uint64_t cap)
{
    if (d == 0 || a == 0 || b == 0)
        return 0;
    uint64_t q = a / d;
    uint64_t r = a % d;
    if (q > cap / b)
        return cap;
    uint64_t hi = q * b;
    /* r < d; avoid overflow when r * b fits or split via scaling. */
    uint64_t lo = (r <= UINT64_MAX / b) ? ((r * b) / d) : (uint64_t)(((double)r * (double)b) / (double)d);
    if (lo > cap - hi)
        return cap;
    return hi + lo;
}

static mtime_t frames_to_ticks(uint64_t frames, uint32_t sample_rate)
{
    return (mtime_t)muldiv_u64_sat(frames, (uint64_t)CLOCK_FREQ, (uint64_t)sample_rate, (uint64_t)INT64_MAX);
}

static uint64_t ticks_to_frames(mtime_t ticks, uint32_t sample_rate, uint64_t total_frames)
{
    if (ticks <= 0 || sample_rate == 0)
        return 0;
    return muldiv_u64_sat((uint64_t)ticks, (uint64_t)sample_rate, (uint64_t)CLOCK_FREQ, total_frames);
}

static int Open(vlc_object_t *obj)
{
    demux_t *demux = (demux_t *)obj;
    const uint8_t *peek = NULL;
    ssize_t peeked;
    bool is_aura_magic = false;
    bool is_renamed_wav = false;
    uint64_t file_size = 0;
    uint8_t *raw = NULL;
    size_t got_total = 0;
    char err_buf[256] = {0};
    AuraHandle *handle = NULL;
    AuraCInfo info;
    vlc_fourcc_t codec;
    es_format_t fmt;
    demux_sys_t *sys = NULL;

    peeked = vlc_stream_Peek(demux->s, &peek, 12);
    if (peeked < 8 || !peek)
        return VLC_EGENERIC;

    if (memcmp(peek, "AURA\x00\x01\x00\x00", 8) == 0) {
        is_aura_magic = true;
    } else if (peeked >= 12 &&
               (memcmp(peek, "RIFF", 4) == 0 || memcmp(peek, "RF64", 4) == 0) &&
               memcmp(peek + 8, "WAVE", 4) == 0 &&
               (has_aura_extension(demux->psz_file) || has_aura_extension(demux->psz_location))) {
        is_renamed_wav = true;
    }

    if (!is_aura_magic && !is_renamed_wav)
        return VLC_EGENERIC;

    if (vlc_stream_GetSize(demux->s, &file_size) != VLC_SUCCESS ||
        file_size <= 8 || file_size > AURA_MAX_INPUT_BYTES) {
        msg_Err(demux, "Unsupported or unknown .aura stream size: %" PRIu64, file_size);
        return VLC_EGENERIC;
    }

    raw = malloc((size_t)file_size);
    if (!raw)
        return VLC_ENOMEM;

    while (got_total < (size_t)file_size) {
        ssize_t n = vlc_stream_Read(demux->s, raw + got_total, (size_t)file_size - got_total);
        if (n <= 0)
            break;
        got_total += (size_t)n;
    }
    if (got_total != (size_t)file_size) {
        msg_Err(demux, "Truncated read while loading .aura file (%zu / %" PRIu64 ")", got_total, file_size);
        free(raw);
        return VLC_EGENERIC;
    }

    handle = aura_c_open(raw, got_total, err_buf, sizeof(err_buf));
    free(raw);
    if (!handle) {
        msg_Err(demux, "Failed to decode .aura: %s", err_buf[0] ? err_buf : "invalid file");
        return VLC_EGENERIC;
    }

    memset(&info, 0, sizeof(info));
    if (aura_c_info(handle, &info) != 0 ||
        info.sample_rate == 0 ||
        info.channels == 0 || info.channels > 16) {
        aura_c_close(handle);
        return VLC_EGENERIC;
    }

    if (info.is_float && info.bits_per_sample == 32) {
        codec = VLC_CODEC_F32L;
    } else if (!info.is_float && info.bits_per_sample == 16) {
        codec = VLC_CODEC_S16L;
    } else if (!info.is_float && info.bits_per_sample == 24) {
        codec = VLC_CODEC_S24L;
    } else if (!info.is_float && info.bits_per_sample == 32) {
        codec = VLC_CODEC_S32L;
    } else {
        aura_c_close(handle);
        return VLC_EGENERIC;
    }

    sys = calloc(1, sizeof(*sys));
    if (!sys) {
        aura_c_close(handle);
        return VLC_ENOMEM;
    }
    sys->handle = handle;
    sys->info = info;
    sys->frame_bytes = (uint32_t)info.channels * (uint32_t)(info.bits_per_sample / 8);
    sys->cursor_frame = 0;

    es_format_Init(&fmt, AUDIO_ES, codec);
    fmt.audio.i_format = codec;
    fmt.audio.i_rate = info.sample_rate;
    fmt.audio.i_channels = info.channels;
    fmt.audio.i_bitspersample = info.bits_per_sample;
    fmt.audio.i_blockalign = sys->frame_bytes;
    fmt.audio.i_physical_channels = channel_mask_for(info.channels);
    uint64_t bitrate = (uint64_t)info.sample_rate * (uint64_t)sys->frame_bytes * UINT64_C(8);
    fmt.i_bitrate = bitrate > (uint64_t)INT_MAX ? INT_MAX : (int)bitrate;

    sys->es = es_out_Add(demux->out, &fmt);
    es_format_Clean(&fmt);
    if (!sys->es) {
        aura_c_close(handle);
        free(sys);
        return VLC_ENOMEM;
    }

    demux->p_sys = sys;
    demux->pf_demux = Demux;
    demux->pf_control = Control;
    return VLC_SUCCESS;
}

static void Close(vlc_object_t *obj)
{
    demux_t *demux = (demux_t *)obj;
    demux_sys_t *sys = demux->p_sys;
    if (sys) {
        if (sys->handle)
            aura_c_close(sys->handle);
        free(sys);
    }
}

static int Demux(demux_t *demux)
{
    demux_sys_t *sys = demux->p_sys;
    uint64_t remaining;
    uint64_t want;
    size_t chunk_bytes;
    block_t *blk;
    int64_t got;
    mtime_t pts;

    if (sys->cursor_frame >= sys->info.total_frames)
        return VLC_DEMUXER_EOF;

    remaining = sys->info.total_frames - sys->cursor_frame;
    want = remaining < AURA_CHUNK_FRAMES ? remaining : AURA_CHUNK_FRAMES;
    chunk_bytes = (size_t)want * sys->frame_bytes;

    blk = block_Alloc(chunk_bytes);
    if (!blk)
        return VLC_DEMUXER_EGENERIC;

    got = aura_c_read_pcm(sys->handle, sys->cursor_frame, want, blk->p_buffer, chunk_bytes);
    if (got <= 0) {
        block_Release(blk);
        return got == 0 ? VLC_DEMUXER_EOF : VLC_DEMUXER_EGENERIC;
    }

    blk->i_buffer = (size_t)got * sys->frame_bytes;
    pts = VLC_TS_0 + frames_to_ticks(sys->cursor_frame, sys->info.sample_rate);
    blk->i_pts = pts;
    blk->i_dts = pts;
    blk->i_length = frames_to_ticks((uint64_t)got, sys->info.sample_rate);

    es_out_SetPCR(demux->out, pts);
    es_out_Send(demux->out, sys->es, blk);
    sys->cursor_frame += (uint64_t)got;
    return VLC_DEMUXER_SUCCESS;
}

static int Control(demux_t *demux, int query, va_list args)
{
    demux_sys_t *sys = demux->p_sys;

    switch (query) {
        case DEMUX_CAN_SEEK:
        case DEMUX_CAN_PAUSE:
        case DEMUX_CAN_CONTROL_PACE:
            *va_arg(args, bool *) = true;
            return VLC_SUCCESS;

        case DEMUX_GET_PTS_DELAY:
            *va_arg(args, int64_t *) = INT64_C(300000);
            return VLC_SUCCESS;

        case DEMUX_GET_LENGTH:
            *va_arg(args, int64_t *) = frames_to_ticks(sys->info.total_frames, sys->info.sample_rate);
            return VLC_SUCCESS;

        case DEMUX_GET_TIME:
            *va_arg(args, int64_t *) = frames_to_ticks(sys->cursor_frame, sys->info.sample_rate);
            return VLC_SUCCESS;

        case DEMUX_SET_TIME: {
            mtime_t target = va_arg(args, int64_t);
            sys->cursor_frame = ticks_to_frames(target, sys->info.sample_rate, sys->info.total_frames);
            es_out_Control(demux->out, ES_OUT_RESET_PCR);
            return VLC_SUCCESS;
        }

        case DEMUX_GET_POSITION: {
            double *pos = va_arg(args, double *);
            *pos = sys->info.total_frames > 0
                ? (double)sys->cursor_frame / (double)sys->info.total_frames
                : 0.0;
            return VLC_SUCCESS;
        }

        case DEMUX_SET_POSITION: {
            double pos = va_arg(args, double);
            if (!(pos >= 0.0)) pos = 0.0;
            if (pos >= 1.0) {
                sys->cursor_frame = sys->info.total_frames;
            } else {
                uint64_t f = (uint64_t)(pos * (double)sys->info.total_frames);
                sys->cursor_frame = f > sys->info.total_frames ? sys->info.total_frames : f;
            }
            es_out_Control(demux->out, ES_OUT_RESET_PCR);
            return VLC_SUCCESS;
        }

        default:
            return VLC_EGENERIC;
    }
}
