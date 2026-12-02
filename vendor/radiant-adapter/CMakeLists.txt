cmake_minimum_required(VERSION 3.22)
project(HoneydewRadiantBridge LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)
set(LYNX_BUILD_APP OFF CACHE BOOL "Build only the Radiant DSP core for Honeydew" FORCE)

add_subdirectory(
    "${CMAKE_CURRENT_LIST_DIR}/../radiant-engine"
    "${CMAKE_CURRENT_BINARY_DIR}/radiant-engine"
    EXCLUDE_FROM_ALL
)

set(HONEYDEW_RADIANT_SOURCES bridge.cpp)
if(ANDROID)
    # Build Radiant's own JUCE editor components from the same source tree. The
    # standalone Radiant JNI/activity is disabled; Honeydew owns the Android UI.
    set(RADIANT_BUILD_ANDROID_JNI OFF CACHE BOOL "Do not build Radiant's standalone Android JNI" FORCE)
    add_subdirectory(
        "${CMAKE_CURRENT_LIST_DIR}/../radiant-engine/app/src/main/cpp"
        "${CMAKE_CURRENT_BINARY_DIR}/radiant-android-app"
        EXCLUDE_FROM_ALL
    )
    list(APPEND HONEYDEW_RADIANT_SOURCES juce_editor_bridge.cpp)
endif()

add_library(honeydew_radiant_bridge STATIC ${HONEYDEW_RADIANT_SOURCES})
target_include_directories(honeydew_radiant_bridge PRIVATE
    "${CMAKE_CURRENT_LIST_DIR}/../radiant-engine/src"
    "${CMAKE_CURRENT_LIST_DIR}/../radiant-engine/third_party/clap/include"
)
target_link_libraries(honeydew_radiant_bridge PUBLIC lynx_core)
if(ANDROID)
    target_compile_definitions(honeydew_radiant_bridge PRIVATE
        JUCE_APPLICATION_NAME_STRING="Honeydew"
        JUCE_APPLICATION_VERSION_STRING="0.5.6"
        JUCE_WEB_BROWSER=0
        JUCE_USE_CURL=0
        JUCE_USE_MP3AUDIOFORMAT=0
        JUCE_PLUGINHOST_VST3=0
        JUCE_PLUGINHOST_LV2=0
        JUCE_PLUGINHOST_AU=0
        JUCE_PLUGINHOST_ARA=0
        JUCE_USE_ANDROID_OPENSLES=0
        JUCE_USE_ANDROID_OBOE=1
    )
    target_link_libraries(honeydew_radiant_bridge PUBLIC radiant_app)
endif()
set_target_properties(honeydew_radiant_bridge PROPERTIES POSITION_INDEPENDENT_CODE ON)

# Rebuild Android release after Radiant submodule portability fix.
