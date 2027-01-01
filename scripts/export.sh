#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
sha=$(git rev-parse HEAD)
tag="dailyschedule-rust:$sha"
if [[ $(docker image inspect "$tag" --format '{{index .Config.Labels "org.opencontainers.image.revision"}}') != "$sha" ]]; then
 echo 'Image revision does not match checkout' >&2
 exit 1
fi
mkdir -p dist
cd dist
name="dailyschedule-rust-$sha"
docker save "$tag" | gzip -n > "$name.tar.gz"
sha256sum "$name.tar.gz" > "$name.sha256"
docker image inspect "$tag" --format '{{.Id}} {{.Os}}/{{.Architecture}}' > "$name.image-id"
sha256sum -c "$name.sha256"
docker load -i "$name.tar.gz"
