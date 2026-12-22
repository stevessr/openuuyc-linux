package org.openuuyc.pico.uu

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.view.Surface
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/** Hardware decoder into one SBS OpenXR Surface; decoder callbacks carry the render poses. */
internal class UuStereoDecoder(
    private val rendered: (UuStereoFrames.Frame) -> Unit,
    private val lost: () -> Unit,
    private val error: (String) -> Unit
) {
    companion object {
        fun mimeForCodec(codec: Int): String? = when (codec) {
            1 -> "video/avc"
            2 -> "video/hevc"
            3 -> "video/av01"
            else -> null
        }

        /** Probe hardware decoders in VR priority order: HEVC -> H.264 -> AV1. */
        fun supportedCodecs(): List<Int> {
            val infos = runCatching {
                MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos
            }.getOrDefault(emptyArray())
            val found = mutableListOf<Int>()
            for (codec in intArrayOf(2, 1, 3)) {
                val mime = mimeForCodec(codec) ?: continue
                val supported = infos.any { candidate ->
                    !candidate.isEncoder && candidate.isHardwareAccelerated &&
                        candidate.supportedTypes.any { it.equals(mime, true) }
                }
                if (supported) found.add(codec)
            }
            return if (found.isEmpty()) listOf(1) else found
        }

        private fun chooseDecoder(
            mime: String,
            width: Int,
            height: Int
        ): Pair<MediaCodecInfo, MediaCodecInfo.CodecCapabilities>? {
            val probeFormat = MediaFormat.createVideoFormat(mime, width, height)
            val candidates = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.mapNotNull { info ->
                if (info.isEncoder || !info.isHardwareAccelerated) return@mapNotNull null
                if (info.supportedTypes.none { it.equals(mime, true) }) return@mapNotNull null
                val caps = runCatching { info.getCapabilitiesForType(mime) }.getOrNull()
                    ?: return@mapNotNull null
                if (!runCatching { caps.isFormatSupported(probeFormat) }.getOrDefault(false)) {
                    return@mapNotNull null
                }
                info to caps
            }
            return candidates.firstOrNull { (info, caps) ->
                info.name.contains("low_latency", ignoreCase = true) ||
                    (Build.VERSION.SDK_INT >= 30 &&
                        caps.isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency))
            } ?: candidates.firstOrNull()
        }
    }

    private val thread = HandlerThread("openuuyc-stereo-decoder").apply { start() }
    private val handler = Handler(thread.looper)
    private val ready = java.util.concurrent.atomic.AtomicBoolean(false)
    fun isReady() = ready.get()
    private var codec: MediaCodec? = null
    private var expectedWidth = 0
    private var expectedHeight = 0
    private val metadata = UuStereoOutput()
    /** Reused across drain passes instead of allocating one per poll. */
    private val bufferInfo = MediaCodec.BufferInfo()
    private val queued = AtomicInteger()
    @Volatile private var closed = false
    @Volatile private var waitingKeyframe = true
    private var drainScheduled = false

    private fun scheduleDrain() {
        if (!drainScheduled && codec != null && !closed && metadata.size > 0) {
            drainScheduled = true
            handler.postDelayed(drain, 1)
        }
    }

    private fun drainNow() {
        val decoder = codec ?: return
        runCatching {
            val info = bufferInfo
            repeat(8) {
                val index = decoder.dequeueOutputBuffer(info, 0)
                if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    val format = decoder.outputFormat
                    val width = if (format.containsKey("crop-right")) {
                        format.getInteger("crop-right") - format.getInteger("crop-left") + 1
                    } else {
                        format.getInteger(MediaFormat.KEY_WIDTH)
                    }
                    val height = if (format.containsKey("crop-bottom")) {
                        format.getInteger("crop-bottom") - format.getInteger("crop-top") + 1
                    } else {
                        format.getInteger(MediaFormat.KEY_HEIGHT)
                    }
                    require(width == expectedWidth && height == expectedHeight) { "双眼码流尺寸与协商格式不符" }
                } else if (index >= 0) {
                    val known = metadata.contains(info.presentationTimeUs)
                    val fresh = metadata.fresh(
                        info.presentationTimeUs,
                        android.os.SystemClock.elapsedRealtime()
                    )
                    decoder.releaseOutputBuffer(index, fresh)
                    if (known && !fresh) {
                        metadata.remove(info.presentationTimeUs)
                        waitingKeyframe = true
                        lost()
                    }
                } else {
                    return@repeat
                }
            }
        }.onFailure { fail(it) }
    }

    private val drain = Runnable {
        drainScheduled = false
        drainNow()
        scheduleDrain()
    }

    fun surface(surface: Surface?, width: Int, height: Int, mime: String) {
        if (closed) return
        val done = CountDownLatch(1)
        handler.post {
            release()
            if (surface != null) runCatching {
                val (info, caps) = chooseDecoder(mime, width, height)
                    ?: kotlin.error("头显不支持此双眼硬件解码格式")
                val format = MediaFormat.createVideoFormat(mime, width, height).apply {
                    setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, UuStereoFrames.MAX)
                    setInteger(MediaFormat.KEY_PRIORITY, 0)
                    setInteger(MediaFormat.KEY_OPERATING_RATE, Short.MAX_VALUE.toInt())
                    if (Build.VERSION.SDK_INT >= 30 &&
                        caps.isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
                    ) {
                        setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                    }
                }
                expectedWidth = width
                expectedHeight = height
                val decoder = MediaCodec.createByCodecName(info.name)
                codec = decoder
                decoder.setOnFrameRenderedListener({ source, pts, _ ->
                    if (source === codec && !closed) {
                        val known = metadata.contains(pts)
                        val frame = metadata.takeThrough(pts, android.os.SystemClock.elapsedRealtime())
                        if (frame != null) rendered(frame)
                        else if (known) {
                            waitingKeyframe = true
                            lost()
                        }
                    }
                }, handler)
                decoder.configure(format, surface, null, 0)
                decoder.start()
                ready.set(true)
            }.onFailure { fail(it) }
            done.countDown()
        }
        // Reconfiguration is called by the XR thread before destroying its old Surface.
        if (Thread.currentThread() !== thread && !done.await(3, TimeUnit.SECONDS)) {
            error("双眼解码器释放超时")
        }
    }

    fun frame(frame: UuStereoFrames.Frame) {
        if (closed) return
        val arrived = frame.receivedAtMs ?: android.os.SystemClock.elapsedRealtime()
        if (queued.incrementAndGet() > 2) {
            queued.decrementAndGet()
            waitingKeyframe = true
            lost()
            return
        }
        handler.post {
            queued.decrementAndGet()
            val decoder = codec ?: return@post
            runCatching {
                val now = android.os.SystemClock.elapsedRealtime()
                if (!UuStereoOutput.withinDeadline(arrived, now)) {
                    waitingKeyframe = true
                    lost()
                    return@post
                }
                if (waitingKeyframe && !frame.keyframe) return@post
                if (frame.keyframe && waitingKeyframe) {
                    decoder.flush()
                    metadata.clear()
                    waitingKeyframe = false
                }
                if (metadata.size >= UuStereoOutput.MAX_PENDING || metadata.contains(frame.id)) {
                    waitingKeyframe = true
                    lost()
                    return@post
                }
                val index = decoder.dequeueInputBuffer(0)
                if (index < 0) {
                    waitingKeyframe = true
                    lost()
                    return@post
                }
                val input = checkNotNull(decoder.getInputBuffer(index))
                input.clear()
                require(input.remaining() >= frame.bytes.size) { "双眼帧超过硬件输入缓冲区" }
                input.put(frame.bytes)
                check(metadata.put(frame, arrived, now))
                decoder.queueInputBuffer(
                    index,
                    0,
                    frame.bytes.size,
                    frame.id,
                    if (frame.keyframe) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                )
                drainNow()
                scheduleDrain()
            }.onFailure { fail(it) }
        }
    }

    private fun fail(value: Throwable) {
        release()
        lost()
        error(value.message ?: "双眼解码失败")
    }

    private fun release() {
        ready.set(false)
        drainScheduled = false
        handler.removeCallbacks(drain)
        val old = codec
        codec = null
        runCatching { old?.stop() }
        runCatching { old?.release() }
        metadata.clear()
        waitingKeyframe = true
    }

    fun close() {
        if (closed) return
        surface(null, 0, 0, "")
        closed = true
        handler.post {
            release()
            thread.quitSafely()
        }
    }
}
