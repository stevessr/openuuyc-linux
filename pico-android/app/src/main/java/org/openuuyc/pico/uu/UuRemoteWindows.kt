package org.openuuyc.pico.uu

import org.json.JSONArray
import org.json.JSONObject

/** Private OUWC/1 on authenticated TEXT only. Session monitor owns this state. */
internal class UuRemoteWindows(private val now: () -> Long) {
    companion object {
        val magic = "OUWC/1\u0000".toByteArray()
        const val MAX_PACKET = 128 * 1024
        fun matches(bytes: ByteArray) = bytes.size >= magic.size && magic.indices.all { bytes[it] == magic[it] }
    }

    data class Window(val id: String, val title: String, val app: String, val focused: Boolean,
                      val current: UuDisplayMode?, val sizes: List<UuDisplayMode>)
    data class Snapshot(val rows: List<Window> = emptyList(), val pending: Boolean = false, val message: String = "")
    private data class Pending(val id: Long, val action: String, val deadline: Long)
    private var pending: Pending? = null
    private var serial = 0L
    private var state = Snapshot()

    fun snapshot(): Snapshot {
        if (pending?.let { now() >= it.deadline } == true) {
            pending = null
            state = Snapshot(message = "远端窗口操作超时；请检查远端是否启用了窗口控制扩展")
        }
        return state
    }

    fun request(action: String, id: String?, size: UuDisplayMode?, send: (ByteArray) -> Boolean): Boolean {
        snapshot()
        if (pending != null) return false
        val row = state.rows.find { it.id == id }
        when (action) {
            "list" -> if (id != null || size != null) return false
            "focus" -> if (row == null || size != null) return false
            "resize" -> if (size == null || size !in row?.sizes.orEmpty()) return false
            else -> return false
        }
        val requestId = ++serial
        val request = JSONObject().put("request_id", requestId).put("action", action)
        id?.let { request.put("window_id", it) }
        size?.let { request.put("size", JSONArray().put(it.width).put(it.height)) }
        if (!send(magic + request.toString().toByteArray())) {
            state = state.copy(message = "控制通道未就绪，窗口请求未发送")
            return false
        }
        pending = Pending(requestId, action, now() + 5000)
        state = state.copy(pending = true, message = "")
        return true
    }

    /** Returns true only for a correlated, successful resize. */
    fun receive(bytes: ByteArray): Boolean {
        snapshot()
        val request = pending ?: return false
        if (bytes.size > MAX_PACKET || !matches(bytes)) return false
        return runCatching {
            val reply = JSONObject(bytes.decodeToString(magic.size, bytes.size, throwOnInvalidSequence = true))
            if (reply.getLong("request_id") != request.id) return false
            val ok = reply.getBoolean("ok")
            val windows = reply.optJSONArray("windows") ?: JSONArray()
            require(windows.length() <= 64 && (ok || windows.length() == 0))
            val rows = List(windows.length()) { index ->
                val w = windows.getJSONObject(index)
                val id = w.getString("id")
                require(id.toByteArray().size in 1..40)
                val width = w.optInt("width")
                val height = w.optInt("height")
                require(width in 0..16384 && height in 0..16384)
                val sizes = w.optJSONArray("sizes") ?: JSONArray()
                require(sizes.length() <= 64)
                Window(id, w.getString("title").take(320), w.getString("application").take(192), w.getBoolean("focused"),
                    if (width > 0 && height > 0) UuDisplayMode(width, height) else null,
                    List(sizes.length()) { i ->
                        val pair = sizes.getJSONArray(i)
                        require(pair.length() == 2)
                        UuDisplayMode(pair.getInt(0), pair.getInt(1)).also {
                            require(it.width in 32..16384 && it.height in 32..16384)
                        }
                    }.distinct())
            }
            val inventory = when {
                !ok && request.action != "resize" -> emptyList()
                ok && (request.action == "list" || request.action == "resize" && rows.isNotEmpty()) -> rows
                else -> state.rows
            }
            val message = when {
                !ok -> reply.optString("error", "远端拒绝了窗口操作").take(480)
                request.action == "list" && rows.isEmpty() -> "远端没有可操作窗口"
                request.action == "focus" -> "远端已确认聚焦"
                else -> ""
            }
            pending = null
            state = Snapshot(inventory, message = message)
            ok && request.action == "resize"
        }.getOrDefault(false)
    }
}
