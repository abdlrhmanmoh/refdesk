#!/bin/bash
# Give out the version in Cargo.toml: build every download on this computer, tag it
# and put both on GitHub, without using any of its minutes. Linux only.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
notes=$(awk -v v="## $version " 'index($0, "## ") == 1 {on = index($0, v) == 1; next} on' CHANGELOG.md)
[ -n "${notes//[[:space:]]/}" ] || { echo "CHANGELOG.md says nothing about $version"; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo "Commit your changes first"; exit 1; }
cargo test --locked --workspace
packaging/local.sh
git tag "v$version" 2>/dev/null || [ "$(git rev-parse "v$version^{commit}")" = "$(git rev-parse HEAD)" ] ||
    { echo "v$version is already the tag of another commit"; exit 1; }
git push origin HEAD "v$version"
(cd target/dist && sha256sum -c --quiet ./*.sha256 && cat ./*.sha256 > SHA256SUMS)
gh release create "v$version" --verify-tag --prerelease --title "$version" --notes "$notes" \
    target/dist/*.{AppImage,deb,rpm,zip,exe} target/dist/SHA256SUMS
