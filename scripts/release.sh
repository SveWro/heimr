#!/bin/bash
set -euo pipefail

version="${1:-}"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "usage: scripts/release.sh X.Y.Z" >&2
  exit 2
fi
cd "$(git rev-parse --show-toplevel)"
if [ -n "$(git status --porcelain)" ]; then
  echo "the working tree has changes; commit or stash them first" >&2
  exit 1
fi
if git rev-parse -q --verify "refs/tags/v$version" >/dev/null; then
  echo "v$version exists already" >&2
  exit 1
fi
if [ "$(git config --get gpg.format || true)" != "ssh" ] || [ -z "$(git config --get user.signingkey || true)" ]; then
  echo "heimr updates itself only to a signed release, but git is not set up to sign with an SSH key; configure one first:" >&2
  echo "  git config gpg.format ssh" >&2
  echo "  git config user.signingkey ~/.ssh/release.pub" >&2
  echo "and on each Mac: heimr release trust ~/.ssh/release.pub" >&2
  exit 1
fi
sign_tag() {
  git tag -s "v$version" -m "heimr $version"
  if ! git cat-file tag "v$version" | grep -q -- "-----BEGIN SSH SIGNATURE-----"; then
    echo "v$version carries no SSH signature; heimr would refuse it" >&2
    exit 1
  fi
  echo "v$version is tagged. Publish it with:"
  echo "  git push origin HEAD v$version"
}

if [ "$(git log -1 --format=%s)" = "Release $version" ] && grep -qxF "version = \"$version\"" Cargo.toml; then
  echo "Release $version is committed already, only its tag is missing."
  sign_tag
  exit 0
fi
notes="$(awk '/^## \[Unreleased\]/{found=1; next} /^## \[/{found=0} found' CHANGELOG.md | grep -v '^[[:space:]]*$' || true)"
if [ -z "$notes" ]; then
  echo "CHANGELOG.md says nothing under [Unreleased]; write down what changed first" >&2
  exit 1
fi

cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
if command -v dist >/dev/null; then
  dist generate --check
fi

python3 - "$version" <<'PY'
import datetime
import re
import sys

version = sys.argv[1]
cargo = open("Cargo.toml").read()
cargo = re.sub(r'^version = "[^"]*"', f'version = "{version}"', cargo, count=1, flags=re.M)
open("Cargo.toml", "w").write(cargo)
log = open("CHANGELOG.md").read()
today = datetime.date.today().isoformat()
log = log.replace("## [Unreleased]", f"## [Unreleased]\n\n## [{version}] - {today}", 1)
open("CHANGELOG.md", "w").write(log)
PY
cargo check --quiet
git add Cargo.toml Cargo.lock CHANGELOG.md
git commit --quiet -m "Release $version"
sign_tag
