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
bmo-testbed pack [--commit <sha>] [--out <dir>]
bmo-testbed deploy --artifact <file> [--message <why>] [--dry-run]
bmo-testbed deploy --artifact <file> --verify
bmo-testbed deploy --artifact <file> --owed
```

- **`pack`** builds the repository at the commit, `HEAD` where none is named, into a release as a
  deployment would, with the release builder's floor (「The floor」), keeps what the declaration says the
  release runs on, and writes `<name>-<version>-<arch>.tar.zst` and its manifest `<name>-<version>-<arch>.json`
  under `--out`, the current directory where none is named. The manifest it writes carries no signature, which
  a deployment from an artifact refuses unless the machine's settings allow unsigned artifacts.
- **`deploy --artifact`** puts the release an artifact holds live, as 「A deployment from an artifact」 states.
- **`deploy --artifact --owed`** runs the steps the repository's live release still owes after its health
  (「What a deployment still owes」); the file says which repository is meant.
- **`deploy --artifact --verify`** checks the artifact as that deployment would before it lays anything, and changes
  nothing. It reads no declaration the artifact carries, so an older testbed can check a newer release.

## The declaration

A repository's `testbed.toml` names what its release runs on in an `[artifact]` table:

| Key | Type | Meaning |
|---|---|---|
| `keep` | list of globs | The paths of the release, from its root, an artifact keeps besides the ones every artifact keeps |
| `drop` | list of globs | Paths under a kept one that the artifact leaves out, such as a folder of packages a built console no longer reads |
| `runtimes` | list of strings | The runtimes the release runs on beside its own binaries, each one the policy names (`bun`), packed into the artifact's `runtime/` folder |

- **Every artifact keeps** `bin/`, `deploy/`, `runtime/`, `tools/`, `policy/`, `lang/`, `migrations/`, `testbed.toml`,
  `install.toml`, `bmo-extension.toml`, `relations.toml` and the `LICENSE`, each where it stands.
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
| `signature` | The digest signed by the set's signing key, base64; absent from what `pack` writes, added by whoever publishes the artifact |
| `signatures` | A list of further signatures of the digest, each by another signing key, base64; added as `signature` is, and may be absent |

## A deployment from an artifact

- **It is a deployment as the source road's is from the release onward** (`docs/deploy.md`, 「What the deploy
  run does, in order」): the data root and backup checks, the deploy root's turn, the backup, then the release
  laid, the steps before the flip, the flip, the restart, the wait for the services to stay up and the steps
  after it, with the same record and events. Where its health or a unit link fails, the release, the record and
  the units go back to what stood before; a failed step after the health goes back to nothing (「What a deployment
  still owes」).
- **It writes the settings files the release declares and the machine lacks** before its env links are laid,
  by the source road's rules (bmo-testbed's `docs/install.md`, 「A settings file that is absent」): one it cannot
  fill and the live release did not declare stops the run.
- **It waits for the deploy root's turn, not in the deployment line** (`docs/deploy.md`, 「The deployment
  line」): it has no gate and no build to take a seat for, and it holds the turn to its end.
- **It waits on the holds** before the steps before the flip and again after them (`docs/deploy.md`, 「A
  deployment that waits on a hold」).
- **It holds the restart turn,** taken after its deploy root's, from before the steps before the flip to its
  end, and runs a step after the health again where another service was restarting (`docs/deploy.md`, 「The
  restart turn」, 「A step that fails while another service restarts」).
- **It leaves out what a release from source needs:** no fetch and no commit picked from a checkout, no gate,
  no build tree and no build; the release is the artifact unpacked under `deploy-releases/<commit's first
  twelve>`, its declaration read from the `testbed.toml` it carries.
- **It checks the artifact first:** the digest against the manifest, the signatures (one of `signature` and
  `signatures` holding against one of the public keys the policy names is enough), and the floor against this
  machine's C library, refusing any that does not hold, with nothing changed.
- **A unit the release no longer carries is taken away:** a unit link into the deploy tree whose file the new release
  leaves out, as a person's machine leaves out the build directory's prune, is stopped, disabled and removed, so no
  link is left dangling.
- **The runtimes it carries stand first on its steps' `PATH`,** so a step or a service that runs `bun` runs the
  one the artifact carries.

## What a deployment still owes

- **A release is whole once it passed its health and every step after it.** Until then `deploy-owed.json` under the
  deploy root names the commit, whether the health passed and the steps not yet succeeded, written before the flip,
  and the deployment record names those steps as `owed`.
- **A step after the health that fails leaves the release live.** That step and the ones declared after it stay
  owed, since a step may stand on the one before it, and the deployment's last line names it, its last lines and
  the words that run it again.
- **A release whose health did not pass is not whole.** It goes back where an earlier release stands; a first
  release stays, unproven, and is deployed again.

## What it refuses

- `pack` refuses a repository with no `[artifact]` table, a deploy step that builds (「The declaration」), a
  runtime the policy does not carry, a kept file above the floor, and a build that fails.
- **A deploy step that builds and an unknown runtime are refused before a change merges:** the `artifact`
  quick check says the same sentences (`docs/checks.md`, 「The quick checks」).
- `deploy --artifact` refuses a digest that does not match, a missing or wrong signature, a floor above this
  machine's, and an artifact of a repository other than the deploy root's.

## The channel

- **A channel is one folder of the package host,** `units/<channel>/` under `https://pkg.ahas.io`, `stable` holding
  the newest release and `nightly` the day's build of the main branches. It holds every artifact with its manifest,
  each manifest again as `<name>.json` under the name the presets file gives its repository, and the presets file
  itself, so `install --from <channel>` (`docs/install.md`) finds a preset and each of its repositories by name.
- **The set's APT key signs the channel's package index,** its public half standing at `apt/bmo.gpg`; the `bmo`
  package stands in the APT repository's suite of the channel's name, `apt/dists/<channel>/`.

## The package

- **`bmo` is the one package a person installs,** made from the testbed's artifact. It holds the testbed's binary
  as `/usr/lib/bmo/bmo-testbed`, the `bmo` command at `/usr/bin/bmo` and the guided install, and depends on every
  system package the set runs on, PostgreSQL, Redis, ffmpeg and Python 3.11 among them, so nothing else is
  installed by hand.
- **`bmo upgrade` moves the install to its channel's newest,** `--nightly` to the nightly channel's, each step said as
  the guided install says it, a check or a cross and the next thing to do. The testbed moves first, deployed by the
  binary its new artifact carries, since an older testbed cannot read a declaration a newer one writes; an upgrade
  that meets a declaration its testbed cannot read stops there, naming it, rather than leaving that repository behind.
  A fetched testbed is unpacked and run only once the package's own testbed has checked its artifact
  (`deploy --artifact --verify`). A refused one is left unrun, the person is told to update the `bmo` package and
  run `/usr/bin/bmo upgrade`, and the upgrade goes on with the testbed standing.
  A testbed the install holds (`docs/install.md`, 「Holding a repository」) is not moved first, and the upgrade runs
  through it.
- **`bmo install` before BMO stands is the guided install;** once the account holds BMO, `/usr/bin/bmo` hands every
  word to the account's own `bmo`, which the install links into `~/.local/bin`, and the testbed's `install` named
  with no mode, `--preset`, `--add`, `--later`, `--status`, `--set`, `--rotate`, `--hold` or `--unhold`, hands itself to the package's guided install where one
  stands, so `bmo install` stays the guided install either way.

## The guided install

- **It is for a person, and asks only what a person has:** the preset, basic, all-in-one or custom (basic and the
  extensions named), all-in-one offered only once the channel carries an artifact of every unit it names, the chat
  service for the basic one, the console, Telegram or Discord, and each value the install verb waits for, a secret
  asked without being shown. It speaks Korean where the locale is Korean and English otherwise.
- **A choice is read from standard input, a value only from a terminal.** Where the input ends, or there is no
  terminal for a value, it says what it waits for, with each value's `--set` command, and exits 3. An empty or
  refused value is asked again on the spot with its rule; Enter leaves for later a repository that may be.
- **It hands the verb's own words on:** `bmo install --set`, `--later` and the rest reach the verb with the
  channel, before `bmo` stands for the account.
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
- **It signs nothing in and makes no supervisor:** a step that fails ends it, naming the step and the command to
  run again. Its end lists what rests or was left for later, each with the command that turns it on, and once the install stands it tells the
  person to open the console, sign in and make their first supervisor, where a model provider is connected too.

## Extensions

- **An extension is any repository of the channel's presets file the install does not hold yet,** added after
  the install from the same channel: `bmo extension list` lists every one the channel carries an artifact of, the installed marked, and
  `bmo extension add <name>…` adds each as `install --add` does, each value it waits for asked as the guided
  install asks it. The testbed serves the `extension` noun by handing its words to the guided install, so the
  account's own `bmo` adds extensions too. The channel the guided install took is kept as `install/channel` under the data root, so an
  extension comes from the same channel. No extension asks for sudo, so an agent adds one as a person does.
