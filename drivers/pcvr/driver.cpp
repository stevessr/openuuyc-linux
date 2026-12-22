// OpenUUYC SteamVR OpenVR server driver.
// Supports two modes configured via `OPENUUYC_STEAMVR_DRIVER_MODE` or
// `steamvr.vrsettings` (`driver_openuuyc.mode`):
//   - "hmd" (default): Virtual HMD (IVRDisplayComponent + IVRVirtualDisplay)
//     plus left/right Touch-compatible controllers and haptic pulse return.
//   - "tracker_only": Legacy diagnostic mode exposing 3 GenericTracker devices
//     so an existing physical HMD is never preempted.
#include "driver_ipc.h"
#include "vendor/openvr_driver.h"
#include "../../pico-android/app/src/main/cpp/pcvr_protocol.h"
#include <algorithm>
#include <array>
#include <atomic>
#include <cerrno>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <fcntl.h>
#include <string>
#include <sys/file.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <thread>
#include <unistd.h>

using Clock = std::chrono::steady_clock;

namespace {

inline uint64_t monotonic_ns() {
    struct timespec ts {};
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) return 0;
    return static_cast<uint64_t>(ts.tv_sec) * 1000000000ULL +
           static_cast<uint64_t>(ts.tv_nsec);
}

inline void fill_pose_from_device(vr::DriverPose_t& pose, const OuvrDevice& d, bool fresh,
                                  bool always_connected) {
    const bool valid = fresh && (d.flags & 3u) == 3u;
    pose.deviceIsConnected = always_connected ? true : fresh;
    pose.poseIsValid = valid;
    pose.result = valid ? vr::TrackingResult_Running_OK : vr::TrackingResult_Running_OutOfRange;
    for (int i = 0; i < 3; ++i) {
        pose.vecPosition[i] = d.position[i];
        pose.vecVelocity[i] = (d.flags & 4u) ? d.linear[i] : 0.0;
        pose.vecAngularVelocity[i] = (d.flags & 8u) ? d.angular[i] : 0.0;
    }
    if (d.flags & 1u) {
        const float norm = std::sqrt(d.orientation[0] * d.orientation[0] +
                                     d.orientation[1] * d.orientation[1] +
                                     d.orientation[2] * d.orientation[2] +
                                     d.orientation[3] * d.orientation[3]);
        if (std::isfinite(norm) && norm > 0.5f) {
            pose.qRotation = {d.orientation[3] / norm, d.orientation[0] / norm,
                              d.orientation[1] / norm, d.orientation[2] / norm};
        } else {
            pose.qRotation = {1, 0, 0, 0};
        }
    } else {
        pose.qRotation = {1, 0, 0, 0};
    }
    // Never compare remote XrTime directly against the Linux clock.
    pose.poseTimeOffset = 0;
}

inline vr::HmdMatrix34_t translation_matrix(float x, float y, float z) {
    vr::HmdMatrix34_t m{};
    m.m[0][0] = 1.f;
    m.m[1][1] = 1.f;
    m.m[2][2] = 1.f;
    m.m[0][3] = x;
    m.m[1][3] = y;
    m.m[2][3] = z;
    return m;
}

inline bool is_tracker_only_mode() {
    if (const char* env = std::getenv("OPENUUYC_STEAMVR_DRIVER_MODE")) {
        return std::strcmp(env, "tracker_only") == 0 || std::strcmp(env, "tracker") == 0;
    }
    if (auto* settings = vr::VRSettings()) {
        char buf[64]{};
        vr::EVRSettingsError err = vr::VRSettingsError_None;
        settings->GetString("driver_openuuyc", "mode", buf, sizeof(buf), &err);
        if (err == vr::VRSettingsError_None && buf[0] != '\0') {
            return std::strcmp(buf, "tracker_only") == 0 || std::strcmp(buf, "tracker") == 0;
        }
    }
    return false;
}

} // namespace

class Tracker final : public vr::ITrackedDeviceServerDriver {
    vr::TrackedDeviceIndex_t index = vr::k_unTrackedDeviceIndexInvalid;
    vr::DriverPose_t pose{};
public:
    const char* serial;
    explicit Tracker(const char* s) : serial(s) {
        pose.qWorldFromDriverRotation.w = pose.qDriverFromHeadRotation.w = pose.qRotation.w = 1;
    }
    vr::EVRInitError Activate(uint32_t i) override {
        index = i;
        auto p = vr::VRProperties()->TrackedDeviceToPropertyContainer(i);
        vr::VRProperties()->SetStringProperty(p, vr::Prop_ModelNumber_String, serial);
        vr::VRProperties()->SetStringProperty(p, vr::Prop_TrackingSystemName_String, "openuuyc");
        vr::VRProperties()->SetStringProperty(p, vr::Prop_SerialNumber_String, serial);
        return vr::VRInitError_None;
    }
    void Deactivate() override { index = vr::k_unTrackedDeviceIndexInvalid; }
    void EnterStandby() override {}
    void* GetComponent(const char*) override { return nullptr; }
    void DebugRequest(const char*, char* b, uint32_t n) override {
        if (n) b[0] = 0;
    }
    vr::DriverPose_t GetPose() override { return pose; }
    void update(const OuvrDevice& d, bool fresh) {
        fill_pose_from_device(pose, d, fresh, false);
        if (index != vr::k_unTrackedDeviceIndexInvalid) {
            vr::VRServerDriverHost()->TrackedDevicePoseUpdated(index, pose, sizeof(pose));
        }
    }
};

class VirtualHmd final : public vr::ITrackedDeviceServerDriver,
                         public vr::IVRDisplayComponent,
                         public vr::IVRVirtualDisplay {
    vr::TrackedDeviceIndex_t index = vr::k_unTrackedDeviceIndexInvalid;
    vr::DriverPose_t pose{};
    uint32_t eye_width = 2160;
    uint32_t eye_height = 2160;
    float refresh_hz = 90.0f;
    float ipd_meters = 0.063f;
    float eye_offset[2][3]{{-0.0315f, 0.f, 0.f}, {0.0315f, 0.f, 0.f}};
    // Tangent FOV in OpenVR GetProjectionRaw convention:
    //   left (neg), right (pos), top = tan(fov_down) (neg), bottom = tan(fov_up) (pos).
    float fov_tan[2][4]{};
    Clock::time_point vsync_epoch = Clock::now();
    std::atomic<uint64_t> last_present_frame_id{0};
    Clock::time_point last_present_time{};
public:
    const char* serial = "openuuyc-hmd";
    VirtualHmd() {
        pose.qWorldFromDriverRotation.w = pose.qDriverFromHeadRotation.w = pose.qRotation.w = 1;
        pose.deviceIsConnected = true;
        pose.poseIsValid = false;
        pose.result = vr::TrackingResult_Running_OutOfRange;
        const float default_tan = std::tan(0.90f); // ~51.5 deg half-FOV
        for (int e = 0; e < 2; ++e) {
            fov_tan[e][0] = -default_tan;
            fov_tan[e][1] = default_tan;
            fov_tan[e][2] = -default_tan;
            fov_tan[e][3] = default_tan;
        }
    }

    void load_defaults_from_settings() {
        auto* settings = vr::VRSettings();
        if (!settings) return;
        vr::EVRSettingsError err = vr::VRSettingsError_None;
        const int32_t w = settings->GetInt32("driver_openuuyc", "eyeWidth", &err);
        if (err == vr::VRSettingsError_None && w >= 64 && w <= 4096 && (w & 1) == 0) {
            eye_width = static_cast<uint32_t>(w);
        }
        err = vr::VRSettingsError_None;
        const int32_t h = settings->GetInt32("driver_openuuyc", "eyeHeight", &err);
        if (err == vr::VRSettingsError_None && h >= 64 && h <= 4096 && (h & 1) == 0) {
            eye_height = static_cast<uint32_t>(h);
        }
        err = vr::VRSettingsError_None;
        const float hz = settings->GetFloat("driver_openuuyc", "refreshRate", &err);
        if (err == vr::VRSettingsError_None && std::isfinite(hz) && hz >= 30.f && hz <= 165.f) {
            refresh_hz = hz;
        }
        err = vr::VRSettingsError_None;
        const float ipd = settings->GetFloat("driver_openuuyc", "ipdMeters", &err);
        if (err == vr::VRSettingsError_None && std::isfinite(ipd) && ipd >= 0.03f && ipd <= 0.10f) {
            ipd_meters = ipd;
            eye_offset[0][0] = -ipd * 0.5f;
            eye_offset[1][0] = ipd * 0.5f;
        }
    }

    vr::EVRInitError Activate(uint32_t i) override {
        index = i;
        vsync_epoch = Clock::now();
        auto p = vr::VRProperties()->TrackedDeviceToPropertyContainer(i);
        vr::VRProperties()->SetStringProperty(p, vr::Prop_ModelNumber_String,
                                              "OpenUUYC PICO Virtual HMD");
        vr::VRProperties()->SetStringProperty(p, vr::Prop_ManufacturerName_String, "OpenUUYC");
        vr::VRProperties()->SetStringProperty(p, vr::Prop_TrackingSystemName_String, "openuuyc");
        vr::VRProperties()->SetStringProperty(p, vr::Prop_SerialNumber_String, serial);
        vr::VRProperties()->SetFloatProperty(p, vr::Prop_DisplayFrequency_Float, refresh_hz);
        vr::VRProperties()->SetFloatProperty(p, vr::Prop_UserIpdMeters_Float, ipd_meters);
        vr::VRProperties()->SetFloatProperty(p, vr::Prop_SecondsFromVsyncToPhotons_Float, 0.011f);
        vr::VRProperties()->SetFloatProperty(p, vr::Prop_UserHeadToEyeDepthMeters_Float, 0.0f);
        vr::VRProperties()->SetUint64Property(p, vr::Prop_CurrentUniverseId_Uint64, 2);
        vr::VRProperties()->SetBoolProperty(p, vr::Prop_IsOnDesktop_Bool, false);
        vr::VRProperties()->SetBoolProperty(p, vr::Prop_HasDriverDirectModeComponent_Bool, false);
        pose.deviceIsConnected = true;
        pose.poseIsValid = false;
        pose.result = vr::TrackingResult_Running_OutOfRange;
        return vr::VRInitError_None;
    }
    void Deactivate() override { index = vr::k_unTrackedDeviceIndexInvalid; }
    void EnterStandby() override {}
    void* GetComponent(const char* name) override {
        if (!name) return nullptr;
        if (std::strcmp(name, vr::IVRDisplayComponent_Version) == 0) {
            return static_cast<vr::IVRDisplayComponent*>(this);
        }
        if (std::strcmp(name, vr::IVRVirtualDisplay_Version) == 0) {
            return static_cast<vr::IVRVirtualDisplay*>(this);
        }
        return nullptr;
    }
    void DebugRequest(const char*, char* b, uint32_t n) override {
        if (n) b[0] = 0;
    }
    vr::DriverPose_t GetPose() override { return pose; }

    // IVRDisplayComponent
    void GetWindowBounds(int32_t* pnX, int32_t* pnY, uint32_t* pnWidth, uint32_t* pnHeight) override {
        if (pnX) *pnX = 0;
        if (pnY) *pnY = 0;
        if (pnWidth) *pnWidth = eye_width * 2;
        if (pnHeight) *pnHeight = eye_height;
    }
    bool IsDisplayOnDesktop() override { return false; }
    bool IsDisplayRealDisplay() override { return false; }
    void GetRecommendedRenderTargetSize(uint32_t* pnWidth, uint32_t* pnHeight) override {
        if (pnWidth) *pnWidth = eye_width;
        if (pnHeight) *pnHeight = eye_height;
    }
    void GetEyeOutputViewport(vr::EVREye eEye, uint32_t* pnX, uint32_t* pnY,
                              uint32_t* pnWidth, uint32_t* pnHeight) override {
        if (pnX) *pnX = (eEye == vr::Eye_Left) ? 0 : eye_width;
        if (pnY) *pnY = 0;
        if (pnWidth) *pnWidth = eye_width;
        if (pnHeight) *pnHeight = eye_height;
    }
    void GetProjectionRaw(vr::EVREye eEye, float* pfLeft, float* pfRight,
                          float* pfTop, float* pfBottom) override {
        const int e = (eEye == vr::Eye_Right) ? 1 : 0;
        if (pfLeft) *pfLeft = fov_tan[e][0];
        if (pfRight) *pfRight = fov_tan[e][1];
        if (pfTop) *pfTop = fov_tan[e][2];
        if (pfBottom) *pfBottom = fov_tan[e][3];
    }
    vr::DistortionCoordinates_t ComputeDistortion(vr::EVREye, float fU, float fV) override {
        // PICO performs optical distortion on the headset.
        vr::DistortionCoordinates_t out{};
        out.rfRed[0] = out.rfGreen[0] = out.rfBlue[0] = fU;
        out.rfRed[1] = out.rfGreen[1] = out.rfBlue[1] = fV;
        return out;
    }
    bool ComputeInverseDistortion(vr::HmdVector2_t* pResult, vr::EVREye, uint32_t,
                                  float fU, float fV) override {
        if (!pResult) return false;
        pResult->v[0] = fU;
        pResult->v[1] = fV;
        return true;
    }

    // IVRVirtualDisplay
    void Present(const vr::PresentInfo_t* pPresentInfo, uint32_t unPresentInfoSize) override {
        if (pPresentInfo && unPresentInfoSize >= sizeof(vr::PresentInfo_t)) {
            last_present_frame_id.store(pPresentInfo->nFrameId, std::memory_order_relaxed);
        }
        last_present_time = Clock::now();
    }
    void WaitForPresent() override {
        if (index == vr::k_unTrackedDeviceIndexInvalid) return;
        const double period_s = 1.0 / static_cast<double>(std::max(refresh_hz, 30.f));
        const auto period = std::chrono::duration_cast<Clock::duration>(
            std::chrono::duration<double>(period_s));
        const auto now = Clock::now();
        if (now < vsync_epoch) return;
        const auto elapsed = now - vsync_epoch;
        const auto count = elapsed / period;
        auto target = vsync_epoch + (count + 1) * period;
        const auto max_wait = period * 2;
        if (target - now > max_wait) target = now + max_wait;
        std::this_thread::sleep_until(target);
    }
    bool GetTimeSinceLastVsync(float* pfSecondsSinceLastVsync, uint64_t* pulFrameCounter) override {
        const double period_s = 1.0 / static_cast<double>(std::max(refresh_hz, 30.f));
        const double elapsed_s = std::chrono::duration<double>(Clock::now() - vsync_epoch).count();
        const double clamped = std::max(0.0, elapsed_s);
        const uint64_t frames = static_cast<uint64_t>(clamped / period_s);
        if (pulFrameCounter) *pulFrameCounter = frames;
        if (pfSecondsSinceLastVsync) {
            *pfSecondsSinceLastVsync = static_cast<float>(clamped - frames * period_s);
        }
        return true;
    }

    void apply_config(const OucfConfig& cfg) {
        eye_width = cfg.eye_width;
        eye_height = cfg.eye_height;
        refresh_hz = cfg.refresh_hz;
        const float dx = cfg.views[0] - cfg.views[11];
        const float dy = cfg.views[1] - cfg.views[12];
        const float dz = cfg.views[2] - cfg.views[13];
        ipd_meters = std::sqrt(dx * dx + dy * dy + dz * dz);
        for (int e = 0; e < 2; ++e) {
            const float* v = cfg.views + e * 11;
            eye_offset[e][0] = v[0];
            eye_offset[e][1] = v[1];
            eye_offset[e][2] = v[2];
            // v[7]=left, v[8]=right, v[9]=up, v[10]=down
            fov_tan[e][0] = std::tan(v[7]);
            fov_tan[e][1] = std::tan(v[8]);
            fov_tan[e][2] = std::tan(v[10]); // top = tan(down)
            fov_tan[e][3] = std::tan(v[9]);  // bottom = tan(up)
        }
        if (index != vr::k_unTrackedDeviceIndexInvalid) {
            auto p = vr::VRProperties()->TrackedDeviceToPropertyContainer(index);
            vr::VRProperties()->SetFloatProperty(p, vr::Prop_UserIpdMeters_Float, ipd_meters);
            vr::VRProperties()->SetFloatProperty(p, vr::Prop_DisplayFrequency_Float, refresh_hz);
            const auto left_eye = translation_matrix(eye_offset[0][0], eye_offset[0][1], eye_offset[0][2]);
            const auto right_eye = translation_matrix(eye_offset[1][0], eye_offset[1][1], eye_offset[1][2]);
            vr::VRServerDriverHost()->SetDisplayEyeToHead(index, left_eye, right_eye);
            const vr::HmdRect2_t left_rect{{fov_tan[0][0], fov_tan[0][2]}, {fov_tan[0][1], fov_tan[0][3]}};
            const vr::HmdRect2_t right_rect{{fov_tan[1][0], fov_tan[1][2]}, {fov_tan[1][1], fov_tan[1][3]}};
            vr::VRServerDriverHost()->SetDisplayProjectionRaw(index, left_rect, right_rect);
            vr::VRServerDriverHost()->SetRecommendedRenderTargetSize(index, eye_width, eye_height);
        }
    }

    void update(const OuvrDevice& head, bool fresh) {
        // Keep deviceIsConnected=true so SteamVR stays alive while waiting for headset tracking.
        fill_pose_from_device(pose, head, fresh, true);
        if (index != vr::k_unTrackedDeviceIndexInvalid) {
            vr::VRServerDriverHost()->TrackedDevicePoseUpdated(index, pose, sizeof(pose));
        }
    }

    uint64_t present_frame_id() const {
        return last_present_frame_id.load(std::memory_order_relaxed);
    }
    uint32_t current_eye_width() const { return eye_width; }
    uint32_t current_eye_height() const { return eye_height; }
    float current_refresh_hz() const { return refresh_hz; }
    float current_ipd() const { return ipd_meters; }
};

class VirtualController final : public vr::ITrackedDeviceServerDriver {
    vr::TrackedDeviceIndex_t index = vr::k_unTrackedDeviceIndexInvalid;
    vr::DriverPose_t pose{};
    int hand = 0; // 0 = left, 1 = right
    vr::VRInputComponentHandle_t trigger_value = vr::k_ulInvalidInputComponentHandle;
    vr::VRInputComponentHandle_t trigger_click = vr::k_ulInvalidInputComponentHandle;
    vr::VRInputComponentHandle_t trigger_touch = vr::k_ulInvalidInputComponentHandle;
    vr::VRInputComponentHandle_t grip_value = vr::k_ulInvalidInputComponentHandle;
    vr::VRInputComponentHandle_t grip_click = vr::k_ulInvalidInputComponentHandle;
    vr::VRInputComponentHandle_t grip_touch = vr::k_ulInvalidInputComponentHandle;
    vr::VRInputComponentHandle_t joystick_x = vr::k_ulInvalidInputComponentHandle;
    vr::VRInputComponentHandle_t joystick_y = vr::k_ulInvalidInputComponentHandle;
    vr::VRInputComponentHandle_t joystick_click = vr::k_ulInvalidInputComponentHandle;
    vr::VRInputComponentHandle_t joystick_touch = vr::k_ulInvalidInputComponentHandle;
    vr::VRInputComponentHandle_t btn_primary = vr::k_ulInvalidInputComponentHandle;   // X (left) / A (right)
    vr::VRInputComponentHandle_t btn_secondary = vr::k_ulInvalidInputComponentHandle; // Y (left) / B (right)
    vr::VRInputComponentHandle_t btn_menu = vr::k_ulInvalidInputComponentHandle;      // menu (left) / system (right)
public:
    vr::VRInputComponentHandle_t haptic_handle = vr::k_ulInvalidInputComponentHandle;
    const char* serial;

    VirtualController(int h, const char* s) : hand(h), serial(s) {
        pose.qWorldFromDriverRotation.w = pose.qDriverFromHeadRotation.w = pose.qRotation.w = 1;
        pose.deviceIsConnected = false;
        pose.poseIsValid = false;
        pose.result = vr::TrackingResult_Running_OutOfRange;
    }

    vr::EVRInitError Activate(uint32_t i) override {
        index = i;
        auto p = vr::VRProperties()->TrackedDeviceToPropertyContainer(i);
        vr::VRProperties()->SetStringProperty(p, vr::Prop_ModelNumber_String,
                                              hand == 0 ? "OpenUUYC PICO Left Controller"
                                                        : "OpenUUYC PICO Right Controller");
        vr::VRProperties()->SetStringProperty(p, vr::Prop_ManufacturerName_String, "OpenUUYC");
        vr::VRProperties()->SetStringProperty(p, vr::Prop_TrackingSystemName_String, "openuuyc");
        vr::VRProperties()->SetStringProperty(p, vr::Prop_SerialNumber_String, serial);
        vr::VRProperties()->SetInt32Property(
            p, vr::Prop_ControllerRoleHint_Int32,
            hand == 0 ? vr::TrackedControllerRole_LeftHand : vr::TrackedControllerRole_RightHand);
        vr::VRProperties()->SetStringProperty(
            p, vr::Prop_InputProfilePath_String,
            "{openuuyc}/input/openuuyc_controller_profile.json");
        vr::VRProperties()->SetStringProperty(p, vr::Prop_ControllerType_String, "oculus_touch");

        if (auto* input = vr::VRDriverInput()) {
            input->CreateScalarComponent(p, "/input/trigger/value", &trigger_value,
                                         vr::VRScalarType_Absolute,
                                         vr::VRScalarUnits_NormalizedOneSided);
            input->CreateBooleanComponent(p, "/input/trigger/click", &trigger_click);
            input->CreateBooleanComponent(p, "/input/trigger/touch", &trigger_touch);
            input->CreateScalarComponent(p, "/input/grip/value", &grip_value,
                                         vr::VRScalarType_Absolute,
                                         vr::VRScalarUnits_NormalizedOneSided);
            input->CreateBooleanComponent(p, "/input/grip/click", &grip_click);
            input->CreateBooleanComponent(p, "/input/grip/touch", &grip_touch);
            input->CreateScalarComponent(p, "/input/joystick/x", &joystick_x,
                                         vr::VRScalarType_Absolute,
                                         vr::VRScalarUnits_NormalizedTwoSided);
            input->CreateScalarComponent(p, "/input/joystick/y", &joystick_y,
                                         vr::VRScalarType_Absolute,
                                         vr::VRScalarUnits_NormalizedTwoSided);
            input->CreateBooleanComponent(p, "/input/joystick/click", &joystick_click);
            input->CreateBooleanComponent(p, "/input/joystick/touch", &joystick_touch);
            if (hand == 0) {
                input->CreateBooleanComponent(p, "/input/x/click", &btn_primary);
                input->CreateBooleanComponent(p, "/input/y/click", &btn_secondary);
                input->CreateBooleanComponent(p, "/input/application_menu/click", &btn_menu);
            } else {
                input->CreateBooleanComponent(p, "/input/a/click", &btn_primary);
                input->CreateBooleanComponent(p, "/input/b/click", &btn_secondary);
                input->CreateBooleanComponent(p, "/input/system/click", &btn_menu);
            }
            input->CreateHapticComponent(p, "/output/haptic", &haptic_handle);
        }
        return vr::VRInitError_None;
    }

    void Deactivate() override {
        index = vr::k_unTrackedDeviceIndexInvalid;
        haptic_handle = vr::k_ulInvalidInputComponentHandle;
    }
    void EnterStandby() override {}
    void* GetComponent(const char*) override { return nullptr; }
    void DebugRequest(const char*, char* b, uint32_t n) override {
        if (n) b[0] = 0;
    }
    vr::DriverPose_t GetPose() override { return pose; }

    void update(const OuvrDevice& grip, const OuvrControls* controls, bool fresh) {
        const bool connected = fresh && (grip.flags & 3u) == 3u;
        fill_pose_from_device(pose, grip, connected, false);
        if (index != vr::k_unTrackedDeviceIndexInvalid) {
            vr::VRServerDriverHost()->TrackedDevicePoseUpdated(index, pose, sizeof(pose));
        }
        if (auto* input = vr::VRDriverInput()) {
            const float trigger = (connected && controls) ? controls->trigger : 0.f;
            const float squeeze = (connected && controls) ? controls->squeeze : 0.f;
            const float jx = (connected && controls) ? controls->x : 0.f;
            const float jy = (connected && controls) ? controls->y : 0.f;
            const uint32_t btns = (connected && controls) ? controls->buttons : 0u;
            input->UpdateScalarComponent(trigger_value, trigger, 0.0);
            input->UpdateBooleanComponent(trigger_click, trigger > 0.75f, 0.0);
            input->UpdateBooleanComponent(trigger_touch, trigger > 0.05f, 0.0);
            input->UpdateScalarComponent(grip_value, squeeze, 0.0);
            input->UpdateBooleanComponent(grip_click, squeeze > 0.75f, 0.0);
            input->UpdateBooleanComponent(grip_touch, squeeze > 0.05f, 0.0);
            input->UpdateScalarComponent(joystick_x, jx, 0.0);
            input->UpdateScalarComponent(joystick_y, jy, 0.0);
            // Bit mapping matches `drivers/openxr/controller_device.h`:
            // bit 0 = joystick click, bit 1 = X/A, bit 2 = Y/B, bit 3 = menu/system.
            input->UpdateBooleanComponent(joystick_click, (btns & 1u) != 0, 0.0);
            input->UpdateBooleanComponent(joystick_touch,
                                          (btns & 1u) != 0 || std::fabs(jx) > 0.05f ||
                                              std::fabs(jy) > 0.05f,
                                          0.0);
            input->UpdateBooleanComponent(btn_primary, (btns & 2u) != 0, 0.0);
            input->UpdateBooleanComponent(btn_secondary, (btns & 4u) != 0, 0.0);
            input->UpdateBooleanComponent(btn_menu, (btns & 8u) != 0, 0.0);
        }
    }
};

class Provider final : public vr::IServerTrackedDeviceProvider {
    int fd = -1, lock_fd = -1, haptics_fd = -1;
    std::string socket_path;
    std::string haptics_path;
    bool tracker_only = false;
    bool added = false;
    uint64_t generation = 0;
    VirtualHmd hmd;
    std::array<VirtualController, 2> controllers{{
        VirtualController(0, "openuuyc-controller-left"),
        VirtualController(1, "openuuyc-controller-right"),
    }};
    std::array<Tracker, 3> trackers{{
        Tracker("openuuyc-head-preview"),
        Tracker("openuuyc-left-preview"),
        Tracker("openuuyc-right-preview"),
    }};
    OuvrFrameV2 latest_v2{};
    bool has_controls = false;
    Clock::time_point received{};
    uint64_t last_submitted_seq = 0;
    bool last_submitted_fresh = false;
public:
    vr::EVRInitError Init(vr::IVRDriverContext* context) override {
        VR_INIT_SERVER_DRIVER_CONTEXT(context);
        const char* runtime = std::getenv("XDG_RUNTIME_DIR");
        if (!runtime) return vr::VRInitError_Driver_Failed;
        std::string directory = std::string(runtime) + "/openuuyc-pcvr";
        if (mkdir(directory.c_str(), 0700) && errno != EEXIST) return vr::VRInitError_Driver_Failed;
        struct stat st {};
        if (lstat(directory.c_str(), &st) || !S_ISDIR(st.st_mode) || st.st_uid != getuid() ||
            (st.st_mode & 077) != 0) {
            return vr::VRInitError_Driver_Failed;
        }
        lock_fd = open((directory + "/provider.lock").c_str(),
                       O_CREAT | O_RDWR | O_CLOEXEC | O_NOFOLLOW, 0600);
        if (lock_fd < 0) return vr::VRInitError_Driver_Failed;
        if (fstat(lock_fd, &st) || !S_ISREG(st.st_mode) || st.st_uid != getuid() ||
            (st.st_mode & 077) != 0 || flock(lock_fd, LOCK_EX | LOCK_NB)) {
            close(lock_fd);
            lock_fd = -1;
            return vr::VRInitError_Driver_Failed;
        }
        socket_path = directory + "/tracking.sock";
        // Holding the provider lock makes reclaiming our own stale socket safe.
        if (lstat(socket_path.c_str(), &st) == 0) {
            if (!S_ISSOCK(st.st_mode) || st.st_uid != getuid()) {
                Cleanup();
                return vr::VRInitError_Driver_Failed;
            }
            if (unlink(socket_path.c_str())) {
                Cleanup();
                return vr::VRInitError_Driver_Failed;
            }
        }
        sockaddr_un addr{};
        addr.sun_family = AF_UNIX;
        if (socket_path.size() >= sizeof(addr.sun_path)) {
            Cleanup();
            return vr::VRInitError_Driver_Failed;
        }
        std::strcpy(addr.sun_path, socket_path.c_str());
        fd = socket(AF_UNIX, SOCK_DGRAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
        if (fd < 0 || bind(fd, reinterpret_cast<sockaddr*>(&addr), sizeof(addr))) {
            if (fd >= 0) close(fd);
            fd = -1;
            Cleanup();
            return vr::VRInitError_Driver_Failed;
        }
        if (chmod(socket_path.c_str(), 0600)) {
            Cleanup();
            return vr::VRInitError_Driver_Failed;
        }

        haptics_path = directory + "/steamvr/haptics.sock";
        haptics_fd = socket(AF_UNIX, SOCK_DGRAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);

        tracker_only = is_tracker_only_mode();
        if (!tracker_only) {
            hmd.load_defaults_from_settings();
            // Register immediately in HMD mode so SteamVR initializes without Error 108.
            vr::VRServerDriverHost()->TrackedDeviceAdded(hmd.serial, vr::TrackedDeviceClass_HMD,
                                                         &hmd);
            for (auto& c : controllers) {
                vr::VRServerDriverHost()->TrackedDeviceAdded(
                    c.serial, vr::TrackedDeviceClass_Controller, &c);
            }
            added = true;
        }
        return vr::VRInitError_None;
    }

    void Cleanup() override {
        if (haptics_fd >= 0) {
            close(haptics_fd);
            haptics_fd = -1;
        }
        if (fd >= 0) {
            close(fd);
            fd = -1;
            unlink(socket_path.c_str());
        }
        if (lock_fd >= 0) {
            close(lock_fd);
            lock_fd = -1;
        }
        hmd.Deactivate();
        for (auto& c : controllers) c.Deactivate();
        for (auto& t : trackers) t.Deactivate();
        tracker_only = false;
        added = false;
        generation = 0;
        latest_v2 = {};
        has_controls = false;
        received = {};
        last_submitted_seq = 0;
        last_submitted_fresh = false;
        VR_CLEANUP_SERVER_DRIVER_CONTEXT();
    }

    const char* const* GetInterfaceVersions() override { return vr::k_InterfaceVersions; }

    void send_haptic(uint32_t hand, const vr::VREvent_HapticVibration_t& h) {
        if (haptics_fd < 0 || haptics_path.size() >= sizeof(sockaddr_un::sun_path)) return;
        const float amp = std::isfinite(h.fAmplitude) ? std::clamp(h.fAmplitude, 0.f, 1.f) : 0.f;
        const float freq =
            std::isfinite(h.fFrequency) ? std::clamp(h.fFrequency, 0.f, 1000.f) : 0.f;
        const float dur_ms_f =
            std::isfinite(h.fDurationSeconds) ? std::max(0.f, h.fDurationSeconds * 1000.f) : 0.f;
        const uint32_t dur_ms = static_cast<uint32_t>(std::min(dur_ms_f, 1000.f));
        OuhpPacket pkt{};
        std::memcpy(pkt.magic, "OUHP", 4);
        pkt.version = 1;
        pkt.generation = generation ? generation : 1;
        pkt.timestamp_ns = monotonic_ns();
        pkt.hand = hand;
        pkt.amplitude = amp;
        pkt.frequency = freq;
        pkt.duration_ms = dur_ms;
        sockaddr_un addr{};
        addr.sun_family = AF_UNIX;
        std::strcpy(addr.sun_path, haptics_path.c_str());
        (void)sendto(haptics_fd, &pkt, sizeof(pkt), MSG_DONTWAIT,
                     reinterpret_cast<const sockaddr*>(&addr), sizeof(addr));
    }

    void RunFrame() override {
        if (fd < 0) return;
        constexpr size_t kMaxBuf =
            sizeof(OuvrFrameV3) > sizeof(OucfConfig) ? sizeof(OuvrFrameV3) : sizeof(OucfConfig);
        alignas(8) unsigned char raw[kMaxBuf]{};
        for (int i = 0; i < 128; ++i) {
            const auto n = recv(fd, raw, sizeof(raw), MSG_TRUNC);
            if (n < 0) break;
            if (n == static_cast<ssize_t>(sizeof(OucfConfig))) {
                OucfConfig cfg{};
                std::memcpy(&cfg, raw, sizeof(cfg));
                if (oucf_valid(cfg)) {
                    generation = cfg.generation;
                    if (!tracker_only) {
                        hmd.apply_config(cfg);
                    }
                }
            } else if (n == static_cast<ssize_t>(sizeof(OuvrFrame))) {
                OuvrFrame f{};
                std::memcpy(&f, raw, sizeof(f));
                if (f.version == 1 && ouvr_valid(f)) {
                    latest_v2 = {};
                    latest_v2.base = f;
                    has_controls = false;
                    received = Clock::now();
                }
            } else if (n == static_cast<ssize_t>(sizeof(OuvrFrameV2))) {
                OuvrFrameV2 f{};
                std::memcpy(&f, raw, sizeof(f));
                if (ouvr_valid(f)) {
                    latest_v2 = f;
                    has_controls = true;
                    received = Clock::now();
                }
            } else if (n == static_cast<ssize_t>(OUVR_FRAME_V3_BYTES)) {
                OuvrFrameV3 f{};
                std::memcpy(&f, raw, OUVR_FRAME_V3_BYTES);
                if (ouvr_valid(f)) {
                    latest_v2 = f.tracking;
                    has_controls = true;
                    received = Clock::now();
                }
            }
        }
        const bool fresh =
            received != Clock::time_point{} && Clock::now() - received < std::chrono::milliseconds(250);
        if (tracker_only && fresh && !added) {
            for (auto& t : trackers) {
                vr::VRServerDriverHost()->TrackedDeviceAdded(
                    t.serial, vr::TrackedDeviceClass_GenericTracker, &t);
            }
            added = true;
            last_submitted_seq = 0;
            last_submitted_fresh = false;
        }
        // Suppress duplicate pose updates between network packets so SteamVR
        // does not extrapolate an old pose as "now" (stop-go micro-jitter).
        if (added &&
            ((fresh && latest_v2.base.sequence != last_submitted_seq) ||
             (fresh != last_submitted_fresh))) {
            if (tracker_only) {
                for (int i = 0; i < 3; ++i) trackers[i].update(latest_v2.base.devices[i], fresh);
            } else {
                hmd.update(latest_v2.base.devices[0], fresh);
                for (int h = 0; h < 2; ++h) {
                    controllers[h].update(latest_v2.base.devices[h + 1],
                                          has_controls ? &latest_v2.controls[h] : nullptr, fresh);
                }
            }
            last_submitted_seq = fresh ? latest_v2.base.sequence : 0;
            last_submitted_fresh = fresh;
        }

        if (!tracker_only) {
            vr::VREvent_t event{};
            for (int i = 0; i < 32; ++i) {
                if (!vr::VRServerDriverHost()->PollNextEvent(&event, sizeof(event))) break;
                if (event.eventType == vr::VREvent_Input_HapticVibration) {
                    // OpenVR packs VREvent_t at 4-byte alignment; copy out before reading 8-byte fields.
                    vr::VREvent_HapticVibration_t vib{};
                    std::memcpy(&vib, &event.data.hapticVibration, sizeof(vib));
                    for (uint32_t h = 0; h < 2; ++h) {
                        if (controllers[h].haptic_handle != vr::k_ulInvalidInputComponentHandle &&
                            vib.componentHandle == controllers[h].haptic_handle) {
                            send_haptic(h, vib);
                        }
                    }
                }
            }
        }
    }

    bool ShouldBlockStandbyMode() override { return false; }
    void EnterStandby() override {}
    void LeaveStandby() override {}
};

extern "C" __attribute__((visibility("default"))) void* HmdDriverFactory(const char* name,
                                                                         int* error) {
    static Provider provider;
    if (!std::strcmp(name, vr::IServerTrackedDeviceProvider_Version)) return &provider;
    if (error) *error = vr::VRInitError_Init_InterfaceNotFound;
    return nullptr;
}
