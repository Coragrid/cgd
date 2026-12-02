#!/usr/bin/env bash
# The cargo-cyclonedx release that generate-sbom.sh requires, which every
# workflow installs from here so that the version and checksum have one source.
#
#   bash packaging/install-cargo-cyclonedx.sh <new directory>
#
# installs the Linux x86_64 release binary into <directory> after checking
# its SHA-256 and prints the directory to add to PATH. Sourced, this file only
# defines the pins.

CGD_CARGO_CYCLONEDX_VERSION="0.5.9"
CGD_CARGO_CYCLONEDX_SHA256="fb8dbee9f182173e062a64a387b21a0badc6fab8b2abf9294973f012972bf6d8"

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  set -euo pipefail
  if (($# != 1)); then
    echo "usage: install-cargo-cyclonedx.sh <new directory>" >&2
    exit 64
  fi
  directory="$1"
  name="cargo-cyclonedx-x86_64-unknown-linux-gnu"
  mkdir -- "${directory}"
  curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 \
    --output "${directory}/${name}.tar.xz" \
    "https://github.com/CycloneDX/cyclonedx-rust-cargo/releases/download/cargo-cyclonedx-${CGD_CARGO_CYCLONEDX_VERSION}/${name}.tar.xz"
  echo "${CGD_CARGO_CYCLONEDX_SHA256}  ${directory}/${name}.tar.xz" | sha256sum --check --quiet
  tar --extract --xz --file "${directory}/${name}.tar.xz" --directory "${directory}"
  printf '%s/%s\n' "$(cd -- "${directory}" && pwd)" "${name}"
fi
