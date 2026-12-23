#!/bin/sh
# The nightly channel laid whole (docs/artifacts.md, 「The channel」): every repository of the set's presets file whose
# declaration holds an `[artifact]` table packed at its main branch's head and signed, the `bmo` package built from
# the testbed's artifact, and both published by publish.sh. A head with no passed run of its whole suite is left at
# the artifact the channel already holds, unless `--ungated` names a channel laid by hand. It waits for another
# publishing to end, and publishes nothing where `testbed/nightly-laid` under the data root holds today's date.
# Usage: nightly.sh [--ungated] [<repository name>...]
set -eu

ungated=
[ "${1:-}" = "--ungated" ] && { ungated=1; shift; }
# The repositories named, where some are: the others are left at the channel's own artifacts.
only=" $* "

here="$(cd "$(dirname "$0")" && pwd)"
data="${BMO_DATA_DIR:-$HOME/.local/share/bmo/data}"
testbed="$here/../bin/bmo-testbed"
[ -x "$testbed" ] || testbed="$(command -v bmo-testbed)"

# A setting from the environment, else from the machine's testbed environment file: each line's key before its first
# `=` and its value verbatim after it, never sourced, so a value stands as it is written.
setting() {
  eval "value=\${$1:-}"
  if [ -z "$value" ] && [ -f "$data/env/testbed.env" ]; then
    value="$(sed -n "s/^$1=//p" "$data/env/testbed.env" | tail -n 1)"
  fi
  printf '%s' "$value"
}

set_dir="$(setting BMO_TESTBED_SET)"
set_with="$(setting BMO_TESTBED_SET_WITH)"
host="$(setting BMO_PACKAGE_HOST_DIR)"
gpg_key="$(setting BMO_PACKAGE_GPG_KEY)"
BMO_PACKAGE_MAINTAINER="$(setting BMO_PACKAGE_MAINTAINER)"
export BMO_PACKAGE_MAINTAINER
signing="$data/env/artifact-signing.key"
gnupg="$data/env/pkg-gnupg"
case "$set_dir" in "~/"*) set_dir="$HOME/${set_dir#"~/"}" ;; esac

missing=
[ -n "$set_dir" ] && [ -f "$set_dir/presets.toml" ] || missing="$missing BMO_TESTBED_SET"
[ -n "$host" ] && [ -d "$host" ] || missing="$missing BMO_PACKAGE_HOST_DIR"
[ -n "$gpg_key" ] || missing="$missing BMO_PACKAGE_GPG_KEY"
[ -n "$BMO_PACKAGE_MAINTAINER" ] || missing="$missing BMO_PACKAGE_MAINTAINER"
[ -f "$signing" ] || missing="$missing env/artifact-signing.key"
[ -d "$gnupg" ] || missing="$missing env/pkg-gnupg"
if [ -n "$missing" ]; then
  echo "nightly publish: missing:$missing; nothing published" >&2
  exit 1
fi

# One publishing at a time on the machine.
mkdir -p "$data/locks"
exec 9> "$data/locks/nightly-publish.lock"
flock 9
today="$(TZ=Asia/Seoul date +%Y%m%d)"
if grep -qx "$today" "$data/testbed/nightly-laid" 2> /dev/null; then
  echo "nightly publish: the channel is already laid for $today; nothing published"
  exit 0
fi

work="$data/testbed/nightly-publish"
rm -rf "$work"
mkdir -p "$work/artifacts" "$work/deb"

# Each repository of the presets file, by its name and its folder in the set.
py="$(command -v python3.13 || command -v python3.12 || command -v python3.11 || command -v python3)"
"$py" -I -c '
import sys, tomllib
for entry in tomllib.load(open(sys.argv[1], "rb"))["repository"]:
    print(entry["name"], entry["folder"], entry.get("url", ""))
' "$set_dir/presets.toml" > "$work/repositories"

packed=0
left=""
: > "$work/packed"
: > "$work/failed"
# A repository this run could not pack, for the event: <name> <why> [<commit> <log>].
unpacked() { printf '%s\t%s\t%s\t%s\n' "$1" "$2" "${3:-}" "${4:-}" >> "$work/failed"; }
# A repository the set keeps outside its folder (BMO_TESTBED_SET_WITH, as the nightly round reads it), found by its
# remote.
outside() {
  printf '%s\n' "$set_with" | tr ':' '\n' | while read -r path; do
    case "$path" in "~/"*) path="$HOME/${path#"~/"}" ;; esac
    [ -n "$path" ] && [ "$(git -C "$path" remote get-url origin 2> /dev/null)" = "$1" ] && { printf '%s' "$path"; break; }
  done
}

while read -r name folder url; do
  [ "$only" = "  " ] || case "$only" in *" $name "*) ;; *) continue ;; esac
  checkout="$set_dir/$folder"
  [ -e "$checkout/.git" ] || [ -z "$url" ] || checkout="$(outside "$url")"
  [ -n "$checkout" ] || { left="$left $name(no checkout)"; unpacked "$name" "no checkout"; continue; }
  [ -d "$checkout/.git" ] || [ -f "$checkout/.git" ] || { left="$left $name(no checkout)"; unpacked "$name" "no checkout"; continue; }
  git -C "$checkout" fetch -q origin 2> /dev/null ||
    { left="$left $name(fetch failed)"; unpacked "$name" "fetch failed"; continue; }
  head="$(git -C "$checkout" rev-parse -q --verify origin/main 2> /dev/null)" ||
    { left="$left $name(no main)"; unpacked "$name" "no main"; continue; }
  # A repository that declares no artifact is no unit of a channel.
  git -C "$checkout" show "$head:testbed.toml" 2> /dev/null |
    "$py" -I -c 'import sys, tomllib; sys.exit(0 if "artifact" in tomllib.loads(sys.stdin.read()) else 1)' 2> /dev/null ||
    continue
  if [ -z "$ungated" ] && ! (cd "$checkout" && "$testbed" passed --commit "$head" > /dev/null 2>&1); then
    left="$left $name(suite not passed at ${head%"${head#???????????}"})"
    continue
  fi
  if (cd "$checkout" && "$testbed" pack --commit "$head" --key "$signing" --out "$work/artifacts") > "$work/pack-$name.log" 2>&1; then
    packed=$((packed + 1))
    echo "$name" >> "$work/packed"
    echo "packed $name at $(printf '%.12s' "$head")"
  else
    left="$left $name(pack failed: $work/pack-$name.log)"
    unpacked "$name" "pack failed" "$head" "$work/pack-$name.log"
  fi
done < "$work/repositories"

# One `nightly-packs-failed` event naming every repository this run could not pack (docs/boundary.md, 「Events」),
# to the machine's hook: the environment's as it stands, else the environment file's with its quotes taken off,
# else the testbed's `notice`.
tell() {
  hook="${BMO_TESTBED_EVENT_HOOK:-}"
  [ -n "$hook" ] || hook="$("$py" -I -c '
import shlex, sys
value = sys.argv[1].strip()
if value.startswith(("\"", "\x27")):
    try:
        words = shlex.split(value)
    except ValueError:
        words = []
    value = words[0] if len(words) == 1 else ""
print(value or shlex.quote(sys.argv[2]) + " notice")
' "$(setting BMO_TESTBED_EVENT_HOOK)" "$testbed")" &&
    "$py" -I -c '
import datetime, json, sys
packed = open(sys.argv[1]).read().splitlines()
fields = ("repository", "why", "commit", "log")
failed = [dict(zip(fields, (value or None for value in line.split("\t")))) for line in open(sys.argv[2]).read().splitlines()]
names = ", ".join(one["repository"] for one in failed)
print(json.dumps({
    "version": 1,
    "event": "nightly-packs-failed",
    "at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="milliseconds"),
    "repository": None,
    "root": None,
    "commit": None,
    "summary": "the nightly publishing could not pack: " + names,
    "detail": {"packed": packed, "failed": failed},
}))
' "$work/packed" "$work/failed" > "$work/packs-failed.json" &&
    timeout -s KILL 60 sh -c "$hook \"\$@\"" sh nightly-packs-failed < "$work/packs-failed.json" > /dev/null 9>&-
}
[ ! -s "$work/failed" ] || tell || echo "nightly publish: the nightly-packs-failed event was not sent" >&2

# The package from the testbed's artifact: the one packed now, else the one the channel holds.
testbed_artifact="$(ls "$work"/artifacts/bmo-testbed-*-x86_64.tar.zst 2> /dev/null | head -n 1)"
if [ -z "$testbed_artifact" ]; then
  held="$host/units/nightly/bmo-testbed.json"
  [ -f "$held" ] || { echo "nightly publish: no testbed artifact packed or held; nothing published" >&2; exit 1; }
  testbed_artifact="$host/units/nightly/$(jq -r .file "$held")"
fi
deb="$("$here/build-deb.sh" "$testbed_artifact" "$work/deb")"

"$here/publish.sh" nightly "$work/artifacts" "$set_dir/presets.toml" "$deb" "$host" "$gnupg" "$gpg_key"
echo "nightly publish: $packed repositories packed"
[ -z "$left" ] || echo "nightly publish: left at the channel's own artifact:$left"
rm -rf "$work/artifacts"
