#!/usr/bin/env bash
# Times α-tocopherol RHF/6-31G* with this program and PySCF, in turns, in the same container
# image with the same number of threads. Prints one line of JSON for each run.
#
# Usage, from anywhere: speed.sh [runs] [threads] [threshold]
# With a threshold, both programs use it for screening instead of their own defaults.
set -euo pipefail
export MSYS_NO_PATHCONV=1

runs=${1:-3}
threads=${2:-8}
threshold=${3:-}

cd "$(dirname "$0")/../../.."
# Docker on Windows needs C:/..., which only Git Bash's pwd can give.
repo=$(pwd -W 2>/dev/null || pwd)
rust=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust/rust-toolchain.toml)

docker build --quiet --tag metastudio-reference - < rust/tools/reference/Dockerfile >&2
# The volume keeps the compiled program apart from builds for this computer.
docker run --rm --volume "$repo:/repo:ro" --volume metastudio-speed:/build \
    --env CARGO_HOME=/build/cargo --env CARGO_TARGET_DIR=/build/target --workdir /repo/rust \
    "rust:$rust-slim-trixie" \
    cargo build --quiet --release --locked --package meta-scf --example speed_gate >&2

container() {
    docker run --rm --cpus "$threads" --volume "$repo:/repo:ro" \
        --volume metastudio-speed:/build:ro "$@"
}
for _ in $(seq "$runs"); do
    container --env RAYON_NUM_THREADS="$threads" --workdir /repo/rust \
        --entrypoint /build/target/release/examples/speed_gate \
        metastudio-reference $threshold
    container --env OMP_NUM_THREADS="$threads" --env TOLERANCE="${threshold:-0}" \
        metastudio-reference speed | grep '^{'
done
