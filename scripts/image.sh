#!/bin/sh
# Build on Debian trixie with Rust stable. This uses the same runtime as Dockerfile.
set -eu
cd "$(dirname "$0")/.."
sha=$(git rev-parse HEAD 2>/dev/null || echo local)
tag=${1:-dailyschedule-rust:$sha}
cargo build --locked --release
dir=$(mktemp -d)
trap 'rm -f "$dir/dailyschedule" "$dir/Dockerfile"; rmdir "$dir"' EXIT
cp target/release/dailyschedule "$dir/"
sed -n '/^FROM debian:/,$p' Dockerfile | sed 's|--from=build /binary|dailyschedule|' > "$dir/Dockerfile"
docker build --build-arg VCS_REF="$sha" -t "$tag" "$dir"
