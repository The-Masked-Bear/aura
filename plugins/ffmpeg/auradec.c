/*
 * AURA (.aura) lossless and 3D spatial audio demuxer for FFmpeg libavformat.
 *
 * Backed by the zero-dependency pure-Rust `libaura_c.a` static library so it supports
 * full AURA v1.0 & v1.1 spatial containers, Reed-Solomon FEC, DSD, and BLAKE3 verification.
 * Because decoded PCM is emitted directly as standard PCM codec IDs, ffmpeg, ffprobe,
 * ffplay, mpv, and any libavformat-based player get native support without a second codec.
 *
 * Compatible with FFmpeg 5.x, 6.x, 7.x, and 8.x:
 *   - Define `AURA_FFMPEG_IN_TREE` inside an FFmpeg source tree (`FFInputFormat`).
 *   - Without `AURA_FFMPEG_IN_TREE`, exposes portable `aura_ff_*` entry points for
 *     standalone linking and smoke-testing across any libavformat major version.
 *
 * SPDX-License-Identifier: MIT OR Apache-2.0
 */

#include <limits.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include "libavcodec/avcodec.h"
#include "libavformat/avformat.h"
#include "libavutil/channel_layout.h"
#include "libavutil/intreadwrite.h"
#include "libavutil/mathematics.h"
#include "libavutil/mem.h"

#include "aura_c.h"

#define AURA_MAX_INPUT_BYTES (512U * 1024U * 1024U)
#define AURA_CHUNK_FRAMES    4096U

typedef struct AuraDemuxContext {
    AuraHandle *handle;
    AuraCInfo   info;
    uint32_t    frame_bytes;
    uint64_t    cursor_frame;
} AuraDemuxContext;

static int aura_probe(const AVProbeData *p)
{
    if (p && p->buf && p->buf_size >= 8 && memcmp(p->buf, "AURA\x00\x01\x00\x00", 8) == 0)
        return AVPROBE_SCORE_MAX;
    return 0;
}

static int aura_read_header(AVFormatContext *s)
{
    AuraDemuxContext *ctx = s->priv_data;
    AVIOContext *pb = s->pb;
    uint8_t *buf = NULL;
    size_t cap = 65536;
    size_t len = 0;
    char err_buf[256] = {0};
    AVStream *st = NULL;
    enum AVCodecID codec_id = AV_CODEC_ID_NONE;

    if (!pb)
        return AVERROR(EINVAL);

    buf = av_malloc(cap);
    if (!buf)
        return AVERROR(ENOMEM);

    for (;;) {
        int n;
        if (len == cap) {
            uint8_t *tmp;
            if (cap >= AURA_MAX_INPUT_BYTES) {
                av_free(buf);
                av_log(s, AV_LOG_ERROR, "AURA input exceeds 512 MiB limit\n");
                return AVERROR_INVALIDDATA;
            }
            cap = cap > AURA_MAX_INPUT_BYTES / 2 ? AURA_MAX_INPUT_BYTES : cap * 2;
            tmp = av_realloc(buf, cap);
            if (!tmp) {
                av_free(buf);
                return AVERROR(ENOMEM);
            }
            buf = tmp;
        }
        n = avio_read(pb, buf + len, (int)((cap - len) > (1U << 20) ? (1U << 20) : (cap - len)));
        if (n == AVERROR_EOF || n == 0)
            break;
        if (n < 0) {
            av_free(buf);
            return n;
        }
        len += (size_t)n;
    }

    ctx->handle = aura_c_open(buf, len, err_buf, sizeof(err_buf));
    av_free(buf);
    if (!ctx->handle) {
        av_log(s, AV_LOG_ERROR, "Failed to open AURA stream: %s\n", err_buf[0] ? err_buf : "invalid file");
        return AVERROR_INVALIDDATA;
    }

    if (aura_c_info(ctx->handle, &ctx->info) != 0 ||
        ctx->info.sample_rate == 0 ||
        ctx->info.sample_rate > (uint32_t)INT_MAX ||
        ctx->info.channels == 0 || ctx->info.channels > 16 ||
        ctx->info.total_frames > (uint64_t)INT64_MAX) {
        aura_c_close(ctx->handle);
        ctx->handle = NULL;
        return AVERROR_INVALIDDATA;
    }

    if (ctx->info.is_float && ctx->info.bits_per_sample == 32) {
        codec_id = AV_CODEC_ID_PCM_F32LE;
    } else if (!ctx->info.is_float && ctx->info.bits_per_sample == 16) {
        codec_id = AV_CODEC_ID_PCM_S16LE;
    } else if (!ctx->info.is_float && ctx->info.bits_per_sample == 24) {
        codec_id = AV_CODEC_ID_PCM_S24LE;
    } else if (!ctx->info.is_float && ctx->info.bits_per_sample == 32) {
        codec_id = AV_CODEC_ID_PCM_S32LE;
    } else {
        aura_c_close(ctx->handle);
        ctx->handle = NULL;
        return AVERROR_PATCHWELCOME;
    }

    ctx->frame_bytes = (uint32_t)ctx->info.channels * (uint32_t)(ctx->info.bits_per_sample / 8);
    ctx->cursor_frame = 0;

    st = avformat_new_stream(s, NULL);
    if (!st) {
        aura_c_close(ctx->handle);
        ctx->handle = NULL;
        return AVERROR(ENOMEM);
    }

    st->codecpar->codec_type = AVMEDIA_TYPE_AUDIO;
    st->codecpar->codec_id = codec_id;
    st->codecpar->sample_rate = (int)ctx->info.sample_rate;
    st->codecpar->bits_per_coded_sample = (int)ctx->info.bits_per_sample;
    st->codecpar->bits_per_raw_sample = (int)ctx->info.bits_per_sample;
    st->codecpar->block_align = (int)ctx->frame_bytes;
    st->codecpar->bit_rate = (int64_t)ctx->info.sample_rate * (int64_t)ctx->frame_bytes * 8;
#if LIBAVUTIL_VERSION_MAJOR >= 58 || (LIBAVUTIL_VERSION_MAJOR == 57 && LIBAVUTIL_VERSION_MINOR >= 24)
    av_channel_layout_default(&st->codecpar->ch_layout, ctx->info.channels);
    if (st->codecpar->ch_layout.nb_channels <= 0) {
        st->codecpar->ch_layout.order = AV_CHANNEL_ORDER_UNSPEC;
        st->codecpar->ch_layout.nb_channels = ctx->info.channels;
    }
#else
    st->codecpar->channels = ctx->info.channels;
    st->codecpar->channel_layout = (uint64_t)av_get_default_channel_layout(ctx->info.channels);
#endif

    st->time_base = (AVRational){ 1, (int)ctx->info.sample_rate };
    st->start_time = 0;
    st->duration = (int64_t)ctx->info.total_frames;
    s->duration = av_rescale_q((int64_t)ctx->info.total_frames, st->time_base, AV_TIME_BASE_Q);
    return 0;
}

static int aura_read_packet(AVFormatContext *s, AVPacket *pkt)
{
    AuraDemuxContext *ctx = s->priv_data;
    uint64_t remaining;
    uint64_t want;
    int byte_len;
    int64_t got;
    int ret;

    if (!ctx->handle || ctx->cursor_frame >= ctx->info.total_frames)
        return AVERROR_EOF;

    remaining = ctx->info.total_frames - ctx->cursor_frame;
    want = remaining < AURA_CHUNK_FRAMES ? remaining : AURA_CHUNK_FRAMES;
    byte_len = (int)(want * ctx->frame_bytes);

    ret = av_new_packet(pkt, byte_len);
    if (ret < 0)
        return ret;

    got = aura_c_read_pcm(ctx->handle, ctx->cursor_frame, want, pkt->data, (size_t)byte_len);
    if (got <= 0) {
        av_packet_unref(pkt);
        return got == 0 ? AVERROR_EOF : AVERROR_INVALIDDATA;
    }

    pkt->size = (int)((uint64_t)got * ctx->frame_bytes);
    pkt->pts = (int64_t)ctx->cursor_frame;
    pkt->dts = (int64_t)ctx->cursor_frame;
    pkt->duration = got;
    pkt->stream_index = 0;
    ctx->cursor_frame += (uint64_t)got;
    return 0;
}

static int aura_read_seek(AVFormatContext *s, int stream_index, int64_t timestamp, int flags)
{
    AuraDemuxContext *ctx = s->priv_data;
    int64_t target_frame;

    if (!ctx->handle)
        return AVERROR(EINVAL);
    if (flags & AVSEEK_FLAG_BYTE)
        return AVERROR(ENOSYS);
    if (stream_index == -1) {
        AVRational tb = { 1, (int)ctx->info.sample_rate };
        target_frame = timestamp <= 0 ? 0 : av_rescale_q(timestamp, AV_TIME_BASE_Q, tb);
    } else if (stream_index == 0) {
        target_frame = timestamp;
    } else {
        return AVERROR(EINVAL);
    }

    if (target_frame <= 0) {
        ctx->cursor_frame = 0;
    } else if ((uint64_t)target_frame >= ctx->info.total_frames) {
        ctx->cursor_frame = ctx->info.total_frames;
    } else {
        ctx->cursor_frame = (uint64_t)target_frame;
    }
    return 0;
}

static int aura_read_close(AVFormatContext *s)
{
    AuraDemuxContext *ctx = s->priv_data;
    if (ctx->handle) {
        aura_c_close(ctx->handle);
        ctx->handle = NULL;
    }
    return 0;
}

#ifdef AURA_FFMPEG_IN_TREE
#include "demux.h"
const FFInputFormat ff_aura_demuxer = {
    .p.name         = "aura",
    .p.long_name    = NULL_IF_CONFIG_SMALL("AURA lossless & 3D spatial audio"),
    .p.extensions   = "aura",
    .p.flags        = AVFMT_GENERIC_INDEX,
    .priv_data_size = sizeof(AuraDemuxContext),
    .read_probe     = aura_probe,
    .read_header    = aura_read_header,
    .read_packet    = aura_read_packet,
    .read_seek      = aura_read_seek,
    .read_close     = aura_read_close,
};
#else
/* Portable standalone entry points for FFmpeg 5/6/7/8+ where FFInputFormat is private. */
size_t aura_ff_priv_data_size(void)                { return sizeof(AuraDemuxContext); }
int    aura_ff_probe(const AVProbeData *p)         { return aura_probe(p); }
int    aura_ff_read_header(AVFormatContext *s)     { return aura_read_header(s); }
int    aura_ff_read_packet(AVFormatContext *s, AVPacket *pkt) { return aura_read_packet(s, pkt); }
int    aura_ff_read_seek(AVFormatContext *s, int stream_index, int64_t ts, int flags) {
    return aura_read_seek(s, stream_index, ts, flags);
}
int    aura_ff_read_close(AVFormatContext *s)      { return aura_read_close(s); }
#endif
