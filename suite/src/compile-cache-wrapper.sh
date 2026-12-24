#!/bin/bash -p
# One compiler call through the compile cache, or straight to the compiler while the gate here is closed.
# Not `sh`: dash drops a variable whose name is no shell name, as Cargo's `CARGO_BIN_EXE_a-b` is.
gate=${0%/*}

if flock -sn "$gate/closing.lock" true; then
  flock -sno -E 213 "$gate/in-use.lock" sccache "$@"
  status=$?
  [ "$status" -eq 213 ] || exit "$status"
fi

exec "$@"
