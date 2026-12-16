# BoringSSL for Android with the NDK's own toolchain and the Ninja beside the CMake running it.
include("$ENV{ANDROID_NDK_HOME}/build/cmake/android.toolchain.cmake")
get_filename_component(SAGANAK_CMAKE_DIR "${CMAKE_COMMAND}" DIRECTORY)
find_program(CMAKE_MAKE_PROGRAM ninja HINTS "${SAGANAK_CMAKE_DIR}")
