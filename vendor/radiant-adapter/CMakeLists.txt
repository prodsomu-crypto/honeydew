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

add_library(honeydew_radiant_bridge STATIC bridge.cpp)
target_include_directories(honeydew_radiant_bridge PRIVATE
    "${CMAKE_CURRENT_LIST_DIR}/../radiant-engine/src"
)
target_link_libraries(honeydew_radiant_bridge PUBLIC lynx_core)
set_target_properties(honeydew_radiant_bridge PROPERTIES POSITION_INDEPENDENT_CODE ON)
