#!/usr/bin/env bash
# Source-only helpers for the Linux release build of cgd: the pinned Zig
# linker toolchain and the runtime floor it must produce. The caller owns
# `set -euo pipefail` and the working directory.

CGD_CARGO_ZIGBUILD_VERSION="0.23.0"
CGD_ZIG_VERSION="0.16.0"
CGD_GLIBC_FLOOR="2.17"

require_cgd_hermetic_linux_toolchain() {
  local cargo_zigbuild_version
  local zig_version

  command -v cargo-zigbuild >/dev/null 2>&1 || {
    echo "cargo-zigbuild ${CGD_CARGO_ZIGBUILD_VERSION} is required" >&2
    return 1
  }
  command -v zig >/dev/null 2>&1 || {
    echo "Zig ${CGD_ZIG_VERSION} is required" >&2
    return 1
  }
  command -v readelf >/dev/null 2>&1 || {
    echo "readelf is required to verify the glibc symbol ceiling" >&2
    return 1
  }

  cargo_zigbuild_version="$(cargo-zigbuild --version | awk '{print $2}')"
  zig_version="$(zig version)"
  if [[ "${cargo_zigbuild_version}" != "${CGD_CARGO_ZIGBUILD_VERSION}" ]]; then
    echo "cargo-zigbuild ${CGD_CARGO_ZIGBUILD_VERSION} is required; found ${cargo_zigbuild_version}" >&2
    return 1
  fi
  if [[ "${zig_version}" != "${CGD_ZIG_VERSION}" ]]; then
    echo "Zig ${CGD_ZIG_VERSION} is required; found ${zig_version}" >&2
    return 1
  fi
}

# The release executable of the package at <manifest-path>, built against the
# glibc floor into the Cargo target directory <target-directory>.
build_cgd_hermetic_linux() {
  local manifest_path="$1"
  local target_triple="$2"
  local target_directory="$3"

  case "${target_triple}" in
    x86_64-unknown-linux-gnu | aarch64-unknown-linux-gnu) ;;
    *)
      echo "unsupported hermetic cgd Linux target: ${target_triple}" >&2
      return 64
      ;;
  esac

  require_cgd_hermetic_linux_toolchain
  CARGO_TARGET_DIR="${target_directory}" \
    cargo zigbuild --locked --release --manifest-path "${manifest_path}" \
    --target "${target_triple}.${CGD_GLIBC_FLOOR}"
}

cgd_linux_binary_path() {
  local target_directory="$1"
  local target_triple="$2"
  printf '%s/%s/release/cgd\n' "${target_directory}" "${target_triple}"
}

cgd_max_required_glibc() {
  local binary="$1"

  readelf --version-info "${binary}" |
    sed -n 's/.*Name: GLIBC_\([0-9][0-9.]*\).*/\1/p' |
    sort -Vu |
    tail -n 1
}

verify_cgd_glibc_ceiling() {
  local binary="$1"
  local expected_ceiling="${2:-${CGD_GLIBC_FLOOR}}"
  local actual_ceiling

  actual_ceiling="$(cgd_max_required_glibc "${binary}")"
  if [[ -z "${actual_ceiling}" ]]; then
    echo "no versioned GLIBC dependency was found in ${binary}" >&2
    return 1
  fi
  if [[ "$(printf '%s\n%s\n' "${expected_ceiling}" "${actual_ceiling}" | sort -V | tail -n 1)" != "${expected_ceiling}" ]]; then
    echo "${binary} requires GLIBC_${actual_ceiling}, above approved GLIBC_${expected_ceiling}" >&2
    return 1
  fi
  printf 'Verified GLIBC symbol ceiling: %s (approved maximum %s)\n' \
    "${actual_ceiling}" "${expected_ceiling}"
}

# The shared libraries the executable may need: glibc's own libraries and,
# on x86_64, the dynamic loader. Anything else would be a runtime dependency
# that a minimal system with glibc 2.17 does not have.
cgd_linux_needed_libraries() {
  case "$1" in
    x86_64-unknown-linux-gnu) echo "ld-linux-x86-64.so.2 libc.so.6 libdl.so.2 libm.so.6 libpthread.so.0" ;;
    aarch64-unknown-linux-gnu) echo "libc.so.6 libdl.so.2 libm.so.6 libpthread.so.0" ;;
    *) return 64 ;;
  esac
}

# The executable's NEEDED entries, sorted and space-separated.
cgd_linux_needed() {
  readelf --dynamic "$1" |
    sed -n 's/.*(NEEDED).*\[\(.*\)\]$/\1/p' |
    LC_ALL=C sort |
    paste -sd ' ' -
}

verify_cgd_linux_needed() {
  local binary="$1"
  local target_triple="$2"
  local expected actual

  expected="$(cgd_linux_needed_libraries "${target_triple}")"
  actual="$(cgd_linux_needed "${binary}")"
  if [[ "${actual}" != "${expected}" ]]; then
    echo "${binary} needs [${actual}]; only [${expected}] are allowed" >&2
    return 1
  fi
  printf 'Verified shared libraries: %s\n' "${actual}"
}
