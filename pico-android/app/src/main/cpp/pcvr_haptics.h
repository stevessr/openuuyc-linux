#pragma once
#include <cstdint>
enum class PcvrHapticDecision {None,Stop,Apply};
inline int pcvr_haptic_clamp_duration_ms(int duration_ms) {
    if(duration_ms<=0)return 0;
    if(duration_ms<40)return 40;
    if(duration_ms>1000)return 1000;
    return duration_ms;
}
inline float pcvr_haptic_clamp_frequency(float frequency) {
    if(frequency<=0.f)return 0.f;
    if(frequency<5.f)return 5.f;
    if(frequency>1000.f)return 1000.f;
    return frequency;
}
inline PcvrHapticDecision pcvr_haptic_decision(bool allowed,bool pending,bool active,bool stop,int64_t age_ns) {
    if(!allowed)return active||pending?PcvrHapticDecision::Stop:PcvrHapticDecision::None;
    if(!pending)return PcvrHapticDecision::None;
    if(stop)return PcvrHapticDecision::Stop;
    if(age_ns<0 || age_ns>250000000)return PcvrHapticDecision::None;
    return PcvrHapticDecision::Apply;
}
