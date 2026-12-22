#pragma once
#include <cmath>
#include <cstdint>
#include <cstring>

// Little-endian host -> OpenVR driver calibration config packet (120 bytes).
// `views` stores two eyes: (x, y, z, qx, qy, qz, qw, fov_left, fov_right, fov_up, fov_down)
// in metres and radians, matching `src/pcvr/device.rs::Calibration`.
struct OucfConfig {
    char magic[4];      // "OUCF"
    uint32_t version;   // 1
    uint64_t generation;
    uint32_t eye_width;
    uint32_t eye_height;
    float refresh_hz;
    float views[22];
    uint32_t reserved;  // 0
};
static_assert(sizeof(OucfConfig) == 120);

inline bool oucf_valid(const OucfConfig& c) {
    if (std::memcmp(c.magic, "OUCF", 4) != 0 || c.version != 1 || c.reserved != 0) {
        return false;
    }
    if (c.eye_width < 64 || c.eye_width > 4096 || (c.eye_width & 1u) != 0) {
        return false;
    }
    if (c.eye_height < 64 || c.eye_height > 4096 || (c.eye_height & 1u) != 0) {
        return false;
    }
    if (!std::isfinite(c.refresh_hz) || c.refresh_hz < 30.f || c.refresh_hz > 165.f) {
        return false;
    }
    for (int eye = 0; eye < 2; ++eye) {
        const float* v = c.views + eye * 11;
        for (int i = 0; i < 11; ++i) {
            if (!std::isfinite(v[i])) return false;
        }
        for (int i = 0; i < 3; ++i) {
            if (std::fabs(v[i]) >= 0.2f) return false;
        }
        float norm = 0.f;
        for (int i = 3; i < 7; ++i) norm += v[i] * v[i];
        if (norm < 0.98f || norm > 1.02f) return false;
        for (int i = 7; i < 11; ++i) {
            if (std::fabs(v[i]) >= 1.56f) return false;
        }
        // v[7]=left, v[8]=right, v[9]=up, v[10]=down
        if (v[8] - v[7] <= 0.05f || v[9] - v[10] <= 0.05f) return false;
    }
    const float dx = c.views[0] - c.views[11];
    const float dy = c.views[1] - c.views[12];
    const float dz = c.views[2] - c.views[13];
    const float ipd = std::sqrt(dx * dx + dy * dy + dz * dz);
    return ipd >= 0.03f && ipd <= 0.10f;
}

// Little-endian OpenVR driver -> host haptic pulse packet (40 bytes),
// exact wire match with `src/pcvr/haptics.rs::decode`.
struct OuhpPacket {
    char magic[4];        // "OUHP"
    uint32_t version;     // 1
    uint64_t generation;
    uint64_t timestamp_ns; // CLOCK_MONOTONIC nanoseconds
    uint32_t hand;        // 0 = left, 1 = right
    float amplitude;      // 0..=1
    float frequency;      // 0..=1000 Hz
    uint32_t duration_ms; // 0..=1000 ms
};
static_assert(sizeof(OuhpPacket) == 40);
