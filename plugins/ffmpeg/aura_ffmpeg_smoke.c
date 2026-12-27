#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "libavcodec/avcodec.h"
#include "libavformat/avformat.h"
#include "libavutil/mem.h"

extern const AVInputFormat ff_aura_demuxer;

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
        assert(ff_aura_demuxer.read_probe(&good_pd) == AVPROBE_SCORE_MAX);
        assert(ff_aura_demuxer.read_probe(&bad_pd) == 0);
    }

    fmt = avformat_alloc_context();
    assert(fmt != NULL);
    ret = avformat_open_input(&fmt, path, &ff_aura_demuxer, NULL);
    if (ret < 0) {
        fprintf(stderr, "avformat_open_input failed: %d\n", ret);
        return 1;
    }

    assert(fmt->nb_streams == 1);
    assert(fmt->streams[0]->codecpar->sample_rate > 0);
    assert(fmt->streams[0]->codecpar->ch_layout.nb_channels > 0);
    printf("FFMPEG_SMOKE OPEN: codec=%s rate=%d Hz ch=%d bits=%d dur_samples=%lld dur_us=%lld\n",
           avcodec_get_name(fmt->streams[0]->codecpar->codec_id),
           fmt->streams[0]->codecpar->sample_rate,
           fmt->streams[0]->codecpar->ch_layout.nb_channels,
           fmt->streams[0]->codecpar->bits_per_raw_sample,
           (long long)fmt->streams[0]->duration,
           (long long)fmt->duration);

    pkt = av_packet_alloc();
    assert(pkt != NULL);
    while ((ret = av_read_frame(fmt, pkt)) >= 0) {
        assert(pkt->size > 0);
        total_frames += pkt->duration;
        packets++;
        av_packet_unref(pkt);
    }
    assert(ret == AVERROR_EOF);
    assert(total_frames == fmt->streams[0]->duration);
    printf("FFMPEG_SMOKE READ: packets=%d total_frames=%lld\n", packets, (long long)total_frames);

    /* Sample-accurate seek test to halfway through the track. */
    {
        int64_t mid = fmt->streams[0]->duration / 2;
        ret = av_seek_frame(fmt, 0, mid, 0);
        assert(ret >= 0);
        ret = av_read_frame(fmt, pkt);
        assert(ret >= 0);
        assert(pkt->pts == mid);
        printf("FFMPEG_SMOKE SEEK: target=%lld got_pts=%lld duration=%lld\n",
               (long long)mid, (long long)pkt->pts, (long long)pkt->duration);
        av_packet_unref(pkt);
    }

    av_packet_free(&pkt);
    avformat_close_input(&fmt);
    printf("FFMPEG_SMOKE PASS\n");
    return 0;
}
