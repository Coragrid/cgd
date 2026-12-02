#!/usr/bin/env bash
# Usage: bash packaging/generate-sbom.sh <output-directory> <target>...
#
# From one `cargo package` of this source, for each Rust target triple:
#   cgd-vX.Y.Z-<target>.cdx.json       the normalized CycloneDX SBOM
#   THIRD-PARTY-LICENSES-<target>.txt  the third-party notices of the archive
# and fail unless both list the same packages. The SBOM's timestamp is
# SOURCE_DATE_EPOCH, by default the time of the checkout's HEAD commit; it has
# no random serial and names packages, not local paths, so a replay gives the
# same bytes. Needs Cargo, jq, Python 3.9+ and the cargo-cyclonedx release
# that install-cargo-cyclonedx.sh installs.
set -euo pipefail

if (($# < 2)); then
  echo "usage: generate-sbom.sh <output-directory> <target>..." >&2
  exit 64
fi

script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
package_root="$(dirname -- "${script_dir}")"
# shellcheck source-path=SCRIPTDIR source=install-cargo-cyclonedx.sh
source "${script_dir}/install-cargo-cyclonedx.sh"
output_directory="$1"
shift
tool="${CARGO_CYCLONEDX_BIN:-cargo-cyclonedx}"
python="$(command -v python3 || command -v python)"

tool_version="$("${tool}" cyclonedx --version)"
if [[ "${tool_version}" != "cargo-cyclonedx-cyclonedx ${CGD_CARGO_CYCLONEDX_VERSION}" ]]; then
  echo "cargo-cyclonedx ${CGD_CARGO_CYCLONEDX_VERSION} is required; found: ${tool_version}" >&2
  exit 1
fi

if [[ -z "${SOURCE_DATE_EPOCH:-}" ]]; then
  SOURCE_DATE_EPOCH="$(git -C "${package_root}" show -s --format=%ct HEAD)" || {
    echo "set SOURCE_DATE_EPOCH outside a Git checkout" >&2
    exit 1
  }
fi
if [[ ! "${SOURCE_DATE_EPOCH}" =~ ^[0-9]+$ ]]; then
  echo "SOURCE_DATE_EPOCH must be an unsigned Unix timestamp" >&2
  exit 1
fi
export SOURCE_DATE_EPOCH

work_directory="$(mktemp -d)"
cleanup() {
  rm -rf -- "${work_directory}"
}
trap cleanup EXIT

package_dir="$("${python}" "${script_dir}/third_party_licenses.py" extract "${package_root}" "${work_directory}/source")"
version="$(sed -n 's/^cgd-//p' <<<"$(basename -- "${package_dir}")")"
root_ref="pkg:cargo/cgd@${version}"
generated_path="${package_dir}/cgd_bin.cdx.json"
mkdir -p -- "${output_directory}"

for target in "$@"; do
  sbom_path="${output_directory}/cgd-v${version}-${target}.cdx.json"
  notices_path="${output_directory}/THIRD-PARTY-LICENSES-${target}.txt"
  rm -f -- "${generated_path}"
  "${tool}" cyclonedx \
    --manifest-path "${package_dir}/Cargo.toml" \
    --format json \
    --describe binaries \
    --license-strict \
    --spec-version 1.5 \
    --target "${target}" \
    -qq
  if [[ ! -f "${generated_path}" ]]; then
    echo "cargo-cyclonedx did not create ${generated_path}" >&2
    exit 1
  fi

  old_root_ref="$(
    jq -er '.metadata.component["bom-ref"] | select(startswith("path+file://"))' \
      "${generated_path}"
  )"
  jq --sort-keys \
    --arg old_root_ref "${old_root_ref}" \
    --arg new_root_ref "${root_ref}" \
    '
      walk(
        if type == "string" and . == $old_root_ref then
          $new_root_ref
        else
          .
        end
      )
      | .metadata.component.purl = $new_root_ref
    ' "${generated_path}" >"${work_directory}/sbom.json"

  jq -e \
    --arg version "${version}" \
    --arg root_ref "${root_ref}" \
    '
      .bomFormat == "CycloneDX"
      and .specVersion == "1.5"
      and ((.serialNumber // null) == null)
      and (.metadata.timestamp | type == "string" and length > 0)
      and .metadata.component.name == "cgd"
      and .metadata.component.version == $version
      and .metadata.component["bom-ref"] == $root_ref
      and .metadata.component.purl == $root_ref
      and any(.dependencies[]; .ref == $root_ref)
      and (.components | length > 0)
      and ([.. | strings | select(contains("file://"))] | length == 0)
    ' "${work_directory}/sbom.json" >/dev/null

  "${python}" "${script_dir}/third_party_licenses.py" notices \
    "${package_dir}" "${target}" "${notices_path}" --sbom "${work_directory}/sbom.json"
  mv -- "${work_directory}/sbom.json" "${sbom_path}"
  printf 'Generated reproducible CycloneDX SBOM: %s\n' "${sbom_path}"
done
