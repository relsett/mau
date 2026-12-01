# The CPU instructions whisper.cpp's ggml is built for, in the hosts we ship (scripts/release-host):
# included right after ggml's project() through .cargo/config.toml. whisper-rs-sys does not
# rebuild when this file changes: run `cargo clean -p whisper-rs-sys` (with --release and
# --target as built) after editing it; release-host does so every time.
#
# Left to itself ggml builds for the machine that builds it (-mcpu=native: an M5's i8mm and SME,
# which an M1 lacks) or, cross-building, for the bare baseline (SSE2, plain NEON: several times
# slower). Instead each build gets the instructions of the last decade, which the host checks
# for before it loads the model (`speech::unsupported`): a computer without them is told so
# rather than crashing. They reach only the ggml-cpu library, which runs nothing at start-up.
set(GGML_NATIVE OFF)
if(CMAKE_SYSTEM_PROCESSOR MATCHES "x86_64|AMD64")
  # x86-64-v3: Intel since Haswell (2013), AMD since Excavator (2015).
  foreach(flag SSE42 AVX AVX2 FMA F16C BMI2)
    set(GGML_${flag} ON)
  endforeach()
elseif(CMAKE_SYSTEM_PROCESSOR MATCHES "aarch64|arm64")
  # Every Apple-silicon Mac; Graviton 2 and later, Ampere, Raspberry Pi 5.
  set(GGML_CPU_ARM_ARCH "armv8.2-a+dotprod+fp16" CACHE STRING "")
endif()

# whisper-rs-sys 0.15 links ggml-blas whenever it is built on a Mac: its build script asks
# cfg!(target_os) of the machine that builds, not of the target. ggml makes that library only
# for Apple targets, so cross-building for Linux an empty one stands in for it.
if(NOT APPLE AND CMAKE_HOST_APPLE AND NOT TARGET ggml-blas)
  file(WRITE "${CMAKE_BINARY_DIR}/ggml-blas-none.c" "typedef int ggml_blas_none;\n")
  add_library(ggml-blas STATIC "${CMAKE_BINARY_DIR}/ggml-blas-none.c")
endif()
