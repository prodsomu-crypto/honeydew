#include <juce_audio_utils/juce_audio_utils.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cstdint>
#include <cstring>
#include <memory>
#include <optional>
#include <mutex>
#include <vector>
#include <unordered_map>
#include <future>
#include <type_traits>
#include <utility>
#include <stdexcept>
#include <thread>
#include <limits>
#include <android/log.h>

#include "core/Effects.h"
#include "core/Song.h"
#include "core/RackRenderer.h"
#include "engine/AudioEngine.h"
#include "ui/FacetEqEditor.h"
#include "ui/FlExtraEditors.h"
#include "ui/PluginEditors.h"
#include "ui/ProEditors.h"
#include "ui/Theme.h"
#include "ui/ThemeSettings.h"
#include "ui/VisualEditors.h"

namespace
{
using lynx::EffectKind;

std::unique_ptr<juce::ScopedJuceInitialiser_GUI> juceGui;
std::unique_ptr<lynx::theme::LookAndFeel> radiantLookAndFeel;
std::mutex initMutex;

// Radiant's editors are JUCE Components. Honeydew's eframe loop runs on
// NativeActivity's app thread, while JUCE owns its message thread on Android's
// UI looper. Never construct, paint, or destroy a JUCE editor on the app thread.
template <typename Task>
void* runJuceTask(void* opaque)
{
    (*static_cast<Task*>(opaque))();
    return nullptr;
}

template <typename Function>
auto onJuceMessageThread(Function&& function) -> std::invoke_result_t<Function>
{
    using Result = std::invoke_result_t<Function>;
    auto* manager = juce::MessageManager::getInstanceWithoutCreating();
    if (manager == nullptr)
        throw std::runtime_error("JUCE message manager has not been initialised");

    if (manager->isThisTheMessageThread())
        return std::forward<Function>(function)();

    std::packaged_task<Result()> task(std::forward<Function>(function));
    auto result = task.get_future();
    manager->callFunctionOnMessageThread(&runJuceTask<decltype(task)>, &task);
    if constexpr (std::is_void_v<Result>)
    {
        result.get();
        return;
    }
    else
    {
        return result.get();
    }
}

void initialiseJuce()
{
    const std::lock_guard lock(initMutex);
    if (juceGui != nullptr)
        return;

    juceGui = std::make_unique<juce::ScopedJuceInitialiser_GUI>();
    radiantLookAndFeel = std::make_unique<lynx::theme::LookAndFeel>();
    juce::LookAndFeel::setDefaultLookAndFeel(radiantLookAndFeel.get());

    lynx::themes::Spec radiantTheme;
    radiantTheme.name = "Radiant";
    radiantTheme.accent = 0xffd0bcff;
    radiantTheme.background = 0xff141218;
    lynx::themeui::apply(radiantTheme, false);
}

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

lynx::AudioEngine& sharedRadiantEngine()
{
    static std::unique_ptr<lynx::AudioEngine> engine = std::make_unique<lynx::AudioEngine>(false);
    return *engine;
}

std::mutex trackMapMutex;
std::unordered_map<std::uint64_t, int> trackMap;

int reserveTrack(std::uint64_t key)
{
    const std::lock_guard lock(trackMapMutex);
    if (const auto found = trackMap.find(key); found != trackMap.end())
        return found->second;

    auto& engine = sharedRadiantEngine();
    auto song = engine.getSong();
    for (int candidate = 1; candidate < (int)song.mixer.size(); ++candidate)
    {
        const auto occupied = std::any_of(trackMap.begin(), trackMap.end(), [candidate](const auto& item) {
            return item.second == candidate;
        });
        if (!occupied)
        {
            trackMap.emplace(key, candidate);
            return candidate;
        }
    }

    if ((int)song.mixer.size() >= lynx::maxMixerTracks)
        return -1;

    const auto candidate = (int)song.mixer.size();
    song.mixer.emplace_back();
    song.mixer.back().name = "Radiant Editor " + std::to_string(candidate);
    song.mixer.back().toMaster = true;
    engine.setSong(std::move(song));
    trackMap.emplace(key, candidate);
    return candidate;
}

void releaseTrack(std::uint64_t key)
{
    const std::lock_guard lock(trackMapMutex);
    trackMap.erase(key);
}

struct RadiantEditor;
std::atomic<RadiantEditor*> activePointerEditor { nullptr };
std::atomic<std::uint16_t> activeAnalyzerId { 0 };

std::mutex editorRegistryMutex;
std::vector<RadiantEditor*> editorRegistry;

struct RadiantEditor
{
    mutable std::mutex mutex;
    lynx::AudioEngine& engine;
    std::unique_ptr<juce::Component> editor;
    juce::Image frame;
    juce::Component::SafePointer<juce::Component> pressed;
    bool pressedIsPopup = false;
    bool pressedPopupIsDesktop = false;
    juce::Point<float> lastPosition;
    juce::Point<float> downPosition;
    juce::Point<int> downScreenPosition;
    juce::Time downTime;
    bool dragged = false;
    int track = -1;
    std::uint64_t key = 0;
    std::uint16_t id = 0;

    explicit RadiantEditor(std::uint16_t effectId, std::uint64_t editorKey)
        : engine(sharedRadiantEngine()), key(editorKey), id(effectId)
    {
        const auto kind = effectKind(effectId);
        if (!kind)
            return;

        track = reserveTrack(key);
        auto song = engine.getSong();
        if (track <= 0 || track >= (int) song.mixer.size())
            return;
        auto slot = lynx::makeEffectSlot(*kind);
        song.mixer[(std::size_t)track].effects.clear();
        song.mixer[(std::size_t)track].effects.push_back(std::move(slot));
        engine.setSong(std::move(song));

        // These are Radiant's actual editor components. The dedicated editors are
        // selected the same way as NativeEffectWindows::open(); the rest use its
        // full native JUCE editor, not Honeydew-generated parameter widgets.
        if (*kind == EffectKind::facetEq)
            editor = lynx::makeFacetEqEditor(engine, track, 0, false);
        else if (lynx::ProEditorWindows::handles(*kind))
            editor = lynx::makeProEditor(engine, track, 0, false);
        else if (lynx::VisualWindows::handles(*kind))
            editor = lynx::makeVisualEditor(engine, track, 0, false);
        else if (lynx::FlExtraWindows::handles(*kind))
            editor = lynx::makeFlExtraSlotEditor(engine, track, 0, false);
        else
            editor = lynx::makeNativeEffectEditor(engine, track, 0, 1.0f, 0);

        if (editor == nullptr)
            return;
        auto w = editor->getWidth();
        auto h = editor->getHeight();
        if (w < 1 || h < 1)
        {
            w = 900;
            h = 620;
            editor->setSize(w, h);
        }
        editor->setVisible(true);
        editor->setOpaque(true);
        activateAnalyzerTap();
        frame = juce::Image(juce::Image::ARGB, w, h, true);
    }

    ~RadiantEditor()
    {
        auto* expected = this;
        if (activePointerEditor.compare_exchange_strong(expected, nullptr, std::memory_order_acq_rel))
        {
            activeAnalyzerId.store(0, std::memory_order_release);
            juce::PopupMenu::dismissAllActiveMenus();
        }
        editor.reset();
        if (track > 0)
        {
            auto song = engine.getSong();
            if (track < (int)song.mixer.size())
            {
                song.mixer[(std::size_t)track].effects.clear();
                engine.setSong(std::move(song));
            }
            releaseTrack(key);
        }
    }

    int width() const noexcept { return editor != nullptr ? editor->getWidth() : 0; }
    int height() const noexcept { return editor != nullptr ? editor->getHeight() : 0; }

    void syncParameters(const float* values, int count)
    {
        if (editor == nullptr || values == nullptr || count <= 0)
            return;
        const auto& song = engine.getSong();
        if (track < 0 || track >= (int) song.mixer.size()
            || song.mixer[(std::size_t)track].effects.empty())
            return;
        const auto available = std::min<int>(count, (int) song.mixer[(std::size_t)track].effects[0].params.size());
        bool changed = false;
        for (int i = 0; i < available; ++i)
            changed |= song.mixer[(std::size_t)track].effects[0].params[(std::size_t)i] != values[i];
        if (!changed)
            return;
        engine.editSong([&](lynx::Song& edited) {
            auto& params = edited.mixer[(std::size_t)track].effects[0].params;
            for (int i = 0; i < available; ++i)
                params[(std::size_t)i] = juce::jlimit(0.0f, 1.0f, values[i]);
        }, false);
    }

    int copyParameters(float* values, int capacity) const
    {
        if (values == nullptr || capacity <= 0 || track < 0
            || track >= (int)engine.getSong().mixer.size()
            || engine.getSong().mixer[(std::size_t)track].effects.empty())
            return 0;
        const auto& params = engine.getSong().mixer[(std::size_t)track].effects[0].params;
        const auto count = std::min<int>(capacity, (int) params.size());
        std::copy_n(params.begin(), count, values);
        return count;
    }

    bool render(std::uint8_t* output, int capacity)
    {
        if (editor == nullptr || output == nullptr || frame.isNull())
            return false;
        const auto w = width();
        const auto h = height();
        const auto needed = (std::size_t) w * (std::size_t) h * 4;
        if (w <= 0 || h <= 0 || needed > (std::size_t) capacity)
            return false;

        // Android drives JUCE's message dispatch from the platform looper. A nested
        // dispatch loop is unavailable on mobile builds; Honeydew requests this
        // render on its UI frame cadence, so paint the live component tree directly.

        // Facet EQ's spectrum cache is normally advanced by a JUCE timer.
        // This editor is rendered off-screen and isShowing() can be false, so
        // its timer callback intentionally skips the update. Tick it explicitly
        // on the same JUCE message thread immediately before painting.
        lynx::tickFacetEqEditor(*editor);
        // Parametric EQ 2 has a separate slot-tap analyzer with its own off-screen
        // update hook. Keep both EQ spectrum views live in the embedded renderer.
        lynx::tickNativeEffectEditor(*editor);

        juce::Graphics graphics(frame);
        graphics.fillAll(juce::Colours::transparentBlack);
        editor->paintEntireComponent(graphics, true);
        std::size_t at = 0;
        for (int y = 0; y < h; ++y)
            for (int x = 0; x < w; ++x)
            {
                const auto colour = frame.getPixelAt(x, y);
                output[at++] = colour.getRed();
                output[at++] = colour.getGreen();
                output[at++] = colour.getBlue();
                output[at++] = colour.getAlpha();
            }
        return true;
    }

    void activateAnalyzerTap() noexcept
    {
        if (track <= 0)
            return;
        activeAnalyzerId.store(id, std::memory_order_release);
        if (auto* times = engine.getProcessTimes())
            times->analyzer.key.store(track * lynx::maxEffectSlots, std::memory_order_release);
    }

    struct PopupHit
    {
        juce::Component* menu = nullptr;
        bool isDesktop = false;
    };

    static juce::Component* findMenuRoot(juce::Component* component)
    {
        while (component != nullptr && component->getName() != "menu")
            component = component->getParentComponent();
        return component;
    }

    static PopupHit embeddedPopupAt(juce::Component& root,
                                    juce::Component& component,
                                    juce::Point<int> rootPosition)
    {
        // MenuWindow instances are siblings under Radiant's embedded editor root.
        // A submenu may be positioned outside the root's own bounds, where
        // Component::getComponentAt() refuses to descend into child components.
        // Walk the complete visible child tree and test each menu in root space.
        for (int i = component.getNumChildComponents(); --i >= 0;)
        {
            if (auto* child = component.getChildComponent(i))
            {
                const auto hit = embeddedPopupAt(root, *child, rootPosition);
                if (hit.menu != nullptr)
                    return hit;
            }
        }

        if (component.getName() == "menu" && component.isVisible())
        {
            const auto local = component.getLocalPoint(&root, rootPosition);
            if (component.getLocalBounds().contains(local))
                return { &component, false };
        }

        return {};
    }

    static bool hasEmbeddedPopup(const juce::Component& component)
    {
        if (component.getName() == "menu" && component.isVisible())
            return true;

        for (int i = 0; i < component.getNumChildComponents(); ++i)
            if (auto* child = component.getChildComponent(i))
                if (hasEmbeddedPopup(*child))
                    return true;

        return false;
    }

    static PopupHit popupAt(juce::Component& editor,
                            juce::Point<int> editorPosition,
                            juce::Point<int> screenPosition)
    {
        // The Android LookAndFeel parents every embedded MenuWindow to the
        // plugin editor. Search all descendants, including submenus outside
        // the editor rectangle, before checking independent Desktop popups.
        if (const auto embedded = embeddedPopupAt(editor, editor, editorPosition);
            embedded.menu != nullptr)
            return embedded;

        if (auto* menu = findMenuRoot(juce::Desktop::getInstance().findComponentAt(screenPosition)))
            return { menu, true };

        return {};
    }

    void pointer(float x, float y, float screenX, float screenY,
                 int action, int button, int clicks)
    {
        if (editor == nullptr)
            return;

        // An outside-card press is sent to each visible card. Only the most recently
        // touched editor owns the active JUCE popup and may consume that global event.
        if ((action == 4 || action == 5) && activePointerEditor.load(std::memory_order_acquire) != this)
            return;

        const juce::Point<float> position(x, y);
        lastPosition = position;
        // The JUCE editor is rendered off-screen into an egui texture. Its local
        // coordinates are therefore not desktop coordinates. egui pointer positions
        // are already in logical points, matching JUCE's density-adjusted Android
        // desktop coordinates, so use the forwarded position for popup hit-testing.
        const juce::Point<int> editorPosition = position.roundToInt();
        const juce::Point<int> screenPosition(juce::roundToInt(screenX), juce::roundToInt(screenY));
        const auto popupHit = popupAt(*editor, editorPosition, screenPosition);
        auto* popup = popupHit.menu;

        // Child MenuWindows use editor-local component geometry, but JUCE's
        // MouseInputSource always stores a desktop-global position. Convert the
        // point through the editor so PopupMenu::getLocalPoint(nullptr, sourcePos)
        // resolves back to the same menu item coordinates.
        const bool sourceUsesEmbeddedEditor =
            (hasEmbeddedPopup(*editor) && !popupHit.isDesktop)
            || ((action == 2 || action == 3) && pressedIsPopup && !pressedPopupIsDesktop);
        const auto embeddedGlobalPosition = editor->localPointToGlobal(editorPosition);
        const auto sourcePosition = sourceUsesEmbeddedEditor
            ? embeddedGlobalPosition.toFloat()
            : screenPosition.toFloat();
        auto source = juce::Desktop::getInstance().getMainMouseSource();
        source.setScreenPosition(sourcePosition);
        if (action == 4)
        {
            if (popup == nullptr)
            {
                // Dismissing a popup destroys its JUCE MenuWindow components. Clear
                // the retained press as well; a later release must not target that window.
                juce::ModifierKeys::currentModifiers =
                    juce::ModifierKeys::currentModifiers.withoutMouseButtons();
                juce::PopupMenu::dismissAllActiveMenus();
                pressed = nullptr;
                pressedIsPopup = false;
                pressedPopupIsDesktop = false;
                dragged = false;
                source.triggerFakeMove();
                return;
            }
            // The popup is outside the image surface, but still belongs to this editor.
            action = 1;
        }

        // JUCE's popup timer determines whether a mouse button is still held by
        // consulting ModifierKeys::currentModifiers (Android's synthetic component
        // events do not update it). Mirror the touch press/release until mouseUp
        // has been delivered so the menu can trigger the highlighted item.
        if (action == 1 || action == 3)
        {
            const auto buttonModifier = button != 0
                ? juce::ModifierKeys::rightButtonModifier
                : juce::ModifierKeys::leftButtonModifier;
            juce::ModifierKeys::currentModifiers =
                juce::ModifierKeys::currentModifiers.withoutMouseButtons().withFlags(
                    static_cast<int>(buttonModifier));
        }
        else if (action == 0 || action == 5)
        {
            juce::ModifierKeys::currentModifiers =
                juce::ModifierKeys::currentModifiers.withoutMouseButtons();
        }
        source.triggerFakeMove();

        // Pointer motion over a popup can continue outside the editor image. Keep
        // feeding JUCE's MenuWindow mouseMove handler there so cascading submenus
        // stay open while the finger moves between menu levels.
        if (action == 5)
        {
            if (popup != nullptr)
            {
                const auto local = popupHit.isDesktop
                    ? popup->getLocalPoint(nullptr, screenPosition).toFloat()
                    : popup->getLocalPoint(editor.get(), editorPosition).toFloat();
                const auto now = juce::Time::getCurrentTime();
                const juce::MouseEvent moveEvent(
                    source, local, {}, 1.0f, 0.0f, 0.0f, 0.0f, 0.0f,
                    popup, popup, now, local, now, 1, false);
                juce::Component::SafePointer<juce::Component> safePopup(popup);
                popup->mouseMove(moveEvent);
            }
            return;
        }

        // JUCE may destroy and recreate active submenu windows while routing hover.
        // SafePointer becomes null automatically instead of leaving a dangling target.
        if ((action == 2 || action == 3) && pressed == nullptr)
        {
            if (action == 2)
                juce::ModifierKeys::currentModifiers =
                    juce::ModifierKeys::currentModifiers.withoutMouseButtons();
            pressedIsPopup = false;
            pressedPopupIsDesktop = false;
            dragged = false;
            return;
        }

        if (action == 0 || action == 1)
        {
            activePointerEditor.store(this, std::memory_order_release);
            activateAnalyzerTap();
        }

        juce::Component* target = nullptr;
        bool targetIsPopup = false;
        bool targetPopupIsDesktop = false;
        if (action == 2 || action == 3)
        {
            target = pressed.getComponent();
            targetIsPopup = pressedIsPopup;
            targetPopupIsDesktop = pressedPopupIsDesktop;
            if (target == nullptr)
            {
                if (action == 2)
                    juce::ModifierKeys::currentModifiers =
                        juce::ModifierKeys::currentModifiers.withoutMouseButtons();
                pressedIsPopup = false;
                pressedPopupIsDesktop = false;
                dragged = false;
                return;
            }
        }
        else if (popup != nullptr)
        {
            target = popup;
            targetIsPopup = true;
            targetPopupIsDesktop = popupHit.isDesktop;
        }
        else
        {
            target = editor->getComponentAt(position.roundToInt());
        }

        if (target == nullptr)
            target = editor.get();

        // JUCE popups are desktop components with global mouse listeners. Route to
        // the popup root so its own item hit-testing and dismissal logic can run.
        if (action == 1 && !targetIsPopup)
            juce::PopupMenu::dismissAllActiveMenus();

        const auto now = juce::Time::getCurrentTime();
        if (action == 1)
        {
            downPosition = position;
            downScreenPosition = screenPosition;
            downTime = now;
            dragged = false;
        }

        const auto local = targetIsPopup && targetPopupIsDesktop
            ? target->getLocalPoint(nullptr, screenPosition).toFloat()
            : target->getLocalPoint(editor.get(), editorPosition).toFloat();
        const auto downLocal = targetIsPopup && targetPopupIsDesktop
            ? target->getLocalPoint(nullptr, downScreenPosition).toFloat()
            : target->getLocalPoint(editor.get(), downPosition.roundToInt()).toFloat();

        const auto modifier = action == 0 ? juce::ModifierKeys()
            : (button != 0 ? juce::ModifierKeys::rightButtonModifier : juce::ModifierKeys::leftButtonModifier);
        const juce::MouseEvent event(
            source, local, modifier, 1.0f, 0.0f, 0.0f, 0.0f, 0.0f,
            target, target, now, downLocal, downTime, juce::jmax(1, clicks), dragged);

        if (action == 1)
        {
            pressed = target;
            pressedIsPopup = targetIsPopup;
            pressedPopupIsDesktop = targetIsPopup && targetPopupIsDesktop;
            // A click can synchronously close a popup or replace its submenu.
            // Do not call a second handler through the raw pointer if that happened.
            juce::Component::SafePointer<juce::Component> safeTarget(target);
            target->mouseDown(event);
            if (clicks > 1 && safeTarget != nullptr)
                safeTarget->mouseDoubleClick(event);
        }
        else if (action == 2)
        {
            // mouseUp marks the popup as eligible to trigger, but its MouseSourceState
            // samples the button transition only on a subsequent mouse event/timer tick.
            // Send an explicit no-button move after clearing the synthetic button state so
            // touch release immediately reaches JUCE's highlighted-item selection logic.
            juce::Component::SafePointer<juce::Component> safeTarget(target);
            target->mouseUp(event);
            juce::ModifierKeys::currentModifiers =
                juce::ModifierKeys::currentModifiers.withoutMouseButtons();
            if (auto* liveTarget = safeTarget.getComponent())
            {
                const juce::MouseEvent releaseMove(
                    source, local, {}, 1.0f, 0.0f, 0.0f, 0.0f, 0.0f,
                    liveTarget, liveTarget, now, local, now, 1, false);
                liveTarget->mouseMove(releaseMove);
            }
            pressed = nullptr;
            pressedIsPopup = false;
            pressedPopupIsDesktop = false;
            dragged = false;
        }
        else if (action == 3)
        {
            dragged = true;
            target->mouseDrag(event);
        }
        else
        {
            target->mouseMove(event);
        }
    }

    void wheel(float x, float y, float screenX, float screenY, float dx, float dy)
    {
        if (editor == nullptr || activePointerEditor.load(std::memory_order_acquire) != this)
            return;

        const auto position = juce::Point<int>((int)x, (int)y);
        const juce::Point<int> screenPosition(juce::roundToInt(screenX), juce::roundToInt(screenY));
        const auto popupHit = popupAt(*editor, position, screenPosition);
        auto* target = popupHit.menu;
        const bool targetIsPopup = target != nullptr;

        // Keep wheel coordinates consistent with pointer events for child menus.
        const auto embeddedGlobalPosition = editor->localPointToGlobal(position);
        const auto sourcePosition = hasEmbeddedPopup(*editor) && !popupHit.isDesktop
            ? embeddedGlobalPosition.toFloat()
            : screenPosition.toFloat();
        auto source = juce::Desktop::getInstance().getMainMouseSource();
        source.setScreenPosition(sourcePosition);
        source.triggerFakeMove();

        if (target == nullptr)
            target = editor->getComponentAt(position);
        if (target == nullptr)
            target = editor.get();

        const auto local = targetIsPopup && popupHit.isDesktop
            ? target->getLocalPoint(nullptr, screenPosition).toFloat()
            : target->getLocalPoint(editor.get(), position).toFloat();
        const auto now = juce::Time::getCurrentTime();
        const juce::MouseEvent event(source, local, {}, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f,
                                     target, target, now, local, now, 1, false);
        juce::MouseWheelDetails details {};
        details.deltaX = dx;
        details.deltaY = dy;
        target->mouseWheelMove(event, details);
    }
};
} // namespace

extern "C"
{
bool honeydew_radiant_ui_wants_analyzer(std::uint16_t id) noexcept
{
    return activeAnalyzerId.load(std::memory_order_acquire) == id;
}

void honeydew_radiant_ui_feed_audio(std::uint16_t id,
                                    const float* inputMid,
                                    const float* outputLeft,
                                    const float* outputRight,
                                    int frames,
                                    double sampleRate,
                                    const float* controlOutputs) noexcept
{
    if (outputLeft == nullptr || outputRight == nullptr || frames <= 0)
        return;

    // Never stall the audio callback behind editor creation/destruction. A missed UI
    // block is harmless; the next block refreshes the rolling spectrum.
    std::unique_lock<std::mutex> lock(editorRegistryMutex, std::try_to_lock);
    if (!lock.owns_lock())
        return;

    for (auto* instance : editorRegistry)
    {
        if (instance == nullptr || instance->id != id || instance->track <= 0)
            continue;

        auto* times = instance->engine.getProcessTimes();
        if (times == nullptr)
            continue;

        const auto effectKey = static_cast<std::size_t>(instance->track) * lynx::maxEffectSlots;
        if (effectKey >= static_cast<std::size_t>(lynx::maxMixerTracks * lynx::maxEffectSlots))
            continue;

        auto& analyzer = times->analyzer;
        if (inputMid != nullptr
            && analyzer.key.load(std::memory_order_relaxed) == static_cast<int>(effectKey))
        {
            const auto written = analyzer.written.load(std::memory_order_relaxed);
            constexpr auto ringSize = lynx::ProcessTimes::AnalyzerTap::size;
            const auto count = std::min(frames, ringSize);
            const auto first = frames - count;
            for (int frame = 0; frame < count; ++frame)
            {
                const auto at = static_cast<std::size_t>(
                    (written + static_cast<std::uint32_t>(frame)) & (ringSize - 1));
                analyzer.pre[at].store(inputMid[first + frame], std::memory_order_relaxed);
                analyzer.post[at].store(
                    0.5f * (outputLeft[first + frame] + outputRight[first + frame]),
                    std::memory_order_relaxed);
            }
            analyzer.sampleRate.store(sampleRate, std::memory_order_relaxed);
            analyzer.written.store(written + static_cast<std::uint32_t>(count),
                                   std::memory_order_release);
        }

        // Publish the native DSP's controller outputs for Radiant's live dynamics
        // displays. The same per-slot cells are read by the original JUCE editors.
        if (controlOutputs != nullptr)
            for (std::size_t output = 0; output < lynx::ProcessTimes::meterOutputs; ++output)
                times->effectMeters[effectKey * lynx::ProcessTimes::meterOutputs + output]
                    .store(controlOutputs[output], std::memory_order_relaxed);
    }
}

void honeydew_radiant_ui_initialise() noexcept
{
    try
    {
        // Called by HoneydewActivity on Android's UI thread, after JUCE's
        // Java.initialiseJUCE() has supplied the application context.
        initialiseJuce();
        auto* manager = juce::MessageManager::getInstanceWithoutCreating();
        if (manager == nullptr || !manager->isThisTheMessageThread())
            __android_log_print(ANDROID_LOG_ERROR, "HoneydewRadiant", "JUCE GUI init did not run on its message thread");
        else
            __android_log_print(ANDROID_LOG_INFO, "HoneydewRadiant", "JUCE GUI initialised on Android UI thread");
    }
    catch (...)
    {
        __android_log_print(ANDROID_LOG_ERROR, "HoneydewRadiant", "JUCE GUI initialisation failed");
    }
}

void* honeydew_radiant_ui_create(std::uint16_t id, std::uint64_t editorKey) noexcept
{
    try
    {
        return onJuceMessageThread([=]() -> void*
        {
            auto instance = std::make_unique<RadiantEditor>(id, editorKey);
            if (instance->editor == nullptr)
                return nullptr;
            {
                const std::lock_guard lock(editorRegistryMutex);
                editorRegistry.push_back(instance.get());
            }
            return instance.release();
        });
    }
    catch (...)
    {
        __android_log_print(ANDROID_LOG_ERROR, "HoneydewRadiant", "Editor creation dispatch failed for effect %u", id);
        return nullptr;
    }
}

void honeydew_radiant_ui_destroy(void* opaque) noexcept
{
    auto* instance = static_cast<RadiantEditor*>(opaque);
    if (instance == nullptr)
        return;
    {
        const std::lock_guard lock(editorRegistryMutex);
        const auto found = std::find(editorRegistry.begin(), editorRegistry.end(), instance);
        if (found != editorRegistry.end())
            editorRegistry.erase(found);
    }
    try
    {
        onJuceMessageThread([instance] { delete instance; });
    }
    catch (...)
    {
        __android_log_print(ANDROID_LOG_ERROR, "HoneydewRadiant", "Editor destruction dispatch failed");
    }
}

void honeydew_radiant_ui_size(void* opaque, std::uint32_t* width, std::uint32_t* height) noexcept
{
    auto* instance = static_cast<RadiantEditor*>(opaque);
    if (width != nullptr) *width = 0;
    if (height != nullptr) *height = 0;
    if (instance == nullptr || width == nullptr || height == nullptr) return;
    try
    {
        onJuceMessageThread([&]
        {
            *width = (std::uint32_t) instance->width();
            *height = (std::uint32_t) instance->height();
        });
    }
    catch (...)
    {
        __android_log_print(ANDROID_LOG_ERROR, "HoneydewRadiant", "Editor size dispatch failed");
    }
}

int honeydew_radiant_ui_render(void* opaque, std::uint8_t* rgba, int capacity) noexcept
{
    auto* instance = static_cast<RadiantEditor*>(opaque);
    if (instance == nullptr) return 0;
    try
    {
        return onJuceMessageThread([&]
        {
            const std::lock_guard lock(instance->mutex);
            return instance->render(rgba, capacity) ? 1 : 0;
        });
    }
    catch (...)
    {
        __android_log_print(ANDROID_LOG_ERROR, "HoneydewRadiant", "Editor render dispatch failed");
        return 0;
    }
}

void honeydew_radiant_ui_pointer(void* opaque, float x, float y, float screenX, float screenY,
                                  int action, int button, int clicks) noexcept
{
    auto* instance = static_cast<RadiantEditor*>(opaque);
    if (instance == nullptr) return;
    try
    {
        onJuceMessageThread([&]
        {
            const std::lock_guard lock(instance->mutex);
            instance->pointer(x, y, screenX, screenY, action, button, clicks);
        });
    }
    catch (...) {}
}

void honeydew_radiant_ui_wheel(void* opaque, float x, float y, float screenX, float screenY,
                               float dx, float dy) noexcept
{
    auto* instance = static_cast<RadiantEditor*>(opaque);
    if (instance == nullptr) return;
    try
    {
        onJuceMessageThread([&]
        {
            const std::lock_guard lock(instance->mutex);
            instance->wheel(x, y, screenX, screenY, dx, dy);
        });
    }
    catch (...) {}
}

void honeydew_radiant_ui_set_parameters(void* opaque, const float* values, int count) noexcept
{
    auto* instance = static_cast<RadiantEditor*>(opaque);
    if (instance == nullptr) return;
    try
    {
        onJuceMessageThread([&]
        {
            const std::lock_guard lock(instance->mutex);
            instance->syncParameters(values, count);
        });
    }
    catch (...) {}
}

int honeydew_radiant_ui_get_parameters(void* opaque, float* values, int capacity) noexcept
{
    auto* instance = static_cast<RadiantEditor*>(opaque);
    if (instance == nullptr) return 0;
    try
    {
        return onJuceMessageThread([&]
        {
            const std::lock_guard lock(instance->mutex);
            return instance->copyParameters(values, capacity);
        });
    }
    catch (...) { return 0; }
}

void honeydew_radiant_ui_smoke_all() noexcept
{
    try
    {
        std::thread([]
        {
            bool passed = true;
            for (std::uint16_t id = 2000; id <= 2031; ++id)
            {
                __android_log_print(ANDROID_LOG_INFO, "HoneydewRadiantSmoke", "START id=%u", id);
                void* editor = honeydew_radiant_ui_create(id, 0x485700000000ULL + id);
                if (editor == nullptr)
                {
                    __android_log_print(ANDROID_LOG_ERROR, "HoneydewRadiantSmoke", "FAIL create id=%u", id);
                    passed = false;
                    break;
                }

                std::uint32_t width = 0, height = 0;
                honeydew_radiant_ui_size(editor, &width, &height);
                const auto bytes = (std::uint64_t) width * (std::uint64_t) height * 4;
                if (width == 0 || height == 0 || bytes == 0 || bytes > (std::uint64_t) std::numeric_limits<int>::max())
                {
                    __android_log_print(ANDROID_LOG_ERROR, "HoneydewRadiantSmoke", "FAIL invalid size id=%u %ux%u", id, width, height);
                    honeydew_radiant_ui_destroy(editor);
                    passed = false;
                    break;
                }

                std::vector<std::uint8_t> pixels((std::size_t) bytes);
                if (honeydew_radiant_ui_render(editor, pixels.data(), (int) bytes) == 0)
                {
                    __android_log_print(ANDROID_LOG_ERROR, "HoneydewRadiantSmoke", "FAIL render id=%u", id);
                    honeydew_radiant_ui_destroy(editor);
                    passed = false;
                    break;
                }

                std::array<float, 256> parameters {};
                const int count = honeydew_radiant_ui_get_parameters(editor, parameters.data(), (int) parameters.size());
                if (count <= 0)
                {
                    __android_log_print(ANDROID_LOG_ERROR, "HoneydewRadiantSmoke", "FAIL parameters id=%u", id);
                    honeydew_radiant_ui_destroy(editor);
                    passed = false;
                    break;
                }
                honeydew_radiant_ui_set_parameters(editor, parameters.data(), count);
                honeydew_radiant_ui_destroy(editor);
                __android_log_print(ANDROID_LOG_INFO, "HoneydewRadiantSmoke", "PASS id=%u size=%ux%u params=%d", id, width, height, count);
            }
            __android_log_print(passed ? ANDROID_LOG_INFO : ANDROID_LOG_ERROR,
                                "HoneydewRadiantSmoke", passed ? "COMPLETE 32/32" : "STOPPED");
        }).detach();
    }
    catch (...)
    {
        __android_log_print(ANDROID_LOG_ERROR, "HoneydewRadiantSmoke", "Could not start smoke-test thread");
    }
}
} // extern "C"
