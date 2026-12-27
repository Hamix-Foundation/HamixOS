#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/hwcontext.h>
#include <libavutil/imgutils.h>
#include <libavutil/opt.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>

#ifdef HX_VAAPI
#include <libavutil/hwcontext_vaapi.h>
#include <va/va.h>
#endif
#ifdef HX_PULSE
#include <pulse/pulseaudio.h>
#else
#include <sys/ioctl.h>
#include <sys/soundcard.h>
#endif

enum { IO_BYTES = 1 << 16, KINDS = 2, MAX_SIDE = 8192, SPEAKER_CHANNELS = 2 };

static const AVRational MICROSECONDS = {1, 1000000};
static const char FORMATS[] = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,ogg,mp3,wav,flac,aac";
static const char CODECS[] =
    "h264,vp8,vp9,av1,libdav1d,aac,mp3,mp3float,opus,vorbis,flac,pcm_s16le,pcm_u8,pcm_s24le,pcm_f32le";

typedef int (*film_read_fn)(void *owner, uint8_t *into, int size);
typedef int64_t (*film_seek_fn)(void *owner, int64_t offset, int whence);

typedef struct film_source {
    AVFormatContext *format;
    AVIOContext *io;
    int streams[KINDS];
    int64_t last[KINDS];
} film_source;

typedef struct film_packet_info {
    int32_t kind;
    int32_t is_key;
    int32_t bytes;
    int64_t pts;
    int64_t dts;
    int64_t duration;
} film_packet_info;

typedef struct film_frame_info {
    int64_t pts;
    int32_t width;
    int32_t height;
    int32_t samples;
    int32_t is_hard;
} film_frame_info;

typedef struct film_decoder {
    AVCodecContext *codec;
    AVFrame *frame;
    AVFrame *plain;
    struct SwsContext *scaler;
    SwrContext *mixer;
    AVChannelLayout layout;
    int rate;
    int format;
    int speed;
} film_decoder;

static AVBufferRef *hardware;

int film_hardware(int *h264, int *vp9, int *av1)
{
#ifdef HX_VAAPI
    if (av_hwdevice_ctx_create(&hardware, AV_HWDEVICE_TYPE_VAAPI, NULL, NULL, 0) < 0)
        return 0;
    AVHWDeviceContext *device = (AVHWDeviceContext *)hardware->data;
    VADisplay display = ((AVVAAPIDeviceContext *)device->hwctx)->display;
    int count = vaMaxNumProfiles(display);
    VAProfile *profiles = av_calloc(count > 0 ? count : 1, sizeof *profiles);
    if (!profiles || vaQueryConfigProfiles(display, profiles, &count) != VA_STATUS_SUCCESS)
        count = 0;
    for (int i = 0; i < count; i++) {
        int points = 0;
        VAEntrypoint entries[32];
        if (vaMaxNumEntrypoints(display) > 32 ||
            vaQueryConfigEntrypoints(display, profiles[i], entries, &points) != VA_STATUS_SUCCESS)
            continue;
        int can_decode = 0;
        for (int j = 0; j < points; j++)
            can_decode |= entries[j] == VAEntrypointVLD;
        *h264 |= can_decode && profiles[i] == VAProfileH264High;
        *vp9 |= can_decode && profiles[i] == VAProfileVP9Profile0;
        *av1 |= can_decode && profiles[i] == VAProfileAV1Profile0;
    }
    av_free(profiles);
    return 1;
#else
    (void)h264, (void)vp9, (void)av1;
    return 0;
#endif
}

void film_source_free(film_source *source)
{
    if (!source)
        return;
    avformat_close_input(&source->format);
    if (source->io) {
        av_freep(&source->io->buffer);
        avio_context_free(&source->io);
    }
    free(source);
}

film_source *film_source_open(void *owner, film_read_fn read, film_seek_fn seek, int64_t *length)
{
    film_source *source = calloc(1, sizeof *source);
    uint8_t *buffer = av_malloc(IO_BYTES);
    if (!source || !buffer) {
        av_free(buffer);
        free(source);
        return NULL;
    }
    source->io = avio_alloc_context(buffer, IO_BYTES, 0, owner, read, NULL, seek);
    source->format = avformat_alloc_context();
    if (!source->io || !source->format) {
        if (!source->io)
            av_free(buffer);
        film_source_free(source);
        return NULL;
    }
    source->io->seekable = seek ? AVIO_SEEKABLE_NORMAL : 0;
    source->format->pb = source->io;
    source->format->format_whitelist = av_strdup(FORMATS);
    source->format->codec_whitelist = av_strdup(CODECS);
    source->format->protocol_whitelist = av_strdup("none");
    if (avformat_open_input(&source->format, NULL, NULL, NULL) < 0 ||
        (seek && avformat_find_stream_info(source->format, NULL) < 0)) {
        film_source_free(source);
        return NULL;
    }
    static const enum AVMediaType types[KINDS] = {AVMEDIA_TYPE_VIDEO, AVMEDIA_TYPE_AUDIO};
    for (int kind = 0; kind < KINDS; kind++) {
        int found = av_find_best_stream(source->format, types[kind], -1, -1, NULL, 0);
        int is_cover = found >= 0 && (source->format->streams[found]->disposition & AV_DISPOSITION_ATTACHED_PIC);
        source->streams[kind] = is_cover ? -1 : found;
        source->last[kind] = INT64_MIN;
    }
    int64_t known = source->format->duration;
    *length = known == AV_NOPTS_VALUE || known <= 0 ? -1 : known;
    return source;
}

AVCodecParameters *film_source_params(film_source *source, int kind)
{
    if (source->streams[kind] < 0)
        return NULL;
    AVCodecParameters *copy = avcodec_parameters_alloc();
    const AVStream *stream = source->format->streams[source->streams[kind]];
    if (copy && avcodec_parameters_copy(copy, stream->codecpar) < 0)
        avcodec_parameters_free(&copy);
    return copy;
}

void film_params_free(AVCodecParameters *params)
{
    avcodec_parameters_free(&params);
}

void film_params_size(const AVCodecParameters *params, int *width, int *height)
{
    *width = params->width;
    *height = params->height;
    AVRational shape = params->sample_aspect_ratio;
    if (shape.num > 0 && shape.den > 0)
        *width = (int)av_rescale(params->width, shape.num, shape.den);
}

int film_source_seek(film_source *source, int64_t to)
{
    source->last[0] = source->last[1] = INT64_MIN;
    return avformat_seek_file(source->format, -1, INT64_MIN, to, to, 0);
}

AVPacket *film_source_next(film_source *source, film_packet_info *info)
{
    AVPacket *packet = av_packet_alloc();
    while (packet && av_read_frame(source->format, packet) >= 0) {
        int kind = packet->stream_index == source->streams[0] ? 0 : packet->stream_index == source->streams[1] ? 1 : -1;
        if (kind < 0 || av_packet_make_refcounted(packet) < 0) {
            av_packet_unref(packet);
            continue;
        }
        av_packet_rescale_ts(packet, source->format->streams[packet->stream_index]->time_base, MICROSECONDS);
        if (packet->dts == AV_NOPTS_VALUE)
            packet->dts = packet->pts;
        if (packet->dts == AV_NOPTS_VALUE)
            packet->dts = source->last[kind] == INT64_MIN ? 0 : source->last[kind] + 1;
        if (packet->pts == AV_NOPTS_VALUE)
            packet->pts = packet->dts;
        source->last[kind] = packet->dts;
        *info = (film_packet_info){
            .kind = kind,
            .is_key = (packet->flags & AV_PKT_FLAG_KEY) != 0,
            .bytes = packet->size,
            .pts = packet->pts,
            .dts = packet->dts,
            .duration = packet->duration,
        };
        return packet;
    }
    av_packet_free(&packet);
    return NULL;
}

void film_packet_free(AVPacket *packet)
{
    av_packet_free(&packet);
}

static enum AVPixelFormat choose_format(AVCodecContext *codec, const enum AVPixelFormat *offered)
{
    for (const enum AVPixelFormat *at = offered; *at != AV_PIX_FMT_NONE; at++)
        if (*at == AV_PIX_FMT_VAAPI && codec->hw_device_ctx)
            return *at;
    for (const enum AVPixelFormat *at = offered; *at != AV_PIX_FMT_NONE; at++)
        if (!(av_pix_fmt_desc_get(*at)->flags & AV_PIX_FMT_FLAG_HWACCEL))
            return *at;
    return AV_PIX_FMT_NONE;
}

void film_decoder_free(film_decoder *decoder)
{
    if (!decoder)
        return;
    avcodec_free_context(&decoder->codec);
    av_frame_free(&decoder->frame);
    av_frame_free(&decoder->plain);
    sws_freeContext(decoder->scaler);
    swr_free(&decoder->mixer);
    av_channel_layout_uninit(&decoder->layout);
    free(decoder);
}

film_decoder *film_decoder_new(const AVCodecParameters *params, int threads)
{
    if (params->width > MAX_SIDE || params->height > MAX_SIDE)
        return NULL;
    const AVCodec *found = NULL;
    if (hardware && params->codec_id == AV_CODEC_ID_AV1)
        found = avcodec_find_decoder_by_name("av1");
    if (!found)
        found = avcodec_find_decoder(params->codec_id);
    film_decoder *decoder = found ? calloc(1, sizeof *decoder) : NULL;
    if (!decoder)
        return NULL;
    decoder->codec = avcodec_alloc_context3(found);
    decoder->frame = av_frame_alloc();
    decoder->plain = av_frame_alloc();
    if (!decoder->codec || !decoder->frame || !decoder->plain ||
        avcodec_parameters_to_context(decoder->codec, params) < 0) {
        film_decoder_free(decoder);
        return NULL;
    }
    decoder->codec->codec_whitelist = av_strdup(CODECS);
    decoder->codec->pkt_timebase = MICROSECONDS;
    decoder->codec->thread_count = threads;
    decoder->codec->max_pixels = (int64_t)MAX_SIDE * MAX_SIDE / 2;
    decoder->codec->get_format = choose_format;
    if (hardware && params->codec_type == AVMEDIA_TYPE_VIDEO)
        decoder->codec->hw_device_ctx = av_buffer_ref(hardware);
    if (avcodec_open2(decoder->codec, found, NULL) < 0) {
        film_decoder_free(decoder);
        return NULL;
    }
    return decoder;
}

int film_decoder_send(film_decoder *decoder, const AVPacket *packet)
{
    int result = avcodec_send_packet(decoder->codec, packet);
    return result == AVERROR(EAGAIN) ? 0 : result < 0 ? -1 : 1;
}

int film_decoder_receive(film_decoder *decoder, film_frame_info *info)
{
    int result = avcodec_receive_frame(decoder->codec, decoder->frame);
    if (result < 0)
        return result == AVERROR(EAGAIN) || result == AVERROR_EOF ? 0 : -1;
    const AVFrame *frame = decoder->frame;
    *info = (film_frame_info){
        .pts = frame->best_effort_timestamp == AV_NOPTS_VALUE ? INT64_MIN : frame->best_effort_timestamp,
        .width = frame->width,
        .height = frame->height,
        .samples = frame->nb_samples,
        .is_hard = frame->hw_frames_ctx != NULL,
    };
    return 1;
}

void film_decoder_flush(film_decoder *decoder)
{
    avcodec_flush_buffers(decoder->codec);
    swr_free(&decoder->mixer);
}

int film_decoder_picture(film_decoder *decoder, uint32_t *into, int width, int height)
{
    AVFrame *frame = decoder->frame;
    if (frame->hw_frames_ctx) {
        av_frame_unref(decoder->plain);
        if (av_hwframe_transfer_data(decoder->plain, frame, 0) < 0)
            return -1;
        decoder->plain->colorspace = frame->colorspace;
        decoder->plain->color_range = frame->color_range;
        frame = decoder->plain;
    }
    decoder->scaler = sws_getCachedContext(decoder->scaler, frame->width, frame->height, frame->format, width, height,
                                           AV_PIX_FMT_BGRA, SWS_FAST_BILINEAR, NULL, NULL, NULL);
    if (!decoder->scaler)
        return -1;
    int is_old = frame->colorspace == AVCOL_SPC_BT470BG || frame->colorspace == AVCOL_SPC_SMPTE170M ||
                 (frame->colorspace == AVCOL_SPC_UNSPECIFIED && frame->height < 720);
    const int *matrix = sws_getCoefficients(is_old ? SWS_CS_ITU601 : SWS_CS_ITU709);
    sws_setColorspaceDetails(decoder->scaler, matrix, frame->color_range == AVCOL_RANGE_JPEG, matrix, 1, 0, 1 << 16,
                             1 << 16);
    uint8_t *planes[4] = {(uint8_t *)into};
    int strides[4] = {width * 4};
    return sws_scale(decoder->scaler, (const uint8_t *const *)frame->data, frame->linesize, 0, frame->height, planes,
                     strides) == height
               ? 0
               : -1;
}

int film_decoder_samples(film_decoder *decoder, int16_t *into, int room, int rate, int speed)
{
    const AVFrame *frame = decoder->frame;
    int is_same = decoder->mixer && decoder->rate == frame->sample_rate && decoder->format == frame->format &&
                  decoder->speed == speed && !av_channel_layout_compare(&decoder->layout, &frame->ch_layout);
    if (!is_same) {
        AVChannelLayout stereo = AV_CHANNEL_LAYOUT_STEREO;
        int from = (int)av_rescale(frame->sample_rate, speed, 100);
        swr_free(&decoder->mixer);
        if (swr_alloc_set_opts2(&decoder->mixer, &stereo, AV_SAMPLE_FMT_S16, rate, &frame->ch_layout, frame->format,
                                from, 0, NULL) < 0 ||
            swr_init(decoder->mixer) < 0 || av_channel_layout_copy(&decoder->layout, &frame->ch_layout) < 0) {
            swr_free(&decoder->mixer);
            return -1;
        }
        decoder->rate = frame->sample_rate;
        decoder->format = frame->format;
        decoder->speed = speed;
    }
    uint8_t *out[1] = {(uint8_t *)into};
    return swr_convert(decoder->mixer, out, room, (const uint8_t *const *)frame->extended_data, frame->nb_samples);
}

#ifdef HX_PULSE
static pa_threaded_mainloop *loop;
static pa_context *context;

static void wake(void)
{
    pa_threaded_mainloop_signal(loop, 0);
}

static void context_changed(pa_context *changed, void *data)
{
    (void)changed, (void)data;
    wake();
}

static void stream_changed(pa_stream *stream, void *data)
{
    (void)stream, (void)data;
    wake();
}

static void stream_writable(pa_stream *stream, size_t bytes, void *data)
{
    (void)stream, (void)bytes, (void)data;
    wake();
}

void film_speaker_prepare(void)
{
    loop = pa_threaded_mainloop_new();
    context = loop ? pa_context_new(pa_threaded_mainloop_get_api(loop), "Nook Browser") : NULL;
    if (!context || pa_threaded_mainloop_start(loop) < 0) {
        if (context)
            pa_context_unref(context);
        context = NULL;
        return;
    }
    pa_threaded_mainloop_lock(loop);
    pa_context_set_state_callback(context, context_changed, NULL);
    int is_fine = pa_context_connect(context, NULL, PA_CONTEXT_NOAUTOSPAWN, NULL) >= 0;
    while (is_fine && pa_context_get_state(context) != PA_CONTEXT_READY) {
        is_fine = PA_CONTEXT_IS_GOOD(pa_context_get_state(context));
        if (is_fine)
            pa_threaded_mainloop_wait(loop);
    }
    if (!is_fine) {
        pa_context_unref(context);
        context = NULL;
    }
    pa_threaded_mainloop_unlock(loop);
}

void film_speaker_close(void *speaker)
{
    pa_threaded_mainloop_lock(loop);
    pa_stream_disconnect(speaker);
    pa_stream_unref(speaker);
    pa_threaded_mainloop_unlock(loop);
}

void *film_speaker_open(int rate)
{
    if (!context)
        return NULL;
    pa_sample_spec spec = {.format = PA_SAMPLE_S16LE, .rate = (uint32_t)rate, .channels = SPEAKER_CHANNELS};
    pa_buffer_attr room = {
        .maxlength = (uint32_t)-1,
        .tlength = (uint32_t)pa_usec_to_bytes(100000, &spec),
        .prebuf = 0,
        .minreq = (uint32_t)-1,
        .fragsize = (uint32_t)-1,
    };
    pa_threaded_mainloop_lock(loop);
    pa_stream *stream = pa_stream_new(context, "Web page", &spec, NULL);
    int is_fine = stream != NULL;
    if (stream) {
        pa_stream_set_state_callback(stream, stream_changed, NULL);
        pa_stream_set_write_callback(stream, stream_writable, NULL);
        pa_stream_flags_t flags = PA_STREAM_ADJUST_LATENCY | PA_STREAM_AUTO_TIMING_UPDATE | PA_STREAM_INTERPOLATE_TIMING;
        is_fine = pa_stream_connect_playback(stream, NULL, &room, flags, NULL, NULL) >= 0;
        while (is_fine && pa_stream_get_state(stream) != PA_STREAM_READY) {
            is_fine = PA_STREAM_IS_GOOD(pa_stream_get_state(stream));
            if (is_fine)
                pa_threaded_mainloop_wait(loop);
        }
        if (!is_fine)
            pa_stream_unref(stream);
    }
    pa_threaded_mainloop_unlock(loop);
    return is_fine ? stream : NULL;
}

int film_speaker_write(void *speaker, const int16_t *samples, int frames)
{
    const char *at = (const char *)samples;
    size_t left = (size_t)frames * SPEAKER_CHANNELS * sizeof *samples;
    int result = 0;
    pa_threaded_mainloop_lock(loop);
    while (left && result == 0) {
        size_t room = pa_stream_writable_size(speaker);
        if (room == (size_t)-1 || !PA_STREAM_IS_GOOD(pa_stream_get_state(speaker))) {
            result = -1;
        } else if (room == 0) {
            pa_threaded_mainloop_wait(loop);
        } else {
            size_t part = room < left ? room : left;
            result = pa_stream_write(speaker, at, part, NULL, 0, PA_SEEK_RELATIVE);
            at += part;
            left -= part;
        }
    }
    pa_threaded_mainloop_unlock(loop);
    return result;
}

int64_t film_speaker_delay(void *speaker)
{
    pa_usec_t delay = 0;
    int is_early = 0;
    pa_threaded_mainloop_lock(loop);
    int result = pa_stream_get_latency(speaker, &delay, &is_early);
    pa_threaded_mainloop_unlock(loop);
    return result < 0 || is_early ? 0 : (int64_t)delay;
}

void film_speaker_drop(void *speaker)
{
    pa_threaded_mainloop_lock(loop);
    pa_operation *flush = pa_stream_flush(speaker, NULL, NULL);
    if (flush)
        pa_operation_unref(flush);
    pa_threaded_mainloop_unlock(loop);
}
#else
typedef struct film_dsp {
    int fd;
    int rate;
} film_dsp;

void film_speaker_prepare(void)
{
}

void *film_speaker_open(int rate)
{
    int format = AFMT_S16_LE, channels = SPEAKER_CHANNELS;
    film_dsp *dsp = calloc(1, sizeof *dsp);
    if (!dsp)
        return NULL;
    dsp->fd = open("/dev/dsp", O_WRONLY | O_CLOEXEC);
    dsp->rate = rate;
    if (dsp->fd < 0 || ioctl(dsp->fd, SNDCTL_DSP_SETFMT, &format) < 0 ||
        ioctl(dsp->fd, SNDCTL_DSP_CHANNELS, &channels) < 0 || ioctl(dsp->fd, SNDCTL_DSP_SPEED, &dsp->rate) < 0 ||
        dsp->rate != rate || channels != SPEAKER_CHANNELS) {
        if (dsp->fd >= 0)
            close(dsp->fd);
        free(dsp);
        return NULL;
    }
    return dsp;
}

int film_speaker_write(void *speaker, const int16_t *samples, int frames)
{
    const film_dsp *dsp = speaker;
    const char *at = (const char *)samples;
    size_t left = (size_t)frames * SPEAKER_CHANNELS * sizeof *samples;
    while (left) {
        ssize_t wrote = write(dsp->fd, at, left);
        if (wrote <= 0 && errno != EINTR)
            return -1;
        if (wrote > 0) {
            at += wrote;
            left -= (size_t)wrote;
        }
    }
    return 0;
}

int64_t film_speaker_delay(void *speaker)
{
    const film_dsp *dsp = speaker;
    int bytes = 0;
    if (ioctl(dsp->fd, SNDCTL_DSP_GETODELAY, &bytes) < 0)
        return 0;
    return (int64_t)bytes * 1000000 / (dsp->rate * SPEAKER_CHANNELS * (int)sizeof(int16_t));
}

void film_speaker_drop(void *speaker)
{
    const film_dsp *dsp = speaker;
    ioctl(dsp->fd, SNDCTL_DSP_RESET, 0);
}

void film_speaker_close(void *speaker)
{
    film_dsp *dsp = speaker;
    close(dsp->fd);
    free(dsp);
}
#endif
