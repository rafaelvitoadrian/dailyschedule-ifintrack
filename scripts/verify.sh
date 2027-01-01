#!/bin/sh
set -eu
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
docker compose --env-file .env.example config --quiet
sha=$(git rev-parse HEAD)
docker build --build-arg VCS_REF="$sha" -t "dailyschedule-rust:$sha" .
scripts/export.sh
