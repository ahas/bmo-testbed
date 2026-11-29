#!/bin/sh
# The `bmo` package built from the testbed's artifact (docs/artifacts.md, 「The package」): the testbed's binary as
# the installer, the `bmo` command and the guided install, and every system package the set runs on as its
# dependencies. Usage: build-deb.sh <bmo-testbed artifact .tar.zst> <out dir>
set -eu

artifact="$1"
out="$2"
# The package's maintainer, a name and an address, given by whoever builds it, since no address stands in this
# repository (docs/PERSONAL-DATA.md).
maintainer="${BMO_PACKAGE_MAINTAINER:?name the maintainer, a name and an address, in BMO_PACKAGE_MAINTAINER}"
here="$(cd "$(dirname "$0")" && pwd)"
manifest="${artifact%.tar.zst}.json"
version="$(jq -r .version "$manifest").$(date -u +%Y%m%d%H%M%S)"
root="$(mktemp -d)"
trap 'rm -rf "$root"' EXIT

mkdir -p "$root/DEBIAN" "$root/usr/bin" "$root/usr/lib/bmo"
tar --zstd -xf "$artifact" -C "$root/usr/lib/bmo" ./bin/bmo-testbed
mv "$root/usr/lib/bmo/bin/bmo-testbed" "$root/usr/lib/bmo/bmo-testbed"
rmdir "$root/usr/lib/bmo/bin"
install -m 755 "$here/bmo" "$root/usr/bin/bmo"
install -m 755 "$here/bmo-install" "$root/usr/lib/bmo/bmo-install"

cat > "$root/DEBIAN/control" <<CONTROL
Package: bmo
Version: $version
Architecture: amd64
Maintainer: $maintainer
Homepage: https://bmo.ahas.io
Depends: systemd, gpg, dbus-user-session, sudo, curl, ca-certificates, jq, zstd, tar, git, rsync, openssh-client, postgresql, postgresql-contrib, redis-server, ffmpeg, poppler-utils, xvfb, util-linux, pipx, python3.11 | python3 (>= 3.11)
Recommends: firefox
Section: misc
Priority: optional
Description: an AI team that carries what you say to the end
 BMO takes what you say in a chat room, turns it into work, has a coding agent
 do it, tests and deploys it, and reports back. Run  bmo install  once after
 this package is installed; every unit comes prebuilt from pkg.ahas.io.
CONTROL

mkdir -p "$out"
dpkg-deb --root-owner-group --build "$root" "$out/bmo_${version}_amd64.deb" > /dev/null
echo "$out/bmo_${version}_amd64.deb"
