#include "../driver.cpp"
#include <cassert>
#include <filesystem>
#include <limits>
#include <map>
#include <queue>
#include <thread>
#include <vector>

struct Settings : vr::IVRSettings {
    std::map<std::string, std::string> strings;
    std::map<std::string, int32_t> ints;
    std::map<std::string, float> floats;
    const char* GetSettingsErrorNameFromEnum(vr::EVRSettingsError) override { return "ok"; }
    void SetBool(const char*, const char*, bool, vr::EVRSettingsError* e) override {
        if (e) *e = vr::VRSettingsError_None;
    }
    void SetInt32(const char* s, const char* k, int32_t v, vr::EVRSettingsError* e) override {
        ints[std::string(s) + ":" + k] = v;
        if (e) *e = vr::VRSettingsError_None;
    }
    void SetFloat(const char* s, const char* k, float v, vr::EVRSettingsError* e) override {
        floats[std::string(s) + ":" + k] = v;
        if (e) *e = vr::VRSettingsError_None;
    }
    void SetString(const char* s, const char* k, const char* v, vr::EVRSettingsError* e) override {
        strings[std::string(s) + ":" + k] = v;
        if (e) *e = vr::VRSettingsError_None;
    }
    bool GetBool(const char*, const char*, vr::EVRSettingsError* e) override {
        if (e) *e = vr::VRSettingsError_ReadFailed;
        return false;
    }
    int32_t GetInt32(const char* s, const char* k, vr::EVRSettingsError* e) override {
        auto it = ints.find(std::string(s) + ":" + k);
        if (it == ints.end()) {
            if (e) *e = vr::VRSettingsError_ReadFailed;
            return 0;
        }
        if (e) *e = vr::VRSettingsError_None;
        return it->second;
    }
    float GetFloat(const char* s, const char* k, vr::EVRSettingsError* e) override {
        auto it = floats.find(std::string(s) + ":" + k);
        if (it == floats.end()) {
            if (e) *e = vr::VRSettingsError_ReadFailed;
            return 0.f;
        }
        if (e) *e = vr::VRSettingsError_None;
        return it->second;
    }
    void GetString(const char* s, const char* k, char* buf, uint32_t n,
                   vr::EVRSettingsError* e) override {
        auto it = strings.find(std::string(s) + ":" + k);
        if (it == strings.end()) {
            if (n) buf[0] = 0;
            if (e) *e = vr::VRSettingsError_ReadFailed;
            return;
        }
        std::snprintf(buf, n, "%s", it->second.c_str());
        if (e) *e = vr::VRSettingsError_None;
    }
    void RemoveSection(const char*, vr::EVRSettingsError* e) override {
        if (e) *e = vr::VRSettingsError_None;
    }
    void RemoveKeyInSection(const char*, const char*, vr::EVRSettingsError* e) override {
        if (e) *e = vr::VRSettingsError_None;
    }
};

struct Properties : vr::IVRProperties {
    vr::ETrackedPropertyError ReadPropertyBatch(uint64_t, vr::PropertyRead_t*, uint32_t) override {
        return vr::TrackedProp_Success;
    }
    vr::ETrackedPropertyError WritePropertyBatch(uint64_t, vr::PropertyWrite_t*, uint32_t) override {
        return vr::TrackedProp_Success;
    }
    const char* GetPropErrorNameFromEnum(vr::ETrackedPropertyError) override { return "ok"; }
    uint64_t TrackedDeviceToPropertyContainer(uint32_t n) override { return n + 1; }
};

struct DriverInput : vr::IVRDriverInput {
    vr::VRInputComponentHandle_t next_handle = 1;
    std::map<std::string, vr::VRInputComponentHandle_t> components;
    std::map<vr::VRInputComponentHandle_t, bool> bool_values;
    std::map<vr::VRInputComponentHandle_t, float> scalar_values;
    std::vector<vr::VRInputComponentHandle_t> haptics;

    vr::EVRInputError CreateBooleanComponent(vr::PropertyContainerHandle_t c, const char* name,
                                             vr::VRInputComponentHandle_t* h) override {
        *h = next_handle++;
        components[std::to_string(c) + name] = *h;
        return vr::VRInputError_None;
    }
    vr::EVRInputError UpdateBooleanComponent(vr::VRInputComponentHandle_t h, bool v,
                                             double) override {
        bool_values[h] = v;
        return vr::VRInputError_None;
    }
    vr::EVRInputError CreateScalarComponent(vr::PropertyContainerHandle_t c, const char* name,
                                            vr::VRInputComponentHandle_t* h, vr::EVRScalarType,
                                            vr::EVRScalarUnits) override {
        *h = next_handle++;
        components[std::to_string(c) + name] = *h;
        return vr::VRInputError_None;
    }
    vr::EVRInputError UpdateScalarComponent(vr::VRInputComponentHandle_t h, float v,
                                            double) override {
        scalar_values[h] = v;
        return vr::VRInputError_None;
    }
    vr::EVRInputError CreateHapticComponent(vr::PropertyContainerHandle_t c, const char* name,
                                            vr::VRInputComponentHandle_t* h) override {
        *h = next_handle++;
        components[std::to_string(c) + name] = *h;
        haptics.push_back(*h);
        return vr::VRInputError_None;
    }
    vr::EVRInputError CreateSkeletonComponent(vr::PropertyContainerHandle_t, const char*,
                                              const char*, const char*,
                                              vr::EVRSkeletalTrackingLevel,
                                              const vr::VRBoneTransform_t*, uint32_t,
                                              vr::VRInputComponentHandle_t*) override {
        return vr::VRInputError_None;
    }
    vr::EVRInputError UpdateSkeletonComponent(vr::VRInputComponentHandle_t,
                                              vr::EVRSkeletalMotionRange,
                                              const vr::VRBoneTransform_t*, uint32_t) override {
        return vr::VRInputError_None;
    }
    vr::EVRInputError CreatePoseComponent(vr::PropertyContainerHandle_t, const char*,
                                          vr::VRInputComponentHandle_t*) override {
        return vr::VRInputError_None;
    }
    vr::EVRInputError UpdatePoseComponent(vr::VRInputComponentHandle_t, const vr::HmdMatrix34_t*,
                                          double) override {
        return vr::VRInputError_None;
    }
    vr::EVRInputError CreateEyeTrackingComponent(vr::PropertyContainerHandle_t, const char*,
                                                 vr::VRInputComponentHandle_t*) override {
        return vr::VRInputError_None;
    }
    vr::EVRInputError UpdateEyeTrackingComponent(vr::VRInputComponentHandle_t,
                                                 const vr::VREyeTrackingData_t*, double) override {
        return vr::VRInputError_None;
    }
};

struct Host : vr::IVRServerDriverHost {
    unsigned added = 0, updated = 0;
    uint32_t rt_w = 0, rt_h = 0;
    unsigned proj_updates = 0, eye_updates = 0;
    std::vector<vr::ETrackedDeviceClass> classes;
    std::vector<vr::ITrackedDeviceServerDriver*> drivers;
    vr::DriverPose_t poses[3]{};
    std::queue<vr::VREvent_t> events;

    bool TrackedDeviceAdded(const char*, vr::ETrackedDeviceClass c,
                            vr::ITrackedDeviceServerDriver* d) override {
        classes.push_back(c);
        drivers.push_back(d);
        d->Activate(added++);
        return true;
    }
    void TrackedDevicePoseUpdated(uint32_t i, const vr::DriverPose_t& p, uint32_t size) override {
        assert(size == sizeof(p));
        assert(i < 3);
        poses[i] = p;
        ++updated;
    }
    void VsyncEvent(double) override {}
    void VendorSpecificEvent(uint32_t, vr::EVREventType, const vr::VREvent_Data_t&,
                             double) override {}
    bool IsExiting() override { return false; }
    bool PollNextEvent(vr::VREvent_t* ev, uint32_t size) override {
        if (events.empty() || !ev || size < sizeof(vr::VREvent_t)) return false;
        *ev = events.front();
        events.pop();
        return true;
    }
    void GetRawTrackedDevicePoses(float, vr::TrackedDevicePose_t*, uint32_t) override {}
    void RequestRestart(const char*, const char*, const char*, const char*) override {}
    uint32_t GetFrameTimings(vr::Compositor_FrameTiming*, uint32_t) override { return 0; }
    void SetDisplayEyeToHead(uint32_t, const vr::HmdMatrix34_t&,
                             const vr::HmdMatrix34_t&) override {
        ++eye_updates;
    }
    void SetDisplayProjectionRaw(uint32_t, const vr::HmdRect2_t&, const vr::HmdRect2_t&) override {
        ++proj_updates;
    }
    void SetRecommendedRenderTargetSize(uint32_t, uint32_t w, uint32_t h) override {
        rt_w = w;
        rt_h = h;
    }
};

struct Context : vr::IVRDriverContext {
    Host host;
    Properties properties;
    Settings settings;
    DriverInput input;
    int dummy = 0;
    void* GetGenericInterface(const char* name, vr::EVRInitError* e) override {
        if (e) *e = vr::VRInitError_None;
        if (!std::strcmp(name, vr::IVRServerDriverHost_Version)) return &host;
        if (!std::strcmp(name, vr::IVRProperties_Version)) return &properties;
        if (!std::strcmp(name, vr::IVRSettings_Version)) return &settings;
        if (!std::strcmp(name, vr::IVRDriverInput_Version)) return &input;
        return &dummy;
    }
    uint64_t GetDriverHandle() override { return 1; }
};

static void test_hmd_mode(const std::string& runtime_dir) {
    setenv("XDG_RUNTIME_DIR", runtime_dir.c_str(), 1);
    unsetenv("OPENUUYC_STEAMVR_DRIVER_MODE");
    Context context;
    Provider provider;
    assert(provider.Init(&context) == vr::VRInitError_None);
    assert(context.host.added == 3);
    assert(context.host.classes[0] == vr::TrackedDeviceClass_HMD);
    assert(context.host.classes[1] == vr::TrackedDeviceClass_Controller);
    assert(context.host.classes[2] == vr::TrackedDeviceClass_Controller);
    assert(context.input.haptics.size() == 2);

    auto* disp = static_cast<vr::IVRDisplayComponent*>(
        context.host.drivers[0]->GetComponent(vr::IVRDisplayComponent_Version));
    auto* vdisp = static_cast<vr::IVRVirtualDisplay*>(
        context.host.drivers[0]->GetComponent(vr::IVRVirtualDisplay_Version));
    assert(disp != nullptr && vdisp != nullptr);
    assert(!disp->IsDisplayOnDesktop() && !disp->IsDisplayRealDisplay());
    uint32_t w = 0, h = 0;
    disp->GetRecommendedRenderTargetSize(&w, &h);
    assert(w == 2160 && h == 2160);
    auto dc = disp->ComputeDistortion(vr::Eye_Left, 0.25f, 0.75f);
    assert(std::fabs(dc.rfRed[0] - 0.25f) < 1e-5f && std::fabs(dc.rfBlue[1] - 0.75f) < 1e-5f);
    float vsync_s = -1.f;
    uint64_t fc = 0;
    assert(vdisp->GetTimeSinceLastVsync(&vsync_s, &fc) && vsync_s >= 0.f);
    vr::PresentInfo_t pi{};
    pi.nFrameId = 42;
    vdisp->Present(&pi, sizeof(pi));

    // Send live OUCF calibration config.
    std::string sock_path = runtime_dir + "/openuuyc-pcvr/tracking.sock";
    int sender = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0);
    assert(sender >= 0);
    sockaddr_un addr{};
    addr.sun_family = AF_UNIX;
    std::strcpy(addr.sun_path, sock_path.c_str());

    OucfConfig cfg{};
    std::memcpy(cfg.magic, "OUCF", 4);
    cfg.version = 1;
    cfg.generation = 9;
    cfg.eye_width = 1920;
    cfg.eye_height = 1920;
    cfg.refresh_hz = 120.f;
    cfg.views[0] = -0.032f;
    cfg.views[6] = 1.f;
    cfg.views[7] = -0.8f;
    cfg.views[8] = 0.8f;
    cfg.views[9] = 0.8f;
    cfg.views[10] = -0.8f;
    cfg.views[11] = 0.032f;
    cfg.views[17] = 1.f;
    cfg.views[18] = -0.8f;
    cfg.views[19] = 0.8f;
    cfg.views[20] = 0.8f;
    cfg.views[21] = -0.8f;
    assert(oucf_valid(cfg));
    assert(sendto(sender, &cfg, sizeof(cfg), 0, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) ==
           sizeof(cfg));
    provider.RunFrame();
    assert(context.host.rt_w == 1920 && context.host.rt_h == 1920);
    assert(context.host.eye_updates == 1 && context.host.proj_updates == 1);

    // Send valid OuvrFrameV2 with controller controls.
    OuvrFrameV2 f2{};
    std::memcpy(f2.base.magic, "OUVR", 4);
    f2.base.version = 2;
    f2.base.sequence = 1;
    for (auto& d : f2.base.devices) {
        d.flags = 15;
        d.position[1] = 1.5f;
        d.orientation[3] = 1.f;
    }
    f2.controls[0].trigger = 0.9f;
    f2.controls[0].buttons = 2; // X button
    f2.controls[1].squeeze = 0.85f;
    f2.controls[1].x = 0.5f;
    assert(ouvr_valid(f2));
    assert(sendto(sender, &f2, sizeof(f2), 0, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) ==
           sizeof(f2));
    provider.RunFrame();
    assert(context.host.poses[0].deviceIsConnected && context.host.poses[0].poseIsValid);
    assert(context.host.poses[1].deviceIsConnected && context.host.poses[1].poseIsValid);
    assert(std::fabs(context.input.scalar_values[context.input.components["2/input/trigger/value"]] -
                     0.9f) < 1e-5f);
    assert(context.input.bool_values[context.input.components["2/input/x/click"]]);
    assert(std::fabs(context.input.scalar_values[context.input.components["3/input/grip/value"]] -
                     0.85f) < 1e-5f);

    // Duplicate RunFrame suppresses redundant pose submission.
    const unsigned prev_updates = context.host.updated;
    provider.RunFrame();
    assert(context.host.updated == prev_updates);

    // Send valid OuvrFrameV3 (444-byte wire format).
    OuvrFrameV3 f3{};
    f3.tracking = f2;
    f3.tracking.base.version = 3;
    f3.tracking.base.sequence = 2;
    assert(ouvr_valid(f3));
    assert(sendto(sender, &f3, OUVR_FRAME_V3_BYTES, 0, reinterpret_cast<sockaddr*>(&addr),
                  sizeof(addr)) == static_cast<ssize_t>(OUVR_FRAME_V3_BYTES));
    provider.RunFrame();
    assert(context.host.updated == prev_updates + 3);

    // Haptic event forwarding over steamvr/haptics.sock.
    std::string hdir = runtime_dir + "/openuuyc-pcvr/steamvr";
    std::filesystem::create_directories(hdir);
    std::string hsock = hdir + "/haptics.sock";
    int hrecv = socket(AF_UNIX, SOCK_DGRAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
    assert(hrecv >= 0);
    sockaddr_un haddr{};
    haddr.sun_family = AF_UNIX;
    std::strcpy(haddr.sun_path, hsock.c_str());
    assert(bind(hrecv, reinterpret_cast<sockaddr*>(&haddr), sizeof(haddr)) == 0);

    vr::VREvent_t hev{};
    hev.eventType = vr::VREvent_Input_HapticVibration;
    vr::VREvent_HapticVibration_t hv{};
    hv.componentHandle = context.input.haptics[1];
    hv.fAmplitude = 0.75f;
    hv.fFrequency = 160.f;
    hv.fDurationSeconds = 0.12f;
    std::memcpy(&hev.data.hapticVibration, &hv, sizeof(hv));
    context.host.events.push(hev);
    provider.RunFrame();

    OuhpPacket hp{};
    assert(recv(hrecv, &hp, sizeof(hp), 0) == static_cast<ssize_t>(sizeof(hp)));
    assert(std::memcmp(hp.magic, "OUHP", 4) == 0 && hp.version == 1 && hp.generation == 9);
    assert(hp.hand == 1 && std::fabs(hp.amplitude - 0.75f) < 1e-5f && hp.duration_ms == 120);

    close(hrecv);
    close(sender);
    provider.Cleanup();
    assert(access(sock_path.c_str(), F_OK) != 0);
}

static void test_tracker_only_mode(const std::string& runtime_dir) {
    setenv("XDG_RUNTIME_DIR", runtime_dir.c_str(), 1);
    setenv("OPENUUYC_STEAMVR_DRIVER_MODE", "tracker_only", 1);
    Context context;
    Provider provider;
    assert(provider.Init(&context) == vr::VRInitError_None);
    auto socket_path = runtime_dir + "/openuuyc-pcvr/tracking.sock";
    struct stat metadata {};
    assert(stat(socket_path.c_str(), &metadata) == 0 && (metadata.st_mode & 077) == 0);
    // A second provider cannot steal the endpoint.
    Provider second;
    assert(second.Init(&context) != vr::VRInitError_None);

    OuvrFrame frame{};
    std::memcpy(frame.magic, "OUVR", 4);
    frame.version = 1;
    frame.sequence = 1;
    for (auto& d : frame.devices) {
        d.flags = 15;
        d.position[1] = 1.6f;
        d.orientation[3] = 1;
        d.linear[0] = .25f;
    }
    assert(ouvr_valid(frame));
    int sender = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0);
    assert(sender >= 0);
    sockaddr_un addr{};
    addr.sun_family = AF_UNIX;
    std::strcpy(addr.sun_path, socket_path.c_str());
    auto transmit = [&] {
        assert(sendto(sender, &frame, sizeof(frame), 0, reinterpret_cast<sockaddr*>(&addr),
                      sizeof(addr)) == sizeof(frame));
        provider.RunFrame();
    };
    transmit();
    assert(context.host.added == 3 && context.host.updated == 3);
    assert(context.host.classes[0] == vr::TrackedDeviceClass_GenericTracker);
    assert(context.host.poses[0].poseIsValid && context.host.poses[0].deviceIsConnected);
    assert(context.host.poses[0].vecPosition[1] > 1.59 && context.host.poses[0].vecVelocity[0] == .25);
    provider.RunFrame();
    provider.RunFrame();
    assert(context.host.updated == 3);

    OuvrFrameV2 frame_v2{};
    frame_v2.base = frame;
    frame_v2.base.version = 2;
    frame_v2.base.sequence = 2;
    assert(ouvr_valid(frame_v2));
    assert(sendto(sender, &frame_v2, sizeof(frame_v2), 0, reinterpret_cast<sockaddr*>(&addr),
                  sizeof(addr)) == sizeof(frame_v2));
    provider.RunFrame();
    assert(context.host.updated == 6);

    frame.devices[0].orientation[3] = std::numeric_limits<float>::quiet_NaN();
    assert(!ouvr_valid(frame));
    transmit();
    assert(context.host.poses[0].poseIsValid && context.host.updated == 6);

    std::this_thread::sleep_for(std::chrono::milliseconds(275));
    provider.RunFrame();
    assert(!context.host.poses[0].poseIsValid && !context.host.poses[0].deviceIsConnected);
    assert(context.host.updated == 9);
    provider.RunFrame();
    assert(context.host.updated == 9);

    close(sender);
    provider.Cleanup();
    assert(access(socket_path.c_str(), F_OK) != 0);
    assert(provider.Init(&context) == vr::VRInitError_None);
    provider.Cleanup();

    // A crashed previous provider leaves a socket; the new lock owner can reclaim it.
    sender = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0);
    assert(bind(sender, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) == 0);
    close(sender);
    assert(provider.Init(&context) == vr::VRInitError_None);
    provider.Cleanup();
    unsetenv("OPENUUYC_STEAMVR_DRIVER_MODE");
}

int main() {
    char path[] = "/tmp/openuuyc-pcvr-test-XXXXXX";
    assert(mkdtemp(path));
    std::string runtime_dir(path);
    test_hmd_mode(runtime_dir);
    test_tracker_only_mode(runtime_dir);
    std::filesystem::remove_all(path);
    std::puts(
        "PASS: HMD+controllers+OUCF+OUHP haptics, v1/v2/v3 validation, tracker-only fallback, staleness, exclusive ownership, cleanup and stale recovery");
}
