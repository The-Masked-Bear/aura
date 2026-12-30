#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "libavcodec/avcodec.h"
#include "libavformat/avformat.h"
#include "libavutil/mem.h"

extern size_t aura_ff_priv_data_size(void);
extern int    aura_ff_probe(const AVProbeData *p);
extern int    aura_ff_read_header(AVFormatContext *s);
extern int    aura_ff_read_packet(AVFormatContext *s, AVPacket *pkt);
extern int    aura_ff_read_seek(AVFormatContext *s, int stream_index, int64_t ts, int flags);
extern int    aura_ff_read_close(AVFormatContext *s);

int main(int argc, char **argv)
{
    const char *path;
    AVFormatContext *fmt = NULL;
    AVPacket *pkt = NULL;
    int ret;
    int64_t total_frames = 0;
    int packets = 0;

    if (argc < 2) {
        fprintf(stderr, "Usage: %s <path-to-file.aura>\n", argv[0]);
        return 2;
    }
    path = argv[1];

    /* Verify probe detects genuine .aura magic and rejects random bytes. */
    {
        uint8_t good_hdr[8] = { 'A', 'U', 'R', 'A', 0, 1, 0, 0 };
        uint8_t bad_hdr[8]  = { 'I', 'D', '3', 3, 0, 0, 0, 0 };
        AVProbeData good_pd = { .buf = good_hdr, .buf_size = 8 };
        AVProbeData bad_pd  = { .buf = bad_hdr,  .buf_size = 8 };
        assert(aura_ff_probe(&good_pd) == AVPROBE_SCORE_MAX);
        assert(aura_ff_probe(&bad_pd) == 0);
    }

    fmt = avformat_alloc_context();
    assert(fmt != NULL);
    fmt->priv_data = calloc(1, aura_ff_priv_data_size());
    assert(fmt->priv_data != NULL);
    ret = avio_open(&fmt->pb, path, AVIO_FLAG_READ);
    if (ret < 0) {
        fprintf(stderr, "avio_open failed: %d\n", ret);
        free(fmt->priv_data);
        fmt->priv_data = NULL;
        avformat_free_context(fmt);
        return 1;
    }

    ret = aura_ff_read_header(fmt);
    if (ret < 0) {
        fprintf(stderr, "aura_ff_read_header failed: %d\n", ret);
        avio_closep(&fmt->pb);
        free(fmt->priv_data);
        fmt->priv_data = NULL;
        avformat_free_context(fmt);
        return 1;
    }

    assert(fmt->nb_streams == 1);
    assert(fmt->streams[0]->codecpar->sample_rate > 0);
#if LIBAVUTIL_VERSION_MAJOR >= 58 || (LIBAVUTIL_VERSION_MAJOR == 57 && LIBAVUTIL_VERSION_MINOR >= 24)
    {
        int ch = fmt->streams[0]->codecpar->ch_layout.nb_channels;
        assert(ch > 0);
        printf("FFMPEG_SMOKE OPEN: codec=%s rate=%d Hz ch=%d bits=%d dur_samples=%lld dur_us=%lld\n",
               avcodec_get_name(fmt->streams[0]->codecpar->codec_id),
               fmt->streams[0]->codecpar->sample_rate,
               ch,
               fmt->streams[0]->codecpar->bits_per_raw_sample,
               (long long)fmt->streams[0]->duration,
               (long long)fmt->duration);
    }
#else
    printf("FFMPEG_SMOKE OPEN: codec=%s rate=%d Hz ch=%d bits=%d dur_samples=%lld dur_us=%lld\n",
           avcodec_get_name(fmt->streams[0]->codecpar->codec_id),
           fmt->streams[0]->codecpar->sample_rate,
           fmt->streams[0]->codecpar->channels,
           fmt->streams[0]->codecpar->bits_per_raw_sample,
           (long long)fmt->streams[0]->duration,
           (long long)fmt->duration);
#endif

    pkt = av_packet_alloc();
    assert(pkt != NULL);
    while ((ret = aura_ff_read_packet(fmt, pkt)) >= 0) {
        assert(pkt->size > 0);
        total_frames += pkt->duration;
        packets++;
        av_packet_unref(pkt);
    }
    assert(ret == AVERROR_EOF);
    assert(total_frames == fmt->streams[0]->duration);
    printf("FFMPEG_SMOKE READ: packets=%d total_frames=%lld\n", packets, (long long)total_frames);

    /* Sample-accurate seek test to halfway through the track. */
    if (fmt->streams[0]->duration > 0) {
        int64_t mid = fmt->streams[0]->duration / 2;
        ret = aura_ff_read_seek(fmt, 0, mid, 0);
        assert(ret >= 0);
        ret = aura_ff_read_packet(fmt, pkt);
        assert(ret >= 0);
        assert(pkt->pts == mid);
        printf("FFMPEG_SMOKE SEEK: target=%lld got_pts=%lld duration=%lld\n",
               (long long)mid, (long long)pkt->pts, (long long)pkt->duration);
        av_packet_unref(pkt);

        ret = aura_ff_read_seek(fmt, -1, 0, 0);
        assert(ret >= 0);
        ret = aura_ff_read_packet(fmt, pkt);
        assert(ret >= 0 && pkt->pts == 0);
        av_packet_unref(pkt);

        assert(aura_ff_read_seek(fmt, 5, 0, 0) < 0);
        assert(aura_ff_read_seek(fmt, 0, 0, AVSEEK_FLAG_BYTE) < 0);
    }

    av_packet_free(&pkt);
    aura_ff_read_close(fmt);
    avio_closep(&fmt->pb);
    free(fmt->priv_data);
    fmt->priv_data = NULL;
    avformat_free_context(fmt);
    printf("FFMPEG_SMOKE PASS\n");
    return 0;
}
