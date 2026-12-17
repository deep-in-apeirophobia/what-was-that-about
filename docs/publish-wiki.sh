#!/usr/bin/env bash
# Copy docs/wiki to the GitHub wiki, rewriting links for it.
#   docs/publish-wiki.sh            push (needs push access to the wiki)
#   docs/publish-wiki.sh --out DIR  only write the pages to DIR
# The first time, someone has to create any page on the repository's Wiki tab: GitHub makes
# the wiki's git repository only then.
set -euo pipefail

repo=${GITHUB_REPOSITORY:-deep-in-apeirophobia/what-was-that-about}
src=$(cd "$(dirname "$0")/wiki" && pwd)
raw="https://raw.githubusercontent.com/wiki/$repo"
blob="https://github.com/$repo/blob/main"

# Page.md -> Page, images/x.png -> the wiki's copy, ../../path -> the file on main.
# The targets are links only, so page text and code blocks stay as they are.
convert() { # <to dir>
  cp -R "$src/." "$1/"
  sed -E -i.bak \
    -e 's#\]\(([A-Za-z0-9_-]+)\.md(\#[A-Za-z0-9_-]+)?\)#](\1\2)#g' \
    -e "s#\]\(images/#](${raw}/images/#g" \
    -e "s#\]\(\.\./\.\./#](${blob}/#g" \
    "$1"/*.md
  rm -f "$1"/*.md.bak
}

if [ "${1:-}" = --out ]; then
  out=${2:?usage: publish-wiki.sh --out DIR}
  mkdir -p "$out"
  convert "$out"
  exit
fi

if [ -n "${GITHUB_TOKEN:-}" ]; then
  remote="https://x-access-token:$GITHUB_TOKEN@github.com/$repo.wiki.git"
else
  remote="git@github.com:$repo.wiki.git"
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if ! git clone -q --depth 1 "$remote" "$work/wiki" 2>/dev/null; then
  echo "::warning::Couldn't clone the wiki. If it has no pages yet, create one at https://github.com/$repo/wiki and run this again."
  exit 0
fi

# docs/wiki is the source: pages removed there disappear from the wiki too.
git -C "$work/wiki" rm -rqf --ignore-unmatch .
mkdir -p "$work/wiki"
convert "$work/wiki"
cd "$work/wiki"
git add -A
if git diff --cached --quiet; then
  echo "The wiki is up to date."
  exit
fi
git commit -q -m "Update from docs/wiki${GITHUB_SHA:+ at ${GITHUB_SHA:0:7}}"
git push -q origin HEAD
echo "Published to https://github.com/$repo/wiki"
