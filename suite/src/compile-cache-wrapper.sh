#!/bin/sh
# One compiler call through the compile cache, or straight to the compiler while the gate here is closed.
gate=${0%/*}

if flock -sn "$gate/closing.lock" true; then
  flock -sno -E 213 "$gate/in-use.lock" sccache "$@"
  status=$?
  [ "$status" -eq 213 ] || exit "$status"
fi

exec "$@"
