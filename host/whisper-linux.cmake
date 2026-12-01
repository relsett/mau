# whisper.cpp's ggml for the Linux host, cross-built on a Mac (scripts/release-host): included
# right after ggml's project() through .cargo/config.toml; it changes nothing on a Mac or in a
# build on Linux itself. whisper-rs-sys does not rebuild when this file changes: run
# `cargo clean -p whisper-rs-sys --release --target <target>` after editing it.
if(APPLE OR NOT CMAKE_CROSSCOMPILING)
  return()
endif()

# whisper-rs-sys 0.15 links ggml-blas whenever it is built on a Mac: its build script asks
# cfg!(target_os) of the machine that builds, not of the target. ggml makes that library only
# for Apple targets, so an empty one stands in for it.
if(NOT TARGET ggml-blas)
  file(WRITE "${CMAKE_BINARY_DIR}/ggml-blas-none.c" "typedef int ggml_blas_none;\n")
  add_library(ggml-blas STATIC "${CMAKE_BINARY_DIR}/ggml-blas-none.c")
endif()

# A cross-build gets no vector instructions beyond the baseline (SSE2, plain NEON), which
# makes Whisper several times slower. The host checks for these before it loads the model
# (`speech::unsupported`), so a computer without them is told so rather than crashing.
if(CMAKE_SYSTEM_PROCESSOR MATCHES "x86_64|AMD64")
  # x86-64-v3: Intel since Haswell (2013), AMD since Excavator (2015).
  foreach(flag SSE42 AVX AVX2 FMA F16C BMI2)
    set(GGML_${flag} ON)
  endforeach()
elseif(CMAKE_SYSTEM_PROCESSOR MATCHES "aarch64|arm64")
  # Graviton 2 and later, Ampere, Raspberry Pi 5.
  set(GGML_CPU_ARM_ARCH "armv8.2-a+dotprod+fp16" CACHE STRING "")
endif()
