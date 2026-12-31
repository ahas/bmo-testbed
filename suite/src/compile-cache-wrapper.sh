#!/bin/bash -p
# One compiler call through the compile cache, or straight to the compiler while the gate here is closed.
# Not `sh`: dash drops a variable whose name is no shell name, as Cargo's `CARGO_BIN_EXE_a-b` is.
gate=${0%/*/*}

# An output shared by hard link has no write permission, which stops the compiler: unlink this call's such
# outputs, so it writes files of its own.
dir= crate= suffix= previous=
for word in "$@"; do
  case $previous in
    --out-dir) dir=$word ;;
    --crate-name) crate=$word ;;
    -C) case $word in extra-filename=*) suffix=${word#*=} ;; esac ;;
  esac
  previous=$word
done
if [[ $dir && $crate && $suffix ]]; then
  for output in "$dir/lib$crate$suffix".{rlib,rmeta,so} "$dir/$crate$suffix"; do
    [[ -f $output && ! -w $output ]] && rm -f -- "$output"
  done
fi

# The cache's server outlives the run whose scratch folder a test's compiler call would hand it.
if [[ $BMO_TESTBED_SCRATCH && $TMPDIR == "$BMO_TESTBED_SCRATCH" ]]; then
  export TMPDIR=$BMO_TESTBED_TMPDIR
  kept=:$LD_PRELOAD:
  kept=${kept//":$BMO_TESTBED_SCRATCH/quiet.so:"/:}
  kept=${kept#:}
  export LD_PRELOAD=${kept%:}
  [[ $LD_PRELOAD ]] || unset LD_PRELOAD
  unset BMO_TESTBED_SCRATCH BMO_TESTBED_TMPDIR
fi

if flock -sn "$gate/closing.lock" true; then
  flock -sno -E 213 "$gate/in-use.lock" sccache "$@"
  status=$?
  [ "$status" -eq 213 ] || exit "$status"
fi

exec "$@"
