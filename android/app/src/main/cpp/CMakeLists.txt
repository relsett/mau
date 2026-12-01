# The JNI bridge to whisper.cpp (whisper_jni.c), one library per CPU tier, built by
# scripts/build-android-whisper with the NDK's toolchain:
#   -DWHISPER_SRC=<whisper.cpp source> -DMAU_TIER=<i8mm|dotprod|base> -DMAU_ARCH=<-march value>
# whisper and ggml are linked in statically, with only the bridge's functions exported.
cmake_minimum_required(VERSION 3.22)
project(mauwhisper C CXX)

set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
set(WHISPER_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(WHISPER_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(WHISPER_BUILD_SERVER OFF CACHE BOOL "" FORCE)
set(WHISPER_CURL OFF CACHE BOOL "" FORCE)
set(GGML_NATIVE OFF CACHE BOOL "" FORCE)
# No OpenMP on Android: ggml's own thread pool (the spike measured it so).
set(GGML_OPENMP OFF CACHE BOOL "" FORCE)
set(GGML_CCACHE OFF CACHE BOOL "" FORCE)
set(GGML_CPU_ARM_ARCH ${MAU_ARCH} CACHE STRING "" FORCE)

add_subdirectory(${WHISPER_SRC} whisper EXCLUDE_FROM_ALL)

add_library(mauwhisper_${MAU_TIER} SHARED whisper_jni.c)
target_link_libraries(mauwhisper_${MAU_TIER} PRIVATE whisper log)
target_compile_options(mauwhisper_${MAU_TIER} PRIVATE -O3 -fvisibility=hidden)
target_link_options(mauwhisper_${MAU_TIER} PRIVATE
    -Wl,--gc-sections -Wl,--exclude-libs,ALL -Wl,-z,max-page-size=16384 -s)
