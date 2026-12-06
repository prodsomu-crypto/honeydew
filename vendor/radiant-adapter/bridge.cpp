#include "core/Effects.h"
#include "core/Denormals.h"
#include "core/Song.h"

#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <memory>
#include <optional>

namespace
{
using lynx::EffectKind;

std::optional<EffectKind> effectKind(std::uint16_t id) noexcept
{
    switch (id)
    {
        case 2000: return EffectKind::epochVerb;
        case 2001: return EffectKind::atrium;
        case 2002: return EffectKind::foilPlate;
        case 2003: return EffectKind::nebula;
        case 2004: return EffectKind::halo;
        case 2005: return EffectKind::horizon;
        case 2006: return EffectKind::luxeVerb;
        case 2007: return EffectKind::reeverb2;
        case 2008: return EffectKind::echoform;
        case 2009: return EffectKind::fruityDelay3;
        case 2010: return EffectKind::spiralEcho;
        case 2011: return EffectKind::orbit;
        case 2012: return EffectKind::latticeMod;
        case 2013: return EffectKind::limiter;
        case 2014: return EffectKind::apexLimiter;
        case 2015: return EffectKind::compressor;
        case 2016: return EffectKind::glowLeveler;
        case 2017: return EffectKind::crestCompressor;
        case 2018: return EffectKind::prismMultiband;
        case 2019: return EffectKind::sentryGate;
        case 2020: return EffectKind::ridgeStrip;
        case 2021: return EffectKind::kilnChannel;
        case 2022: return EffectKind::facetEq;
        case 2023: return EffectKind::hushDeEsser;
        case 2024: return EffectKind::ember;
        case 2025: return EffectKind::lynxTune;
        case 2026: return EffectKind::stereoShaper;
        case 2027: return EffectKind::parametricEq;
        case 2028: return EffectKind::aether;
        case 2029: return EffectKind::autoPan;
        case 2030: return EffectKind::quellDenoiser;
        case 2031: return EffectKind::geminiDoubler;
        default: return std::nullopt;
    }
}

struct Instance
{
    std::unique_ptr<lynx::Effect> processor;
    std::array<std::atomic<float>, lynx::EffectParams{}.size()> params {};
    std::array<float, 8192> analyzerInput {};
    std::atomic<double> sampleRate { 48000.0 };
    std::uint16_t id = 0;
};

#if defined(__ANDROID__)
extern "C" bool honeydew_radiant_ui_wants_analyzer(std::uint16_t id) noexcept;
extern "C" void honeydew_radiant_ui_feed_audio(std::uint16_t id,
                                                const float* inputMid,
                                                const float* outputLeft,
                                                const float* outputRight,
                                                int frames,
                                                double sampleRate,
                                                const float* controlOutputs) noexcept;
#endif

const lynx::EffectInfo* effectInfo(std::uint16_t id) noexcept
{
    const auto kind = effectKind(id);
    return kind ? &lynx::effectInfo(*kind) : nullptr;
}
} // namespace

extern "C"
{
void* honeydew_radiant_create(std::uint16_t id) noexcept
{
    try
    {
        const auto kind = effectKind(id);
        if (!kind)
            return nullptr;

        auto instance = std::make_unique<Instance>();
        instance->id = id;
        const auto slot = lynx::makeEffectSlot(*kind);
        instance->processor = lynx::makeEffect(slot);
        if (!instance->processor)
            return nullptr;

        for (std::size_t index = 0; index < instance->params.size(); ++index)
            instance->params[index].store(slot.params[index], std::memory_order_relaxed);
        return instance.release();
    }
    catch (...)
    {
        return nullptr;
    }
}

void honeydew_radiant_destroy(void* opaque) noexcept
{
    delete static_cast<Instance*>(opaque);
}

int honeydew_radiant_parameter_count(std::uint16_t id) noexcept
{
    const auto* info = effectInfo(id);
    return info == nullptr ? -1 : static_cast<int>(std::min(info->params.size(), lynx::EffectParams{}.size()));
}

const char* honeydew_radiant_parameter_name(std::uint16_t id, std::uint32_t index) noexcept
{
    const auto* info = effectInfo(id);
    if (info == nullptr || index >= info->params.size() || index >= lynx::EffectParams{}.size())
        return nullptr;
    return info->params[index].name;
}

float honeydew_radiant_parameter_default(std::uint16_t id, std::uint32_t index) noexcept
{
    const auto* info = effectInfo(id);
    if (info == nullptr || index >= info->params.size() || index >= lynx::EffectParams{}.size())
        return 0.0f;
    return info->params[index].defaultValue;
}

void honeydew_radiant_prepare(void* opaque, double sampleRate) noexcept
{
    auto* instance = static_cast<Instance*>(opaque);
    if (instance != nullptr && instance->processor != nullptr)
    {
        if (std::isfinite(sampleRate) && sampleRate > 0.0)
            instance->sampleRate.store(sampleRate, std::memory_order_relaxed);
        instance->processor->prepare(sampleRate);
    }
}

void honeydew_radiant_reset(void* opaque) noexcept
{
    auto* instance = static_cast<Instance*>(opaque);
    if (instance != nullptr && instance->processor != nullptr)
        instance->processor->reset();
}

void honeydew_radiant_set_parameter(void* opaque, std::uint32_t index, float value) noexcept
{
    auto* instance = static_cast<Instance*>(opaque);
    if (instance == nullptr || index >= instance->params.size() || !std::isfinite(value))
        return;
    instance->params[index].store(std::clamp(value, 0.0f, 1.0f), std::memory_order_relaxed);
}

void honeydew_radiant_process(void* opaque,
                              float* left,
                              float* right,
                              int frames,
                              double bpm,
                              double startBeat,
                              int playing,
                              const float* keyLeft,
                              const float* keyRight) noexcept
{
    auto* instance = static_cast<Instance*>(opaque);
    if (instance == nullptr || instance->processor == nullptr || left == nullptr || right == nullptr || frames <= 0)
        return;

    // Keep every native Radiant effect out of denormal arithmetic while processing.
    // The guard restores the calling audio thread's floating-point mode on return.
    const lynx::ScopedFlushDenormals flushDenormals;
    instance->processor->setSidechain(keyLeft, keyRight);
    instance->processor->setPlaying(playing != 0);
    instance->processor->setSongPosition(startBeat * static_cast<double>(lynx::ppq));
    lynx::EffectParams params {};
    for (std::size_t index = 0; index < params.size(); ++index)
        params[index] = instance->params[index].load(std::memory_order_relaxed);
#if defined(__ANDROID__)
    // Only copy pre-effect audio while this effect's embedded editor owns the
    // live analyzer tap. The DSP itself is unaffected, and meter values are
    // still published for every open editor below.
    const bool canFeedAnalyzer =
        frames <= static_cast<int>(instance->analyzerInput.size())
        && honeydew_radiant_ui_wants_analyzer(instance->id);
    if (canFeedAnalyzer)
        for (int frame = 0; frame < frames; ++frame)
            instance->analyzerInput[static_cast<std::size_t>(frame)] =
                0.5f * (left[frame] + right[frame]);
#endif

    instance->processor->process(left, right, frames, params, bpm);

#if defined(__ANDROID__)
    std::array<float, 8> controlOutputs {};
    for (std::size_t output = 0; output < controlOutputs.size(); ++output)
        controlOutputs[output] = instance->processor->controlOutput(static_cast<int>(output));
    honeydew_radiant_ui_feed_audio(
        instance->id, canFeedAnalyzer ? instance->analyzerInput.data() : nullptr,
        left, right, frames, instance->sampleRate.load(std::memory_order_relaxed),
        controlOutputs.data());
#endif
}

int honeydew_radiant_latency_samples(const void* opaque) noexcept
{
    const auto* instance = static_cast<const Instance*>(opaque);
    return instance != nullptr && instance->processor != nullptr
        ? instance->processor->latencySamples()
        : 0;
}
} // extern "C"
