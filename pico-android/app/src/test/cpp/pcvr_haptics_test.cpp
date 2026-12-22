#include "pcvr_haptics.h"
#include <cassert>
#include <cmath>

int main() {
    // Tiny positive durations and frequencies are raised for PICO actuators.
    assert(pcvr_haptic_clamp_duration_ms(1) == 40);
    assert(pcvr_haptic_clamp_duration_ms(39) == 40);
    assert(pcvr_haptic_clamp_duration_ms(40) == 40);
    assert(pcvr_haptic_clamp_duration_ms(250) == 250);
    assert(pcvr_haptic_clamp_duration_ms(1500) == 1000);
    assert(pcvr_haptic_clamp_duration_ms(0) == 0);
    assert(pcvr_haptic_clamp_duration_ms(-5) == 0);

    assert(pcvr_haptic_clamp_frequency(0.f) == 0.f);
    assert(pcvr_haptic_clamp_frequency(-1.f) == 0.f);
    assert(pcvr_haptic_clamp_frequency(1.f) == 5.f);
    assert(pcvr_haptic_clamp_frequency(5.f) == 5.f);
    assert(std::fabs(pcvr_haptic_clamp_frequency(160.f) - 160.f) < 1e-4f);
    assert(pcvr_haptic_clamp_frequency(2000.f) == 1000.f);

    // Decision policy remains strict on focus/permission, stop, and staleness.
    assert(pcvr_haptic_decision(false, true, false, false, 0) == PcvrHapticDecision::Stop);
    assert(pcvr_haptic_decision(false, false, true, false, 0) == PcvrHapticDecision::Stop);
    assert(pcvr_haptic_decision(false, false, false, false, 0) == PcvrHapticDecision::None);
    assert(pcvr_haptic_decision(true, true, false, true, 0) == PcvrHapticDecision::Stop);
    assert(pcvr_haptic_decision(true, true, false, false, 250'000'001) == PcvrHapticDecision::None);
    assert(pcvr_haptic_decision(true, true, false, false, 10'000'000) == PcvrHapticDecision::Apply);
}
