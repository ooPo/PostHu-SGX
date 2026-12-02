# Used by the release workflow on Windows: builds SDL3 with the static C
# runtime (/MT), matching the app's `-C target-feature=+crt-static`.
# CMake otherwise picks the DLL runtime (/MD) and the link fails.
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded")
