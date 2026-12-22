#!/bin/sh
# One channel published to the package host's folder (docs/artifacts.md, 「The channel」): every artifact with its
# manifest, the manifest copied as `<preset name>.json` from the presets file's repository list, the presets file
# itself, and the `bmo` package into the APT repository's suite of the channel's name, its index signed. Once all of
# that stands, a publishing of `nightly` removes the nightly builds and `bmo` packages older than the policy keeps
# them. The `stable` index lists no nightly package.
# Usage: publish.sh <channel: stable|nightly> <artifacts dir> <presets.toml> <bmo .deb> <host folder> <gpg home> <key id>
set -eu

channel="$1"; artifacts="$2"; presets="$3"; deb="$4"; host="$5"; gnupg="$6"; key="$7"
units="$host/units/$channel"
apt="$host/apt"
policy="$(cd "$(dirname "$0")/../policy" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "${work:?}"' EXIT

mkdir -p "$units" "$apt/pool/main" "$apt/dists/$channel/main/binary-amd64" "$work/index/pool/main"
cp "$presets" "$units/presets.toml"

# Each repository of the presets file by its folder's last name, the name its declaration gives its artifact. For
# `nightly`, the builds to remove are listed too: a build some `<name>.json` named before this publishing or names
# after it is kept, so an install that has just read the old name still finds its file. The packages the index is
# to list are linked under `index/`; the highest version before this publishing and after it is never removed.
python3 -I - "$presets" "$artifacts" "$units" "$channel" "$policy" "$work" "$apt/pool/main" "$deb" <<'PYTHON'
import functools, json, pathlib, re, shutil, subprocess, sys, time, tomllib
presets, artifacts, units = sys.argv[1], pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
channel, policy, work = sys.argv[4], pathlib.Path(sys.argv[5]), pathlib.Path(sys.argv[6])
pool, deb = pathlib.Path(sys.argv[7]), pathlib.Path(sys.argv[8])
names = {entry["name"] for entry in tomllib.loads(pathlib.Path(presets).read_text())["repository"]}

# The archives the channel's pointers name: a pointer is a JSON file naming another archive than its own.
def fetched(strict):
    files = set()
    for path in units.glob("*.json"):
        try:
            file = json.loads(path.read_text())["file"]
            if file != path.name.removesuffix(".json") + ".tar.zst":
                files.add(file)
        except (ValueError, KeyError, TypeError) as why:
            if strict:
                sys.exit(f"publish: {path} does not read, so no old build is removed: {why!r}")
    return files

kept = fetched(False) if channel == "nightly" else set()
for manifest in sorted(artifacts.glob("*-x86_64.json")):
    read = json.loads(manifest.read_text())
    shutil.copy(manifest, units / manifest.name)
    shutil.copy(artifacts / read["file"], units / read["file"])
    for name in (read["name"], f"bmo-{read['name']}"):
        if name in names:
            shutil.copy(manifest, units / f"{name}.json")

word = tomllib.loads((policy / "versions.toml").read_text())["nightly"]
days = tomllib.loads((policy / "artifacts.toml").read_text())["channel"]["nightly_kept_days"]
nightly = re.compile("-" + re.escape(word) + r"\.\d{8}(?!\d)")
before = time.time() - days * 86400

if channel == "nightly":
    kept |= fetched(True)
    # A build's age is the newer of its two files' times on the host, when they were laid there.
    builds = {}
    for path in units.iterdir():
        for suffix in (".tar.zst", ".json"):
            if path.name.endswith(suffix) and nightly.search(path.name):
                stem = path.name.removesuffix(suffix)
                builds[stem] = max(builds.get(stem, 0), path.stat().st_mtime)
    (work / "units").write_text("".join(
        f"{stem}\n" for stem, laid in sorted(builds.items()) if laid < before and f"{stem}.tar.zst" not in kept))

# Versions are ordered as apt orders them.
def order(one, other):
    for relation, sign in (("gt", 1), ("lt", -1)):
        versions = [name.removeprefix("bmo_").removesuffix("_amd64.deb") for name in (one, other)]
        code = subprocess.run(["dpkg", "--compare-versions", versions[0], relation, versions[1]]).returncode
        if code == 0:
            return sign
        if code != 1:
            sys.exit(f"publish: dpkg could not compare {one} with {other}")
    return 0

def highest(packages):
    return {max(packages, key=functools.cmp_to_key(order))} if packages else set()

held = {path.name for path in pool.glob("bmo_*_amd64.deb")}
keep = highest(held) | highest(held | {deb.name}) | {deb.name}
removed = set()
if channel == "nightly":
    removed = {name for name in held - keep if nightly.search(name) and (pool / name).stat().st_mtime < before}
(work / "debs").write_text("".join(f"{name}\n" for name in sorted(removed)))

for name in {path.name for path in pool.glob("*.deb")} | {deb.name}:
    if name in removed or (channel != "nightly" and nightly.search(name)):
        continue
    (work / "index/pool/main" / name).symlink_to((pool / name).resolve())
PYTHON

cp "$deb" "$apt/pool/main/"
(cd "$work/index" && apt-ftparchive packages pool/main) > "$apt/dists/$channel/main/binary-amd64/Packages"
(cd "$apt" && gzip -kf "dists/$channel/main/binary-amd64/Packages" \
  && apt-ftparchive -o "APT::FTPArchive::Release::Suite=$channel" -o "APT::FTPArchive::Release::Codename=$channel" \
    -o "APT::FTPArchive::Release::Components=main" -o "APT::FTPArchive::Release::Architectures=amd64" \
    release "dists/$channel" > "dists/$channel/Release")
GNUPGHOME="$gnupg" gpg --batch --yes --local-user "$key" --clearsign -o "$apt/dists/$channel/InRelease" "$apt/dists/$channel/Release"
GNUPGHOME="$gnupg" gpg --batch --yes --export "$key" > "$apt/bmo.gpg"
# Only here, past everything that can fail: a publishing that failed removes nothing.
if [ "$channel" = nightly ]; then
  removed=0
  while read -r stem; do
    rm -f "${units:?}/${stem:?}.json" "${units:?}/${stem:?}.tar.zst"
    removed=$((removed + 1))
  done < "$work/units"
  echo "removed $removed old nightly builds"
  removed=0
  while read -r name; do
    rm -f "${apt:?}/pool/main/${name:?}"
    removed=$((removed + 1))
  done < "$work/debs"
  echo "removed $removed old nightly packages"
fi
echo "published $channel"
