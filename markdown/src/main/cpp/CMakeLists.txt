cmake_minimum_required(VERSION 3.5.0)
project(wenfolio_markdown_windowing)

if(DEFINED PACKAGE_FIND_FILE)
  include(${PACKAGE_FIND_FILE})
endif()

if(OHOS_ARCH STREQUAL "arm64-v8a")
  set(WENFOLIO_RUST_TARGET "aarch64-unknown-linux-ohos")
elseif(OHOS_ARCH STREQUAL "x86_64")
  set(WENFOLIO_RUST_TARGET "x86_64-unknown-linux-ohos")
else()
  message(FATAL_ERROR "Unsupported HarmonyOS ABI for the Markdown planner: ${OHOS_ARCH}")
endif()

if(NOT WENFOLIO_CARGO_EXECUTABLE AND DEFINED ENV{WENFOLIO_CARGO_EXECUTABLE})
  set(WENFOLIO_CARGO_EXECUTABLE "$ENV{WENFOLIO_CARGO_EXECUTABLE}" CACHE FILEPATH "Host Cargo executable" FORCE)
endif()
find_program(WENFOLIO_CARGO_EXECUTABLE NAMES cargo
    HINTS "$ENV{CARGO_HOME}/bin" "$ENV{USERPROFILE}/.cargo/bin" "$ENV{HOME}/.cargo/bin"
    NO_CMAKE_FIND_ROOT_PATH)
if(NOT WENFOLIO_CARGO_EXECUTABLE)
  message(FATAL_ERROR
      "Install Rust with Cargo and the ${WENFOLIO_RUST_TARGET} target. Set WENFOLIO_CARGO_EXECUTABLE if Cargo is outside the host PATH.")
endif()

set(WENFOLIO_CARGO_HOME "$ENV{CARGO_HOME}" CACHE PATH "Optional host Cargo home")
set(WENFOLIO_RUSTUP_HOME "$ENV{RUSTUP_HOME}" CACHE PATH "Optional host rustup home")
set(WENFOLIO_CARGO_ENV "")
foreach(RUST_HOME CARGO_HOME RUSTUP_HOME)
  if(WENFOLIO_${RUST_HOME})
    list(APPEND WENFOLIO_CARGO_ENV "${RUST_HOME}=${WENFOLIO_${RUST_HOME}}")
  endif()
endforeach()

get_filename_component(WENFOLIO_RUST_SOURCE "${CMAKE_CURRENT_SOURCE_DIR}/../../../../engine" ABSOLUTE)
set(WENFOLIO_RUST_OUTPUT "${CMAKE_CURRENT_BINARY_DIR}/large_markdown")

# Rust panics can retain Cargo registry paths in loadable sections even after stripping.
if(CMAKE_HOST_WIN32)
  set(WENFOLIO_HOST_HOME "$ENV{USERPROFILE}")
else()
  set(WENFOLIO_HOST_HOME "$ENV{HOME}")
endif()
set(WENFOLIO_RUST_REGISTRY_HOME "${WENFOLIO_CARGO_HOME}")
if(NOT WENFOLIO_RUST_REGISTRY_HOME)
  set(WENFOLIO_RUST_REGISTRY_HOME "${WENFOLIO_HOST_HOME}/.cargo")
endif()
set(WENFOLIO_RUST_REMAPS "")
function(wenfolio_add_rust_remap source target)
  if(source)
    file(TO_CMAKE_PATH "${source}" normalized_source)
    list(APPEND WENFOLIO_RUST_REMAPS "--remap-path-prefix=${normalized_source}=${target}")
    if(CMAKE_HOST_WIN32)
      string(REPLACE "/" "\\" windows_source "${normalized_source}")
      list(APPEND WENFOLIO_RUST_REMAPS "--remap-path-prefix=${windows_source}=${target}")
    endif()
    set(WENFOLIO_RUST_REMAPS "${WENFOLIO_RUST_REMAPS}" PARENT_SCOPE)
  endif()
endfunction()
wenfolio_add_rust_remap("${WENFOLIO_RUST_SOURCE}" "/wenfolio-markdown")
wenfolio_add_rust_remap("${WENFOLIO_RUST_OUTPUT}" "/wenfolio-markdown-build")
wenfolio_add_rust_remap("${WENFOLIO_RUST_REGISTRY_HOME}/registry" "/cargo/registry")
wenfolio_add_rust_remap("${WENFOLIO_RUSTUP_HOME}" "/rustup")
string(ASCII 31 WENFOLIO_RUST_FLAG_SEPARATOR)
string(REPLACE ";" "${WENFOLIO_RUST_FLAG_SEPARATOR}" WENFOLIO_RUST_FLAGS "${WENFOLIO_RUST_REMAPS}")
if(DEFINED ENV{CARGO_ENCODED_RUSTFLAGS} AND NOT "$ENV{CARGO_ENCODED_RUSTFLAGS}" STREQUAL "")
  set(WENFOLIO_RUST_FLAGS "$ENV{CARGO_ENCODED_RUSTFLAGS}${WENFOLIO_RUST_FLAG_SEPARATOR}${WENFOLIO_RUST_FLAGS}")
elseif(DEFINED ENV{RUSTFLAGS} AND NOT "$ENV{RUSTFLAGS}" STREQUAL "")
  separate_arguments(WENFOLIO_HOST_RUSTFLAGS NATIVE_COMMAND "$ENV{RUSTFLAGS}")
  string(REPLACE ";" "${WENFOLIO_RUST_FLAG_SEPARATOR}" WENFOLIO_HOST_RUSTFLAGS "${WENFOLIO_HOST_RUSTFLAGS}")
  set(WENFOLIO_RUST_FLAGS "${WENFOLIO_HOST_RUSTFLAGS}${WENFOLIO_RUST_FLAG_SEPARATOR}${WENFOLIO_RUST_FLAGS}")
endif()
list(APPEND WENFOLIO_CARGO_ENV "CARGO_ENCODED_RUSTFLAGS=${WENFOLIO_RUST_FLAGS}")

set(WENFOLIO_MARKDOWN_ARCHIVE
    "${WENFOLIO_RUST_OUTPUT}/${WENFOLIO_RUST_TARGET}/release/libwenfolio_large_markdown.a")
add_custom_command(
    OUTPUT "${WENFOLIO_MARKDOWN_ARCHIVE}"
    COMMAND "${CMAKE_COMMAND}" -E env ${WENFOLIO_CARGO_ENV}
        "${WENFOLIO_CARGO_EXECUTABLE}" build --locked --release --lib
        --manifest-path "${WENFOLIO_RUST_SOURCE}/Cargo.toml"
        --target "${WENFOLIO_RUST_TARGET}"
        --target-dir "${WENFOLIO_RUST_OUTPUT}"
    DEPENDS "${WENFOLIO_RUST_SOURCE}/Cargo.toml"
            "${WENFOLIO_RUST_SOURCE}/Cargo.lock"
            "${WENFOLIO_RUST_SOURCE}/src/lib.rs"
    VERBATIM)
add_custom_target(wenfolio_large_markdown_build DEPENDS "${WENFOLIO_MARKDOWN_ARCHIVE}")

add_library(wenfolio_markdown_windowing SHARED napi_init.cpp)
add_dependencies(wenfolio_markdown_windowing wenfolio_large_markdown_build)
target_compile_features(wenfolio_markdown_windowing PRIVATE cxx_std_17)
set_target_properties(wenfolio_markdown_windowing PROPERTIES
    CXX_VISIBILITY_PRESET hidden VISIBILITY_INLINES_HIDDEN YES LINK_FLAGS "-Wl,--exclude-libs,ALL")
target_link_libraries(wenfolio_markdown_windowing PRIVATE
    "${WENFOLIO_MARKDOWN_ARCHIVE}" libace_napi.z.so dl m)
