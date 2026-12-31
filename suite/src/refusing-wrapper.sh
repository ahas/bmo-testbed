#!/bin/bash -p
# Refuses the compiles Cargo asks for, which it marks by the form it wants their messages in. A call asking the
# compiler about itself, or a build script's own probe of it, runs, so that no script keeps a wrong answer.
for word in "$@"; do
  case $word in
    --error-format=* | --json=*) exit 1 ;;
  esac
done

exec "$@"
