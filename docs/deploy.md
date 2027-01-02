# Deployment: a repository's releases on the machine it runs on

## What it is

- **The `deploy` verb puts one commit of a repository live** on the machine it runs on, as a release
  beside the one serving, flipped onto in one rename, with its declared services restarted and
  watched, and rolled back where they do not come up. What the repository builds, which services it
  runs and how its health is read are its declaration's (`docs/declaration.md`).
- **A commit is deployed by its own declaration.** The `testbed.toml` the commit carries, read from the
  commit itself and never from the checkout's work tree, is the one its deployment runs by: whether the
  gate runs, the setup of the tree the gate reads and the gate's static check and suite on this machine,
  the release's env links, the build, the deploy steps, the units it marks, the backup it takes
  and its directory, the health, the console probe and whether the backup upload starts. A commit
  that changes its own steps is therefore judged and built by the steps it changes them to. A commit
  carrying none runs by every default. The checkout's own declaration answers only what the deployment
  needs before it has picked a commit, and what reads the checkout as it stands: the repository's name,
  where the deployment stands (its deploy root, with the deploy tree, the record, the log and the
  progress under it, and its data root), the event hook, and the consumers a major change runs the
  suites of. A commit whose declaration does not read, names the repository otherwise, places the
  deploy root, the deploy tree or the data root elsewhere, or deploys nothing is refused with nothing
  changed; such a commit is deployed from a checkout brought to it.
- **The hosted deploy tool** puts a commit live for a session the verb refuses, puts every
  repository's waiting main branch live in one call, cancels a waiting deployment and reads the deploy
  history, through the tool host (「The hosted deploy tool」).
- **`deploy remove`** takes a repository's deployment off the machine again (「Taking a repository off:
  `deploy remove`」).
- **The `backups` verb** sends the backups deployments took to remote storage and keeps them rotated.
  A machine's runtime data apart from any deployment is the data backup's (`docs/backup.md`).
- **One repository, one deploy tree.** Every place below is the declaration's, relative to the
  repository's declared deploy root.

## The places

| Name | What it is |
|---|---|
| Deploy tree | A symbolic link to the live release: the one stable path every unit, every link and every caller names, moved from one release to the next by a single rename |
| Releases | `deploy-releases/` beside the link, one release per deployed commit, named by its first twelve hex digits |
| Build tree | A detached worktree moved to each commit inside `deploy-expand` beside the link, at the source checkout's own absolute path below that folder, where the gate run on this machine and the release build run, its target directory kept warm between deployments until the prune takes it (「The releases」) |
| Committed trees | `deploy-trees/` beside the link, one detached worktree for each repository holding a tree outside the repository its build reads by a path, moved to the head of that repository's main branch, which the release and the build tree read such a tree from (「The releases」) |
| Data root | The repository's runtime data, inside no checkout and inside no release |
| Deployment record | `deployed.json` under the deploy root, naming the repository it is, the commit that runs, its subject, the reason it was deployed, its deployed version (「The deployed version」), when it was laid down and the backup behind it |
| Deployment log | `deployed.log` under the deploy root, one line per deployment |
| Progress record | `deploy-progress.json` under the deploy root, where a run stands while it runs |
| Run lock | `deploy-run.lock` under the deploy root, the deploy root's turn, which the deployment under way holds to its end (「The deployment line」) |
| Backup directory | `<deploy root>/backups` unless the declaration names another, where the deployment's backup is written, readable by the user alone, inside neither the data root nor a git work tree |

- **The data root is never inside a git work tree.** A deployment finding it there does not start.
- **A deployment's own files stand under its deploy root, never in its data root.** The data root
  holds the repository's runtime data alone, so several repositories may declare the same data root
  without one deployment writing over another's record or log.
- **Every place but the deploy tree can be moved** by the variables `docs/boundary.md` lists. The
  deploy tree is the declaration's alone: every process a release starts carries `BMO_DEPLOY_DIR`
  naming its own release, so a deployment started from any of them would otherwise aim at that
  release's repository rather than its own.

## The releases

- **A release is a detached git worktree of the repository at its commit,** its submodules brought to the
  commits it pins, then the declared env links laid. Its `bin/` holds the binaries built for that commit, and
  its `bin/built-from` names that same commit.
- **A release holds no test setup.** The `[test].setup` steps do not run in it; the packages it reads at run
  time are installed into it by a build step (`docs/declaration.md`, 「`[[build.step]]`」). A release made
  again for a commit whose build steps install none therefore lacks them, while one that already stands whole
  is taken back as it is.
- **A release is whole once its build ended.** `bin/built-from` is written last, after every declared
  build step has placed what it places and the binaries are in, so a release whose worktree stands at its
  commit and whose `bin/built-from` names that commit is whole; one stopped before that point lacks the
  mark or names another commit.
- **A deployment makes its release afresh every time.** It prepares a release only for a commit the
  deployment record does not name, since a commit the record names is already live and lays nothing
  down. A release standing under that commit's name was left by a run that never went live, or one
  stopped before its record, or went live once and was left behind; the deployment takes it away and
  builds the release again, so the declared build steps run again. Only going back takes a standing
  release as it stands, and only a whole one (「Going back: `deploy rollback`」).
- **A deployment builds committed trees only.** The repository is read at the commit deployed, and
  every tree it names outside itself at the head of the main branch its own repository declares
  (`check.main`), read as `docs/declaration.md`, 「The main branch's head」, says, the remote asked
  first, so a checkout working on another branch with its own main branch left behind lays main as
  the remote holds it; never a checkout's working tree. A checkout is where a job edits, and the base libraries' and the sibling
  repositories' checkouts are shared by every repository built on them: a build reading a working
  tree compiles whatever another job has half written there, fails for a reason that is not in the
  repository it deploys, or puts that unfinished work live. The gate run on this machine, the release
  and the build tree all read these committed trees, and so does the bench on a placed machine
  (「Where a deployment runs」).
- **Once it has picked its commit, a deployment reads its repository through the repository's primary
  checkout:** the main worktree of the git directory the checkout it was asked from shares, said on a
  line naming it where it is another. A job's checkout is a linked worktree, removed once its work is
  merged, which is often while the deployment asked from it still waits for its deploy root's turn or
  the line, or runs its gate. Picking the commit reads the checkout it was asked from, its `HEAD` and
  its open changes among them, before any wait (「What the deploy run does, in order」, step 2). Every
  later step runs in the primary checkout: the build tree and the committed trees, the release, the
  prunes, the service manager, the backup and its upload, and the deployment's own process moves into it
  inside its unit, so nothing it starts inherits a directory that may go. Where git names no main worktree that stands,
  as for a bare repository, the deployment goes on from the checkout it was asked from.
- **The trees the workspace names by a path outside the repository — the base libraries and the
  sibling repositories' crates a release build reads — are laid where each manifest names them, as
  links into the committed trees, and so is every tree those trees name in turn.** A tree so named is
  built as a dependency and reads its own path dependencies, a sibling's crate reaching a third
  repository's crate by a path: the list follows the package standing in each named tree to the paths
  its manifest names, its dev-dependencies left out since Cargo reads none of a dependency's, until no
  new tree turns up, and every tree on it is laid as the first ones are. A worktree of the repository
  alone carries nothing beside it, so the release and the build tree read such a tree through a link
  laid where the path points. A tree that is a member of another Cargo workspace — one Cargo, asked from the
  checkout's copy of it, places under a workspace root above it — reads its inherited fields from
  that root, so the link is laid at the root instead, and the named path resolves through it; every
  tree named inside one workspace shares that one link. A standalone package is linked by itself.
- **The build tree stands at its checkout's own path, mirrored inside `deploy-expand`,** and every link
  laid for it stands inside that folder at its tree's own path, so each path a manifest names resolves
  there as it does beside the checkout. Cargo reads a path as written, never through the links it
  crosses: a tree named by a manifest of the workspace and again by a manifest of a tree laid for it is
  one path only where every tree stands at its own place, and two paths to one package are two packages
  of one name, which no lock can hold. A link laid beside a tree whose surroundings are not the
  checkout's would put a tree's own path dependencies at a place the checkout's layout never names, and
  links beside the deploy root would be shared with every other repository deployed beside it. A folder
  `deploy-expand` that is itself a worktree is taken away, through the repository it belongs to, before
  the build tree is made inside it.
- **The releases folder is reached from beside the build tree as it is from beside the deploy tree.** A
  declared step that places files into its release names the releases folder by its place beside the
  repository's top level, the build tree's parent joined to the releases folder's own name. So each time
  the build tree is put at its commit, once the trees laid for it stand, a link of that name is laid in
  the build tree's parent onto the deploy root's releases folder, which is made where it does not stand
  yet. A link already onto it is left as it is, and a link pointing elsewhere outside the committed trees
  is moved onto it. A folder standing there that holds nothing but folders named as releases are, which a
  step that wrote through that place before the link stood leaves, is taken away through the guarded
  removal and the link laid in its place. A tree laid there for the workspace, a link into the committed
  trees, or anything else standing there stops the deployment before anything is built, the line naming
  the place, since the step would write into it instead of the release.
- **A release lays the trees its own manifests name, and no further.** A release builds nothing: its
  binaries are built in the build tree and placed into it, so no Cargo workspace is resolved in it, and
  the trees those trees name in turn are laid in the build tree alone, where the build resolves them.
- **The list of trees is read off Cargo's word from the workspace at the commit deployed,** never from a
  checkout's working tree, which may stand at another commit, behind main among them, and miss a path
  dependency the commit adds. A worktree reads no manifest until the trees its manifests name stand
  where they point, so the list is read from a detached worktree of the commit made beside the primary
  checkout for the reading and taken away once it is read, named after the checkout's folder and the
  commit behind a leading dot, a leftover of a reading cut off taken away first: there, the paths the
  commit's manifests name reach what they reach from the checkout. The reading holds the commit's own
  files, its submodules left out, since a workspace's members stand in the repository itself, and a
  commit with no Cargo manifest at its root is read for nothing. The trees those trees name in turn, and where each one's
  link goes, are read from the trees beside the checkout. A tree that is no worktree of the checkout's
  repository names no commit of it, and is read from the checkout as it stands. What a link reaches is
  the committed tree alone. Where a link is to be laid, a link already on its committed tree is left as
  it is, a link pointing elsewhere, onto a checkout's working tree among them, is
  moved onto it, and a folder holding nothing but folders and links, as an earlier laying leaves, is
  replaced; any other tree standing there is left as it is.
- **The committed trees stand in `deploy-trees/`,** one detached worktree for each repository holding
  a tree on that list, named after that repository's folder with a short digest of its path, a
  tree inside the repository reached at its own path within the worktree. Each is put at its
  repository's main head the way the build tree is put at the commit (below): made where it is not
  there yet, moved by a checkout where it is, every path the head moved stamped, its submodules brought
  to their pins, and made again where it stands as a worktree of another repository. A tree the
  checkout does not carry, a tree no git repository holds, one whose repository holds the checkout
  itself, and one whose repository's main branch does not stand refuse the deployment before anything
  is built, the line naming the tree and why. Each laying reads the main head at that moment, so a
  dependency merged while a deployment runs reaches its build at its new committed head, never at its
  working tree.
- **A release is finished before anything serves from it.** Prepared and built while the live release
  goes on serving; the deploy tree's link is then moved onto it by a new link written beside the old
  one and renamed over it, so every reader sees one release or the other and never a tree half moved.
- **The build tree is stamped where its commit moved.** A build reads a source by its modification
  time against what it built before, and the build tree is kept warm between deployments. Every path
  the new commit changed is therefore stamped with the moment the tree is put at it, so a build the
  commit moves is a build that runs; a path the commit removed is none to stamp.
- **The build tree holds the commit it is moved to and nothing the commit before left.** Where the tree
  is moved from another commit, every file the new commit does not track, untracked and ignored alike, is
  taken away once it stands at the commit, all but its target directory, which stays warm. A package an
  earlier commit's setup installed, a tree its steps vendored, or a file a removed step wrote therefore
  never reaches the gate of the next commit, which judges exactly what that commit holds. A run that starts
  on the tree, the gate on this machine, finds the same taken away even where the tree already stands at
  the commit, so nothing a failed run at that commit wrote reaches it. Put again within that run, at the
  commit it already stands on, the tree keeps what the run's own setup laid there, so the build after the
  gate reads the tree the gate set up. A committed tree outside the repository is put at its
  main head the same way.
- **The build tree's target directory lasts three days past the last deployment.** The prune (「The Cargo
  build directory」) removes it once the deployment record was written more than three days ago and no
  deployment of the deploy root is running: the progress record holds no run without an ending whose
  process is alive. The next deployment builds its release from nothing. A deploy root holding no record
  that reads keeps its build tree's target directory, and the build tree itself always stays.
- **The build tree's target directory carries the release build's mark,** a file the deployment writes into
  it before its build stage begins, every time and whether or not the commit holds a Cargo workspace. The
  build tree is a checkout the gate builds in like any other, and the release build's target directory
  stands inside it, apart from the build root, so without the mark it would read as a stray `target/` a
  build typed outside the Cargo verb left (「The Cargo build directory」). Between the release build's end
  and the binaries' placement no Cargo process works in the build tree, the declared `[build]` steps
  running there instead, so only the mark keeps that window: from the start of the build until the
  binaries are placed, and past it until the span above, no rule of the prune takes the target directory.
  A binary that is gone all the same when it is placed fails the deployment with every service untouched,
  the line naming the file it looked for.
- **A build tree made from a checkout that is no longer the deployment's source is discarded and made
  again.** The tree belongs to the deployment's source only while the common git directory it names is
  that source's. A tree naming another checkout, or one whose git directory cannot be read, is removed
  through the repository it belongs to, and a new worktree is made from the source at the commit. A
  source whose own git directory cannot be read says nothing about whose tree it is: the build tree is
  left as it stands, and the deployment stops at its gate, naming the source.
- **A binary is placed into a release once.** A binary whose bytes equal the previous release's is
  hard-linked to that file; a binary that differs is copied in. What differs is what the deployment
  restarts (「The unit links」).
- **A `git worktree` command runs under the repository's worktrees lock,** an exclusive `flock` of
  `bmo-worktrees.lock` in the common git directory, taken for the one command and let go, so that no
  removal or prune takes a registration another command has just made. Another program takes turns
  with the testbed by locking the same file. Where git names no common directory or
  the lock cannot be taken, the command runs without it.
- **A process stays on the release it started from.** Its executable and working directory resolve to
  the release's real path, so a flip changes what the next start runs and nothing a running process
  reads. A process hands the release it reads on to what it starts, through `BMO_DEPLOY_DIR`.
- **Retention:** each deployment prunes the releases twice, before it prepares its own and once it is
  live. A prune keeps the live release, the one before it, the one the deployment itself runs from,
  the one it lays down, the one every deployment of the deploy root still under way lays down and every
  release a live process stands in, and takes every other away through the guarded removal and then
  `git worktree prune`.
  - **A deployment is under way** where the progress record holds its run without an ending, or the
    testbed's record holds it for the repository without an end, and its process lives. Its release is
    the one its commit names. The deploy root's turn keeps a second deployment from starting beside it,
    and the prune keeps its release all the same.
  - **A testbed's record that cannot be read prunes no release,** said on a line as a warning, as
    where the live processes cannot be read.
  - **A process stands in a release** where its working directory or executable lies inside it, or its
    `BMO_DEPLOY_DIR` names it, as `/proc` says of every process of the account.
  - **More than twelve releases left standing** after a prune sends a `releases-pinned` event naming,
    for each release kept only because a process stands in it, the processes that do.
- **A release is never cleaned.** Its untracked files belong to the runtime. A release goes only whole.

## A deploy tree that is still a directory

- **The deployment's first step adopts it,** before the backup: a deploy tree that is a real directory
  rather than a link is taken into the release layout once.
  1. A release is prepared at the commit the directory stands on, the `[test].setup` steps run in it since no
     build step will, and the directory's `bin/` is hard-linked into it, so the binaries running now and the
     release's are the same files.
  2. The directory and a link onto the release are exchanged in one rename (`renameat2` with
     `RENAME_EXCHANGE`), so there is no instant without a deploy tree.
  3. The directory becomes a retired tree, `deploy.retired-<time>` beside the link, and
     `git worktree repair` points the repository's record of that worktree at it.
- **A run cut off on the way is finished by the next.**
- **The retired tree stays until nothing stands in it,** and the first deployment that finds no process
  in it removes it.
- **A deploy tree that cannot be adopted,** a directory that is not a git worktree at a commit, or a
  file in its place, is refused before the backup.

## The env files

- **Secrets are never kept in two copies.** Each declared env link is a symbolic link in the release to
  a file under the data root, so the deployment's backup carries them along.
- **A missing env file refuses the deployment.**

## The unit links

- **The installed user units the repository's services run through are symbolic links into the deploy
  tree,** under `~/.config/systemd/user/` or `$XDG_CONFIG_HOME/systemd/user/`, naming the stable path
  and never a release, so the flip moves every unit with it and a rollback's flip moves them back.
- **A unit the deployment keeps installed says so itself,** by one line in its `[Install]` section:
  `X-BMO-Deploy=` and its mark. systemd ignores keys beginning `X-`, and no list of such units is kept
  anywhere else.
  - `bot`: the one service whose health the deployment waits on. Linked and enabled, stopped,
    restarted and watched by every deployment.
  - `restart`: a service linked where no unit of its name is installed, enabled, and restarted by every
    deployment just before the `bot` service, in the order of their paths.
  - `binary`: a service that runs one of the release's binaries; linked and enabled, and restarted only
    where this deployment placed different bytes for the program its `ExecStart` names, or linked the
    unit itself.
  - `timer`: a timer, with the service of its own name beside it, linked, the timer enabled and
    started.
  - `link`: a service something else starts, or a slice other units run in, linked and nothing more.
  - `retire`: a unit that goes; once the `bot` service has come up, it is stopped,
    disabled and unlinked, a timer's service with it.
- **A unit a placed machine keeps as well says so by a second line,** `X-BMO-Placed=` and its mark,
  beside its deploy mark. Where the settings name placed machines (「Where a deployment runs」), every
  deployment lays these units on each of them, all at once, once it is live (「What the deploy run does, in order」):
  - `timer`: a timer, with the service of its own name beside it, laid, the timer enabled and started
    there;
  - `link`: a service or a slice, laid and nothing more.

  A laid unit is the release's file as it stands, written whole under that machine's
  `~/.config/systemd/user/` and renamed over whatever stood at its name there, then that machine's user
  service manager reloaded, each laid timer enabled and started, and that account's login linger turned
  on there, so its user manager — and with it every timer laid on it — stands beyond the connection that
  laid them. Where linger cannot be turned on the machine is said on a line with what it answered, the
  units laid and the timers started all the same. A placed machine keeps no release
  of the repository, so a laid unit is a plain file rather than a link; it names its programs by the
  same paths under that machine's home as here, `%h` read there as that machine's home. A machine that
  cannot be reached, or a unit that cannot be laid or a timer started there, is a warning naming the
  machine and what it said, and the deployment goes on.
- **The unit files a deployment reads are services, timers and slices;** any other kind of file the
  declared globs reach is not a unit of the deployment's.
- **Before anything changes, every unit link into the deploy tree is read,** and the commit asked
  whether it has the file it points at. A link the commit would leave dangling is matched to the one
  tracked file of the commit with the unit's own name and relinked to it right after the flip. A link
  with no such file, or with more than one, is refused before the backup.
- **A marked unit installed as a plain file** is moved aside as `<unit>.before-deploy`, never deleted,
  and linked in its place; one linked anywhere but the deploy tree is relinked to it.
- **Every service unit carries the account's tool directories on its `PATH`,** each language naming
  where its own runner stands under the home (`docs/testbed.md`, 「Languages」), so a repository's setup
  step and its runners find their tools in the unit as they do on the caller's own line.
- **A repository with no `bot` unit** deploys all the same: it restarts what its marks say and waits on
  no health.

## The slices

- **Every unit the testbed starts or ships runs in a slice that says what kind of work it is,** so every
  line it writes carries that slice in the journal and a reader of the journal tells the work apart by it.
  The slices are this repository's own unit files in `units/`, each with a description, marked `link` and
  linked by every deployment of it like its other units.

| Slice | What runs in it |
|---|---|
| `bmo-backup.slice` | The data backup's services, `bmo-data-backup`, `bmo-data-backup-media` and `bmo-data-backup-drill` (`docs/backup.md`), and a deployment's backup upload, `bmo-backup-upload-<stamp>-<call>` |
| `bmo-check.slice` | Every step fence, `bmo-check-<pid>-<n>.scope`, a check step's (`docs/checks.md`, 「The static check」) and each other build's (`docs/testbed.md`, 「Memory」), and the scope of a `run`, a Cargo verb or `pack`, `bmo-run-<pid>.scope` |
| `bmo-deploy.slice` | Every deployment's unit, `bmo-deploy-<stamp>-<call>` (「Where a deployment runs」) |
| `bmo-suite.slice` | A suite run's fence, `bmo-suite-<pid>.scope`, the daily whole run's unit, `bmo-full-suite-<stamp>`, the nightly round's, `bmo-nightly-suites` started by its timer and `bmo-nightly-suites-<stamp>` started by hand, and the test server, `bmo-test-postgres` (`docs/suite.md`) |
| `bmo-upkeep.slice` | The prune of the Cargo build directory, `bmo-cargo-prune`, its trim, `bmo-disk-trim`, and the watch of the placed machines, `bmo-placed-prune` (「The Cargo build directory」), the merging of identical files, `bmo-dedupe` (`docs/dedupe.md`), and the compile cache's server, `sccache`, with its check, `bmo-compile-cache` (「The compile cache」) |

- **A slice whose file is not installed yet still takes its units:** the user service manager makes a
  slice that is named but has no file, so a unit started before the deployment that links the file runs
  all the same.

## Where a deployment runs

- **Every deploy run runs in a transient user unit of its own,** `bmo-deploy-<stamp>-<call>`, in
  `bmo-deploy.slice` (「The slices」). A run that is not already inside a deployment's unit starts one,
  prints its name and the command that reads its journal, and exits 0; the caller's death reaches nothing
  from then on.
- **A unit's name belongs to the one call that made it,** and says when and from where it was made: the
  stamp is the millisecond the call asked, the call the number of the process that asked, standing
  between the stamp and the end of the name. The service manager refuses a unit whose name already
  stands, and two calls asked in one millisecond are two processes. A reader takes the moment a
  deployment was asked from the stamp part of its unit's name.
- **A unit that cannot be started is a refusal.**
- **What runs inside a deployment's unit runs where it is,** but for the gate and the Cargo release
  build: the unit is started with `BMO_DEPLOY_UNIT` naming it, and every process in it inherits the
  variable.
- **A build run on this machine stands in a step fence** (`docs/checks.md`, 「The static check」), the Cargo
  release build and each declared build step, so what it takes counts against the fence's ceilings and not
  against the deployment's unit; one that reaches a ceiling fails on a line naming the step, the fence and
  the ceiling. The other steps run where the deployment stands.
- **The gate and the Cargo release build go to a placed machine** where the machine's settings name
  any (`docs/boundary.md`, 「Placement」, 「The placed machine」), whatever the orders say: first to the one
  of the deployment's seat of the line (「The deployment line」), and the build first to the one that passed
  the gate. A machine that does not answer, or whose connection breaks under the work, passes it to the
  next in the settings' order, which starts it over. While another is left to take it, a machine that is
  loaded or short of disk is put behind the others, and is then taken as it stands. A check, suite or build
  that fails is passed to no other machine, and neither is a bench that cannot be made ready while its
  machine answers. The deployment benches the commit
  there, each repository holding an outside tree with it at its main head (「The releases」), pushed
  and checked out as the bench itself is, never copied from a working tree, in a bench of the repository's own that no
  run and no other repository's deployment copies into, one bench for the repository whichever of its
  checkouts the deployment is taken from, as the build tree stands apart and stands once here
  (`docs/boundary.md`, 「A deployment's bench stands apart」), and sets the bench up with the declared
  setup steps; the static check (`check static`, no test among it) and the suite then run there, each as
  that machine's own testbed verb in its own turn, and the Cargo release build runs there in that machine's Cargo build root,
  from which the deployment reads the built binaries back over `rsync` into its own build directory
  before it places them. **A release binary runs on the machine it is deployed to:** each binary brought
  back is read for the newest GNU C library symbol version it asks for, and where any asks for one newer than
  this machine's C library, the deployment names them and that version on a line, takes them out of its build
  directory and runs the Cargo release build here, the gate's verdict standing as that placed machine gave it.
  The deploy root keeps that it did, in `deploy-built-here.json`, against the machine that built them, with this
  machine's C library and the binaries named; while this machine has that library still, the repository's next
  deployments ask that machine for no build, and with every machine so kept they run the release build here from
  the start, saying so on a line. A build a machine makes that runs here as it came lets its mark go. A record
  naming no machine is read as the first machine's. Where every machine still to be asked breaks or does not
  answer and another is so kept, the build runs here, whatever the order says.
  Where the order leaves this machine out (`docs/boundary.md`, 「The placed machine」), a build asking for a
  newer library is asked of the next machine at once; with every machine kept so, `last_resort` `local` builds
  here and `wait` fails the stage, naming the machines, the binaries and `deploy-built-here.json`, and so does a
  build whose remaining machines break until the tries are spent, which names those kept; `local` builds here then. Such a mark under `wait` holds every later
  deployment of the repository until this machine's library moves or the file is removed.
  The declared `[build]` steps, which write into the release and read the data
  root, run where the deployment runs, as does everything after the build. **The gate and the build never
  run on this machine where the settings name placed machines, unless the deployment holds this machine's
  seat of the line, every placed machine breaks under them or their builds ask for a newer C library than
  this machine's (above), or every one lacks a program of the gate (below)** (an order leaving this machine
  out keeps its own rule, below)**:** where no placed machine can be reached, before the deployment has begun there or
  after, the work comes to this machine where the placement order names it, and the machines are otherwise
  waited for and the work tried again
  (「A connection that breaks under the placed machine」), the stage failing once the tries are spent; a
  bench that cannot be made ready while the machine answers fails the stage. The flaky tests a placed
  gate found stay in that machine's record, so the deployment reports none.
- **Where the order leaves this machine out, a gate no placed machine judged is asked of the runners at once,**
  where the order names them, whether the machines broke, lack a program or ran none of the suite, and where
  none is named at all. Where they come to no whole result and a connection broke, the gate is tried again, and
  once the tries are spent `local` judges here and `wait` fails the stage. With none broken, trying again would
  help nothing: `local` judges here at once, and `wait` tries again and then fails on why. A release build whose
  machines break is tried again the same way, and with no placed machine named it is built here.
- **The gate goes only to a machine whose `PATH` finds every program its static check needs** (the steps'
  `programs`, `docs/declaration.md`). A placed machine lacking one is named on a line and passed over. Where
  every one lacks one and none broke, the gate comes to this machine, whatever the order says. This machine
  lacking one, its seat of the line passes the gate to the placed machines, and where none takes it the gate
  fails naming the programs, with nothing run, its one step `programs` ending 75. The build asks for none.
- **A placed machine runs this machine's live testbed release, or nothing runs there.** Before the
  bench is made ready, the commit that machine's testbed was built from is read and compared with the
  live testbed release's, the one the testbed's deploy tree names at that moment, since a testbed there
  of another release would judge the gate by other rules without saying so (`docs/boundary.md`, 「The
  placed machine」). Where they differ, or that machine's testbed names none, the deployment first brings
  that machine's testbed to the live release, copied, run there once and read back as the step after the
  switch does (below), and says so on a line. A deployment running from an older release, one that began
  before the testbed's own deployment went live, so brings that machine to the newer live release and
  never back to its own. Where that does not take, or the caller sets `BMO_TESTBED_PLACEMENT` empty, the
  stage fails with nothing changed, its reason naming both commits and what the machine answered. A
  placed machine left on another release, by a copy after the switch that did not take or by a machine
  away at that moment, is so brought to the live release by the next deployment of any repository, and by
  the next run placed there before it (`docs/testbed.md`, 「A run on another machine」).
- **A deployment of the testbed brings every placed machine's testbed to its release,** all at once, once it is live
  (「What the deploy run does, in order」, step 15). A deployment is the testbed's where its release's
  `bin/` holds a file of the name the settings' `testbed` binary ends in. It reads the settings'
  `destination`, `ssh`, `machine` and `testbed`: over that `ssh` it copies the live release's binary
  of that name onto the settings' `testbed` and the release's `bin/built-from` beside it, the
  `built-from` last, each written whole beside its place there and renamed over it, so a testbed
  running there goes on undisturbed and no half-copied file is read as a match. Before the `built-from`
  is written it runs the copied testbed there once, asking its help, so a binary that does not run on
  that machine is a failure here rather than at the next run, and that machine never names the commit
  for a testbed that does not run. It then reads that `built-from` back as the gate does and checks that
  it names the commit just put live. It copies under the same lock as a run that brings that machine to the
  live release (`docs/testbed.md`, 「A run on another machine」), so the two never write over each other.
  The deployment's line names the machine, the files written there and the commit read back. A machine
  that cannot be reached, a copy or a read that fails, a `built-from` that names another commit or
  none, or a copied testbed that does not run there is a warning on a line naming the machine and what it
  answered: the deployment here stays live, and the next run or deployment of any repository placed
  there brings that machine's testbed to the live release before anything runs there (above). Nothing is
  copied where the settings name no machine, or where the deployment's caller sets `BMO_TESTBED_PLACEMENT`
  empty.
- **A passed suite is looked for in each machine's own record,** since a record is per machine and a run
  placed elsewhere is written by the machine it ran on (`docs/boundary.md`, 「The record」). The
  deployment reads its own machine's record first, before the gate is asked or placed, which holds a
  close's suite that ran here. Where that holds none and the gate stands on a placed machine, the gate
  asks that machine's record once its static check there has passed, through that testbed's `passed`
  verb in the bench, which holds a close's suite placed there. A placed machine whose testbed does not
  answer it with a run runs the suite.
- **The unit is handed `PATH` and the roots the caller resolved,** so the run aims at exactly what the
  caller aimed at, and `BMO_TESTBED_FRONT=1`, so every heavy command of the run stands at the front of
  its lane.
- **A gate's suite leaves the run where it stood.** The suite runs in the deployment's process, and its
  fence moves that process into a scope of its own; once the gate answers, the run is put back into its
  unit's control group, so every line it says afterwards, a failed stage's line with it, is read from
  the deployment unit's journal.
- **A dry run and a refusal stay in the caller's process:** a refusal exits 2 there, and `--dry-run`
  says there what the run would do, changing nothing and starting no unit.

## The deployment line

```mermaid
flowchart TD
  A[deployments asked together] --> B[each starts its own unit]
  B --> R[its deploy root's turn, once the one before of the same root has ended]
  R --> C[ticket in the deployment line]
  C --> D{its turn?}
  D -- not yet --> E[says where it stands]
  E --> F{bound passed?}
  F -- no --> D
  F -- yes --> G[goes on beside the holder, said on a line]
  D -- yes --> H[gate, backup, release, build]
  G --> H
  H --> I[lets the line go]
  I --> T[the restart turn, once no hold keeps it]
  T --> J[steps before the flip to the steps after the health]
  J --> U[lets the restart turn go, then ends with its own outcome]
  U --> K[lets its deploy root's turn go]
```

- **The deployment line has a seat for each machine that builds deployments:** one for this machine and
  one for each placed machine the settings name. Where the placement order leaves this machine out
  (`docs/boundary.md`, 「Placement」), the line has no seat of this machine's: one for each placed machine, and one
  where none is named. Every deployment stands in it, the lock `deploy-line.lock` under the testbed
  data root's `locks/` and `deploy-line-seat2.lock` and on beside it, the first to ask going first. A deployment on
  a placed machine's seat, counted as the settings write the machines, passes its gate and its release build
  there first; one on the last seat, this machine's, passes them on this machine, while the units and the testbed
  of the placed machines are still laid there. Each machine so builds one deployment at a time, but for work
  another machine passed on and a release build a placed machine's C library sends here
  (「Where a deployment runs」).
- **The verb and the hosted tool take any number of deployments at once.** Each call starts its own unit
  as before; the unit waits its turn in the line and ends with its own outcome, which its caller reads as
  it reads any deployment's.
- **One deployment of a deploy root runs at a time.** Before it stands in the line, a deployment takes
  its deploy root's turn, the lock `deploy-run.lock` under the deploy root, the first to ask going
  first, and holds it to its end, whatever its outcome; one whose process dies lets go with it. A
  deployment whose deploy root has a deployment under way waits there until that one has ended, however
  long that takes, with no bound. A deployment from an artifact takes the same turn though it stands in no
  line; its ticket carries no commit, so no other deployment lays its release down in its place. Two
  deployments of one deploy root side by side would each read the live release before the other's
  flip, write over each other's progress record, prune each other's release and flip over each
  other, so the later one waits and goes on from what the earlier one left live.
  - **While it waits it says so,** at once and then at the line's pace, naming the deployment it
    waits behind. It holds no ticket in the line meanwhile, so deployments of other repositories pass
    it.
  - **A deployment started inside the unit of a run of its own deploy root that has not ended and whose
    process still stands** carries that run on (「What a deployment says of itself as it runs」) and takes
    no turn of its own, since the run it carries holds it. Whether that run stands is read from the
    machine's mark its progress record carries, by the same rule as every other entry of the machine
    (`docs/testbed.md`, 「A holder that dies lets go」): a record whose number the machine has given to
    another process, or to none, is a run that has gone, and its lock went with it. Nothing is then
    carried, so the deployment takes the deploy root's turn itself and begins the record it will end.
- **A deployment stands in the line once its refusals are judged** and its deploy root's turn has come,
  after the commit is read and before it writes its progress record (「What the deploy run does, in
  order」, step 2), so a refusal and a dry run never wait. A deployment waiting for either has written
  nothing into its progress record or the testbed's record yet, so two deployments of one repository
  never write one progress record at once: it is read through its unit's journal, which the hosted tool
  follows it by.
- **A repository and commit stand once.** Every deployment of a deploy root holds a ticket under its deploy
  root's turn from the moment it stands for that turn until it ends, waiting or holding it, and the ticket
  names the whole commit it asks for. Before the verb starts a unit, in the caller's own process, it
  fetches the remote, reads the commit asked for as a commit, a whole or shortened name, `HEAD` where none
  is given, and reads the commit each of those tickets names the same way, so `d935412` and
  `d9354126cf6753f0…` are one commit. Where one of them is the commit asked for:
  - **the call attaches to it and starts nothing.** It prints a line naming that deployment's unit, its
    repository and commit, how long ago it asked and how to read its journal, and exits 0, so a caller that
    follows the unit it is told follows that deployment as it would its own. Asked with `--first`, the call
    raises that deployment to first as `deploy first` does before it attaches; one that holds the line or
    is marked first already is attached to as it stands.
  - **An ask that brings what the standing one lacks stands on its own:** one asked with `--before-start`
    or `--no-check`, since each is a promise of its own run.
  - **The judgement is made of the tickets standing when the call is asked.** A unit started but still
    reading its commit holds no ticket for a few seconds, so two calls in that moment each start one; the
    later of the two then ends at its turn on the commit already live, or on the failure below.
  - Where the commit or the remote cannot be read in the caller's process, the verb starts the unit as
    asked, and the unit refuses what is to be refused.
- **A commit outside main is refused before any unit starts** (「What it refuses」): an ask without
  `--local-commit` is refused with 2 in the caller's process, saying what the deployment would say.
- **A later commit asked while a deployment of the repository waits joins it.** Where no deployment stands for the
  commit asked for, and a deployment of the same deploy root waits for its turn or holds it while it still waits in
  the machine's line, asking for a commit the one asked for carries, the call starts nothing: it leaves the later
  commit beside the deploy root's turn for that deployment's unit, prints a line naming that deployment and the
  commit it will lay down, and exits 0, so the line holds one deployment of the repository however many commits
  are asked. That deployment reads the commit left for it with the ones waiting deployments ask for, at its root's
  turn and again at its line's, and lays the furthest down in place of its own as below; what was left for it is
  taken away as it ends. A deployment asked with `--before-start` or `--no-check` is joined by none, nor does an ask
  with `--before-start`, `--no-check`, `--first` or `--local-commit` join one, since each is a promise of its
  own run.
- **A commit whose gate failed and that main still stands on is refused.** Before the verb starts a unit, it
  reads the testbed's record for the newest ended deployment of the repository and the commit. Where that one
  failed in its gate (the `check` stage) and the repository's main branch, its remote's as the declaration
  names it (`docs/declaration.md`, 「The main branch's head」), still stands on that very commit, the call
  refuses with 2, naming that deployment's unit, when it ended and its reason: running the same gate on the
  same tree fails the same way, and the mend is a new commit on main. A main that has moved since, so that its
  head is another commit, reopens it, and so does an ask with `--first`, which says on purpose that the gate
  is to run again; an ask with `--no-check` runs no gate and is not refused for one. A record that cannot be
  read refuses nothing. A gate that ran nothing for want of a program (「Where a deployment runs」) is no
  failure of the commit's: nothing is refused for it, here or at a waiting deployment's turn. A gate whose last step was a suite
  that ran nothing, the deployment's own or the dependents', ending with exit code 75, is no failure of the
  commit's either.
- **A commit whose gate failed while the deployment waited ends it at its turn.** Once its turns come, and
  before its gate, a deployment reads the record again; where a deployment of the same commit failed in its
  gate after this one was asked, it refuses with 2, naming that deployment, and lets both turns go, with
  nothing written into its progress record or the testbed's record, since that failure was told already. One
  asked with `--no-check` runs no gate and goes on, and a gate that ended on a suite that ran nothing ends
  none.
- **Its turn reads the live release again.** Once its turn comes, the deployment reads the deployment
  record again, so the range its gate checks and the major change it judges are against what the
  deployment before it put live.
- **A deployment whose turn comes lays down the newest commit asked for behind it.** Once its deploy root's
  turn comes, it reads the deployments still waiting for that turn. Where one of them asks for a commit that
  carries its own, it puts that commit live in place of its own, the furthest on where several do, and says so
  on a line: the repository is checked, built and restarted once for all of them, and each deployment it took
  the commit of ends at its own turn on the commit already live, as below. It reads the commit it takes afresh:
  its declaration, its places and every refusal are judged of that commit, and a refusal ends the deployment
  as any refusal does. The line's turn may come long after the root's, so once it does, before the gate, the
  deployment reads the waiting deployments again and takes the furthest commit asked for meanwhile the same way,
  holding both turns. Two things keep a deployment to its own commit: its gate left out with `--no-check`,
  since the pass it stands on is its own commit's, and a waiting deployment asked with `--before-start`, whose
  command runs only in its own restart. A waiting commit outside main (「What it refuses」) is not taken,
  whatever word it was asked with; its own deployment puts it live at its own turn. A waiting commit whose
  newest ended deployment in the testbed's record
  failed in its gate is not taken, since its gate would fail again; its own deployment answers for it at its
  own turn. A waiting deployment a cancel has marked is not taken either (「A deployment still waiting is
  cancelled」).
- **A deployment whose commit went live while it waited ends there.** At every look while it waits for its deploy
  root's turn or in the machine's line, a deployment reads the deployment record; where the live commit is its own
  or carries it, and no later commit was left for it, it ends at once with nothing laid down, its turns let go,
  rather than standing in the line until its turn. It begins no progress record, since the deploy root's
  record is the run's that laid the live commit down, and says on its line what any deployment that lays
  nothing down says (below).
- **A commit the live commit already carries ends the deployment at its turn the same way.** Where the commit
  asked for is an ancestor of the one the record read again names, laying it down would take back every commit
  after it, so the deployment lays nothing down and ends as below; taking a deployment back is the rollback
  verb's (「Going back: `deploy rollback`」).
- **A repository taken back stays where it was taken.** Where the deployment record says a rollback took the
  repository back from a commit, a deployment of that commit or of one it carries is refused, saying the
  commit live, the commit it was taken back from and that only a commit newer than that one is laid: at every
  look while it waits for its deploy root's turn or in the line, and again at its turn. A flush of the waiting
  main branches and a deployment that waited from before the rollback therefore lay only a newer commit, never
  the one the rollback left. The first deployment that goes live after the rollback writes its record without
  the mark, so the hold ends there.
- **A commit already live when its turn comes ends the deployment there.** Where the record read again
  names the commit asked for, the deployment begins its progress record and ends it at once with nothing laid
  down, as below, lets the line go and exits 0: no gate, no backup, no release, no restart and no event,
  since what it would lay down is what serves already. A deployment of the live commit asked while
  another stands ahead of it in the line therefore runs whole only where that other one has put
  something else live by then.
- **A deployment that lays nothing down never answers its own commit as live.** Its line says what is live
  now, that the commit asked for is already contained in it (the live commit is that commit or carries it),
  that nothing was changed, and that `deploy rollback` (a session: `testbed/deploy_rollback`) takes the
  repository back to an older release. Where it began a progress record, it ends it with the outcome `live`,
  since the commit asked for is served, and names the live commit as `containedIn` beside it, with that line
  as the reason; the testbed's record keeps the same as the deployment's `containedIn` and `reason`. Every
  reader answers from that: `testbed/deploy` (「The hosted deploy tool」), `deploy history` (「The deploy
  history: `deploy_history`」) and whoever reads the progress record, which tells a deployment that put its
  commit live from one that laid nothing down by `containedIn` alone.
- **The gate may run ahead of the seat** where the placement order names GitHub Actions' runners
  (`docs/boundary.md`, 「GitHub Actions' runners」). A deployment with a gate that has waited their
  `after_seconds` for the line sends the static check and the suite there, over its commit and the main head
  of every sibling and of the shared versions' repository. A seat that comes before the runners claim the gate calls them off, and the gate runs in
  the line; one that comes after is held while the results are waited for. A pass over the same commit and
  sibling heads, compared since the live commit or an earlier one, stands for the gate, and the release is
  still built in the line. A failure that comes while the deployment waits takes it out of the line and ends
  it as a failed gate. A result that is not whole, or of sibling heads or shared versions that have moved, leaves the gate to
  the line. A cancel and a later commit taking the deployment's place call the runners off.
- **Where the order names a place after the runners, the gate is theirs first:** it is sent to them as soon as
  the deployment asks for its seat of the line, and a seat that comes does not call them off. The gate step
  waits until they claim it, pass it on or are late, their lead (`policy/runners.toml`, `lead_seconds`, and
  `preparing_seconds` for jobs that are only late, as `docs/boundary.md`, 「Placement」, states them) counted
  from the push, or, before the push, their lead from the step's start; passed on or late, they are called off
  and the gate runs in the line. The release is built in the line all the same.
- **It holds the line from the gate to the end of the build** (steps 3 to 6), then lets it go. What
  follows waits on services rather than on any machine's threads, so the next deployment's gate begins
  while this one restarts, where the next deployment is of another deploy root; one of the same deploy
  root still waits its root's turn. A deployment that ends sooner, failed or stopped, lets the line go as
  it ends, and one whose process dies lets go with it.
- **While it waits it says so,** every policy's seconds, sixty: how long it has waited, how many
  deployments stand ahead and which one holds the line. Once its turn comes it says how long it waited.
- **A ticket stands for its taker's process alone:** its words name the machine's mark for that process
  beside the number and the moment its name carries, so whoever reads a line takes away a ticket whose
  number the machine has since given another process, and no deployment waits behind one that has ended
  (`docs/testbed.md`, 「A holder that dies lets go」).
- **The wait has a bound and never fails the deployment.** Once it has waited the policy's minutes, 720,
  it says so on a line naming the holder and goes on beside it, outside the line. The bound stands far
  past what a whole batch of deployments takes, so only a holder that has stopped coming to an end is
  passed.
- **A deployment marked first goes ahead of every deployment waiting in the line, never ahead of the
  one holding it.** The deploy verb's `--first <why>` marks it, and so does the hosted tool's `first`
  (「The hosted deploy tool」). It stands in the line ahead of every unmarked deployment waiting there, so
  it takes the next seat of the line let go, whatever the number of seats; every holder runs on uncut, since
  a seat is handed on only when its holder lets go. Deployments marked first stand among themselves in the
  order of the moments they were marked, those marked before they reached the line included. The mark orders
  the line alone: a deployment
  still waiting for its deploy root's turn waits there first come, as before, and stands first once it
  reaches the line.
- **A deployment already waiting is raised to first** by `deploy first <unit> --why <why>`, naming its
  unit, the one name a waiting deployment has, since it has written nothing into the testbed's record
  yet. The raise leaves a mark for the unit beside the line's lock, `deploy-line.first/<unit>.json`
  under the same `locks/`. The deployment reads it as it waits and moves itself ahead at once, its ticket
  moved in one step (`docs/testbed.md`, 「The turn」), marked first as of the moment of the raise; one still waiting for its deploy root's turn reads it as it reaches
  the line. A raise is refused, with nothing left behind, for a unit that is not a running deployment
  unit, one the testbed's record already holds, since that one has passed the line, one holding a seat of
  the line, and one already marked first.
- **Every first mark says who marked it and why.** Who is the `--by` given, else the account the verb
  runs as; the hosted tool names the session's holder. Why is the English reason given. The deployment
  says both on a line once it is marked, its waiting lines name them, and `status` shows them beside
  its ticket.
- **A deployment still waiting is cancelled** by `deploy cancel <unit> --why <why>`, naming its unit as
  the raise does. A deployment waits, and may be cancelled, until it holds both its turns and has begun
  its progress record: up to then it has built, restarted and written nothing. The cancel leaves a mark
  for the unit beside the line's lock, `deploy-line.cancel/<unit>.json` under the same `locks/`, saying
  who cancelled it, why and when. The deployment reads it at each look while it waits for its deploy
  root's turn or in the line, which come at the line's pace, and once more as its turns come, before its
  gate. Reading it, it says on a line who cancelled it and why, lets both turns go, writes nothing into
  its progress record or the testbed's record and exits 2; a later commit left for it goes with it. The
  mark is taken away as the deployment ends, and a cancel takes away the marks of units no longer
  running first.
  - **A cancel and the deployment's last look never cross.** Both are made under one short lock beside the
    line's, `deploy-line.cancel.lock` under the same `locks/`, held only while a cancel is judged and left
    or a deployment looks. A deployment whose last look finds no cancel leaves a passed mark for its unit,
    `deploy-line.passed/<unit>` under the same `locks/`, naming itself, before its gate; a cancel asked from
    then on finds it and is refused, so a cancel said done is always read.
  - **A commit another deployment took is no longer cancelled.** A deployment that takes the commit of one
    waiting behind it (「A deployment whose turn comes lays down the newest commit asked for behind it」,
    above) passes over every waiting deployment a cancel has marked, and chooses under the same lock; each
    waiting deployment whose commit the one it takes carries gets a passed mark naming the taker, since the
    taker puts that commit live. A cancel of one of them is refused saying which running deployment carries
    its commit; a passed mark whose taker no longer runs carries nothing and is taken away.
  - **A cancel is refused,** with nothing left behind, for a name that is no deployment unit, a unit that is
    not running, one holding a seat of the line, one whose passed mark names itself or one the testbed's record
    already holds, since those have begun and run to their own end, one whose commit a running deployment
    carries, and one cancelled already. Each refusal names who
  may act and what to do next. Who is the `--by` given, else the account the verb runs as; the hosted
  tool names the session's holder. It is refused from a harness's shell, as the deployment is (「What
  it refuses」): a session cancels through the hosted tool.
- **`status` lists the line as it will serve it,** after the lanes and the close line (`docs/boundary.md`,
  「`status`」): the deployment holding each seat held, in the order their tickets stand, then every deployment
  waiting, each with its repository, its commit, its unit, how long ago it asked, its first mark where it has
  one, and whether it waits in the line or for its deploy root's turn. A holder's ticket says it holds a seat,
  so every deployment building on any machine is named a holder, even where a deployment marked first stands
  ahead of its ticket, and none of them is read as waiting: none is cancelled, raised or has its commit taken.
  - **Those in the line come first,** in the order the line serves them.
  - **Those waiting for their deploy root's turn stand where they will reach it.** A deployment lets the line go
    at the end of its build and its deploy root's turn only at its own end, so the line passes to the next one
    waiting there before that deploy root's next waiting deployment reaches it. `status` therefore follows the
    line one turn at a time, the seat held longest freed first, reading each deployment as ending once its seat
    has passed on: as it ends,
    its deploy root's next waiting deployment reaches the line behind every one waiting there, or, marked first,
    by `--first` or by a raise not yet read, ahead of every unmarked one, after those marked before it. A deploy
    root whose deployment stands nowhere in the line, past its build or not yet in it, is read as having ended,
    so its next waiting deployment reaches the line at once.
  - **The deploy roots are found through the line.** A deployment about to stand for its deploy root's turn
    enrols that turn's lock beside the line's, a file for each deploy root under `deploy-line.roots/` in the
    same `locks/`, so `status` reads every deploy root that has had a deployment without knowing any
    repository. A deploy root with no ticket standing adds nothing.

## The restart turn

- **One deployment on the machine restarts at a time,** whatever repository it is of: the lock
  `deploy-restart.lock` under the testbed data root's `locks/`. A deployment holds it from before its steps
  before the flip to the end of its steps after the health, or, where it fails in between, to the end of its
  rollback, so no deployment restarts a service while another one calls it. A follow-up stands behind every
  other ticket waiting for the turn (「Following a source」). The line is let go before, so
  gates and builds go on meanwhile.
- **While it waits it says so,** at once and then at the line's pace, naming the deployment holding the turn. An
  urgent deployment stands ahead of every other one waiting.
- **It is never held over a wait on a hold.** A deployment waits on its holds first, then takes the turn and asks
  the holds again; where one stands by then, it lets the turn go and starts over.
- **The wait has a bound and never fails the deployment.** Once it has waited the policy's minutes, 30, it says
  so on a line naming the holder and goes on without the turn.
- **A run carried on inside its deploy root's running deployment takes no turn** (「The deployment line」), since it
  would wait on the run that carries it.

## A step that fails while another service restarts

- **A console probe or a step after the health that fails is judged before it fails the deployment.** The
  turn cannot see a restart made outside a deployment, or a service still starting after the one that restarted
  it has ended.
- **The other services are read off the service manager:** the units every other live release links into its own
  deploy tree and marks `bot`, `restart` or `binary`.
- **A unit excuses the failure** where it is starting or stopping, or became active no earlier than the policy's
  seconds, 30, before the failed try began. One systemd has brought back more than the policy's times, 3, is
  crashing over and over and excuses nothing, and one start of a unit excuses one retry.
- **Where none does, the fault is the release's own** and the deployment fails at once.
- **Otherwise the deployment says which units it waits for,** waits until each is active and back, then runs that
  probe or step again, and that one alone. A `bot` unit is back once its release's declared health answers; any
  other unit, and one whose release declares no health, once it has been active for the same 30 seconds.
- **One limit, the policy's seconds, 180, spans the deployment's whole run of the probe and the steps,** from the
  first failure excused. Past it the deployment fails as it otherwise would, its reason naming the units waited
  for.
- **So a probe and a step after the health are written to be safe to run again.**

## A deployment that waits on a hold

- **A repository declares when it, or what it leans on, must not restart** (`docs/declaration.md`,
  `[[deploy.hold]]`): a command, and the repositories that wait while it answers that it holds. A repository
  named there names in turn who joins it (`[[deploy.lean]]`), followed to the end, so each repository says only
  what it calls itself.
- **The holds are read off what is live:** the `testbed.toml` of the live release of every checkout the
  machine's registry names (`docs/suite.md`, 「The dependents of a major change」), one for each deploy tree,
  read afresh at every ask. A checkout that deploys nothing or has nothing live holds nothing; a registry or a
  declaration that does not read is a warning, once, and the deployment goes on without it.
- **A command is run only where the deploying repository is one its hold reaches,** in the live release that
  declares it. Exit 0 holds nothing; exit 1 holds, what it printed saying why; anything else, a signal, a
  command that cannot be run or one still running after the policy's time for an ask is unknown, and is ended
  with every process it started.
- **The deployment waits twice,** after its build and after its steps before the flip, past the deployment
  line, so deployments of other repositories go by, and holding its deploy root's turn but never the restart
  turn (「The restart turn」). It asks every few seconds, the policy's, until no hold keeps it. A hold unknown
  for the policy's asks running is given up with a warning and does not keep that deployment again while it
  stays unknown. A rollback waits as a deployment does; the rollback a failed deployment makes of itself waits on nothing.
- **It says what it waits on** as that changes and at the line's pace: each hold with what its command said,
  that it goes out by itself, and the `deploy urgent` call that puts it out now. The progress record, the
  testbed's record and `status` carry the same.
- **An urgent deployment waits on no hold,** and stands ahead for the restart turn: `deploy --urgent <why>`,
  `deploy rollback --urgent <why>`, or `deploy urgent <unit> --why <why>` for one already standing. The mark, who made it and why, is left beside the
  line in `deploy-line.urgent/`, read at every ask and taken away as the deployment ends; every deployment
  ahead of it for its repository's turn is marked with it, so it does not stand behind a held one. Who and why
  are kept in the deployment's record. The line's order is what `--first` makes it.
- **A deployment from an artifact** waits the same way, holding its deploy root's turn as it does, says it in its
  own output and takes `--urgent`; it has no unit, so `deploy urgent` does not reach it, neither by its own name
  nor through an urgent deployment behind it.

## A connection that breaks under the placed machine

- **Each command there is first tried again by itself** where its connection is refused or breaks
  (`docs/boundary.md`, 「The placed machine」); what follows is for a connection those tries did not get back.
- **A deployment's work moves to the next placed machine where the connection breaks under it** (「Where a
  deployment runs」), said on a line naming the machine and the work. The connection counts as broken where
  `ssh` ends with its own code, 255, where the read-back of the built binaries ends with its connection's
  code, whether or not the machine answers by then, or where a bench that could not be made ready or
  binaries that could not be read back leave the machine not answering. A machine that does not answer at
  all is passed over the same way.
- **Where the order leaves this machine out and names the runners or sets `last_resort` `wait`**
  (`docs/boundary.md`, 「The placed machine」), the two points after this one give way to `last_resort`, after
  the runners for a gate (「Where a deployment runs」): a try in which the
  machines broke is one broken try, tried again as below; once the tries are spent, `local` judges or builds here,
  said on a line, and `wait` fails the stage.
- **Where the placement order names this machine, work no placed machine did comes here:** the deployment
  says so on a line naming the machines and the work, and runs that work here from its beginning: the whole
  gate as this machine's own, or the build in this machine's build directory. Machines that are down never
  hold a deployment.
- **Where the order does not name this machine, the work is tried again.** One try in which every placed
  machine broke or did not answer is one broken try: the deployment says so on a line naming the machines,
  the work and the pause, waits the pause, and runs that work again from its bench, the whole gate or the
  build with its read-back. Nothing moves to the machine the deployment runs on, since the order keeps the
  machine that serves apart from the machines that check and build.
- **The pause and the tries are the policy's:** a pause of sixty seconds between tries, and as many tries
  as half an hour of pauses holds, thirty-one, so a machine that drops away for a few minutes, or keeps
  dropping away and coming back, is waited out, and machines away for half an hour fail the stage.
- **Once the tries are spent, the stage fails naming the connection:** the machines and how many tries
  running it broke on. No exit code stands in for it. The deployment's `deploy-failed` carries that
  reason, which is how the failure is told.
- **A failure of the work's own is not tried again:** a check or a suite that fails, or a build that
  fails, ends its stage at once with its own exit code, as the build's line names it.
- **A placed machine that runs nothing of the gate's suite passes the whole gate on,** as where its test
  server does not stand (`docs/suite.md`, 「The test database」): the next placed machine takes it, and where
  none is left it runs here if the order names this machine, and otherwise the stage fails at
  once with that machine's reason, with no further try. Under an order leaving this machine out, the runners and
  then `last_resort` take it instead (「Where a deployment runs」).
- **A run that is no deployment's is not tried there again:** it passes on down the order, to the next
  machine that takes it or here (`docs/boundary.md`, 「The placed machine」).

## Following a source

A **source** is another repository whose files a service's release is built from, read by a path. A deployment
that follows a source is a **follow-up**. Sources are read off what the build reads and what each repository
declares; no repository or service is named in code or policy.

- **Every release records its sources** in `bin/built-sources.json`: the machine that built it, and for each
  source the commit built, the files Cargo's dep-info names there with every manifest above them, and the
  newest commit found to build the same program. A binary with no dep-info leaves every file read.
- **The judgement** compares the files read between that commit and the source's main head:

  | Verdict | When |
  |---|---|
  | nothing waits | no file read changed |
  | waits for the source | the source is deployed and a changed file is not in its live commit |
  | waits for an ordinary deployment | the service's main brings more than a followed `Cargo.lock` |
  | stopped | a follow-up failed or was rolled back and the files have not changed since |
  | follows at the next hourly run | a changed source is deployed and its change is live |
  | waits for the daily run | every changed source is a library with no deployment, or the release has no record |

- **When a follow-up goes out.** `bmo-deploy-follow.timer` starts the hourly ones. The daily ones start inside a
  night window `policy/deploy.toml` sets, no more at once than it allows, the longest waiting first, one per
  service a window; one already tried that night goes after the others, and what does not fit waits for the next
  night. A service with both kinds of change goes with the
  first that is due. `deploy --follow` in a checkout starts one at once.
- **A deployment somebody asked for goes first.** A follow-up stands in the deployment line and for the restart
  turn behind every other ticket, no call attaches to it or leaves it a commit, and it gives up where a deployment of its repository is
  asked for while it waits.
- **A follow-up builds first and deploys only a changed program.** It builds the head against the sources with the
  live release's version, asking the machine that built that release first, whichever seat of the line it holds,
  and builds elsewhere where that one cannot be reached. Where every binary is byte for byte the live
  one, the record takes the new commits and nothing else happens: no gate, backup, restart, deployment or
  notice. Build steps are not run for the comparison.
- **A changed program is deployed by a commit of its own:** an empty commit over the head naming each source
  commit in a `Built-From` trailer, pushed without force through the repository's merge line, and only while the
  main branch still stands on the head. A head that is itself new, as a followed lock's, is deployed as it stands.
  The deployment keeps every check and hold of a deployment; its gate runs the whole suite, since the
  repository's own files are the same.
- **Nobody is told a follow-up went live;** the deploy history and `deploy sources` show it. A failure is told as
  any failed deployment, once: `deploy-follow.json` under the deploy root keeps the source commits it failed on,
  and nothing is tried again until a file read changes. A follow-up lost to the connection to its build or gate
  machine is no failure of its sources: it is told once and tried again.
- **A program not made by Cargo counts as changed:** a binary a build step makes, or a service declaring none.

## The hosted deploy tool

- **A session the verb refuses puts a commit live through the tool host.** A harness's session carries
  `CLAUDE_PID`, so `deploy` refuses it (「What it refuses」). The testbed therefore provides a hosted
  tool, which the tool host runs outside every harness (bmo-pocket's `docs/mcp-host.md`, 「Placed
  tools」), and a session calls it through `bmo use`, waiting for its answer, or with `--async` going on
  and woken by it once the deployment has ended.
- **It is one tool, `deploy`, of seven entries under the namespace `testbed`,** each shown only to a session
  whose record holds the capability `deploy`, so whoever may put a commit live is whoever may use any of
  them, and nobody else:
  - `testbed/deploy` puts one commit live (below);
  - `testbed/deploy_waiting` puts every repository's waiting main branch live in one call (「Every waiting
    main put live: `deploy_waiting`」);
  - `testbed/deploy_cancel` cancels one waiting deployment (「A waiting deployment cancelled:
    `deploy_cancel`」);
  - `testbed/deploy_rollback` takes a repository back to a release that still stands (「A repository taken
    back: `deploy_rollback`」);
  - `testbed/deploy_history` reads the deploy history, and `testbed/deploy_history_set` and
    `testbed/deploy_history_remove` refuse to change it (「The deploy history: `deploy_history`」).

  Each entry has its own input schema and manual beside the manifest. The entries that act are reached by
  `act`; `deploy_history` and the two entries that refuse to change it declare themselves read-only, so
  they are reached by `call`. A call waits for what it follows however long it takes; the
  manifest names no span.
- **What follows, up to the entries' own sections below, is `testbed/deploy`'s.**
- **Its arguments,** stated by the input schema beside its manifest:

  | Argument | Type | Meaning |
  |---|---|---|
  | `repository` | string, required | The repository to deploy, by the `name` its checkout's declaration names, with or without a leading `bmo-` |
  | `commit` | string, required | The commit to put live, by its hexadecimal name, whole or shortened; it must be on main or a release branch, or be a pushed commit a release tag names |
  | `why` | string, required | Why the deploy is made, in English, handed to the verb as `--message` |
  | `dry_run` | boolean, optional | Say what the deployment would do, changing nothing and starting no unit |
  | `attach` | boolean, optional | Start nothing: answer the outcome of the newest deployment of the commit the record holds, following it to its end where it still runs |
| `urgent` | string, optional | Wait on no hold, with this English reason (「A deployment that waits on a hold」). Where a deployment of the same repository and commit already stands, the call makes that one urgent with `deploy urgent` and follows it to its end |
| `first` | string, optional | Mark the deployment first in the deployment line, with this English reason, the session's holder named as who marked it (「The deployment line」). Where a deployment of the same repository and commit already waits, for its deploy root's turn or in the line, the call raises that one and follows it instead of starting another |

- **The checkout comes from the machine's registry** (`docs/suite.md`, 「The dependents of a major
  change」): the file `BMO_TESTBED_CHECKOUTS` names, or `checkouts.toml` under the `testbed/` of the
  data root `BMO_DATA_DIR` names, which the tool host hands every call from the session's record. Each
  checkout the registry lists has its declaration read, and the one whose `name` is the repository asked
  for, a leading `bmo-` taken off both, is the checkout.
- **It runs the verb in that checkout** with the commit, the reason, `--dry-run` where asked, and
  `--first` with `--by` naming the session record's `holderName` where `first` is given, its
  environment the call's with `CLAUDE_PID` and `BMO_DEPLOY_UNIT` taken out, so the verb starts its unit
  as it does for any caller outside a harness. The binary is the one of the release the tool is placed
  from, its `bin/bmo-testbed`, or `bmo-testbed` on the path where the tool runs from anywhere else.
- **It waits the deployment out by the testbed's record,** however long it runs. Before the verb runs
  it takes the number of the record's last event; it reads the unit's name off the line the verb
  prints; then, every few seconds, it reads the record's `deployment.created` and `deployment.changed`
  events after the last number it read, the same events and numbers `GET /events` streams and resumes
  from by `Last-Event-ID` (`docs/boundary.md`, 「The event stream」), and takes the deployment whose
  unit is that unit. It ends where that deployment has ended, by its own outcome or because its process
  went without ending it.
  - **A read that fails is no outcome.** A record that cannot be opened or read is read again at the
    next turn, from the same number; a resume from before the record's window reads the deployment by
    its id instead.
  - **The unit is asked as well,** every turn, whether it is still active. Where it has ended and the
    record holds no deployment of it, since a run that cannot write the record goes on without it, the
    deployment record under the repository's deploy root is judged instead.
- **It raises a deployment already waiting** where `first` is given and a deployment of the same
  repository and commit stands waiting, for its deploy root's turn or in the line: the call raises it
  as `deploy first` does, by the unit its ticket names, and follows it as it would its own, starting
  nothing; one marked first already is followed as it stands. Without `first`, the verb itself attaches to a
  deployment of the same commit standing for the deploy root (「The deployment line」) and names its unit, which
  the call then follows as it would one it started.
- **It attaches to a deployment already under way.** Where the record's newest deployment of the
  repository is still running and is of the commit asked for, the call runs no verb and follows that
  deployment as it would its own. With `attach`, the call starts nothing whatever that deployment's
  state: it answers the outcome of the newest deployment of the commit the record holds, following it
  where it still runs, and refuses where the record holds none.
- **When its host stops,** the call is ended with it. The entry declares `ends_at_stop` (bmo-pocket's
  `docs/mcp-host.md`, 「The host's stop」), since a deployment of the tool host itself stops the host
  while the call waits on that deployment: the call does not hold the host's stop, so the deployment never
  waits on its own caller. At the stop the host ends the call's process, and the deployment runs on in its
  own unit, untouched. A call without `--async` is answered as failed, saying the host stopped, and a call
  of the same repository and commit with `attach`, once the host is back, answers what came of it.
- **A call taken up again starts nothing.** `testbed/deploy` and `testbed/deploy_waiting` declare
  `idempotent` as well, so the next host runs an `--async` call of one again, handing it `first_asked_at`,
  when it was first made (bmo-pocket's `docs/mcp-host.md`, 「The host's stop」). Unless it is a dry run or
  asked `attach`, such a call of `testbed/deploy` follows, in this order: a deployment standing for the
  deploy root's turn, of the commit or one a later commit carrying it was left for; else the record's newest
  deployment, rollbacks aside, not ended before `first_asked_at`, of the commit, or else of a commit carrying
  it. Where neither is found it answers `unchanged:` where the commit live is or carries the one asked, and
  otherwise an error saying to call again.
- **A held deployment is answered at once.** Where the deployment a call follows waits on a hold, or has no
  record yet and waits its turn behind one that does, the call ends with a first line `held:`, what it waits
  on, that it goes out by itself and how to call for it urgently or to wait for it, not marked an error. A call
  with `attach` or `urgent` follows it to its end. `deploy_waiting` and `deploy_rollback` answer the same way.
- **What it answers:**
  - **live:** where the record's deployment went live, a first line `live:` with the commit and its
    subject, then a line `rollback by` with who asked it and why where the deployment was a rollback, then the commit live before the call began where the call started the deployment, the
    reason and the unit; judged by the deployment record instead, where it names the commit asked for
    and was written after the call began;
  - **unchanged:** where the deployment laid nothing down, never `live:` for the commit asked: a first line
    `unchanged:` saying the live commit already contains the commit asked and nothing was changed, then
    `live:` with the live commit and its subject, a line naming `testbed/deploy_rollback` as what takes the
    repository back to an older release, the unit and the deployment; judged by the record's `containedIn`,
    or, where the record holds no deployment of the call's because it ended while it waited, by the
    deployment record naming a later commit that carries the one asked, as git answers in the checkout, or
    unchanged since the call began and naming the commit asked itself (「The deployment line」);
  - **not live:** otherwise, an error answer naming the deployment, its unit, its state, the stage it
    stopped in and its reason, or, judged by the deployment record, what that record names, with the
    last thirty lines of the unit's journal;
  - **a refusal of the verb,** which ends 2, a verb that ends with any other failure, and a verb that
    names no unit: an error answer carrying what the verb said;
  - **a dry run:** what the verb said.
- **What it refuses,** as an error answer before the verb runs:
  - arguments that are not its shape, a required one empty, or a commit that is not a hexadecimal name;
  - a registry that does not stand, or does not read, named by its path;
  - a repository no checkout of the registry declares, naming the names the registry's checkouts
    declare and the checkouts whose declaration does not read;
  - a repository two checkouts declare, naming both;
  - a repository whose declaration deploys nothing;
  - with `attach`, a commit of which the record holds no deployment of the repository, or a record that
    cannot be read.
- **The testbed's own deployment places it,** before the flip: the tool's executable, its manifest and
  its entries' input schemas and manuals are copied into the release's `tools/deploy/.placed/`, which is
  put into the tool host's registry for the service `testbed` with the capability `deploy` allowed.
- **Every entry ends with its host's stop** (`ends_at_stop`), for the reason `testbed/deploy` does;
  `deploy` and `deploy_waiting` alone are taken up again after it.

### Every waiting main put live: `deploy_waiting`

- **A repository's main waits where its head is not live.** For the supervisor who puts commits live in
  batches, one call puts every waiting one live: for each checkout of the machine's registry whose
  declaration reads and deploys, whose deploy record names a live commit, and whose main branch's head
  (`docs/declaration.md`, 「The main branch's head」, the remote asked first) is neither that commit nor
  carried by it, that head waits. A head a rollback holds back, the commit the rollback left or one it
  carries (「The deployment line」), does not wait, and is passed over with a line saying so. Nor does a head
  that differs from the live commit in the root `Cargo.lock` alone with no locked registry or git package
  moved, a lock that only followed what the repository builds against (`docs/checks.md`, 「The consumer
  check」): it goes live with the next change. Where the head is live or only its lock followed, the sources
  are judged (「Following a source」): a due follow-up reads `waits:` with why, an hourly one started through
  `deploy follow` and not waited for, a daily one only said. A repository the
  registry lists under one name in more than one
  checkout is passed over, said as `testbed/deploy` refuses it. A repository with no live release is
  never put live by it: adding a service to the machine is `install --add`, the owner's alone.
- **Its arguments:** `why`, a required English string naming the batch, handed to each deployment as
  `--message`, and `dry_run`, a boolean, which says what waits and starts nothing.
- **It starts every waiting repository's deployment first, then follows each to its end,** each as
  `testbed/deploy` does with the head as its commit and the same environment, binary and checkout, so
  the deployment line takes them in its own order and a deployment of the same commit already standing
  is followed rather than started again. Starting them all before following any means a deployment
  of the tool host itself, which ends the call at its stop, leaves every other one started.
- **Taken up again it starts nothing:** unless it is a dry run, it follows each repository's deployment
  found as `testbed/deploy` taken up again finds one, of any commit, and says where every other repository
  stands as a dry run does.
- **What it answers:** a line for each repository of the registry, in name order: `live:` with the
  commit where it went live, `unchanged:` with what `testbed/deploy` answers where nothing was laid down,
  `not live:` with what `testbed/deploy` answers where it did not, `waits:`
  with the live commit and the head on a dry run or the verdict of its sources, `nothing waits` where its head is live or only its lock followed, and the reason
  where it was passed over. The answer is an error where any deployment it started or followed did not go
  live; a dry run, a repository passed over and a call where nothing waits make it none.
- **What it refuses,** before anything starts: arguments that are not its shape or an empty `why`, and a
  registry that does not stand or does not read, naming the administrator as who mends it.

### A waiting deployment cancelled: `deploy_cancel`

- **It cancels one deployment of a repository and commit that waits** for its deploy root's turn or in
  the line (「The deployment line」): its arguments are `repository`, `commit` and `why`, strings and
  required, read as `testbed/deploy` reads them.
- **It finds the waiting deployment's unit by its ticket** and runs `deploy cancel` in the checkout with
  that unit, the reason and `--by` naming the session record's `holderName`, in the environment
  `testbed/deploy` runs the verb in. It then asks the unit every few seconds until it has ended.
- **What it answers:** `cancelled:` with the repository, the commit, the unit, who and why, where the unit
  ended with the testbed's record holding no deployment of it; an error saying it had begun and runs to
  its own end where the record holds one, since it took its turn before it read the mark.
- **It reads the deploy root's turn first, then the line,** so the deployment cancelled is the one that asked
  for the commit, never one that took the commit over while it waited in the line.
- **What it refuses,** each saying who may act and the next step: arguments that are not its shape, the
  refusals `testbed/deploy` makes of the repository, a commit a call left for a deployment already standing,
  saying that deployment carries it and runs to its end, a commit no deployment of the repository waits for,
  since one under way is no longer waiting and nothing waits otherwise, and whatever `deploy cancel`
  refuses, with what it said.

### A repository taken back: `deploy_rollback`

- **It takes one repository back to a release that still stands,** as `deploy rollback` does (「Going back:
  `deploy rollback`」): its arguments are `repository`, `commit` and `why`, strings and required, read as
  `testbed/deploy` reads them, `why` an English sentence written into the record and the history.
- **Its `urgent`,** a string it may take too, goes to the verb as `--urgent`.
- **It runs `deploy rollback`** in the checkout with the commit, the reason and `--by` naming the session
  record's `holderName`, in the environment `testbed/deploy` runs the verb in, then follows the deployment it
  started to its end as `testbed/deploy` follows one.
- **What it answers** is what `testbed/deploy` answers of a deployment it started, its second line naming
  who asked the rollback and why; the refusals of the verb, a release that stands no more with the ones that still stand, and a
  migration the older release cannot read, come back as an error with what the verb said.

### The deploy history: `deploy_history`

- **The deploy history is the testbed's record of deployments,** written by each deployment as it runs.
  It is made by the system, so nobody changes it or takes a deployment out of it: not a session, not a
  job, not the supervisor and not the administrator through any verb or entry.
- **`testbed/deploy_history` reads it** as `deploy history` prints it (`docs/boundary.md`, `deploy`):
  the deployments newest first, one a line, each naming its repository as the record keeps it. Its
  arguments are `repository`, a string, one repository's, named with or without a leading `bmo-`, and
  `limit`, a whole number, 20 where none is given and 200 at most. The two names of one repository are
  one repository's: a repository asked by either name keeps its deployments whichever name the record
  holds them under. A record that cannot be read answers an error naming why.
- **`testbed/deploy_history_set` and `testbed/deploy_history_remove` refuse whatever they are handed,**
  as `deploy history set` and `deploy history remove` do: an error saying the history is the system's
  record that nobody may change, and that the next step is to put the wanted commit live with
  `testbed/deploy`, or to take the repository back to a release that still stands with
  `testbed/deploy_rollback`.

## What the deploy run does, in order

1. **Check the data root and the backup directory,** and stop where either stands where it may not
   (「What it refuses」).
2. **Pick the commit.** After `git fetch`, take the commit `--commit` names, or the checkout's `HEAD`,
   and check it is on main, a release branch or a pushed release tag (「What it refuses」);
   `--local-commit` lifts that refusal with one warning line naming the commit. Read the commit's
   declaration, and stop where it does not read, names
   the repository otherwise than the checkout's, places the deployment elsewhere or deploys nothing, or
   where an env file it declares is missing. Judge the settings files the commit's `install.toml` declares and the
   machine lacks (bmo-testbed's `docs/install.md`, 「A settings file that is absent」): stop where one the live
   release did not declare cannot be filled, warn of the others, and count a file this run will write as standing
   for the env links. A rollback judges none, and a deployment an install or an upgrade makes leaves them to it
   (`--no-settings`). Check every unit link will still find its unit file. From
   here on, read the repository through its primary checkout (「The releases」). Then
   take the deploy root's turn once no other deployment of it is under way, stand in the deployment line
   until its turn comes or its bound passes, and read the deployment record
   again, ending there, live, where it names the commit (「The deployment line」). Adopt a deploy tree that
   is still a directory.
3. **Pass the gate:** the declared static check and the suite over the range from the deployed commit,
   each heavy command at the front in its lane's deployment's seat (`docs/testbed.md`, 「The front of the
   line」), with what failed run once more, on a placed
   machine where the settings name any (「Where a deployment runs」). As the build tree stands at the commit,
   the gate is also asked to begin what the release runs elsewhere, which its answer does not judge: the
   testbed's own deployment begins the build of the runners' binary there (`docs/boundary.md`, 「GitHub
   Actions' runners」). `--no-check`
   leaves it out where the caller already ran it, and so does a declaration with `gate = false`. The
   deployment asks the gate through a hand of its own, which the binary answers with the suite's
   static check and run, so a test stands in for it.
   - **A check that runs long is told.** Where the time from the start of the check to the gate's answer
     passes the policy's, the deployment sends `deploy-check-slow` to the machine's hook
     (`docs/boundary.md`, 「Events」), and goes on as it would have.
   - **The whole gate is left out where it already passed on the same ground.** A gate that passes is
     written into this machine's record (`docs/boundary.md`, 「The record」) by the deployment itself:
     the repository, the commit, the commit the range began at (none where nothing was live), the head
     of every repository the gate laid beside the tree it judged, and the tree's toolchains as the
     `toolchain` verb answers them where the gate ran (`docs/boundary.md`, 「`toolchain`」), with the
     machine it ran on. Every later gate, once it has laid its tree and read its toolchains, asks the
     record for a pass of the same repository, commit, range, heads and toolchains written within the
     policy's hours, twenty-four. Where one stands the gate runs nothing, neither the static check nor
     the suite, and the deployment says on one line that the gate is left out, naming when the pass was
     written and the machine it ran on. Anything less certain runs the gate: a sibling's head that
     moved, another toolchain, another range, a pass older than the limit, or toolchains that could not
     be read, which find no pass and write none. The suites a major change runs are never left out.
   - **The suite is left out where it already passed on the commit.** The close that landed the commit
     ran the repository's whole suite on it (`docs/testbed.md`, 「The close line」), so a passed run of
     it is taken in place of the gate's own. The run taken is the newest test run of the repository's
     whole suite (`docs/boundary.md`, 「Members」: kind `suite`, `whole`) begun on exactly the commit,
     from a checkout with no uncommitted changes to tracked files (`clean`), however long ago it began
     while the record still keeps it (`docs/boundary.md`, 「The record」: the policy's days, thirty),
     since the commit and the unmodified tree fix what it ran; where it passed, the gate runs its static
     check alone, and the deployment says on one line that the suite is left out, naming the run: its
     id, when it began, the checkout it ran in with the machine where that is not this one, and its log.
     Anything less certain runs the suite: no such run; the newest one failed, was not run, still runs
     or is gone; a run on another commit, of part of the suite, or from a tree with uncommitted changes;
     a run whose commit, tree or wholeness the record does not hold. The record is asked where the run
     would have been written (「Where a deployment runs」). The suites a major change runs are never left
     out.
   - **The gate's own suite is part of the suite where a commit was live.** It then runs over the range
     from the deployed commit, the tests the change reaches, so its run is written as not `whole` and
     never stands for a later `passed` (`docs/boundary.md`) of the commit, which only a run of the whole
     suite on it answers. Where nothing was live it runs the whole suite, and that run stands as any
     other whole run does.
   - **The gate reads the commit's committed trees.** On this machine it runs in the build tree, put at
     the commit with the trees outside the repository, the declared sibling trees among them, laid at their committed heads (「The releases」)
     before the static check begins, and never in the checkout, whose working tree may stand anywhere; on
     a placed machine it runs in the bench, made ready the same way, every file the commit does not
     track taken away there, those its git ignores among them, so an earlier gate's installed packages and
     built output never stand beside the commit (`docs/boundary.md`, 「The placed machine」). A build tree or a tree outside
     the repository that cannot be laid stops the deployment in the check stage with nothing changed.
     The build tree holds the commit and nothing another commit's setup left in it (「The releases」).
   - **The gate goes by the commit's declaration.** Its setup, its static check and its suite are the
     ones the commit declares, as the bench on a placed machine reads them from the commit too, and so
     are the sibling trees and the shared versions' checkout the bench lays beside it; the checkout's
     working tree, which may stand at an older commit or hold an edit half written, declares none of them,
     so nothing standing in a checkout changes what the gate answers.
   - **A failed gate names what failed.** Its reason, which the deployment record keeps, gives the
     step's exit; for a suite that failed, the tests its log names as failed, each with its unit, up to the
     policy's number, ten, and how many more there are; and the log the failed step wrote, as it stands
     on this machine. A gate on a placed machine asks its suite there `--json`, so the suite ends on the
     line naming its log, and a suite that failed has that log brought here as a static check's kept
     failing log is (`docs/boundary.md`, 「The placed machine」); the reason names the copy here, so it
     can be read after that machine's own logs have moved on. A suite that ran nothing, ending with exit code
     75, names no test: the reason gives the verdict its log ends on, which says why.
   - **The tree the gate reads is set up first.** The `[test].setup` steps the commit declares run
     there, in order, before the static check and the suite, so a fresh tree holds the packages its
     check needs (`docs/declaration.md`). A step that fails stops the deployment in the check stage with
     nothing changed. The gate is left out by `--no-check` or the commit's `gate = false`, and the setup
     with it. No release runs these steps (「The releases」).
   - **The gate judges the deployed repository alone.** Its formatting and its lints read the
     repository's own packages, the members of its Cargo workspace standing inside its root, and never
     a package outside it: neither a sibling repository's crate the workspace names by a path, nor the
     other members of the workspace that crate belongs to. A sibling is read only where the repository's
     own crates compile against it, at its committed head; its warnings are shown and never denied. A
     sibling's formatting or lints therefore never fail a deployment, and its uncommitted changes are
     never read, while every file of the repository's own is judged in full (`docs/checks.md`,
     「The static check」). A declaration declares no step of its own that formats or lints these
     packages (`docs/declaration.md`); one that still declares a step only repeating them, such as a
     `cargo fmt --all --check` that would follow a path dependency into a sibling's tree, has it left
     out for them. A sibling whose version has moved past the one the repository's lock names fails
     nothing, since the lock's path packages are brought to their manifests before the lints and the
     build (「The Cargo build directory」). A sibling whose committed head does not compile still fails
     the gate, since the repository's crates that depend on it cannot be checked, and the release build,
     which reads the same committed tree (「The releases」), would fail on it as well.
   - **A major change runs its consumer's suites as well.** The major of the commit's deployed version
     (「The deployed version」) is compared with the version in the deployment record of the release live
     before it; where they differ, the deployment runs `dependents --run` (`docs/suite.md`, 「The dependents of a major
     change」) after the gate and before the backup. A consumer's failure stops the deployment with
     nothing changed. `--no-check` leaves the gate out but not this run.
   Before the backup the settings files are judged again against the live release as it then stands and written,
   a machine-wide lock keeping one writer at a time; a value found nowhere now fails the check stage.
4. **Take the backup,** before anything changes (「Backups」).
5. **Prepare the release,** pruning the releases first. A release of that commit still standing is taken
   away and the release made afresh (「The releases」).
6. **Build:** the build tree's target directory marked as the release build's
   own (「The releases」), then the Cargo release build, on a placed machine where the
   settings name one and here again where a binary it built asks for a newer C library than this
   machine's (「Where a deployment runs」), then the declared `[build]` steps in the build tree, then the
   declared binaries placed into the release's `bin/`, hard-linked or copied, the ones that differ
   noted. `bin/built-from` is written last. A
   library the release build took past the limit to compile, on either machine, is a warning of the
   deployment, which goes on (「The Cargo build directory」), and so is build state the release build here
   threw away (「The Cargo build directory」). A
   build that fails stops the deployment with every service untouched, its line naming the step and
   the exit code it ended on, or the connection where that broke (「A connection that breaks under the
   placed machine」). The deployment line is let go here, what the gate began beside it is waited for, the holds
   are waited on (「A deployment that waits on a hold」) and the restart turn is taken (「The restart turn」).
   - **The wait for what the gate began** asks again every ten seconds, for ten minutes at most, and says one
     line as it begins. Where it failed or is not ready by then, the deployment warns why and goes live. An
     urgent deployment, or one made urgent meanwhile, does not wait. A rollback, `--no-check` and
     `gate = false` neither begin nor wait.
7. **The steps before the flip,** declared under `[deploy]` with that phase: each runs in the release;
   one that fails stops the deployment with nothing flipped. The holds are then asked again, the restart turn
   let go where one stands. A declaration's `quiet` command is read and given no effect.
8. **Record it** in `deployed.json` and `deployed.log` under the deploy root. The record names the repository by its
   declared name and, beside the commit, its subject, when it was laid down and the backup, the reason the deploy was made and
   the deployed version: the reason is `--message` where the caller gave one, else the commit's
   subject; the version is the one 「The deployed version」 names, read when the commit was picked. A
   relaunched session reads the reason and the version to say which unit was deployed and why.
9. **Flip the deploy tree:** confirm every unit link will resolve in the release, write a new link
   beside the deploy tree and rename it over the old one.
10. **Restart:** relink the dangling unit links, link the marked units, reload, restart the `restart`
    units and the `binary` units whose binaries changed, then the `bot` service.
    - **Every unit drains on its stop.** Asked to stop by `SIGTERM`, a unit takes no new work, ends or
      hands over what it holds, keeping what a caller re-attaches to, and then exits; work under way when
      the stop comes is drained like any other. A unit's drain is its own repository's; the deployment
      sends the stop through the service manager and waits for the unit to end.
    - With `--before-start <command>`, stop the `bot` service, run the command, then start it.
    - Wait until the declared health answers 0, until the `bot` service gives up starting, or until the
      wait's bound passes, whichever comes first. The service gives up starting where systemd holds it
      failed or inactive, or has restarted it since the wait began, which says the process the restart
      started has ended. The bound is the declaration's `health_wait_seconds`, else the testbed's policy,
      ten minutes, counted from the start of the wait: a service that stays running and never says it is
      ready, such as one waiting on a credential nobody has given it, is held to it like one that does not
      start. An ask of the health is waited for until it ends, and one still running when the bound passes
      is ended there with every process it started. Then read the unit once: up is active and running. A
      `bot` service with no health declared is up where that reading finds it running.
    - A unit that will not restart, one that gives up starting before its health answers, one whose health
      has not answered when the bound passes, or one not read running once it came up is rolled back
      (「Rollback」). The deploy output says which of them it was, how long it waited and what the last
      ask heard.
    - Then the `retire` units go.
    Where this run wrote a settings file or made a token, every unit bound to a binary is restarted, a changed
    binary or not, and an automatic rollback restarts them all back.
11. **Probe the console face,** where the declaration brings a console screen (`docs/declaration.md`,
    `[deploy.console]`): the probe asks the service as a console would, point by point, and the first
    point it refuses fails the deployment, which says the point and rolls back as a service that did not
    come up does (「The console probe」, 「Rollback」). A refusal while another service restarts is probed again
    (「A step that fails while another service restarts」).
12. **The steps after the health,** declared with that phase, in order, each run until it ends. One that
    fails while another service restarts runs again (「A step that fails while another service restarts」); one
    that fails for good fails the deployment: the deploy output says the step, its exit and what it said, the steps after
    it are not run, and the deployment rolls back as a service that did not come up does (「Rollback」),
    since what the release declares it needs once it is up did not happen. A step is written to do only
    what is due, so the next deployment runs it again from where it stands. The restart turn is let go after the
    last of them.
13. **Prune the releases.** A release that cannot be removed is a warning.
14. **Lay the placed machines' units,** where the settings name any and the release marks units for
    them (「The unit links」). What fails on one is a warning naming it.
15. **Bring every placed machine's testbed to the release,** where the deployment is the testbed's and
    the settings name any (「Where a deployment runs」). This stands after every step that could still roll
    the deployment back, so no machine runs a release this one has left. What fails on one is a warning
    naming it.
16. **Start the backup upload,** where the declaration names a remote, as a transient user unit of its
    own, `bmo-backup-upload-<stamp>-<call>`, its two parts as a deployment unit's (「Where a deployment
    runs」), in `bmo-backup.slice`, running the `backups` verb in the primary checkout (「The releases」),
    and end without waiting for it.

- **The deployment ends** with its outcome written into the progress record and the testbed's record,
  and only then sends its `deployed` event naming the commit, the flaky tests its gate found, and the
  warnings. A deployment that does not go live likewise writes its outcome before it sends
  `deploy-rolled-back` and `deploy-failed`, so an event hook that is slow never holds a deployment
  unended (`docs/boundary.md`, 「Events」).

## The deployed version

The set the repository belongs to stands at one version, which moves only at a release the owner declares
(bmo-chat's `docs/conventions.md`, 「Versions」); between releases the deployed state is the day's nightly.
The deployment names which of the two it laid, as its record's `version`, read once it has picked its
commit.

- **The version is read off the tags,** as the repository's fetch left them; no file of the commit is read for
  it. A release tag is the policy's prefix before a semantic version of major 1 or above that is a stable
  release, an alpha, a beta or a release candidate; any other tag, an upstream's kept in a fork among them,
  counts for nothing.
- **A commit a release tag names is that release.** Where release tags point at the commit itself, the deployed
  version is the newest of them, as `1.0.0` for the commit tagged `v1.0.0` and `1.1.0-beta.2` for the commit
  tagged `v1.1.0-beta.2`.
- **Any other commit is the day's nightly** of the version main leads to from the newest release tag the commit
  reaches: `<that version>-0.nightly.<YYYYMMDD>`, the day the deployment picked its commit in the platform's time
  zone, Asia/Seoul, which the testbed's policy holds as its distance from UTC. Main leads to the next unreleased
  version: the set's first release, `1.0.0`, where the commit reaches no release tag, as
  `1.0.0-0.nightly.20261124`; the version itself where that is an alpha, as `1.1.0-0.nightly.20261124` after
  `1.1.0-alpha.2`; and the minor above anything else, a stable release, a beta or a release candidate whose line
  has a branch of its own, as `1.1.0-0.nightly.20261124` after `1.0.0` and `1.2.0-0.nightly.20261201` after
  `1.1.0-beta.1`. Semver orders every nightly after the release before it and before every alpha, beta, release
  candidate and release of the version it leads to.
- **The build carries it.** The deployment hands the version to the Cargo release build, wherever it runs, and to
  every declared build step and deploy step as `BMO_VERSION`, so what the unit compiles or bundles in is the
  version its record names.
- **The nightly is a name, never a version anything declares.** No manifest and no tag holds it; which
  change is live is the record's commit, which the record names beside it.

## The console probe

A service bringing a screen to a console is held to bmo-ui's console plugin contract (bmo-ui's
`docs/console-bundles.md`) once it has started, so a release whose console face breaks the contract never
stays live. The contract is the one statement of what is asked; the probe asks the parts of it a console
meets first, as a console asks them.

- **What it asks with.** The declared `reach` command runs from the release and answers the service's base
  address, the console's credential and the service's own token. The two credentials go as bearer tokens;
  neither is written into the deployment's output, its record or its events. A service holding no token
  of its own answers none (`docs/declaration.md`, `[deploy.console]`): the probe then makes a credential of
  its own, one no service holds, asks with it where it would ask with the service's token, and says so on
  one line. A console face refuses with a 401 every call carrying neither the console's credential nor the
  console's own key, so the point holds a face to the same answer either way.
- **The release the manifest is held to.** The shared versions the declaration names
  (`[check.shared_versions]`) pin the release of the console layer every console and bundle builds on, by
  its version, its packed file and the file's sha256, and list the earlier releases it stays compatible
  with the same way; the pinned release and the compatible ones are the pin's range (`docs/checks.md`,
  「The quick checks」, `shared-versions`). A console attaches a bundle built on any release of the range,
  so the probe holds the release being deployed to the one release of the range it vendors. Shared
  versions that do not read fail the probe. Where they pin none, or the declaration names no shared
  versions, the manifest is taken as it was answered, its reading and its layer's point are passed over,
  and the deployment says so on one line.
- **The vendored release.** A release of the range is vendored where the release being deployed tracks a
  file under that release's file name whose bytes hash to that release's sha256, as every client vendors
  it; every tracked copy of the name is tried, so a stale copy beside it does not hide it. The releases are
  tried in turn, the pinned one first and then the compatible ones in the order the shared versions list
  them, and the first vendored one is the release the manifest is held to. A release tracking no release
  of the range fails the probe, naming the range's files.
- **The manifest's reading is the layer's own.** The manifest is read by the layer's shared reading of it,
  the module `console-manifest` of the vendored release, through bmo-chat's console face, which runs it by
  Bun on that release's packed file (bmo-chat's `docs/console-face.md`). The testbed carries no reading of
  its own, and takes the contract's route and the headers a console sets from the same console face, so a
  manifest the contract refuses is refused here as the layer words it.
- **The points, in order.** The first that does not hold fails the probe:

```mermaid
flowchart TD
  A[reach answers] --> B[manifest with the console's credential, no role: 200]
  B --> C[read by the vendored release's reading]
  C --> D[layer is the vendored release]
  D --> E[words, no role: 200 and a JSON object]
  E --> F[module and stylesheet, no role: 403]
  F --> G[module and stylesheet with the manifest's role: 200]
  G --> H[the four paths with the service's own token, or the probe's own where it holds none: 401]
  H --> I[the console's fit program ends 0]
```

  - the manifest at `/console-manifest`, asked with the console's credential and no owner key or role,
    answers 200;
  - the release vendors a release of the pin's range, and the manifest reads by the reading in its packed
    file;
  - its `layer` is the vendored release's version;
  - its words, asked the same way, answer 200 with a JSON object;
  - its module, and its stylesheet where it names one, asked with the console's credential and no role,
    answer 403; where the manifest names share reads they answer 200, since a reader with no sign-in
    loads them;
  - the same, asked with the manifest's role as `Owner-Role`, and an owner key as `Owner-Key` where the
    manifest asks for one, answer 200; the owner key is the testbed's own subject, `service:testbed`, which
    names no person;
  - the manifest, the words, the module and the stylesheet, asked with the service's own token and the
    manifest's role, answer 401, and so do they asked with the probe's own credential where the service
    holds no token. Only these four paths are asked so: a service whose API prefix is its root still
    answers its own token on every other route;
  - the console live on this machine opens the screen, as its fit program tells (below).
- **The live console's fit.** The console's release holds a program at `console-fit/fit.js` under this
  machine's data root. The probe runs it by Bun and hands it on its standard input one JSON object:
  `address` and `token`, the reach's base address and console credential, and `name`, the manifest's name.
  Ending 0 holds the point. Any other end refuses the release with what the program wrote on its standard
  output, or on its errors where it wrote nothing there, both credentials taken out. Where no such program
  stands, the point is passed over and the deployment says so on one line.
- **A wait that runs out is a refusal.** Each ask waits the policy's seconds, thirty, for an answer, as a
  console leaves out a service that does not answer.
- **How a refusal reads.** The deployment fails at the stage after the health, naming the point, what it
  asked and what came, and rolls back where a `bot` service stands to restart (「Rollback」). A repository
  with no `bot` service fails the same way with nothing rolled back.

## What a deployment says of itself as it runs

- **Every run writes where it stands into one progress record,** `deploy-progress.json` under the
  deploy root, or the file `BMO_DEPLOY_PROGRESS` names, from the moment its turn in the deployment line
  comes (「The deployment line」). A reader needs only the file and the run's process.
- **It names from its start every stage the run means to pass,** its plan: `check`, `backup`, `tree`,
  `build`, `before`, `restart`, `stay-up`, `after`; `rollback` is never planned. A run of `deploy rollback`
  plans no `check`, and no `tree` or `build` where the release it goes back to is whole. Each stage is written
  with when it began.
- **Each heavy step is written as it begins and as it ends,** with its exit code, how long it waited
  for its turn and how long it ran, under the stage it ended in. A heavy step that neither writes nor works for
  the silence limit while it holds its lane's turn is ended as hung and fails with exit code 124
  (`docs/testbed.md`, 「A holder whose command falls silent lets go」). A step whose command a signal
  ended is written with exit code 1, and the gate's lines for it name the signal in place of an exit
  code (`docs/checks.md`, 「The static check」). Steps are named by their declared
  English ids. A declared step the static check left out as repeating the Cargo workspace check is
  written as passed, exit 0 with no wait and no run (`docs/checks.md`, 「The static check」).
- **While it waits on a hold** the record names each in `held` (the hold's id, the repository declaring it,
  what it said and since when), and an urgent one names `urgent` (who and why); `held` is empty once it waits
  no longer.
- **It ends with an outcome:** `live`, `rolled-back`, `failed`, or `stopped` where nothing went live by
  the run's own judgement, with the reason beside it. A run that laid nothing down because the live commit
  already contains the one asked for ends `live` with `containedIn` naming the live commit (「The deployment
  line」).
- **What a failed step said is quoted from its end,** to the length the policy names: a command says why it
  failed last, so the end of a long build output is the part that tells what stopped the run. A step ended as
  hung names that first, ahead of everything it wrote before it fell silent.
- **A run that dies leaves its progress record unended.** The file names the machine's mark for the process
  that wrote it beside that process's number, so a reader takes the record as cut off once the number
  carries another process or none, and does not wait on the next run to write over it; the record itself
  is never ended by a reader.
- **A record is carried on only while the run that began it stands,** since that run is the one that ends
  it. A deployment started inside the unit of a run whose process has gone begins a record of its own,
  which it ends itself, and that record stands in the file in place of the cut-off one; what the gone run
  reached is read from the testbed's record, where its deployment is ended by the record's own rule
  (「The deployment line」; `docs/testbed.md`, 「A holder that dies lets go」).
- **The testbed's record holds the same,** written with every change of the progress record as the
  deployment the HTTP service answers, with every line the run says as one of its log lines, and,
  before every unit the run stops or restarts, a restart naming the unit and why, for the unit to read
  as it starts again (`docs/boundary.md`, 「The record」).
- **A deployment whose own process never ended is ended in the testbed's record,** not here: as the record
  is written to again it ends one it still holds `running` whose process is gone, `killed` where the
  machine saw it go and `lost` where the machine restarted while it ran, so its release is no longer held
  out of the prune as one a deployment under way stands in, and `deploy history` says what the machine can
  of how it ended (`docs/boundary.md`, 「The record」;
  「A holder that dies lets go」).

## A deployment cut off in the middle

- **`deployed.json` then names a commit the `bot` service has not started on.** The record is written
  once the release is built, just before the flip, so the deploy tree stands on the new release or the
  one before, while the service is still the one that started before, or is down.
- **A cut before the flip leaves the live release serving;** the half-made release is made afresh by the
  next run of its commit.
- **The remedy:** `deploy --commit <that commit>` takes the release still standing, flips onto it again
  and starts the service on it.

## Rollback

- **When:** a unit cannot be started or restarted, the `bot` service gives up starting before its health
  answers, its health has not answered when the wait's bound passes, it is not read running once it came
  up, the console probe refuses it, or a step after the health fails, the last two for good (「A step that fails
  while another service restarts」). A repository with no `bot` service
  has nothing to restart, so a probe or a step after the health that fails there fails the deployment with
  the tree left on the new release, and the output says so.
- **What the deploy output says first,** so the reason survives the rollback: what was waited for and
  what the last ask heard; the unit as systemd holds it, its state, its main process, its restarts and
  last exit status; the machine's load and its pressure stalls; the tail of the service's journal since
  the restart.
- **The deployment rolls back to the release that was live before,** at once, keeping the restart turn until
  the rollback has ended:
  1. stops the service that did not come up;
  2. flips the deploy tree back onto that release, which a deployment never prunes, and relinks the
     dangling unit links, with no setup and no build;
  3. writes that commit back as the deployment record, with a line in the log saying it was a rollback;
  4. reloads the units and restarts the service, with the `binary` units whose binaries differ between
     the two releases;
  5. waits for the health again, under the same bound, and reads the unit the same way.
- **The release tree and the service manager are reached through two hands,** one for the tree and one
  for the services, so a test drives a rollback with stand-ins for both.
- **It moves the code alone.** Data the failed release wrote stays; the backup the deployment took
  before anything changed stays for the case where that is not tolerable.
- **What is not rolled back:** a first deployment, a deployment with `--before-start`, and a release
  that no longer stands or a flip that fails, where the service is left down and the event says so.
- **Nor a deployment a later one has overtaken.** Deployments of one repository pass the line one after
  the other but wait for their services side by side, so a later one can flip the tree, write its record
  and restart the service while an earlier one still waits. Where the deployment record no longer names
  the commit that failed, the tree and the service are the later deployment's: the earlier one fails,
  saying which commit the record names now, and leaves them untouched, stopping nothing.
- **It sends a `deploy-rolled-back` event** naming the commit that failed, why, the commit rolled back
  to, whether the service answers now and the journal to read, and the deployment still fails with a
  `deploy-failed` event.
- **Going back by hand** is the rollback verb's (「Going back: `deploy rollback`」).

## Going back: `deploy rollback`

- **`deploy rollback --commit <commit> --why <reason>` takes the repository back to a release that still
  stands,** run in the repository's checkout like the deployment itself, `--by` naming who asked where the
  caller is not the process's user. It is a deployment of that release on the deployment's own road: the deploy
  root's turn and the deployment line, the backup, the steps before the flip, the record, the flip, the units
  and the health wait, the console probe and the steps after the health, as 「What the deploy run does, in
  order」 says, and a release that fails its health is rolled back as any deployment's (「Rollback」).
- **What it leaves out:** the gate and the dependents' suites, since the release went live once already; both
  prunes of the releases, so the releases it may go back to next still stand; and, where the release is whole
  (「The releases」), the preparing and the build: the release is flipped onto as it stands. A release that stands
  but is not whole is prepared and built afresh, as a deployment's.
- **It moves every unit of the repository together:** every `binary` unit is restarted with the `restart`
  units and the `bot` service, whether or not its binary differs, so nothing keeps running from the release
  being left.
- **A deployment waiting behind it never takes it over, nor it them:** its ticket says it goes back, so no later
  deployment is joined into it and it is joined into none (「The deployment line」).
- **It is recorded as a rollback.** The deployment record names the commit gone back to and the commit it was
  taken back from, the one an earlier rollback still holding left where one does, which holds every later
  deployment of that commit or one it carries off (「The deployment line」); where the commit gone back to
  carries that one, nothing is held; the log's line says it was a rollback from that commit, by whom and why; the testbed's record holds
  the deployment with who asked and why, which `deploy history` prints; and the `deployed` event carries the
  same in its detail.
- **What it refuses, before anything changes,** each with exit code 2 and a line saying why:
  - a release that stands no more, naming the releases that still stand and which one is live;
  - the commit already live, and a repository with nothing live;
  - a migration the older release cannot read: a file the release being left declares among its store's
    migrations (`docs/declaration.md`, `[test.database]`, `migrations`) that it adds or changes against the
    release gone back to, unless the same declaration names it among the migrations an older release reads all
    the same (`rollback_safe`). The refusal names each such file;
  - from a harness's shell, as the deployment is (「What it refuses」); a harness's session goes back through
    the hosted tool (「A repository taken back: `deploy_rollback`」).
- **A commit outside main does not refuse it** (「What it refuses」): the release went live once already.
- **The refusals are judged twice:** in the caller's own process before any unit starts, so the caller reads
  them at once, and again once the turn comes, against what is live then.

## Taking a repository off: `deploy remove`

- **`deploy remove` takes a repository's deployment off the machine it runs on,** run in the
  repository's checkout like the deployment itself; `remove` is the same verb under its own name, which `bmo remove`
  reaches. It is the inverse of what deployments laid: what
  the repository's own removal steps undo of its own (a standing line it declared in another service,
  a registration it made), the unit links into its deploy tree, and the deploy tree.
- **It plans by default and changes nothing:** every act it would make is printed `planned`, one line
  each. `--yes` makes them, each printed `doing` as it starts.
- **What it does, in order:**
  1. **The removal steps** the live release's own declaration carries, `phase = "removal"` in
     `[[deploy.step]]` (`docs/declaration.md`), each run from the live release in their order. The
     steps are the live release's and not the checkout's, since what goes is what that release laid. A
     step that fails is said with its exit code and what it printed, and the removal goes on, so one
     service that cannot be reached never leaves the rest standing.
  2. **The units:** every unit link into the deploy tree (「The unit links」) is stopped, disabled and
     unlinked, a link that will not go said and passed over, and the service manager reloaded once.
  3. **The deploy tree:** the deploy root with its releases, its record, its log and its build tree,
     through the guarded removal (「What it refuses」).
- **What stays:** the data root and everything under it, the checkout and its git history, a unit laid
  on a placed machine (「Where a deployment runs」), which that machine's own removal takes, and every
  registration the repository's removal steps do not name.
- **A repository with no live release** has no removal steps to run and says so; its unit links and its
  deploy root, where any stand, go all the same.
- **It is refused from a harness's shell,** as the deployment is (「What it refuses」): taking a service
  off is the administrator's act, never a job's.
- **Its exit code** is 0 once every act ran, a step that failed among them, 1 where the guarded removal
  refused the deploy root, and 2 where it is refused before anything is done: from a harness's shell, or
  for a repository that deploys nothing.

## What it refuses

- **A harness's shell.** A process a harness started, `CLAUDE_PID` set, is refused before anything is
  done, by the deployment and by `deploy cancel` alike. A harness's session deploys and cancels through
  the hosted tool (「The hosted deploy tool」).
- **A checkout with uncommitted changes to tracked files,** where the run takes the checkout's own
  `HEAD`; a run handed `--commit` reads nothing of the open files.
- **A commit outside main,** which `--local-commit` lifts for the run asked with it. A commit is
  deployed where one of these holds: the remote's main branch holds it, main being the branch the
  checkout's declaration names (`check.main`), never the deployed commit's own; a
  `release/<major>.<minor>` branch of the remote holds it; or a release tag points at it and any branch of
  the remote holds it. The branches are the remote-tracking ones of `origin`. Any other commit is refused,
  saying the branches that hold it, or that none does, and that it is to be merged into main and main's
  commit deployed. A commit only on this machine can never be fetched again if the disk dies, and a
  release laid from one is not recoverable from the remote. Asked with the word, the run says one warning
  line naming the commit and where it stands, which stands in the deploy output and in the `deployed`
  event's warnings (「What the deploy run does, in order」). The word lifts this refusal alone: every other
  refusal above stands. A rollback is not refused for it, its release having gone live once already.
- **A unit link the commit would leave dangling** with no single file of its name to relink to.
- **A data root inside a git work tree,** and **a missing env file** the commit's declaration links.
- **A settings file the live release did not declare and that cannot be filled,** and one that is to be written
  while another live release's `install.toml` does not read.
- **A commit whose declaration does not read,** names the repository otherwise than the checkout's,
  places the deployment elsewhere than the checkout's does, or deploys nothing. The two names of one
  repository, with and without a leading `bmo-`, are one repository's: a commit that only adds or takes
  off the prefix names the checkout's own repository.
- **A deploy root another repository holds.** One deploy root is one repository's: its record names the repository
  whose release it stands on, and a repository of another name whose declaration names the same root is refused
  before anything changes, from a checkout and from an artifact alike, so it never lays its tree over the live one.
  The two names of one repository, with and without a leading `bmo-`, hold the root for the same one. A record
  that names no repository holds the root for none.
- **A backup directory inside the data root or inside a git work tree.** Every file the backup writes
  and takes away again, its staging, its scratch, a part file and a backup that failed, goes through
  the guarded removal, which nothing inside the data root passes.
- **Any deletion inside or above the data root.** Every deletion the deployment makes goes through one
  guarded removal that refuses both directions.

## Backups

- **The backup is taken by the deployment, before anything changes,** into the backup directory:
  `<name>-<date>-<time>.tar.zst`, the name declared, a two-digit ordinal added where two are taken in
  one second. A backup named for the repository's name without a leading `bmo-` is that repository's
  backup still, and the upload and its rotation read the two names as one.
- **What goes in:** the declared snapshot command's output first, the copy and its manifest the command
  writes into a scratch directory, held in the archive as `.backup-snapshot/`; then the data root packed
  as it is, the declared exclusions left out.
- **How it is compressed:** one tar stream through `zstd -T0` at level 3. A file that changes while tar
  reads it goes in as it stood, which tar ends with exit code 1, a backup taken; any other tar failure
  fails the deployment with nothing changed.
- **Read back as it is packed, once:** every byte written is also hashed and decompressed through a
  second zstd and tar, which take the snapshot out again; the file is then read back from disk and
  hashed again, and the snapshot held to its manifest by the declared verify command. Any mismatch
  deletes that backup and fails the deployment.
- **Each part is timed apart** and written as a step of the progress record: `snapshot`, `pack`,
  `check`.
- **The backup directory is readable by the user alone,** since it holds env files.

## Sending backups away

- **The `backups` verb,** started by every deployment as its last step in a unit of its own, and run by
  hand the same way.
- **One at a time:** a run that finds another going waits for it to end, however long it takes, saying
  so every thirty seconds, then works on what it left.
- **What it sends:** every backup in the directory not yet confirmed, newest first, unless as many newer
  ones as are kept already stand remotely.
- **A copy is confirmed only once read back.** The local file's SHA-256 is taken; it is uploaded with
  that checksum as the object's `sha256` metadata, unless an object of its name already stands and
  reads back matching; the object is read back whole and its size and SHA-256 must match; a match
  writes a receipt beside the backup, `<name>.sent`, holding the checksum, and a mismatch removes the
  object.
- **Then the rotation:** remotely, every object past the newest kept, five unless declared, is removed;
  locally, every backup but the newest is removed with its receipt, or where as many newer copies as
  are kept stand remotely.
- **A failure never touches the deployment,** which ended before the upload began. A step that fails
  leaves its backup on the local disk, the run goes on with the others, and a `backup-upload-failed`
  event names each backup, the step and what the command said.
- **Remote storage** is an S3-compatible bucket reached through the AWS command with a profile, both
  declared.

## The Cargo build directory

- **One build root holds every checkout's builds:** `~/.local/share/bmo/cargo-target` unless
  `BMO_CARGO_TARGET_DIR` names another. Each checkout that builds through the Cargo verb builds in a
  directory of its own under its `checkouts/`, its build directory and its target directory at once.
  Cargo holds one lock over a build directory for the whole of a build, so a directory of its own is
  what lets the checkouts' builds run side by side, each in its own seat. A dependency from a registry or
  a git source is shared between those directories through the machine's store (below).
- **A project built apart from its checkout's workspace** builds under `projects/` in the checkout's
  directory, one directory a project, recording the project's path as a checkout's directory records the
  checkout's. Its units fall under the checkout directory's prune rules, build locks, ceiling and keepers.
- **A build keeps incremental state in every profile,** as Cargo's own default for the development and
  test profiles does and as its `incremental` setting allows a release. The Cargo verb sets
  `CARGO_PROFILE_DEV_INCREMENTAL`, `CARGO_PROFILE_TEST_INCREMENTAL` and `CARGO_PROFILE_RELEASE_INCREMENTAL`
  to `true`, over the profiles' own word, unless its caller already names them. A checkout is built
  again after each small change, a deployment's bench after each commit, and with the state kept the crate
  that changed is compiled in a fraction of the time. The state stands in the checkout's directory, one
  session a crate, and the prune takes it back from a working checkout once it has stood unchanged for its
  span. A deployment's release build is the same crates after each commit, so with the state kept in its
  bench it compiles the crate that changed in seconds where the whole of it is minutes. The one variable
  that sets incremental state for every profile is never set, since the compile cache refuses to run under
  it.
- **What a stopped compile left is thrown away, not built on.** rustc writes some files of its last finished
  incremental session in place (rust-lang/rust#81280), so a compile that is stopped changes state that had
  finished, and a later build on it fails to link or makes a wrong program. Before each start of a compiling
  command of the Cargo verb, of a consumer check's build and of a deployment's release build here, in the
  profile directories it builds in and under Cargo's build lock:
  - a crate whose latest finished session holds a file written after its `work-products.bin` loses its
    incremental directory;
  - a profile directory without the `.left-state` mark whose state holds `*.pre-lto.bc` files is emptied once;
  - a build that then fails on what its compiles recorded as a metadata error, the compiler stopping by itself
    or a link error naming a missing or doubled symbol the compiler made has its profile directories emptied
    and is run once more, taking nothing from the store. A failure of the code, and a run that was not
    started, was ended by a signal or was ended as hung, is not run again.

  Emptying takes `incremental`, `.fingerprint`, `deps`, `build` and `examples`. Each thing thrown away is told
  on a `notice:` line, which a deployment holds as a warning.
- **A slow library is named.** After a passed build of a profile other than the development one, the Cargo
  verb writes on standard error a `notice:` line for each library it compiled for longer than the limit,
  with the time it took, read from the times Cargo leaves in the profile directory's fingerprints.
- **The consumer check's trees build in one directory for each consumers folder** (`docs/checks.md`, 「The
  consumer check」), with no workspace wrapper, so the trees of a folder share what they compile. A check in the
  first folder writes a deployment's mark into its directory, so it is kept as long as a deployment's checkout;
  the other folders' directories are pruned and held under the size ceiling as a checkout's. A check built on
  a placed machine uses that machine's own consumers folders and their directories.
- **A checkout's directory says which builds stand in it.** After each `check`, `clippy`, `test`, `build`,
  `nextest` or `bench` the Cargo verb started, passed or not, its `built.json` holds for that kind of build,
  `check` or `build` in the profile directories it builds in, the units those directories then held and when
  it ended. The build is taken to stand while that mark is no older than the span a prune leaves a unit and
  most of its units are still there; `status --fill` answers it (`docs/boundary.md`, 「`status`」).
- **A dependency compiled in one checkout is not compiled again in another** where the machine has the
  compile cache the Cargo Book names for sharing built dependencies between workspaces, `sccache`, on its
  search path: the verb names as `RUSTC_WRAPPER` a wrapper, written under the build root's
  `compile-cache/sharing/`, apart from the path a binary of an earlier version writes its own at, that
  hands each compiler call to it. The cache keeps what is compiled without
  incremental state, which is every dependency from a registry, and passes the workspace's own crates
  through. A caller that names `RUSTC_WRAPPER` keeps its own, a machine without the program builds as it
  always did, and one without `flock` names the program itself. The cache is the program's own, in its own
  directory and under its own size limit (「The compile cache」); each checkout's directory still holds the
  units its builds stand on.
- **Whether a build stands built is asked of Cargo,** with the build's own words and variables, in no turn,
  through a second wrapper under `compile-cache/` that refuses every compile Cargo asks for, which it knows by
  the message form Cargo wants, and lets the compiler answer about itself and a build script probe it: the
  asking passes only where nothing is left to compile.
- **One store holds each registry unit once a machine:** the profile directories standing at the build
  root. A build goes through it only where its compiler calls go through the gate's wrapper.
  - **A shared file** is a library in `deps/` or a build script's program, one file linked by the store and
    the checkouts, with no write permission. The wrapper unlinks such an output of a compiler call before
    the compiler writes it. Everything else of a unit is copied, what a build script wrote among it, with
    its modification time kept, since Cargo judges freshness by those times.
  - **A passed build gives** its finished units of the packages its lock takes from a registry or a git
    source, a path package's name excepted. Each unit's fingerprint directory, in the store and in the
    checkout, names its version and the versions of the units it was built from, and a unit is given only
    where each of those stands in the store in that version.
    A unit the store no longer holds goes back under the version the checkout's names, so that the units
    built from it can be laid again, where the versions it was built from are those standing and Cargo has
    not written its fingerprint since it got the version; any other unit given gets a new version and takes
    the units built from the old one out. A unit the checkout got from the store and Cargo built again
    replaces the store's, as does the checkout's for a store unit built from other versions than stand there,
    which nobody can be laid. Otherwise a unit the checkout built apart from the store's leaves the store's
    as it is.
    A build that built no such unit since the last whole giving, recorded in the checkout's directory as
    `shared-given.json` under the giving rule it was made by, takes no lock and reads no unit; after the
    rule changes, a checkout's next build gives whole again.
  - **A checkout is laid** before Cargo runs, where its lock's sourced packages or the command's profile
    directories differ from the last laying, recorded in its directory as `shared-laid.json`: every store
    unit of a sourced package whose dependencies are laid in the versions it names. A unit the checkout holds
    whole stays as it is: one Cargo finished, on units that are whole there and not compiled since. A unit of
    the checkout built from one laid anew is removed, a checkout's own crate by its fingerprint alone, so
    Cargo compiles it again.
  - **Both take Cargo's build lock** of the checkout's profile directories and then of the store's, the
    store's waited for up to 30 seconds and the checkout's not at all; a step that does not get them is
    passed over. Neither fails a build.
- **Every build goes through the Cargo verb,** which sets the build directory for whatever checkout it
  runs in, a scratch clone as much as a repository of the umbrella. A build typed outside the verb,
  plain `cargo`, lands in the checkout's own `target/` and shares nothing; such a `target/` is a
  stray the prune takes away.
- **A sibling that resolves elsewhere is compiled again.** Cargo knows a path package by the path its
  manifest names and judges it fresh by its files' times, so a link on that path pointed at another
  checkout of the sibling, as a job tree is linked to a checkout its job holds, would leave the build on
  what it compiled before. The Cargo verb records in the checkout's directory, as `outside-sources`, where
  each path the checkout's manifests lead outside it resolves, and where one resolves elsewhere than at
  the last build, it drops Cargo's record of every package of that sibling's repository, in every
  profile, before Cargo runs, so those packages and what stands on them are compiled again. A directory
  with no record yet only gets one.
- **A lock's path packages follow their manifests.** A package Cargo reads from a path, a sibling
  repository's crate or a base library, stands in the lock at the version its manifest names, and the
  sibling moves that version with commits of its own. So before a command that holds the lock, one
  naming `--locked` or `--frozen`, the Cargo verb lets Cargo resolve the workspace offline and write the
  lock just before the command starts, and keeps what it wrote only where the path packages alone moved:
  every package from a registry or a git source stands in it as it stood, and so does the lock's own
  format. The resolution is Cargo's update of the workspace with nothing freed to move, which fetches no
  package's source, so a machine whose cache lacks the source of a package none of its builds compile
  aligns its lock as every other does. It reads the registry's index from the machine's cache first, and
  where that cache names no entry a registry package of the lock needs and the command may reach the
  network, one naming neither `--offline` nor `--frozen`, it resolves again reading the index online. The
  verb then says on one line which path packages moved, from which version to which. Where anything else
  moved, or Cargo could not locate the workspace, read its lock or resolve by either road, the lock is put back
  byte for byte, the verb says on one line why it left the path packages as the lock holds them, and the
  command judges the lock as it stood, so a registry package's lock is held exactly as `--locked` holds it.
  Once the command ends, the lock is put back as it was found, unless something else has written it
  since, so the checkout's tracked files never change under a check and a deployment never finds its
  checkout holding uncommitted changes a check left (「What it refuses」). A lock that already matches
  its manifests is left untouched, and so is the lock of a command naming its manifest by
  `--manifest-path`. The release build and `pack`'s build (`docs/artifacts.md`, 「The floor」) do the same in the
  build tree around their runs (「The releases」), and a run of the suite that tests a crate does it once around the whole run, since its
  crates' tests run outside the verb and may run Cargo themselves (`docs/suite.md`, 「Heavy units run in a
  lane of one」), so a
  sibling's new version fails no gate, no check, no suite, no release build and no pack.
- **Removing what a build superseded.** After a build, check, lint, test, bench or run the Cargo verb
  carried has passed, the units of the checkout's own crates that its earlier builds left and this one
  replaced go. What a build stands on is Cargo's own word, its JSON messages, asked for with the same
  words on the lock's path packages brought to their manifests as the command itself ran on them. A record in the
  checkout's target directory names, for each shape of build, the unit its last build stood on at each
  place, with the generation it was built in. The removal takes Cargo's build lock only where no build
  holds it at that moment, leaving what it found to the next build otherwise; it stands in no queue of
  its own, and never fails its build.
- **Both of Cargo's layouts are read:** the prune, the removal after a build and the forgetting of a moved
  sibling find a unit by the hash in its names under `.fingerprint/`, `deps/` and `build/`, and as the folder
  `build/<package>/<hash>/`.
- **The prune,** the `prune` verb, run every five minutes by `bmo-cargo-prune.timer` in `bmo-upkeep.slice`
  where one is due (below),
  choosing what goes while it holds no lock and then removing it one thing at a time (below), never standing
  in the testbed's line, removes:
  - from a profile directory standing at the build root itself, a unit of a checkout's own crates no live
    checkout's record names, built more than half a day ago, and any other unit no build has read for
    two days, or `--older-than` days, never a day or less;
  - from a profile directory of a live checkout's own directory the same: a unit of the checkout's own
    crates no record names, built more than half a day ago, and any other unit no build has read for the
    span, a deployment's checkout's spans counted back from its last deployment's build (below). A build
    leaves a unit behind each time a crate of the checkout changes, so without this a checkout's directory
    grows with every build it has made. A shared file (below) says nothing of when a checkout's unit was
    read, as another checkout's read moves its times;
  - incremental state superseded or idle, before anything else and whether or not the rest is due
    (「Incremental state」 below);
  - incremental state unchanged for three hours, or `--incremental-older-than` hours, at the build root
    and in each live checkout's directory, a deployment's checkout's counted back the same way, where a
    crate's whole incremental directory stays while a unit the checkout stands on may have written it (below);
  - the directory of a checkout that no longer exists, a deployment's bench removed among them, since no
    deployment builds there again, and likewise the directory of a project its checkout no longer holds;
  - the whole `target/` directory of a live checkout or of a project inside it, a stray a build typed
    outside the Cargo verb left, where it stands apart from the build root, no Cargo process and no testbed
    run is working in the checkout and neither it nor the checkout's `target/` carries a release build's
    mark, each asked again just before it is removed where it stands, since the prune's other reading may have
    taken minutes since it was found;
  - never a unit a live checkout's current outputs or record stand on, nor anything Cargo does not name
    by a unit hash, nor a `target/` a Cargo process or a testbed run is working in or that is the build root
    itself, nor a deployment's build tree's `target/`, which carries the release build's mark and goes only
    by its own span (「The releases」), nor anything in the directory a running deployment builds in.
- **A deployment's checkout keeps what its last deployment built there.** A deployment's checkout is one a
  deployment has built in within the span a deployment's build tree keeps its target directory, three days
  (「The releases」): the Cargo verb, run for a command standing at the front (`docs/testbed.md`, 「The
  front of the line」), writes a mark into the checkout's directory under the build root at every such
  command, so the mark's time says when a deployment last built there. A deployment's bench on a placed
  machine and the checkout a deployment checks here carry it, and so does the release build there, which
  builds in its bench's directory. Such a directory is read only when its repository deploys, so the
  prune's rules judge it by their spans counted back from the mark's time instead of from now: what the
  last deployment's builds read or wrote stays however long ago that was, and what only earlier
  deployments' builds left goes once the span before the mark has passed it. A crate no deployment's build
  compiled anew keeps a session as old as it was, so its incremental directory stays while a unit may have
  written it that the records name or that such a unit is built from, as the fingerprints name it. A unit may
  have written a directory of its target's crate name last changed within the unit's last compile, from its
  `invoked.timestamp` to its outputs, or before it where that compile did not succeed. While the disk has its
  room free, these checkouts keep their incremental state to a limit of their own
  (「Incremental state」 below).
  - **A lock that moved leaves a crate's whole incremental directory behind.** A crate's incremental state
    stands in a directory named by the crate's hash, which changes whenever a package the crate is built
    from moves, a sibling's path package among them; Cargo opens a new directory for the new hash and
    never removes the old one. The counted spans take those, since no build after the change writes them and,
    in a deployment's checkout, no record names the old hash's unit.
  - **Once the mark is older than the span,** no deployment has built there since, and the directory is a
    working checkout's again, its spans counted from now; a deployment building there marks it again.
  - **Nothing goes from the directory a running deployment builds in,** by the rules or the ceiling: the
    source checkout or the build tree of a deployment of the machine's registry whose progress record holds
    a run without an ending whose process is alive.
  - `--all`, run by hand, still clears it.
- **A close bench keeps what its last close built there.** A run in a close bench (`docs/boundary.md`, 「The
  close's benches」) writes a mark of its own into the checkout's directory under the build root at every Cargo
  command, and for the prune policy's span, three days, the rules judge that directory by their spans counted
  back from the mark's time. The idle limit on incremental state takes from it all the same.
- **The same prune takes the deployments' build trees' target directories** that have outlived their
  span (「The releases」). It finds the deploy roots through the machine's registry of checkouts
  (`docs/suite.md`, 「The dependents of a major change」): each checkout's declaration names its deploy
  root, and a deploy root several checkouts name is read once. A registry that does not read is said and
  passed over; a checkout whose declaration does not read or deploys nothing names no deploy root. The
  removal is the guarded one (「What it refuses」), and `--all` and the spans of the build root do not
  change it.
- **A profile directory stands in the build directory or in a named target's folder there,** as
  `<target>/<profile>`, and in each checkout's directory the same way. The prune reads both, and `--all`
  clears a target's folder as it does a profile directory, leaving its locks and what a build holds.
- **Incremental state is held down by every prune but `--all`,** a timed one that is not due among them,
  each removal made as below and passing over a profile directory a build holds:
  - a crate keeps its latest finished session and that session's lock alone; a crate with no finished
    session is left as it stands;
  - the checkouts none of whose sessions changed for an hour keep 20 GB of incremental state together (the
    prune policy's). While they hold more, a checkout's state goes whole: the working checkouts' first, then
    those that passed a check lately, then the close benches', the deployments' checkouts' last, each
    kind's longest unchanged first;
  - while the disk holding the build directory has free at least the room the ceiling always leaves free
    (「Its ceiling is a setting of the machine」 below), the deployments' checkouts stand apart from that
    20 GB and keep a tenth of the disk's size together, never less than 20 GB, their longest unchanged going
    first. With less free than that room they share the 20 GB;
  - nothing goes from the directory a running deployment builds in, and no idle state of a checkout whose
    command holds or waits for a seat of the machine's turn, whose close stands in a close line or whose
    built program is running;
  - the limit is each build directory's own, so each machine holds its own.
- **A timed prune runs only where one is due.** The timer runs `prune --when-due`, which first reads what the
  directory holds against its ceiling and when the last prune ended, and prunes only where the directory
  holds more than its ceiling, the deployments' checkouts more than theirs where the machine sets one, or
  the last prune ended at least the prune policy's span ago, two hours. Otherwise it says on one line what
  the directory holds of its ceiling and how long ago it was last pruned, removes nothing but the
  incremental state above.
  - **It keeps to this machine.** Due or not, it trims nothing and reaches no placed machine, so neither a long
    trim nor a machine that does not answer holds back the next timed one. Each of those has a timer and service of
    its own, `bmo-disk-trim` running `prune --trim` and `bmo-placed-prune` running `prune --placed`, every
    five minutes.
  - **It is what bounds the directory between two whole prunes.** A day of many checkouts building at once
    fills the directory by gigabytes a minute, so a prune spaced hours apart would let it stand over its
    ceiling by as much as the disk has free. Read every five minutes, the directory stands over its ceiling
    for no longer than the growth of five minutes and one prune, while the rules counted in days and hours
    still run at least every two hours.
  - **Reading what the directory holds costs a walk of it,** seconds on a directory of a hundred gigabytes,
    with no lock held and at the slice's idle priority, so no build waits on it.
  - **When the last prune ended is the modification time of a mark** the prune writes at the build root once
    it has pruned, a dry run excepted, whether timed or run by hand. A build root holding no mark is due.
- **The filesystem is trimmed where its last trim is old enough,** by `prune --trim` and after a prune run by
  hand that is not a dry run: where the prune policy's trim span, two hours, has passed since the last
  trim began, or no trim is recorded, and after every `--all`. Otherwise the prune says on one line when the
  filesystem was last trimmed. A trim takes every free block of the filesystem, whatever freed it, so one
  trim gives back what every prune before it freed. When the last trim began is the modification time of a
  second mark at the build root, written as the trim command starts, so a trim that failed is tried again at
  the same span. A prune run by hand trims once its removals are done. The trim
  runs the prune policy's
  trim command, which runs `fstrim` through `sudo`, on the build root, and the free blocks of the filesystem
  holding it go back to whatever that filesystem stands on. On a virtual disk, as a WSL machine's is inside its host's drive,
  the disk file then shrinks on the host drive. Without the trim, the blocks a prune frees stay allocated
  in the disk file, so the host drive does not get them back.
  - **It belongs to the verb,** which holds the span, the lock and the event, so the timed trim and the one
    after a prune by hand are one trim.
  - **The trim needs root,** so it goes through `sudo` with no password prompt. Where `sudo` refuses, or the
    disk takes no trim, the prune says what was said on a line and sends a `disk-trim-failed` event naming
    the build root (`docs/boundary.md`, 「Events」); the prune's outcome does not change.
  - **A disk that has gone long untrimmed can take minutes,** and whoever runs the trim waits for it to end,
    which the timed prune never does.
  - **One trim runs at a time.** The trim holds a lock on a file at the build root, handed to the trim command
    as its standard input, so it stays held until the command ends even where the prune is killed first. A
    prune finding it held says so and starts none, `--all` included, and a clear leaves the file standing.
  - A dry run, a refused prune and a build root that does not exist trim nothing.
- **One prune at a time removes from a build directory,** since two would each free the same excess. It holds a
  lock on a file at the build root until it ends; another prune finding it held says so and removes nothing,
  ending with 0 given `--when-due` and with 75 otherwise. A dry run, `--trim` and `--placed` take none. A prune
  run by hand holds it through its trim and the placed machines' sweep, so timed prunes remove nothing meanwhile.
- **A build waits on a prune only for the moment one thing is taken from its directory.** Measuring and
  choosing take no lock. Each removal then takes Cargo's build lock of the profile directories it stands in
  alone, compares its files with what was read as it was chosen, renames it into `.prune-taken/` at the build
  root, lets the lock go and deletes it from there; what a prune cut off left in that folder, the next one
  deletes. A checkout's directory that goes whole takes every lock in it.
  - **What was built or read since it was chosen stays:** a file the reading did not hold, or one whose
    modification or access time moved. A shared file's access time is left out in a checkout's directory, and a
    directory's times are left out everywhere. A file already gone is no change. The line says how many
    removals stayed for it, and the longest a build lock was held.
  - **A read within a day is made to show.** A relatime disk moves no access time of a file read within a day
    of its last read, so as a fingerprint file standing so is read for the choosing, its mode is set again to
    what it is, after which the next read moves the time. A dry run sets nothing.
  - **A lock a build holds is not waited for.** It is asked for once a removal; the prune says on a line which
    profile directory a build holds, and that removal is left to a later prune.
  - **A checkout that no longer exists is asked for again under its locks,** so one made again meanwhile stays.
  - **What keeps output is read again** during the removals, once the last reading is a second old, and before
    every removal that empties a checkout's directory.
- **Every prune but `--all` says how much of the store is usable:** the units a new checkout can be laid,
  of those the store holds, judged as a laying judges them and read without counting as their use.
- **`--dry-run`** says what it would remove, the build trees' target directories and what enforcing the
  ceiling would take with it, and trims nothing; it takes no build lock and counts what would go;
  **`--all`**, run by hand only, clears the whole directory, however lately it was used, but Cargo's lock
  files, what a build holds the lock over, the prune's and the trim's lock files and the compile cache's `compile-cache/`, which running builds compile through,
  and trims after it.
- **Its ceiling is a setting of the machine:** `BMO_CARGO_TARGET_CEILING_GB`, in gigabytes of a thousand
  million bytes, and 240 where the environment names no positive whole number (the prune policy's). The
  timed prune reads it from `env/testbed.env` as it reads the hook (below).
  - **It is one size, not a share per checkout.** What fills the disk is every checkout's builds at once,
    and a checkout is made for each piece of open work, so a ceiling that grows with the checkouts grows
    with the work and bounds nothing on a disk of fixed size. The order of removal below keeps the
    checkouts in use and takes the idle ones first.
  - **It bounds the deployments' checkouts too, and takes from them last.** They count toward what the
    directory holds like any other checkout, and the enforcement takes from them only once the shared units
    and every working checkout's rebuildable output have gone and the directory is still over, so a
    deployment compiles from cold only where the directory cannot otherwise stand under its ceiling. What
    a running deployment builds in stays whatever the directory holds, and its line and its event name it
    (below).
  - **It is never more than the filesystem can hold.** The ceiling is the lesser of the setting and what
    the filesystem holding the build root leaves the directory with the prune policy's room, 50 GB, still
    free: what the directory holds and the free space this account may write, less that room. On a disk
    whose free space is below that room for other reasons, the ceiling falls with it, to nothing at worst,
    and the prune then takes everything it may.
  - **On a placed machine the room is the placement floor and a margin** where that is more than the 50 GB: the
    floor laid at its build root (below) and the prune policy's margin, 30 GB, so a prune there does not stop at
    the floor the machine placing runs on it asks for. A build root holding no floor keeps the 50 GB.
- **The placement floor is laid at each placed machine's build root,** in `.placed-disk-floor`, in bytes, by each
  sweep of the machine that places on it (below), since that machine's timed prune cannot read the settings
  here. **That machine's prune is also started at once, `bmo-cargo-prune.service`, where its build
  disk is seen below the floor,** by a placed run's reading, the reading a waiting run makes when looking to move there and this machine's prune: once
  as the disk comes below, again each due span it stays below, and not for another disk the settings name, which
  the prune frees nothing on directly.
- **The deployments' checkouts may have a tighter ceiling of their own where the machine sets one:**
  `BMO_CARGO_TARGET_DEPLOYMENT_CEILING_GB`, in gigabytes of a thousand million bytes, read as the ceiling
  is, and the prune policy's where the environment names no positive whole number. The policy's is 0, which
  sets none: by default the deployments' checkouts answer to the directory's ceiling alone. Where it names
  one, the enforcement holds them to it as well: where they hold more, rules 8 and 9 below run on until they are
  the slack below it, even with the directory under its own ceiling, each removal freeing what it frees from both.
- **The ceiling is enforced as the prune's last stage.** Once the rules above have removed what they
  remove, the prune of a directory that stood over its ceiling removes build output Cargo
  rebuilds when it is next wanted, by nine rules in this order, each taking its own in order of least
  recent read and the next rule beginning only where the one before it leaves more to empty:
  1. **shared units:** a unit in a profile directory standing at the build root itself, never one that a
     unit staying there is built from, as its fingerprint names it, in whichever profile directory of the
     build root either stands: a unit stays whether a link, a lock or anything else holds it. A unit whose
     fingerprint does not read stays too, with what it or its shared version names as built from;
  2. **live checkouts' own units:** a unit in a profile directory of a working checkout's directory, its
     dependencies as much as its own crates, across every working checkout at once;
  3. **live checkouts' target directories:** whatever else a working checkout's profile directories hold,
     its incremental state and the binaries Cargo handed back among it, a checkout's directory at a time;
  4. **own units of the working checkouts that passed lately:** as rule 2, for the working checkouts whose
     check passed within the prune policy's span, 6 hours, as the record holds it, since such a checkout may
     be waiting to land; rules 2 and 3 leave them alone;
  5. **target directories of the same:** as rule 3;
  6. **close benches' own units:** as rule 2, for the close benches' directories, which rules 2 to 5 leave
     alone;
  7. **close benches' target directories:** as rule 3, for the same;
  8. **deployments' checkouts' own units:** as rule 2, for the deployments' checkouts;
  9. **deployments' checkouts' target directories:** as rule 3, for the same.
  - **A shared file** is one with two links or more and no write permission.
  - **A rule of units (1, 2, 4, 6, 8) leaves a unit whose shared file keeps a link outside it,** as removing
    it would free little of what it holds. The shared units' rule also leaves every unit a staying one is
    built from (rule 1). **The shared units' rule runs again** after rules 3, 5, 7 and 9
    while there is more to empty, taking the units whose other links those removals took away.
  - **It empties past the ceiling,** so what one prune frees lasts a while of builds: a directory over its ceiling
    before the rules above remove anything is brought the prune policy's slack, 15 percent of the ceiling, below
    it, even where those rules alone brought it under. Rules 8 and 9 go no further than the ceiling itself for
    the directory's sake; deployments' checkouts over their own ceiling are brought the same slack below that
    one. Whether a prune is due and whether the directory stays over are judged by the ceilings themselves.
  - **It stops as soon as the directory holds no more than that,** counting the disk each removal
    frees: a file's allocated size once its last link goes, the links the rules above removed among them.
  - **Read is measured by the one reading the rules above judge "unread" by:** the newest access or
    modification time of any file the unit or directory carries, a directory counted by its modification
    time alone. A shared file's times are left out of a checkout's units and directories, as any other
    checkout's read moves them. A shared unit is read as lately as anything built from it, and of two read
    alike the one built from the other goes first, so what stays is whole however early the rule stops. The
    reading is taken before the prune removes anything, so no removal of its
    own makes a directory look used, and the prune's own reads leave access times where they were. A dry run
    therefore orders the removals as the run would. It is taken where the directory stands over its ceiling
    before the rules above remove anything.
  - **A removal that stays for having been used counts nothing,** and the next in its rule's order goes in its
    place.
  - **A removal that frees nothing is passed over,** such as a unit whose every file a live checkout's
    directory still links: its disk goes only with that link.
  - **It never removes** Cargo's lock files and their queues; anything from a profile directory whose build
    lock a build holds; what was built or read since it was chosen; the
    directory of the checkout or the build tree of a deployment of the machine's registry that is running,
    whose release build's own target directory stands outside the build root under its own span;
    the directory of a checkout a program built there is running from; the directory of a checkout whose
    command holds a seat of the machine's turn or waits for one, as a whole suite holds one from its build
    through its last crate's tests, so the test binaries a run has built and not yet started stay however long
    ago its directory was last read; the directory of a checkout whose close stands in its
    repository's close line (`docs/testbed.md`, 「The close line」); and nothing outside the profile
    directories, so each live checkout keeps its directory, its records and its locks.
  - **A placed machine keeps no record of the deployments whose builds it carries;** there a
    deployment's release build is kept as its bench's directory is, by the deployment's mark and the
    build locks its builds hold, and between two of its builds the ceiling may take from it last.
- **A timed prune that leaves the directory over its ceiling** sends a `cargo-target-over-ceiling` event
  naming what holds what is left: a profile directory a build's lock holds, a checkout's directory a running
  deployment builds in, one a program built there runs from, one whose command holds or waits for the
  machine's turn, or one whose close stands in a close line, each with about how much disk it holds. A dry
  run sends nothing.
  - **It goes out once each time the directory comes to stand over, and again each due span it stays
    over,** two hours, not at every run of a timer that reads the directory every five minutes. When it last
    went out is the modification time of a third mark at the build root, written as it is sent. A prune that
    leaves the directory within its ceiling, and a timed run that finds it within its ceiling and is not due,
    take the mark away, so the next time the directory stands over the event goes out at once.
- **A prune that leaves too little free sends `build-disk-low`,** so the shortage is told before a check or a
  deployment fails for it. The floor is the one laid at the build root, else the 50 GB of room the ceiling
  leaves. It is judged once everything the prune removes is gone, and the event says why the room could not be
  made: what holds the directory over its ceiling, or, where it is within it, that files outside it or builds
  written meanwhile take the rest. It goes out again only each due span, and the disk counts as recovered only
  the policy's margin, 30 GB, above the floor, since a prune that aims at the floor's room leaves the disk
  hovering about it. A dry run and `--all` send nothing.
- **Each placed machine runs the same prune and trim on the same timers** over its own build root, the settings'
  `cargo_target` (`docs/boundary.md`, 「The placed machine」), where its builds, its benches' checks and
  the deployments' release builds land. `bmo-cargo-prune.timer` and `bmo-disk-trim.timer`, their services
  and `bmo-upkeep.slice`
  carry the placed mark beside their deploy mark, so every deployment of the testbed lays them on every
  placed machine and starts the timers there (「The unit links」); each service runs the testbed binary at
  its deploy tree's path under that machine's home, which is where that machine's settings' `testbed`
  stands by default. Its ceiling is that machine's own, the `BMO_CARGO_TARGET_CEILING_GB` its own
  `env/testbed.env` names, held to the filesystem there, as its build root is its own. Its events,
  `cargo-target-over-ceiling` among them, go to that machine's own hook,
  or its own journal where it has none. The placing machine's sweep takes away the benches there whose
  places stand nowhere here, so this prune finds those checkouts gone and, with them, whole build directories
  rather than units (`docs/boundary.md`, 「The placed machine」).
- **Every placed machine's free disk is read here by `prune --placed` and after every prune run by hand,** all
  machines at once, where the settings name any; one that cannot be reached keeps the others from nothing. Its
  benches are swept and its floor laid first, so the reading follows what the sweep freed: at every prune run
  by hand, and by `prune --placed` where the last sweep began the prune policy's due span, two hours, ago or
  more, as the modification time of a mark at this machine's build root says. A `--dry-run` sweeps nothing. The
  watch's service is ended after thirty minutes, so a connection that never ends does not keep the next run from
  starting.
  For the reading, `findmnt`, through one `ssh` command, reads the filesystem holding that machine's build
  root and each path in the settings' `disk_paths`: its source and its free space.
- **A machine on a virtual disk is warned by its host drive.** Where the machine's disk is a virtual one
  inside a host drive, as a WSL machine's is, the settings' `disk_paths` names that drive's mount. For a
  WSL machine whose disk file stands on `C:`, that mount is `/mnt/c`.
  - Inside the virtual disk, free space says only how much room the disk file may still grow by. It says
    nothing of the host drive: the distribution can show hundreds of gigabytes free while the host drive
    stands at none and every write inside fails.
  - The host drive's figure is therefore the one that warns of a full host. The virtual disk's own figure
    is read beside it, since the disk file also stops at its own maximum size.
- **A disk below the floor sends `placed-disk-low`.** The floor is the settings' `disk_free_gigabytes`,
  50 GB where they name none (the prune policy's). The event names the machine, the floor, and each disk
  below it by its path, its source (the drive itself, `C:\`, for a WSL drive mount) and its free space
  (`docs/boundary.md`, 「Events」).
  - **It goes out once as a disk there comes to stand below the floor, and again each due span one stays
    below,** two hours, as `cargo-target-over-ceiling` does, not at every prune of a timer that prunes every
    five minutes while the build directory stands over its ceiling. When it last went out is the
    modification time of a fourth mark at this machine's build root, written as it is sent; a placed machine
    of a `[[machines]]` table (`docs/boundary.md`, 「The placed machine」) has a mark of its own, told by its
    label. A reading that
    finds every disk there read and above the floor takes the mark away, so the next time one stands below
    the event goes out at once; a machine out of reach, or a path that does not read, leaves the mark as it
    stands.
- **The event goes to this machine's hook.** The timed prune's service reads `env/testbed.env` under the
  default data root, `$HOME/.local/share/bmo/data`, where that file exists, so the machine names `BMO_TESTBED_EVENT_HOOK` there: the
  command that carries an event to the person who keeps the machine. Where no hook is named, the event is
  the line the prune writes on its standard error, which a timed prune leaves in this machine's journal,
  read with `journalctl --user -u bmo-cargo-prune.service`, or the service of the run that sent it,
  `bmo-disk-trim.service` or `bmo-placed-prune.service`.
- A path whose free space does not read is said on a line. A machine that cannot be reached is said on
  one line, and its disk is not read. A dry run reads and says the free space, sends nothing and leaves
  the mark as it stands.
- **What it says:** first, where it took any, how many superseded incremental sessions and locks it removed
  and which idle checkouts' incremental state, each with about how much disk; then how many units, incremental directories, loose files, checkout target directories and
  stray checkout `target/` directories it removed, about how much disk that freed, the disk's free space
  before and after; then the ceiling and how it was computed, what the directory holds against it, and
  where it is over, how far, what each rule of the enforcement removed and about how much disk, what the
  directory holds after, and where it stays over, what holds the rest; then the build trees' target
  directories it removed, by their deploy roots, about how much disk they held, and each one it could not
  remove with why; then what the trim said, or why it did not run; then, where the settings name a placed
  machine, the free space of each path read there, with the drive holding it, against the floor.

## The compile cache

- **The server is a user unit of this repository's,** `sccache.service`, linked by every deployment and
  restarted by none. It keeps what it cached in `~/.local/share/bmo/compile-cache`, which an emptying of
  `~/.cache` leaves and no backup or dedupe set takes. A machine's `env/testbed.env` may name its own
  size.
- **The server can be restarted under running builds** through the gate the wrapper stands in: while it is
  closed a compile starting runs without the cache, and a closing waits for the compiles going through the
  cache to end, giving up with the gate open where they do not within its wait.
- **A cache that runs and stores nothing is found by using it.** `bmo-testbed compile-cache`, run by
  `bmo-compile-cache.timer` every two minutes here and on every placed machine, asks for the unit, for the
  server's statistics and folder, and has a compile no earlier one matches stored and then found again.
- **It restarts the server behind the gate:** at once where the unit is not running or the server keeps
  another folder, else where the check fails twice. Where running compiles do not end within its wait the
  server is left running.
- **What a restart does not bring back is told once:** `compile-cache-broken` (`docs/boundary.md`,
  「Events」), and not again until a run finds the cache healthy. A placed machine's is read by the sweep
  and told from here as `placed-compile-cache-broken` (`docs/boundary.md`, 「The placed machine」).
