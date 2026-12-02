#!/usr/bin/env bash
# Release archives of cgd for Linux and macOS, in three phases that can run
# in different jobs, and a candidate that runs them all on one machine.
#
#   bash packaging/archive.sh build <target> <new directory>
#   bash packaging/archive.sh pack <target> <directory> <output-directory>
#   bash packaging/archive.sh smoke <archive> <version>
#   bash packaging/archive.sh candidate <target> <output-directory>
#
# build: compile the release executable for <target>, which must be the host,
#   check its runtime floor (Linux: glibc 2.17 and only glibc's libraries;
#   macOS: 11.0 and only system libraries) and write cgd, runtime.json (the
#   floor facts) and THIRD-PARTY-LICENSES-rust.html (the build toolchain's
#   notices of the Rust standard library) into <directory>.
# pack: from <directory> holding cgd, THIRD-PARTY-LICENSES.txt and
#   THIRD-PARTY-LICENSES-rust.html, write cgd-vX.Y.Z-<target>.tar.gz and its
#   .sha256 into <output-directory>. The packed executable generates the
#   shell completions.
# smoke: check an archive as a user receives it: its .sha256 when present,
#   the member list, and the executable extracted into an empty directory.
# candidate: build, generate the notices of the source package (see
#   third_party_licenses.py), pack and smoke.
#
# Needs Cargo, jq and tar; Linux builds also need the pinned Zig toolchain of
# hermetic-linux.sh and readelf, macOS builds otool.
set -euo pipefail

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
package_root="$(dirname -- "${script_dir}")"
manifest_path="${package_root}/Cargo.toml"
# shellcheck source-path=SCRIPTDIR source=hermetic-linux.sh
source "${script_dir}/hermetic-linux.sh"

fail() {
  echo "archive.sh: $*" >&2
  exit 1
}

# Arguments are relative to the caller's directory; the phases run in the
# package root, where rustup finds a rust-toolchain.toml that pins Rust.
caller_directory="${PWD}"
absolute() {
  if [[ "$1" == /* ]]; then printf '%s\n' "$1"; else printf '%s/%s\n' "${caller_directory}" "$1"; fi
}

unix_target() {
  case "$1" in
    x86_64-unknown-linux-gnu | aarch64-unknown-linux-gnu | x86_64-apple-darwin | aarch64-apple-darwin) ;;
    *) fail "unsupported Unix target: $1" ;;
  esac
}

metadata() {
  cargo metadata --locked --no-deps --format-version 1 --manifest-path "${manifest_path}"
}

package_version() {
  metadata | jq -er '.packages[] | select(.name == "cgd") | .version'
}

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum -- "$1"; else shasum -a 256 -- "$1"; fi |
    awk '{print $1}'
}

build() {
  local target="$1" directory host target_directory binary minos libraries library licenses
  directory="$(absolute "$2")"
  unix_target "${target}"
  host="$(rustc -vV | sed -n 's/^host: //p')"
  [[ "${host}" == "${target}" ]] || fail "refusing to label host ${host} as ${target}"
  mkdir -- "${directory}"
  target_directory="$(metadata | jq -er '.target_directory')"

  case "${target}" in
    *-unknown-linux-gnu)
      build_cgd_hermetic_linux "${manifest_path}" "${target}" "${target_directory}"
      binary="$(cgd_linux_binary_path "${target_directory}" "${target}")"
      verify_cgd_glibc_ceiling "${binary}"
      verify_cgd_linux_needed "${binary}" "${target}"
      jq -n --arg glibc "$(cgd_max_required_glibc "${binary}")" \
        --arg needed "$(cgd_linux_needed "${binary}")" \
        '{glibc: $glibc, needed: ($needed | split(" "))}' >"${directory}/runtime.json"
      ;;
    *-apple-darwin)
      MACOSX_DEPLOYMENT_TARGET=11.0 cargo build --locked --release --manifest-path "${manifest_path}"
      binary="${target_directory}/release/cgd"
      minos="$(otool -l "${binary}" | awk '$2 == "LC_BUILD_VERSION" {found = 1} found && $1 == "minos" {print $2; exit}')"
      [[ "${minos}" == 11.0 ]] || fail "${binary} requires macOS ${minos:-(unknown)}, not 11.0"
      libraries="$(otool -L "${binary}" | tail -n +2 | awk '{print $1}' | LC_ALL=C sort)"
      while IFS= read -r library; do
        case "${library}" in
          /usr/lib/* | /System/Library/*) ;;
          *) fail "${binary} links ${library}, which is not part of macOS" ;;
        esac
      done <<<"${libraries}"
      printf 'Verified minimum macOS %s and system libraries:\n%s\n' "${minos}" "${libraries}"
      jq -n --arg minos "${minos}" --arg libraries "${libraries}" \
        '{minimum_macos: $minos, libraries: ($libraries | split("\n"))}' >"${directory}/runtime.json"
      ;;
  esac

  licenses="$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html"
  [[ -f "${licenses}" ]] || fail "the Rust toolchain has no ${licenses}"
  install -m 0755 "${binary}" "${directory}/cgd"
  install -m 0644 "${licenses}" "${directory}/THIRD-PARTY-LICENSES-rust.html"
  printf 'Built cgd for %s: %s\n' "${target}" "${directory}/cgd"
}

pack() {
  local target="$1" input output version base work stage name page
  input="$(absolute "$2")"
  output="$(absolute "$3")"
  unix_target "${target}"
  for name in cgd THIRD-PARTY-LICENSES.txt THIRD-PARTY-LICENSES-rust.html; do
    [[ -f "${input}/${name}" ]] || fail "${input} has no ${name}"
  done
  version="$(package_version)"
  base="cgd-v${version}-${target}"
  work="$(mktemp -d)"
  stage="${work}/${base}"
  mkdir -p -- "${stage}/man/man1" "${stage}/completions" "${output}"

  install -m 0755 "${input}/cgd" "${stage}/cgd"
  for name in README.md LICENSE-MIT LICENSE-APACHE; do
    install -m 0644 "${package_root}/${name}" "${stage}/${name}"
  done
  for name in THIRD-PARTY-LICENSES.txt THIRD-PARTY-LICENSES-rust.html; do
    install -m 0644 "${input}/${name}" "${stage}/${name}"
  done
  for page in "${package_root}"/docs/man/*.1; do
    install -m 0644 "${page}" "${stage}/man/man1/"
  done
  "${stage}/cgd" completions bash >"${stage}/completions/cgd.bash"
  "${stage}/cgd" completions zsh >"${stage}/completions/_cgd"
  "${stage}/cgd" completions fish >"${stage}/completions/cgd.fish"

  # Files only, in byte order, so the member list is the same on every host.
  (cd -- "${work}" && find "${base}" -type f | LC_ALL=C sort >"${work}/members")
  COPYFILE_DISABLE=1 tar -czf "${output}/${base}.tar.gz" -C "${work}" -T "${work}/members"
  printf '%s  %s\n' "$(sha256 "${output}/${base}.tar.gz")" "${base}.tar.gz" \
    >"${output}/${base}.tar.gz.sha256"
  rm -rf -- "${work}"
  printf 'Packed %s\n' "${output}/${base}.tar.gz"
}

# The member list of an archive of <base> for <target>: every file below the
# top-level directory, in byte order.
expected_members() {
  local base="$1" page
  {
    printf '%s\n' cgd README.md LICENSE-MIT LICENSE-APACHE THIRD-PARTY-LICENSES.txt \
      THIRD-PARTY-LICENSES-rust.html completions/cgd.bash completions/_cgd completions/cgd.fish
    for page in "${package_root}"/docs/man/*.1; do
      printf 'man/man1/%s\n' "$(basename -- "${page}")"
    done
  } | sed "s#^#${base}/#" | LC_ALL=C sort
}

smoke() {
  local archive version name target base work binary usage
  archive="$(absolute "$1")"
  version="$2"
  name="$(basename -- "${archive}")"
  [[ "${name}" == "cgd-v${version}-"*.tar.gz ]] || fail "${name} is not an archive of cgd ${version}"
  target="${name#"cgd-v${version}-"}"
  target="${target%.tar.gz}"
  unix_target "${target}"
  base="cgd-v${version}-${target}"
  if [[ -f "${archive}.sha256" ]]; then
    [[ "$(cat -- "${archive}.sha256")" == "$(sha256 "${archive}")  ${name}" ]] ||
      fail "${name} does not match ${name}.sha256"
  fi
  work="$(mktemp -d)"
  if ! diff -u <(expected_members "${base}") <(tar -tzf "${archive}" | grep -v '/$' | LC_ALL=C sort); then
    fail "${name} does not hold the expected files"
  fi
  mkdir -- "${work}/extract"
  tar -xzf "${archive}" -C "${work}/extract"
  binary="${work}/extract/${base}/cgd"
  [[ -x "${binary}" ]] || fail "${base}/cgd is not executable"
  "${binary}" --help >/dev/null
  "${binary}" --output json version | jq -e --arg version "${version}" '.version == $version' >/dev/null ||
    fail "${base}/cgd does not report version ${version}"
  "${binary}" completions bash >/dev/null
  usage="$("${binary}" </dev/null)"
  [[ "${usage}" == *"Usage: cgd"* ]] || fail "bare ${base}/cgd does not print its usage"
  rm -rf -- "${work}"
  printf 'Smoke-tested %s\n' "${name}"
}

candidate() {
  local target="$1" output work python source
  output="$(absolute "$2")"
  work="$(mktemp -d)"
  python="$(command -v python3 || command -v python)"
  build "${target}" "${work}/build"
  source="$("${python}" "${script_dir}/third_party_licenses.py" extract "${package_root}" "${work}/source")"
  "${python}" "${script_dir}/third_party_licenses.py" notices \
    "${source}" "${target}" "${work}/build/THIRD-PARTY-LICENSES.txt"
  pack "${target}" "${work}/build" "${output}"
  smoke "${output}/cgd-v$(package_version)-${target}.tar.gz" "$(package_version)"
  rm -rf -- "${work}"
}

cd -- "${package_root}"
case "${1:-} $#" in
  "build 3") build "$2" "$3" ;;
  "pack 4") pack "$2" "$3" "$4" ;;
  "smoke 3") smoke "$2" "$3" ;;
  "candidate 3") candidate "$2" "$3" ;;
  *)
    sed -n '2,8p' "${BASH_SOURCE[0]}" >&2
    exit 64
    ;;
esac
