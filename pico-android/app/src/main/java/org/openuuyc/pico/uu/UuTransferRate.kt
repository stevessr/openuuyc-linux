package org.openuuyc.pico.uu

/** One transfer worker owns these monotonic samples; progress may start at a resumed offset. */
internal class UuTransferRate {
    data class Sample(val recent: Long?)
    private var baseline: Pair<Long, Long>? = null
    private var previous: Pair<Long, Long>? = null
    private var lastBytes = 0L
    private var smoothed: Double? = null

    fun observe(bytes: Long, nowMs: Long): Sample {
        lastBytes = bytes
        val last = previous
        if (last == null) {
            baseline = bytes to nowMs
            previous = baseline
        } else if (nowMs - last.second >= 1000) {
            val instant = rate(bytes - last.first, nowMs - last.second)
            smoothed = smoothed?.let { (it + instant) / 2 } ?: instant
            previous = bytes to nowMs
        }
        return Sample(smoothed?.toLong())
    }

    fun average(nowMs: Long): Long? = baseline?.let { (bytes, time) ->
        if (nowMs > time && lastBytes > bytes) rate(lastBytes - bytes, nowMs - time).toLong() else null
    }

    private fun rate(bytes: Long, elapsedMs: Long) = bytes.coerceAtLeast(0) * 1000.0 / elapsedMs
}
