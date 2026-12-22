package org.openuuyc.pico.uu
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
class UuPcvrRequestsTest {
    @Test fun startCarriesCalibrationAndOptionalBackend() {
        val calibration=JSONObject().put("eye_width",1920)
        val plain=UuPcvrRequests.control(7,true,calibration)
        assertEquals(7,plain.getInt("id"));assertEquals("start",plain.getString("op"))
        assertEquals(1920,plain.getJSONObject("calibration").getInt("eye_width"))
        assertFalse(plain.has("backend"))
        val mirror=UuPcvrRequests.control(8,true,calibration,UuPcvrRequests.BACKEND_STEAMVR)
        assertEquals("steamvr",mirror.getString("backend"))
        assertFalse(mirror.has("calibration"))
    }
    @Test fun aSteamVrAttachNeedsNoEyeCalibration() {
        val attach=UuPcvrRequests.control(9,true,null,UuPcvrRequests.BACKEND_STEAMVR)
        assertFalse(attach.has("calibration"));assertTrue(attach.has("backend"))
    }
    @Test fun stopNeverCarriesStartOnlyFields() {
        val stop=UuPcvrRequests.control(3,false,JSONObject().put("eye_width",1920),UuPcvrRequests.BACKEND_STEAMVR)
        assertEquals("stop",stop.getString("op"))
        assertFalse(stop.has("calibration"));assertFalse(stop.has("backend"))
    }
    @Test fun protocolV2StartCarriesCodecsBitrateAndModel() {
        val req=UuPcvrRequests.control(5,true,null,UuPcvrRequests.BACKEND_STEAMVR,listOf(2,1),60_000_000,"PICO 4 Ultra")
        assertEquals(2,req.getInt("protocol_version"))
        assertEquals(2,req.getJSONArray("codecs").getInt(0))
        assertEquals(1,req.getJSONArray("codecs").getInt(1))
        assertEquals(60_000_000,req.getInt("max_bitrate_bps"))
        assertEquals("PICO 4 Ultra",req.getString("device_model"))
        assertEquals("recenter",UuPcvrRequests.recenter().getString("op"))
        assertEquals(80_000_000,UuPcvrRequests.setBitrate(80_000_000).getInt("max_bitrate_bps"))
    }
}
