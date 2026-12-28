#!/bin/bash
# from-circleci.sh <git tree> <version> <folder>: fetches the Mac app that CircleCI built and
# tested from exactly this code. Exit code 3: there is no such build.
# Needs CIRCLECI_TOKEN (a read-only key for this project), GH_TOKEN and REPO.
set -euo pipefail
tree=$1 version=$2 out=$3
[ -n "${CIRCLECI_TOKEN:-}" ] || { echo "The secret CIRCLECI_TOKEN is not set."; exit 3; }
api="https://circleci.com/api/v1.1/project/github/$REPO"
ask() { curl -sS --retry 3 -H @<(printf 'Circle-Token: %s' "$CIRCLECI_TOKEN") "$@"; }

builds=$(ask --fail "$api?limit=30&filter=successful" | jq -r '.[] | select(.workflows.job_name == "mac") | "\(.build_num) \(.vcs_revision)"')
number=
while read -r build commit; do
  [ -n "$build" ] || continue
  if [ "$(gh api "repos/$REPO/git/commits/$commit" --jq .tree.sha 2>/dev/null || true)" = "$tree" ]; then
    number=$build
    break
  fi
done <<< "$builds"
[ -n "$number" ] || { echo "CircleCI has no tested build of tree $tree."; exit 3; }

mkdir -p "$out"
files=$(ask --fail "$api/$number/artifacts")
for name in "WeathaDock_${version}_aarch64.dmg" "WeathaDock_${version}_aarch64.app.tar.gz"; do
  url=$(jq -r --arg path "mac/$name" '.[] | select(.path == $path) | .url' <<< "$files")
  [[ $url =~ ^https://([a-z0-9-]+\.)*(circle-artifacts|circleci)\.com/ ]] || { echo "Build $number has no $name."; exit 1; }
  # The key goes to CircleCI alone: where it points on to the file elsewhere, that is asked without.
  read -r code onward <<< "$(ask -o "$out/$name" -w '%{http_code} %{redirect_url}' "$url")"
  if [ -n "$onward" ]; then
    [[ $onward == https://* && $onward != */private/* ]] || { echo "CircleCI does not accept the key."; exit 1; }
    curl -sS --fail --retry 3 -L -o "$out/$name" "$onward"
  elif [ "$code" != 200 ]; then
    echo "CircleCI answered $code for $name."; exit 1
  fi
done
gzip -t "$out/WeathaDock_${version}_aarch64.app.tar.gz"
tail -c 512 "$out/WeathaDock_${version}_aarch64.dmg" | head -c 4 | grep -q koly || { echo "The disk image is not complete."; exit 1; }
echo "Fetched build $number of CircleCI (tree $tree):"
ls -l "$out"
