#!/bin/bash -p
# A compiler call that only asks the compiler about itself runs; one that would compile is refused.
for word in "$@"; do
  case $word in
    -vV | --version | --print | --print=*) exec "$@" ;;
  esac
done

exit 1
