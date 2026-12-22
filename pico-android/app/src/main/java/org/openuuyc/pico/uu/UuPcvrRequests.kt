package org.openuuyc.pico.uu

import org.json.JSONArray
import org.json.JSONObject

/** Built-in PCVR control-channel requests; one place decides the wire shape. */
internal object UuPcvrRequests {
    /** Explicit attach to a running SteamVR scene. The host must never turn
     * this into the tracking-only fallback, so it fails with a reason. */
    const val BACKEND_STEAMVR = "steamvr"
    const val PROTOCOL_VERSION = 2

    fun control(
        id: Int,
        start: Boolean,
        calibration: JSONObject?,
        backend: String? = null,
        codecs: List<Int> = emptyList(),
        maxBitrateBps: Int? = null,
        deviceModel: String? = null
    ): JSONObject {
        val request = JSONObject().put("id", id).put("op", if (start) "start" else "stop")
        if (start) {
            // Attaching to SteamVR uses the headset's tracked head pose for
            // alignment, not its eye calibration; only a device-bridge start
            // needs the calibration payload.
            if (backend == null) calibration?.let { request.put("calibration", it) }
            backend?.let { request.put("backend", it) }
            if (codecs.isNotEmpty() || maxBitrateBps != null || !deviceModel.isNullOrBlank()) {
                request.put("protocol_version", PROTOCOL_VERSION)
            }
            if (codecs.isNotEmpty()) {
                request.put("codecs", JSONArray().apply { codecs.forEach { put(it) } })
            }
            if (maxBitrateBps != null && maxBitrateBps > 0) {
                request.put("max_bitrate_bps", maxBitrateBps)
            }
            if (!deviceModel.isNullOrBlank()) {
                request.put("device_model", deviceModel.take(64))
            }
        }
        return request
    }

    fun recenter(): JSONObject = JSONObject().put("id", 0).put("op", "recenter")

    fun setBitrate(bps: Int): JSONObject =
        JSONObject().put("id", 0).put("op", "set-bitrate").put("max_bitrate_bps", bps)
}
