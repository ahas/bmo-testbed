#!/bin/sh
# One channel published to the package host's folder (docs/artifacts.md, 「The channel」): every artifact with its
# manifest, the manifest copied as `<preset name>.json` from the presets file's repository list, the presets file
# itself, and the `bmo` package into the APT repository's suite of the channel's name, its index signed.
# Usage: publish.sh <channel: stable|nightly> <artifacts dir> <presets.toml> <bmo .deb> <host folder> <gpg home> <key id>
set -eu

channel="$1"; artifacts="$2"; presets="$3"; deb="$4"; host="$5"; gnupg="$6"; key="$7"
units="$host/units/$channel"
apt="$host/apt"

mkdir -p "$units" "$apt/pool/main" "$apt/dists/$channel/main/binary-amd64"
cp "$presets" "$units/presets.toml"

# Each repository of the presets file by its folder's last name, the name its declaration gives its artifact.
python3 -I - "$presets" "$artifacts" "$units" <<'PYTHON'
import json, pathlib, shutil, sys, tomllib
presets, artifacts, units = sys.argv[1], pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
names = {entry["name"] for entry in tomllib.loads(pathlib.Path(presets).read_text())["repository"]}
for manifest in sorted(artifacts.glob("*-x86_64.json")):
    read = json.loads(manifest.read_text())
    shutil.copy(manifest, units / manifest.name)
    shutil.copy(artifacts / read["file"], units / read["file"])
    for name in (read["name"], f"bmo-{read['name']}"):
        if name in names:
            shutil.copy(manifest, units / f"{name}.json")
PYTHON

cp "$deb" "$apt/pool/main/"
(cd "$apt" && apt-ftparchive packages pool/main > "dists/$channel/main/binary-amd64/Packages" \
  && gzip -kf "dists/$channel/main/binary-amd64/Packages" \
  && apt-ftparchive -o "APT::FTPArchive::Release::Suite=$channel" -o "APT::FTPArchive::Release::Codename=$channel" \
    -o "APT::FTPArchive::Release::Components=main" -o "APT::FTPArchive::Release::Architectures=amd64" \
    release "dists/$channel" > "dists/$channel/Release")
GNUPGHOME="$gnupg" gpg --batch --yes --local-user "$key" --clearsign -o "$apt/dists/$channel/InRelease" "$apt/dists/$channel/Release"
GNUPGHOME="$gnupg" gpg --batch --yes --export "$key" > "$apt/bmo.gpg"
echo "published $channel"
