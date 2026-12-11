#!/usr/bin/env bash
# Build the macOS half of a CLI release on this Mac: register it as a one-job GitHub Actions
# runner (label floo-cli-mac) for each of the release's two macOS jobs, then leave.
#
# Run it on Patrick's Mac once the tag is pushed (release.yml's macOS jobs wait for it).
# Apple's SDK runs only on a Mac, and getfloo's CI runs on nothing GitHub-hosted
# (Patrick 2026-12-11). Needs `gh` signed in as a floo-cli admin, and Xcode's command line tools.
set -euo pipefail

repo=getfloo/floo-cli
jobs=${1:-2}  # x86_64-apple-darwin and aarch64-apple-darwin
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

case "$(uname -m)" in
  arm64) arch=arm64 ;;
  x86_64) arch=x64 ;;
  *) echo "unsupported Mac: $(uname -m)" >&2; exit 1 ;;
esac
gh release download -R actions/runner --pattern "actions-runner-osx-${arch}-*.tar.gz"
tar xzf actions-runner-osx-"${arch}"-*.tar.gz

for _ in $(seq "$jobs"); do
  token=$(gh api -X POST "repos/$repo/actions/runners/registration-token" --jq .token)
  # Ephemeral: the runner takes one job and GitHub removes it after, so nothing stays registered.
  ./config.sh --unattended --ephemeral --replace --url "https://github.com/$repo" \
    --token "$token" --name "floo-cli-mac-$(hostname -s)" --labels floo-cli-mac
  ./run.sh
done
