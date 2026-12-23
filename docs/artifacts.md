# Unit artifacts: `pack` and a deployment from an artifact

## What it is

- **An artifact is one repository's release, built once and carried to another machine whole.** It is the
  release tree a deployment prepares (`docs/deploy.md`, 「The releases」) with only what the release runs on,
  packed into one file with a manifest and a signature. A machine that installs it compiles nothing,
  installs no package of a language's own and reads no checkout: every binary, every built console, every
  placed tool and every prompt the repository's deploy steps read stands in it already.
- **It is how a person's machine gets BMO.** The release builder packs each unit of the set at a release
  tag or at the head of main; the person's machine fetches the artifacts from the package host and deploys
  each from its file (「A deployment from an artifact」). The source road, a checkout deployed by its
  commit, stays the road of a machine that develops the set.
- **What a repository's release needs is that repository's own to declare** (「The declaration」); the testbed
  knows no unit by name.

## The words

```
bmo-testbed pack [--commit <sha>] [--out <dir>] [--key <file>]
bmo-testbed pack --sign <manifest> --key <file>
bmo-testbed deploy --artifact <file> [--message <why>] [--dry-run]
```

- **`pack`** builds the repository at the commit, `HEAD` where none is named, into a release as a
  deployment would, with the release builder's floor (「The floor」), keeps what the declaration says the
  release runs on, and writes `<name>-<version>-<arch>.tar.zst` and its manifest `<name>-<version>-<arch>.json`
  under `--out`, the current directory where none is named. `--key` names the signing key's file, read as
  the policy's signer reads it; without one the manifest carries no signature, which a deployment from an
  artifact refuses unless the machine's settings allow unsigned artifacts.
- **`pack --sign`** signs an artifact already packed in place: its archive's digest read again against the
  manifest, and the manifest written back with the signature, as a channel's publish signs what was packed unsigned.
- **`deploy --artifact`** puts the release an artifact holds live, as 「A deployment from an artifact」 states.

## The declaration

A repository's `testbed.toml` names what its release runs on in an `[artifact]` table:

| Key | Type | Meaning |
|---|---|---|
| `keep` | list of globs | The paths of the release, from its root, an artifact keeps besides the ones every artifact keeps |
| `drop` | list of globs | Paths under a kept one that the artifact leaves out, such as a folder of packages a built console no longer reads |
| `runtimes` | list of strings | The runtimes the release runs on beside its own binaries, each one the policy names (`bun`), packed into the artifact's `runtime/` folder |

- **Every artifact keeps** `bin/`, `deploy/`, `runtime/`, `tools/`, `policy/`, `lang/`, `migrations/`, `testbed.toml`,
  `install.toml` and the `LICENSE`, each where it stands.
- **A repository with no `[artifact]` table packs nothing:** `pack` refuses it, naming the table, so a unit
  is only offered as an artifact once its repository has said what its release runs on.
- **Everything a deploy step builds moves to a build step.** A deploy step runs on the person's machine, so a
  repository whose deploy steps compile, install a language's packages or read a checkout outside the
  release declares that work as a `[[build.step]]` writing into the release instead, and `pack` refuses a
  declaration whose deploy step names `cargo`, `bun install`, `npm` or `git` (「What it refuses」).

## The floor

- **An artifact runs on every machine at or above the policy's floor:** Linux on the architecture it names,
  with the GNU C library at the policy's version or above, `2.35` (Ubuntu 22.04). `pack` builds Rust for that
  floor with `cargo zigbuild --target <arch>-unknown-linux-gnu.<floor>`, holding the lock with its path packages
  brought to their manifests as a release build does (`docs/deploy.md`, 「The Cargo build directory」), and reads
  every ELF file it keeps before it writes the artifact: one that asks for a newer symbol version of the C library
  refuses the pack, naming the file and the version.
- **A runtime the release names is packed at the policy's version,** its binary fetched from its own release
  and checked against the checksum the policy holds, so every artifact of a set carries the same one.

## The manifest

One JSON object beside the artifact:

| Member | Meaning |
|---|---|
| `name` | The repository's name |
| `version` | The deployed version the commit names (`docs/deploy.md`, 「The deployed version」) |
| `commit` | The commit it was built from |
| `arch` | `x86_64` or `aarch64` |
| `glibc` | The highest symbol version of the C library any kept file asks for |
| `sha256` | The artifact file's digest |
| `signature` | The digest signed by the set's signing key, base64; absent where the pack was not signed |

## A deployment from an artifact

- **It is a deployment as the source road's is from the release onward** (`docs/deploy.md`, 「What the deploy
  run does, in order」): the data root and backup checks, the deployment line, the backup, then the release
  laid, the steps before the flip, the flip, the restart, the wait for the services to stay up and the steps
  after it, with the same record, events and rollback.
- **It leaves out what a release from source needs:** no fetch and no commit picked from a checkout, no gate,
  no build tree and no build; the release is the artifact unpacked under `deploy-releases/<commit's first
  twelve>`, its declaration read from the `testbed.toml` it carries.
- **It checks the artifact first:** the digest against the manifest, the signature against the set's public
  key the policy names, and the floor against this machine's C library, refusing any that does not hold,
  with nothing changed.
- **A unit the release no longer carries is taken away:** a unit link into the deploy tree whose file the new release
  leaves out, as a person's machine leaves out the build directory's prune, is stopped, disabled and removed, so no
  link is left dangling.
- **The runtimes it carries stand first on its steps' `PATH`,** so a step or a service that runs `bun` runs the
  one the artifact carries.

## What it refuses

- `pack` refuses a repository with no `[artifact]` table, a deploy step that builds (「The declaration」), a
  kept file above the floor, and a build that fails.
- `deploy --artifact` refuses a digest that does not match, a missing or wrong signature, a floor above this
  machine's, and an artifact of a repository other than the deploy root's.

## The channel

- **A channel is one folder of the package host,** `units/<channel>/` under `https://pkg.ahas.io`, `stable` holding
  the newest release and `nightly` the newest head of every main branch. It holds every artifact with its manifest,
  each manifest again as `<name>.json` under the name the presets file gives its repository, and the presets file
  itself, so `install --from <channel>` (`docs/install.md`) finds a preset and each of its repositories by name.
- **`packaging/publish.sh` lays a channel,** from a folder of packed artifacts, the presets file and the `bmo`
  package, into the host's folder, and the package into the APT repository's suite of the channel's name,
  `apt/dists/<channel>/`, its index signed with the set's APT key, whose public half stands at `apt/bmo.gpg`.
- **A `nightly` publishing removes old nightlies,** unit builds and `bmo` packages alike, once they have lain on the
  host longer than the days the policy keeps them. It always keeps each build a `<name>.json` names, or named
  just before the publishing, the highest package before and after it, and the package it lays. Releases and betas
  stay. Removal comes after the index is signed, so a publishing that fails removes nothing.
- **The `stable` suite lists no nightly package,** though both suites share one pool, and a `stable` publishing
  removes nothing.
- **`packaging/nightly.sh` lays the `nightly` channel whole:** every repository of the set's presets file whose
  declaration holds an `[artifact]` table, its checkout in the set's folder or, kept outside it, among the ones
  `BMO_TESTBED_SET_WITH` names, found by its remote, is packed at its main branch's head, read from its remote,
  and signed;
  the `bmo` package is built from the testbed's artifact; and `publish.sh` lays them into the host's folder. A
  repository whose head has no passed run of its whole suite (`passed --commit`, 「The nightly round」 in
  `docs/suite.md`) is left at the artifact the channel already holds, so the channel only moves to a head its
  suite passed on; `--ungated` packs every head as it stands, for a channel laid by hand, and repository names after it pack those alone. A repository whose
  pack fails is left the same way and named, and the run goes on. The repositories it could not pack, for a failed
  pack or a missing checkout, fetch or main branch, are told in one `nightly-packs-failed` event before anything is
  published (`docs/boundary.md`, 「Events」).
- **One publishing runs at a time:** `nightly.sh` waits for the one holding the lock, then publishes nothing where
  `testbed/nightly-laid` under the data root holds today's date in Seoul, as `YYYYMMDD`.
- **It runs each morning, after the nightly round,** through `bmo-nightly-publish.timer`, which every deployment of
  this repository links and starts on the machine that builds the set; an artifact leaves both units out, since a
  person's machine publishes nothing. Its settings stand in the machine's testbed environment file:
  `BMO_TESTBED_SET`, the index whose `presets.toml` and checkouts it reads; `BMO_PACKAGE_HOST_DIR`, the host's
  folder; `BMO_PACKAGE_GPG_KEY`, the APT key's id in the keyring `env/pkg-gnupg` under the data root; and
  `BMO_PACKAGE_MAINTAINER`, the package's maintainer. The artifacts are signed with `env/artifact-signing.key`.
  Where any setting is missing it says which and publishes nothing.

## The package

- **`bmo` is the one package a person installs:** `packaging/build-deb.sh` builds it from the testbed's artifact.
  It holds the testbed's binary as `/usr/lib/bmo/bmo-testbed`, the `bmo` command at `/usr/bin/bmo` and the guided
  install, and depends on every system package the set runs on, PostgreSQL, Redis, ffmpeg and Python 3.11 among
  them, so nothing else is installed by hand.
- **`bmo upgrade` moves the install to its channel's newest,** `--nightly` to the nightly channel's, each step said as
  the guided install says it, a check or a cross and the next thing to do. The testbed moves first, deployed by the
  binary its new artifact carries, since an older testbed cannot read a declaration a newer one writes; an upgrade
  that meets a declaration its testbed cannot read stops there, naming it, rather than leaving that repository behind.
  A testbed the install holds (`docs/install.md`, 「Holding a repository」) is not moved first, and the upgrade runs
  through it.
- **`bmo install` before BMO stands is the guided install;** once the account holds BMO, `/usr/bin/bmo` hands every
  word to the account's own `bmo`, which the install links into `~/.local/bin`, and the testbed's `install` named
  with no mode, `--preset`, `--add`, `--status`, `--set`, `--rotate`, `--hold` or `--unhold`, hands itself to the package's guided install where one
  stands, so `bmo install` stays the guided install either way.

## The guided install

- **It is for a person, and asks only what a person has:** the preset, basic, all-in-one or custom (basic and the
  extensions named), all-in-one offered only once the channel carries an artifact of every unit it names, the chat service for the basic one, the console, Telegram or Discord, and each value the
  install verb waits for, a secret asked without being shown. It speaks Korean where the locale is Korean and
  English otherwise.
- **Over an install that stands it asks no preset:** where the data root holds `install/preset.json`, it goes on with
  the preset and the choices named there, and the install keeps the repositories added and held, so running it
  again, or running it on a machine first installed from source checkouts, changes no preset. The extensions picked
  on the first run are kept in `install/extras` under the data root until each is added, so a run that stopped at a
  value adds them once it is run again.
- **It asks for sudo once, for what only root makes:** the account's PostgreSQL role that may make databases, and
  lingering, so the account's services run while nobody is logged in.
- **It brings Redis to 6.2 or later,** whose commands the console's sessions are written with: a machine whose Redis
  is older, as Ubuntu 22.04's 6.0 is, gets Redis's own package from its APT repository in its place.
- **It runs the install verb from the channel until it ends,** each step shown as it is done, the run started again
  after each value is given, then adds each extension the same way. `--nightly` takes the nightly channel.
- **It signs Claude Code in where the first agent needs it:** where the run stops at the check that the first chat
  agent's road answers, it opens Claude Code on the person's terminal to sign in, and runs on once it is left.

## Extensions

- **An extension is any repository of the channel's presets file the install does not hold yet,** added after
  the install from the same channel: `bmo extension list` lists every one the channel carries an artifact of, the installed marked, and
  `bmo extension add <name>…` adds each as `install --add` does, each value it waits for asked as the guided
  install asks it. The channel the guided install took is kept as `install/channel` under the data root, so an
  extension comes from the same channel. No extension asks for sudo, so an agent adds one as a person does.
