package org.openuuyc.pico.uu

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class UuRemoteWindowsTest {
    private fun reply(body: String) = UuRemoteWindows.magic + body.toByteArray()

    @Test fun desktopCatalogAndResizeRoundTrip() {
        val state = UuRemoteWindows { 0 }
        assertTrue(state.request("list", null, null) { UuRemoteWindows.matches(it) })
        val row = """{"id":"niri:42","title":"Editor","application":"foot","focused":true,"width":800,"height":600,"sizes":[[1280,720]]}"""
        assertFalse(state.receive(reply("""{"request_id":1,"ok":true,"windows":[$row]}""")))
        assertEquals(UuDisplayMode(800,600), state.snapshot().rows.single().current)
        assertFalse(state.request("resize", "niri:42", UuDisplayMode(900,700)) { fail("unadvertised preset"); true })
        assertTrue(state.request("resize", "niri:42", UuDisplayMode(1280,720)) {
            val request = JSONObject(it.decodeToString(UuRemoteWindows.magic.size))
            assertEquals("niri:42", request.getString("window_id"))
            assertEquals("[1280,720]", request.getJSONArray("size").toString())
            true
        })
        assertFalse(state.receive(reply("""{"request_id":7,"ok":true}""")))
        assertTrue(state.snapshot().pending)
        val updated = row.replace("\"width\":800,\"height\":600","\"width\":1280,\"height\":720")
        assertTrue(state.receive(reply("""{"request_id":2,"ok":true,"windows":[$updated]}""")))
        assertEquals(UuDisplayMode(1280,720), state.snapshot().rows.single().current)
        assertTrue(state.request("resize", "niri:42", UuDisplayMode(1280,720)) { true })
        assertFalse(state.receive(reply("""{"request_id":3,"ok":false,"error":"refused"}""")))
        assertEquals("refused", state.snapshot().message)
        assertEquals(1, state.snapshot().rows.size)
    }

    @Test fun oldPeerOffersNoInventedSizeAndLateReplyCannotReviveList() {
        var now = 0L
        val state = UuRemoteWindows { now }
        assertTrue(state.request("list", null, null) { true })
        state.receive(reply("""{"request_id":1,"ok":true,"windows":[{"id":"x11:1","title":"Editor","application":"app","focused":false}]}"""))
        assertTrue(state.snapshot().rows.single().sizes.isEmpty())
        assertTrue(state.request("focus", "x11:1", null) { true })
        now = 5000
        assertFalse(state.receive(reply("""{"request_id":2,"ok":true}""")))
        assertFalse(state.snapshot().pending)
        assertTrue(state.snapshot().rows.isEmpty())
    }
}
