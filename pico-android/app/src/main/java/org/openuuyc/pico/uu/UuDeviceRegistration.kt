package org.openuuyc.pico.uu

import org.json.JSONObject

/** Android DeviceInitData, 17 fields, rechecked against the official 4.49.0 Android client.
 * This is a controller: never advertise an available Android capture service.
 */
internal fun deviceRegistrationBody(identity: UuIdentity, profile: UuAndroidRegistrationProfile): JSONObject = JSONObject()
    .put("name", profile.brand + profile.model)
    .put("client_id", identity.clientId)
    .put("system_id", identity.systemId)
    .put("system_version", profile.sdk.toString())
    .put("gaid", "")
    .put("install_id", identity.machineGuid)
    .put("build_fingerprint", profile.fingerprint)
    .put("brand", profile.brand)
    .put("manufacturer", profile.manufacturer)
    .put("model", profile.model)
    .put("product", profile.product)
    .put("rom", profile.rom)
    .put("abi", profile.abis.joinToString(", "))
    .put("resolution", profile.resolution)
    .put("screen_size", profile.screenSize)
    .put("dpi", profile.dpi)
    .put("controllable", false)


// 4.49.0 returns MyDevice. Accept legacy replies that carry only the ID,
// but do not bind an Android installation to an explicitly non-Android row.
internal fun registeredAndroidDeviceId(reply: JSONObject, previous: String): String {
    val device = reply.getString("device_id")
    val validId = Regex("[a-z0-9]{16}")
    require(validId.matches(device)) { "UU 注册返回了无效设备 ID" }
    require(!reply.has("platform") || reply.getInt("platform") == 2) { "UU 注册返回了非 Android 设备" }
    require(!validId.matches(previous) || previous == device) { "UU 注册返回了不同的设备；已保留原身份" }
    return device
}

/** Official Android uses its own Android ID for both initial identifiers, with the
 * installation UUID as client-ID fallback. Never change an already bound tuple.
 */
internal fun androidEnrollmentIdentifiers(device: String, storedClient: String, storedSystem: String,
                                          androidId: String, install: String): Pair<String, String> =
    if (device.isNotBlank() && storedClient.isNotBlank()) storedClient to storedSystem
    else (androidId.takeIf { it.isNotBlank() && it.any { c -> c != '0' } } ?: install) to androidId
