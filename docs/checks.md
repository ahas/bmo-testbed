# Checks: which tests a change runs, the static check and the quick checks

## Which tests a change runs

- **Declared by each package itself, never by a central table.** Adding a package touches only that
  package. The testbed reads the repository's own manifests: the root workspace list and each
  package's manifest for a Bun or Node workspace, `cargo metadata` for a Cargo workspace.
- **What a package declares,** in a `bmo` section of its own manifest (a crate in
  `[package.metadata.bmo]`):
  - `reads`: globs of paths outside any package that its tests read, such as a document or a prompt.
    A glob another package claims does not mark this one, so every such read is declared. A crate's
    `reads` also reach the paths of another crate, such as a test reading another crate's source, so
    such a read is declared too;
  - `runs`: files of another package it launches as a process, or a crate's directory whose binary its
    tests start, which the suite builds for its test files only where a package names it so (`docs/suite.md`,
    「Heavy units run in a lane of one」);
  - `always`: the package is selected on every change;
  - `check`: a command checking a part of the package that is not covered by its runner, run inside the
    package's folder through `sh`, as one unit of the suite where the package is marked and as one step
    of the change check where a changed path is the package's or matches its `reads`.
- **A project of its own declares its browser test files** in the same `bmo` section of its own
  manifest, as `browser`: globs from the project's folder, reaching none of a project standing inside it.
  Where the suite marks the project, each file they reach is a unit of its own in the suite's browser
  lane, started once the project's check has ended (`docs/suite.md`, 「Browser files run in a lane of one」).
  It declares there too, as `reads`, globs from the repository's root of the paths outside it that its check
  reads, such as a document its types are generated from.
- **A project of its own may have the change check narrowed to its touched tests,** by three more keys of
  that section; the suite runs its check whole all the same.
  - `tests`: globs from the project's folder naming its test files, and what turns the narrowing on;
  - `static`: the manifest script that is its static check. It runs ahead of the tests, so it installs what
    the project needs installed;
  - `test_reads`: tables of `files`, globs of its test files from the project's folder, and `paths`, globs
    from the repository's root of what those files read beyond their imports. A test that lists a folder or
    opens a path named any other way is reached only by such a table.

  A section that does not read, or whose `static` names no script of the manifest, fails the project's step
  with why.
- **A project of its own** is a directory carrying its own package manifest and the lockfile a declared
  language names (`docs/testbed.md`, 「Languages」) that the root workspace does not list; a
  repository declaring no such language has none to find. Projects nest: a directory carrying the two
  files inside another project is a project of its own, beside the one holding it. The directory
  declares itself by its two files, unless the declaration
  turns discovery off or names its projects (`docs/declaration.md`). It names its own check: the
  `check` script of its manifest, run inside it, its static check and its tests together, readying the
  project first, its locked packages among that. Its tests are the script's last step, and every step
  ends the script where it fails, so a check whose tests ran passed every step before them and a run once more of the files that
  failed stands for the whole check (`docs/suite.md`, 「What failed runs once more」). A project whose
  manifest gives none fails every run that selects it. The project's
  test files are run by that script and by nothing else of the testbed's, apart from the browser files
  it declares and the change check of a narrowed project: a script that stops at the static check leaves
  them run nowhere in the suite (`docs/suite.md`, 「Which files run」).
- **A tool checked by its manifest** is a folder under the declared tools directory that no crate,
  package or project holds, declared by its own manifest, whose check command runs inside the folder.
  A manifest that does not read, or names no check, fails the unit. The selected suite marks it for a path
  inside the folder, and for a marked crate its command runs `cargo` over: one of the packages that `cargo`
  names, or any marked crate where it names none of the workspace's or the command cannot be read.
- **The rule, over a set of changed paths:**
  1. **Owner:** a path inside a package's directory marks that package; the longest directory wins.
  2. **Root configuration:** a file at the root that a declared language names as its root
     configuration, such as the workspace manifest, the lockfile and the runner's and compiler's
     configuration, marks every package.
  3. **Reads:** a path matching a package's `reads` marks that package. A path outside every package,
     project and tool that no package's or project's `reads` matches marks every package, so a file nobody
     claims is never skipped.
  4. **Runs:** a changed path that is a file a package's `runs` names, or a file that file imports at
     any depth, marks that package.
  5. **Dependents:** a package whose dependencies name a package marked by the rules above is marked in
     turn, until nothing more is marked. A mark by `reads` alone stops at the package that declared it.
  6. **Always:** every package declaring `always` is marked.
- **A document,** a `*.md` at the root or under `docs/` that no crate folder, project, tool or package
  holds, is no unit's path. The selected suite and the static check read in its place the tracked files
  spelling its file name before a closing quote, markdown, TOML and `package.json` files aside; a `reads`
  matching the document marks its reader besides.
- **A repository declaring no workspace package** runs everything where a path is one nothing says the reach
  of: outside every crate folder, project, tool, runner folder, declared test file, `reads` and root
  configuration, and not the source, tests, benches, examples or build script of a crate at the root. The
  run names the path.
- **A path of a Cargo workspace marks crates:**
  - a path inside a crate's directory marks that crate;
  - a crate standing at the workspace's root holds every path that no other crate's directory holds and
    no other unit holds: a project of its own, a workspace package, a tool checked by its manifest, a
    folder below the root where a declared language's runner reads its configuration, and a test file a
    declared language runs. Such a path marks it as its own, beside any crate whose `reads` match it;
  - the root `Cargo.toml`, `Cargo.lock` and `rustfmt.toml`, and anything under `.cargo/`, mark every
    crate;
  - a path matching a crate's `reads` marks that crate, and the mark stops there, wherever the path
    stands: outside every crate, or inside another crate beside that crate's own mark. A crate marked so
    has its tests run whole, and its dependents are not marked for it;
  - a crate whose dependencies name a marked crate is marked in turn, read from `cargo metadata`.
- **A path matching a project's `reads` marks that project** for its own check, beside whatever else marks
  the path, and claims the path as a package's `reads` does.
- **A narrowed project is marked also where it owes a test,** wherever the changed path stands.
- **A path inside a project of its own marks that project** for its own check and no package; so does
  the project's own path where a range moved a submodule's pin. Where projects nest, a path belongs to
  the innermost project whose directory holds it, as a path belongs to the deepest package: a path
  inside the nested project, its manifest and lockfile among them, marks the nested project alone,
  and a path of the outer project outside it marks the outer project alone. A change holding paths of
  both marks both, each for its own check.
- **The changed paths** are the commits of the range the caller names, with every file in the working
  tree that is modified or not yet tracked. With no range the run takes everything.
- **The run says why.** Its first lines name every marked unit with the rule that marked it, and every unit
  left out as one no changed path reaches.
- **An import is followed** to the checkout's files, however deep, where it names one by:
  - a relative path;
  - the name of a workspace package, alone or with a subpath, read through the package's `exports` under
    every condition, or its entry or the path inside it where it has none: a package the root's workspaces
    list, or one a project of its own lists in its own manifest;
  - an alias of a `tsconfig.json` or `jsconfig.json`: `paths` and `baseUrl`, with what `extends` reads in,
    from the configuration nearest the importing file, and where that one names no standing file, from every
    `tsconfig*.json` and `jsconfig*.json` of the checkout, so an alias holds though the configuration a
    framework generates is not yet made.
- **An import of types alone is not followed,** since the runtime strips it, except in a single-file
  component, whose compiler may read such a type to build the component's properties.
- **A URL built against a module's own address,** `new URL(…, import.meta.url)`, names what it reads:
  - a file, which is followed as an import is;
  - a folder, or a template's folder before the first thing put into it: a change to any path under it
    reaches the module, and what stands in it is not followed;
  - where the path is not spelled there, every relative path the module spells.
- **A name no file stands for still reaches** every path it would have been found at, so taking a file away
  reaches what names it.
- **What it cannot see:** a launch whose path is assembled from pieces, an import whose name or a path no
  static reading finds, such as one joined from a folder's path, and a module a framework loads with no
  import. The daily whole run catches them (`docs/suite.md`).

## The static check

- **The quick checks go first,** where the repository enables or owes any (「The quick checks」).
- **Then the steps are the repository's,** declared in order under `[check]` (`docs/declaration.md`):
  a type check, a format check, a lint, a front-end build. Each runs through `sh` in the directory it
  declares, the root by default, in the lane it declares or where it stands, and is timed. A step
  declaring the paths that reach it runs only for a change touching one of them; a check of every path
  runs them all.
- **A step naming `programs` runs only where the `PATH` finds every one.** Where one is missing the command
  is not started and waits for no turn: the step ends 75 with a line for each missing program, opening as a
  missing command's does (`docs/testbed.md`, 「The result」) and naming the machine, the program and the step.
  A step naming programs that ends 75 with such a line is not run rather than failed; any other exit code is
  what it is for any step. The line the static check ends on names the first step that failed, else the first
  that did not get its turn, else the first missing a program; `check static` ends 75 in that last case alone.
  A change check sends a step this machine lacks a program for to a placed machine that has it
  (`docs/boundary.md`, 「Placement」).
- **A Cargo workspace's check comes last,** where a crate is marked: `cargo fmt --check`, then
  `cargo clippy --locked` over its targets with every warning an error, both through the Cargo verb, in
  the wide lane, run again where the kernel killed it for want of memory; formatting compiles nothing
  and runs at once. `--locked` holds the lock's registry and git packages as they stand; its path
  packages, a sibling repository's crates among them, are first brought to the versions their manifests
  name (`docs/deploy.md`, 「The Cargo build directory」), so a sibling's new version never fails it.
  - **The lints name the targets,** `--lib --bins --tests --examples` and each bench by `--bench`, so a
    target declaring `test = false` is not built as a test. `--lib` is left out where no package of the
    repository's own has a library. Where a bench of theirs requires features, or Cargo cannot read the
    workspace, they run with `--all-targets`.
  - **The formatting runs on the toolchain the declaration names for it,** `[check] format_toolchain`
    (`docs/declaration.md`), as `cargo +<toolchain> fmt --check`, and on the account's default toolchain
    where it names none. A `rustfmt.toml` using options only a nightly rustfmt knows is read whole by that
    rustfmt alone: a stable one passes over them with a warning and formats otherwise, so such a repository
    names a nightly toolchain there. A machine whose rustup lacks the toolchain or its rustfmt is given
    them first (`docs/testbed.md`, 「Languages」), so every machine a check runs on formats alike.
  - **Both judge the repository's own packages and no other:** the whole workspace where every member
    stands inside the repository's root, and otherwise each member inside it, named. Formatting never
    follows a path dependency, so a sibling repository's crate the workspace names, and the workspace
    that crate belongs to, are never formatted; the lints reach the workspace's members alone, and a
    path dependency is compiled as a dependency, its warnings shown and never denied. A workspace Cargo
    cannot read is judged whole, and one with no member inside the root owes neither step.
  - **A declaration declares no step of its own that type-checks, formats or lints the workspace's
    crates** (`docs/declaration.md`, 「`[[check.step]]`: one static step each, in order」); the rules
    after this one say what becomes of a step a declaration still declares.
  - **A declared step that only repeats it is left out,** so a check formats and lints once, and a
    declared format step never follows a path dependency into a sibling repository's checkout. A step
    only repeats it where it runs at the root and its command, split the way the shell splits it, is
    Cargo's, `cargo` or the Cargo verb `bmo-testbed cargo`, with one of these subcommands and no other
    word:
    - `fmt` with `--check`, given before `--` or alone after it, besides `--all`, `-q` or `--quiet`,
      which the workspace's formatting covers;
    - `clippy` or `check`, besides `--all`, `--workspace`, `--all-targets`, `--locked`, `--offline`,
      `--frozen`, `-q` or `--quiet`, and for `clippy` nothing after `--` but every warning denied, as
      `-D warnings` or `-Dwarnings`, which the workspace's lints cover, since they check every crate as
      they lint it and deny every warning. What `--all-targets` adds to the targets those lints name is only
      test builds of targets declaring they have no tests.
  - **Any other word runs the step as declared:** a feature, a package, a target selection, a lint, a
    manifest path, a toolchain, a variable set before the command, a shell operator, and a `fmt` that
    rewrites rather than checks; so does a step declaring another directory. Where no crate is marked,
    or the workspace has no member inside the root, every declared step runs.
  - **A step left out says so in one line,** naming the step and the workspace check's step that covers
    it, and counts as passed: exit 0, no wait and no run, in the steps a caller is told, a deployment's
    progress record and its times.
  - **Every other step not owed says why in one line:** a declared step whose `when` no changed path
    matches, the workspace's formatting and lints where no crate is marked, and in a deployment's gate a
    step its build runs next (`docs/declaration.md`, 「`[[check.step]]`: one static step each, in order」).
    None of them is told to a caller as a step, and the change check lists none.
- **Cargo runs only through `bmo-testbed cargo`,** never plain `cargo`. The verb sets the shared build
  directory (`docs/deploy.md`, 「The Cargo build directory」) so dependencies compile once; a plain
  `cargo` lands in the checkout's own `target/`, which shares nothing and which the prune takes away.
  The harness hook refuses a plain heavy `cargo` and names the verb line to run instead
  (`docs/testbed.md`).
- **Every step runs to its end,** a failing one stopping none after it, and each says its exit code,
  how long it waited for its turn and how long it ran. A step holding a lane's turn that neither writes to
  its output files nor works for the silence limit is ended as hung and fails with exit code 124 (`docs/testbed.md`,
  「A holder whose command falls silent lets go」), and so does the workspace's own lint step, which holds
  no turn of its own but is watched the same way.
- **Every step runs in a fence of its own:** a transient scope, `bmo-check-<pid>-<n>.scope` in
  `bmo-check.slice` (`docs/deploy.md`, 「The slices」), the check's process number and the step's own
  count, which the user's service manager starts around a keeper the step holds before its command
  starts. The command moves itself into the scope before it executes, so it and everything it starts are
  born inside and count against the scope alone. A command that may not move itself — one started from a
  login session's scope, as a placed check is over `ssh`, whose move would need the session's own parent
  group — tells the step so and waits, and the manager moves it into the scope, delegated for that, before
  it executes, so it is born inside all the same. A command run again after an out-of-memory kill runs in
  the same scope.
  - **The ceilings** are the static-check policy's: sixteen gigabytes of memory, two of swap beyond it,
    and 8,192 tasks.
  - **Why:** without a scope a step's processes count against whatever unit its caller stands in. A job's
    close stands in its job pane's service, whose one ceiling every job pane shares, so a front-end build
    that alone fits is killed there for the memory of other jobs' dev servers and type checks. Inside its
    scope the step meets only its own ceiling and the machine's memory, which is what the memory gate
    reads (`docs/testbed.md`, 「Memory」).
  - **A step whose own ceiling was reached says so,** naming the scope and the ceiling, and is not run
    again for memory, as for any fence it stands in (`docs/testbed.md`, 「Memory」); a testbed verb inside
    the step reads the same fence and says the same.
  - **The scope goes with the step:** once the command has ended the keeper is let go, and a process the
    step left running stays in the scope until it ends. Where the process holding the fence dies without
    ending it, killed outright, the keeper kills everything in the scope. It ignores TERM, so ending a tied run
    whole does not end it before it has done that.
  - **Where the scope cannot be had,** no user service manager reached, the manager refusing it, or the
    command moved into it neither by itself nor by the manager, a line on standard error says why and the
    step runs where its caller stands.
- **A step or consumer build that gets no fence is offered to the kernel's out-of-memory killer first,** with
  what it starts, so where memory runs out under the check the kernel ends that and not the check.
- **A step a signal ended says the signal.** Its line, and the check's failing line where it is the
  first to fail, name the signal in place of an exit code, so a command killed from outside is never
  read as a lint or a test that failed; it counts as exit code 1 for a caller.
- **A step ends when its command ends.** Its output is taken through files of the run's own, never a
  pipe, so a process the step left running, a server a test stood up or a stand-in it never stopped,
  holds nothing the check waits on.

## The quick checks

- **They read the tree without running any of it,** take seconds together, and are the failures a
  check meets most, so they run first. Each runs only where the repository's declaration enables it,
  `artifact` and `empty-line` excepted, and reads the paths the declaration names; the testbed ships no
  word list and no ledger.
- **Recorded input and installed packages are never read:** a file under a `fixtures/` or a
  `node_modules/` folder holds words somebody else wrote. `rules` and `names` are not held to this: they
  read every file git tracks or would track, under either folder too, and a rule leaves out only what its
  `except` reaches. `wording` and `dashes` also pass over a test
  file, a `.test.` file, a file under a `tests/` or `test/` folder or a `tests.rs`, whose words are made
  up; `language` counts its lines as test input.
- **`wording`:** no tracked or new file the declaration's `wording_files` reach, the wording document
  itself aside, uses a term the document bans, and no allowed use in it has gone stale; a file that is
  not UTF-8 text holds no words to read. The document's shape, how a banned term is found on a line of
  its own language and what an allowed use covers are bmo-text's wording (bmo-text's `docs/api.md`,
  `wording`); which files are read is the testbed's.
- **`dashes`:** no text the code writes for a person holds a dash between words. People's text is
  every literal in the files the declaration names as people's text. Comments, regular expressions,
  a Rust test module and a literal that is one dash and nothing else pass. Each language is read by
  its own parser: TypeScript by oxc, a single-file component by the tree-sitter HTML grammar with oxc
  for its scripts, Rust by the tree-sitter Rust grammar, YAML and TOML by their serde readers.
  - **`check dashes <file…>`** rewrites a markdown file's dashes between words the way a person types
    the same sentence, as bmo-text's `without_dashes` rewrites a wrapped text (bmo-text's
    `docs/api.md`, `dashes`).
- **`language`:** no code file holds more lines with a letter that is not English in them than the
  repository's ledger allows it, and a file the ledger does not name is allowed none; a ledger file not
  yet written allows none anywhere. Whether a line holds such a letter, written as itself or named by an
  escape, in a comment as much as in a literal, is bmo-text's verdict (bmo-text's `docs/api.md`,
  `english`): a letter of any script but Latin. A mark is no letter, so the corner brackets and
  typographic quotation marks a document reference is written in hold no line on their own, and a letter
  standing between them holds it all the same. A language a file cannot do without, the letters of a
  check that reads them or the input of its tests, is written as itself and stands in the ledger. A
  screen's language pack, inherently a translation in any repository, is passed over, so no repository
  carries a ledger line for one. A submodule's files are passed over too: they are another
  repository's code, held to that repository's own ledger. The ledger is a JSON object from each file's
  path to its count.
  `--settle` lowers the ledger to what each file holds now and never raises it; `--kinds` reads each
  area's such lines by what holds them: a
  comment, test input, people's text, another literal, or a line of a language no parser here reads.
  `korean` names the same check, in the declaration and as the verb's part, and `korean_ledger` the
  same ledger.
- **`layout`:** the README's folder table, the table whose first header cell is `Folder`, names every
  top-level folder and no other; no folder of the top two levels is named for a language outside a
  project of its own; no folder, a `fixtures/` one included, bears its parent's name, installed packages
  and submodules aside; and every folder holding a `Cargo.toml` or a `package.json` is a member of its
  workspace or a project of its own, and every member holds one.
- **`dependencies`:** every dependency a manifest names is one the declaration allows. A crate's
  manifest is read in every dependency table, a target's included, and a package's in every
  dependency list. A registry crate or package passes, and so does one inside the repository. One
  from another repository, named by a path outside the root, by git, or by a package spec naming no
  registry, passes only where the crate or package it names, a renamed one by its own name, is among
  the declared base libraries.
  - **Guarded packages:** a package whose name begins with one of the declaration's `guarded_packages`,
    whatever it comes from, is a declared base library or a package this repository's own manifests name.
    That holds for a manifest's entry, for a Rust file's `name::` path, anywhere in its text, the `-` of a
    package name read as `_`, and for every module a script or a single-file component imports, types
    included. The code read is the repository's own, recorded input included, installed packages and
    submodules aside. With no prefix declared no code is read.
- **What `base_libraries` is not:** the declaration's `upstreams` name the repositories whose major
  changes run this repository's suite (`docs/suite.md`, 「The dependents of a major change」); the
  `dependencies` check does not read them.
- **`cargo-profile`:** the repository's root `Cargo.toml` holds every profile setting that keeps each
  build's output small, as bmo-chat's `docs/conventions.md`, 「Rust builds」, states them: `[profile.dev]`
  with `debug = "line-tables-only"`, `split-debuginfo = "unpacked"` and `incremental = false`,
  `[profile.test]` with `debug = "line-tables-only"`, `strip = "debuginfo"` and `incremental = false`,
  `[profile.dev.package."*"]` and `[profile.test.package."*"]` with `debug = false`, and
  `[profile.release]` with `debug = false` and `strip = "debuginfo"`. A setting left out or set otherwise
  is named with what it should be; a repository with no root `Cargo.toml` has nothing to hold. Setting
  them is each repository's own change. The profiles state what a build typed outside
  the verb keeps; the Cargo verb turns incremental state on over them for every profile
  (`docs/deploy.md`, 「The Cargo build directory」).
  - **Crates of other repositories are held too,** since Cargo takes profiles from the manifest of the
    workspace it builds alone. The check follows the paths that lead out of the checkout as far as they go,
    reading the files on disk: its own crates with their development dependencies, every other crate
    without them, and only the crates its root `Cargo.lock` holds with no source.
  - **A crate's owner** is the nearest `Cargo.toml` at or above its folder that declares `[workspace]`, or
    the crate's own where none does. Every setting the owner makes under
    `[profile.<name>.package.<crate>]` for that crate must stand in the root `Cargo.toml` with the same
    value; one left out or set otherwise is named with the profile, the crate, the value and the owner.
    The owner's `package."*"` and its settings for registry crates are not looked at.
  - **A manifest or lock on the way that does not read** is named.
- **`personal-data`:** no file of the checkout holds personal data. Every file git tracks or would track
  is read a line at a time for the forms the policy names: a mail address, an account's home path, a telephone
  number, a token and a private network address. A finding names the file, the line and the kind, never
  the value.
  - **Text alone is read,** and no installed package under a `node_modules/` folder. A file whose bytes are not valid UTF-8, such as a packed release, an image or a
    font, holds no lines and is passed over, so a run of its bytes that happens to take one of the forms'
    shapes is no finding. The count the clean line gives is of the files read.
  - **What stands:** a mail address in the space kept for documents (`example.com`, `.test` and their
    kin); a unit of the service manager written as a template and its instance, and a package named
    with its version, which both have a mailbox's shape; a version pinned after an equals sign, which has
    an address's; a home path whose folder names a role, such as `user`, or begins with `agent-`; digits that stand inside a longer number,
    as a fraction's do, and have a telephone number's shape; a folder named `home` or `Users` under
    another folder, which is no account's home; a token written all in lowercase, which is a
    placeholder somebody typed, a generated secret being mixed case; an address of no private network, the
    loopback among them; a whole block kept for private networks, written as its first address and its length; and a finding whose matched text holds a string the declaration's
    `personal_data_allowed` names.
  - **One check for every repository.** The forms and what they let stand are the testbed's policy, so a
    repository keeps no copy of them and no test of its own for this; what differs in one repository is
    its `personal_data_allowed`.
- **`shared-versions`:** the repository's Cargo manifests and lock, and the packages its package manifests
  vendor, hold to the shared versions, as bmo-chat's `docs/conventions.md`, 「Shared versions」, states the
  rule. It reads files alone and runs no Cargo and no package manager.
  - **Where the shared versions stand:** `shared-versions.toml` at the root of the repository the
    declaration's `[check.shared_versions] repository` names, found in the machine's registry of checkouts
    (`docs/suite.md`, 「The dependents of a major change」) as the checkout whose declaration gives that name,
    so a worker's copy and a scratch clone read the same file as the primary checkout. A registry that does
    not read, no checkout or two declaring the name, and a file that does not read are the check's one fault.
  - **The file as that repository's main branch holds it:** but for a checkout of a set that moved it
    (below), the check reads the file from the head of the branch that checkout's own declaration names as `[check] main`, as `docs/declaration.md`, 「The main
    branch's head」, reads it without asking the remote, through git, never from the
    checkout's working tree. A shared version is one every consumer is held to only once it is on the
    shared repository's main; a checkout of that repository standing on a release branch or a job's branch,
    or holding the file changed and not committed, is work under way, so whatever it holds there leaves the
    answer where main has it. A checkout that is no git repository, or whose main branch does not hold the
    file, is the check's one fault. A placed run handed its checkouts (`docs/boundary.md`,
    「The placed machine」) reads otherwise: there the copies are the caller's, which lays the file over its
    copy as the caller's main holds it, so the run reads the file as it stands in the copy, and a run it sends
    on takes that file. Where such a run
    cannot read the shared versions, the check is not run rather than failed, since the caller left them out,
    and the static check ends 75 where no other step failed. A placed run of a worker's
    copy of the shared repository itself knows that repository by the primary checkout's copy alone, so the
    bench of the worker's copy is no second checkout declaring the name (`docs/boundary.md`, 「The placed
    machine」).
  - **The file as a checkout of the set moved it:** in a change check over several checkouts, one of them
    moved the file where its `HEAD` holds it otherwise than the merge base of its `HEAD` and the head of
    its own main branch does. Where such a checkout gives the declared repository name, every checkout of
    the set is held to the file as its `HEAD` holds it, never to its working tree, a set of that checkout
    alone included. A file left as it was, a `HEAD` already on main and a main head that does not read
    leave the answer where main has it, and so does a checkout the call does not name. Two such checkouts
    of one name, and a file that does not read at `HEAD`, are the check's one fault. The consumer builds
    and the checks outside a set read main.
  - **What it leaves out:** a manifest, a lock or a package manifest one of the globs of the declaration's
    `[check.shared_versions] exclude` reaches is not read at all, so a fork's upstream folders, which the
    repository neither builds nor may rewrite, stand outside the check while its own files stay under it.
    The globs read paths from the root, a `**` reaching any depth.
  - **The manifests:** every `Cargo.toml` the checkout tracks or holds new, in its
    `[workspace.dependencies]` and in every dependency table, a target's included. An entry naming a listed
    crate, by its key or by the package it renames, is the file's line byte for byte after its key, its
    comments aside; an entry taken from the workspace adds nothing but `optional`. A fault names the
    manifest, the table and the crate, the entry as it reads and the line to write instead.
  - **The lock:** every `Cargo.lock` the checkout tracks or holds new. Every registry package stands at the
    version the snapshot holds of its semver line, and one whose crate or line the snapshot does not name is a
    fault too. A package read from a path is no registry package and is not read, whatever version the lock
    gives it. A version apart names the lock, the crate, both versions and the `shared-versions take` that
    moves it. A crate or line the snapshot lacks names the lock, the crate, its version, the `take` that
    serves where the requirement is brought to a line the snapshot holds, and the `shared-versions move` that
    lists it from a checkout of the shared repository (`docs/boundary.md`, 「`shared-versions`」).
  - **The packages:** every `package.json` the checkout tracks or holds new, outside a `node_modules/` or a
    `fixtures/` folder, in each of its lists naming packages: `dependencies`, `devDependencies`,
    `peerDependencies`, `optionalDependencies`, `overrides` and `resolutions`. An entry naming a package the
    file pins under `[packages]`, by its version, its file and the file's sha256, is the pinned release's or
    one of the earlier releases the file's `[compatible]` table lists for that package, each by its version,
    its file and the file's sha256:
    - an entry naming a file, `file:` and a path from the manifest's folder, names one of those releases'
      files, and the bytes standing at that path hash to that release's sha256. A path naming any other
      file, a file not standing there, and bytes that hash otherwise each fail, the last naming both hashes;
    - any other entry is one of those releases' versions as it is written, so a range, a tag or another
      version fails.

    Compatible releases listed for a package the file does not pin leave the file unread.

    The pinned release and the compatible ones are the pin's range, each a release of the set or a day's
    nightly packed between releases (bmo-chat's `docs/conventions.md`, 「Versions」), whatever its version
    reads as. A fault names the manifest, the list, the package, the entry as it reads and what to write
    instead: an entry standing on no release of the range is named with the range's versions in semver's
    order, every nightly after the release before it and before the release it leads to, and the pinned
    release as the one to vendor.
    The file names no unit, so a package pinned there holds every checkout alike; a file pinning no package
    holds no package manifest.
  - **An exception** the declaration names for a crate (`docs/declaration.md`) holds the crate's entries to
    the exception's line instead of the file's, and lets the lock hold the versions it names, those of a
    crate or line the snapshot lacks included. One writing a line for a crate the file lists no line of,
    whose line is the file's or does not read as one line for the crate, or
    naming a version the lock does not hold, is named.
  - **`check shared-versions --report`** holds every checkout of the registry to the same file, each with
    the exceptions and the files left out its own declaration names, whether or not it enables the check,
    and changes nothing: a line per checkout naming the crates whose entries differ, the lock's versions
    that differ, those the snapshot does not list, and for each pinned package the checkout names, the entries it writes for it beside the
    pinned version and the pin's range; a line for each checkout whose declaration does not read; and a
    last line counting the checkouts that differ. It ends 1 where any checkout differs.
- **`rules`:** the repository's own code rules hold, each a `[[check.rule]]` of its declaration
  (`docs/declaration.md`). A rule reads every file git tracks or would track that its `files` reach and its
  `except` does not, recorded input among them. A rule naming a `line` refuses each line of a UTF-8 file that
  matches it; a rule naming none refuses each file it reaches. A finding names the file, the line where there
  is one, the rule and how to mend it.
- **`names`:** no text file of the checkout holds a name listed in the TOML file the variable
  `BMO_NAMES_LIST` names, which is kept outside every repository. The list holds `words`, matched as whole
  words in any case; `exact_words`, whole words as written; `anywhere`, matched wherever they stand; and
  `allowed`, terms holding a name as part of themselves, set aside first. A finding names the file and the
  line, never the name. Where the variable is unset the check passes and says the names were not checked;
  a list that does not read fails it.
- **`plugged`:** no code, settings file or agent instruction of the checkout names a service outside the
  core. A finding names the file, the line and the name.
  - **The outside names** come from the set the checkout stands in, two folders above its root: each
    `[[repository]]` of `presets.toml` whose folder is under `services/`, `tools/` or `apps/`, and each
    folder there holding a `testbed.toml` or a `tool.toml`, less the repositories `[preset.core]` names in
    `units` and `clone`, each without its `bmo-`. A new service is caught with no change to the check. Where
    no `presets.toml` stands there, the check passes and says no name was checked.
  - **A name that is no ordinary word** is found as a word in any case, with `-`, `_`, a space or nothing
    between its parts; anything but an ASCII letter or digit bounds a word.
  - **A name that is an ordinary word too,** as the policy lists them, is found only as `bmo-<name>` or
    `bmo_<name>`, `service:<name>`, `<NAME>_ADDRESS`, a `<name>/…` path right after a quote, the quoted value of a
    `unit`, `namespace`, `service` or `repository` field or list, and a `bmo/<name>_…` tool inside quotes.
  - **Agent instructions** are the Markdown under `prompts/` and `tools/` at the root, every `SKILL.md`, and all
    Markdown under a folder below the root that holds one.
  - **Unread:** test files, recorded input, installed packages, submodules, other Markdown, SQL, lock files,
    licences and notices, the language ledger, the generated API document, files marked as generated, and what
    `[check.plugged] except` names; `[check.plugged] allow` takes its texts out first
    (`docs/declaration.md`).
- **`artifact`:** a declaration with an `[artifact]` table holds nothing `pack` refuses on reading it alone
  (`docs/artifacts.md`, 「What it refuses」). Every such declaration owes it; `check.quick` does not name it.
- **`empty-line`:** a place with nothing in it, a list or a whole page, is drawn by `bmo-ui`'s `EmptyState`,
  and no screen draws its own line there. A repository owes it, with nothing declared, where one of its
  `package.json` files is named `bmo-ui` or lists it as a dependency; any other repository is told nothing,
  and a manifest that does not read is the check's one fault. A finding names the file, the line and how to
  mend it.
  - **What is read:** the template of every single-file component but test files, recorded input,
    installed packages, submodules and `EmptyState`'s own file, by the tree-sitter HTML grammar, with oxc
    for its conditions and interpolations. A line is a `p`, `li` or `div` holding nothing but words and
    the elements that only dress them.
  - **What is a fault:**
    - the first line of a branch whose condition says nothing is there: a `length` or `size` compared as
      none, or negated, a name `empty` or `isEmpty`, and the `v-else` or `v-else-if` after the opposite
      condition. `a && b` needs one side to say so and `a || b` both; `!(a && b)` counts only where every
      other part is true in the branch it stands in. A component with no condition of its own forgets the
      branch around it;
    - the first line in an `#empty` slot, and in a file whose name opens with `Empty`;
    - a line that is one translation whose keys all say nothing is there: a last part `no_…`, `…_empty`,
      `…_none`, `empty`, `none` or `nothing`, or a part `empty` before it;
    - a line holding a `template` branch that says nothing is there;
    - `EmptyState` with a class that aligns it or gives it space on one side alone, or `mx-`.
  - **What passes:** what stands under a `dd`, a `span` on its own, a line classed `text-error` or
    `text-warning`, and a branch `EmptyState` stands in.
  - **A place that differs on purpose** says why in `<!-- empty-line: reason -->` right before the element.
    A comment giving no reason, and one excusing nothing, are faults.
  - **What it cannot see:** a condition and a key whose names do not say empty, a line a script's render
    function draws, and an `EmptyState` drawn where its part should have been hidden.
- **`quick` runs every enabled one, and `artifact` and `empty-line` where they are owed,** and prints a
  line for each, ending non-zero where any failed.

### `function-length`

The one check that judges a change rather than the tree. Every repository owes it and no declaration names
it: the change check and the close's pre-check run it, `check quick` and `check static` do not, so a
deployment's gate and the whole suite never fail on a function already on main.

- **A function fails** where the change adds it with more than 150 counted lines, or grows it past that. One
  that stood longer at the base and is no longer now passes. Each fault names the file, the line, the
  function and its counted lines, with those it had before.
- **The lines counted** run from the first line of the signature to the closing line, attributes, decorators
  and doc comments before it left out. Blank lines and lines holding only a comment do not count, a Python
  docstring among the comments; a line of code with a comment after it does. Lines a formatter wrapped count.
- **A function is** a function, method, constructor or accessor, each arm of a `macro_rules!` macro, and, in
  TypeScript and JavaScript, a function value bound to a name or passed to a call. One inside another counts
  in the outer one, and only the outermost is measured. A test is held to the same limit; the callback of a
  test group (`describe`) is none, and each function in it is measured by itself.
- **The languages read** are Rust, TypeScript and JavaScript, the scripts of a Vue screen and an HTML page,
  Python, shell, PowerShell, Swift and SQL's `CREATE FUNCTION` and `PROCEDURE`.
- **The files left out** are generated ones (a mark among the first five lines), those under `vendor`,
  `vendored`, `third_party`, `fixtures/` or `node_modules/`, and a submodule's.
- **The length before** is that of the longest function of the same name in the same file at the base; else
  that of a function gone from the change's files whose counted lines the new one shares more than half of,
  counted from both sides, so a renamed or moved function is not new. Else the function is new. A function
  moved in from another repository has no base here and counts as new.
- **A file its parser cannot read** is named on a `notice:` line and fails nothing; one syntax error leaves
  the whole file unread. A base the checkout's history does not hold judges nothing and is said the same way.
- **What it cannot see:** C++, C#, Kotlin, Lua and other languages not named above, a function written inside
  a macro invocation, a Rust or Swift closure bound outside a function, and a Python `lambda`.

## Code repeated across repositories

- **A change is told the copies it adds.** `check` says one line opening `notice: ` for each run of lines a
  change adds that another repository already holds, naming that repository and file, as many as the policy
  tells and the rest counted. It never fails a check and needs no key of any declaration.
- **A copy** is a run of compared lines, as long as the policy's window, standing in two repositories.
  Compared are the lines of the policy's languages with blanks, comments and imports dropped; a generated or
  vendored file, a submodule's file and a file a declaration's `[check.shared_versions] exclude` reaches are
  not read. A run with too few lines of any length, as closing brackets make, is no copy.
- **Added** is a run the checkout holds and the commit its change is read since holds nowhere, so a file
  moved inside its repository is none.
- **The other repositories** are those of the machine's registry of checkouts, each as the head of its main
  branch holds it; a checkout changed beside it in a set is read as it stands, so code moved from it into a
  base library is no copy.
- **It is looked for by the call itself,** before the run is placed, since a placed machine holds no
  registry. Where no registry can be read, one line says copies were not looked for.
- **`check copies --report`** measures every repository of the registry: the repeated and the compared lines,
  product and test apart, then the largest groups with their files, the smaller ones counted; `--json` gives
  the structure, with as many groups as fit under the answer's ceiling. The lines of
  a base library count as repeated while another repository still keeps a copy of them.

## Lines tailored to one

- **A change is told the lines it adds that compare a name with fixed text,** where the checkout's
  declaration names `tailored` in its quick checks; a repository saying nothing is told nothing. `check` says
  one line opening `notice: tailored: ` for each, as many as the policy tells and the rest counted. It never
  fails a check, and as a quick check it finds no fault.
- **What is seen:** on one line, a name whose last word the policy lists (a language, locale, country, region,
  currency, time zone, model, provider, maker, platform, operating system, messenger, user, account or
  organisation), compared with quoted text holding a letter by equality, a prefix, suffix or containment
  call, or membership of a written list.
- **What is not seen:** `match` and `switch` arms, tables and maps, build attributes, prompts, settings and
  declared defaults, a name the policy does not list, and a comparison split over lines.
- **Files** are those copies compares, test files and recorded input aside. **Added** is a line that, its
  blanks normalised, no compared file of the commit the change is read since holds, so a moved line is none.
- **It is looked for by the call itself,** before the run is placed, as copies are.
- **`check tailored --report`** lists every such line of the checkout it runs in, whatever its
  declaration names; `--json` gives them as a list.

## The close's pre-check: `check quick --all`

- **One call answers for the whole branch before a close:** `check quick --all`. It runs the enabled
  quick checks, `artifact` and `empty-line` where they are owed, the language check, `function-length`,
  and the Cargo workspace's own formatting and lints, and runs no declared step and no test.
- **The changed-paths filter is ignored, whole by design.** The quick checks read the whole tree as
  they always do; the language check is run even where the declaration does not enable it, held to its
  declared ledger or, where the declaration names none, to no ledger at all — which allows no line with
  a letter that is not English in any file; and the formatting and lints run wherever the repository
  holds a Cargo workspace with a member of its own, whether or not any change marks a crate.
  `--since <commit>` names the base the branch is read since, by default its merge base with the declared
  main; the range narrows none of those checks, and `function-length` alone judges the change since it.
- **What each part says is what the plain part says,** the formatting and lints saying their step lines
  as the static check says them. It ends 1 where anything failed and 0 where none did.
- **`check quick` without `--all` is unchanged:** the enabled quick checks, `artifact` and `empty-line`
  where they are owed, and nothing else.

## The change check

- **One call for a change's writing check and its first verification:** the `check` verb. In order:
  the static check's own steps for the change, then the test files the change touches, `cargo test` on
  the crates it touches itself, and the check of every tool, project and package the change reaches, a
  step each. A project's check script, or a narrowed project's static script, runs in the narrow lane's
  turn.
- **A narrowed project the change marks runs no check script:** its `static` script is one step, and the
  test files it owes, none where no test reaches the change, are further steps run from inside it as its own
  check runs them, the runner ordering them as it does unasked, apart from the browser files being those its
  `browser` globs reach too. Bun so runs them one after another in one process, which the project's tests are
  written for: side by side they would share a database server's connections and the machine's processor.
- **The test files are one step for each declared language and folder they run from**
  (`docs/suite.md`, 「Which files run」), each file handed by its path from that folder, apart from the files
  the declaration names as browser files: each of those is a step of its own, after the step of the other
  files of its language and folder, so a change's browser files run one at a time as the suite runs them
  (`docs/suite.md`, 「Browser files run in a lane of one」). A browser file's step is handed no per-test limit
  of the runner's own, since ending one test of such a file takes down the browser the whole file shares, and
  the step of the other files keeps the limit (`docs/suite.md`, 「How long a unit and a test may run」). A
  browser file alone costs the change check the few seconds it would have run beside another. The whole suite
  stays with the close.
- **Its static steps are the static check's,** asked of the same place with the change it reads, so the
  two never check differently (「The static check」): the enabled quick checks, the declared steps the
  change reaches, and, where the change marks a crate, the Cargo workspace's `cargo fmt --check`, on the
  toolchain the declaration names for it, and
  `cargo clippy --locked` with every warning an error over the targets of the repository's own packages,
  through the Cargo verb in the shared build directory.
  - **The lints are its type check:** they check every crate as they lint it, so no `cargo check` runs
    beside them.
  - **A declared step that only repeats them is left out** as the static check leaves it out: its line
    is an `ok` line saying it was left out and which of the workspace check's steps covers it, with no
    wait and no run, and it counts as passed.
- **A step run inside a project of its own holding a crate apart from the workspace** builds in that project's
  own build directory, set where the step starts, so a step sent to another machine names no path of this one.
- **The change is read two ways.** Given files, it is those files. Given none, it is every path changed
  since `--since`, by default the merge base with the main branch, with the working tree and the
  untracked files. A `--since` that names no commit this checkout's history holds, such as another
  repository's last live commit on a unit this repository took over, narrows nothing: every tracked path
  counts as changed.
- **What it touches is one function's answer:** a crate a changed path belongs to or declares it reads
  is tested, and it and every crate depending on it are checked; a test file runs where it changed
  itself, reaches a changed file by what it imports or reads by URL (「Which tests a change runs」), or is
  one a `[[test.reads]]` table names whose paths a changed path matches (`docs/declaration.md`); a
  project's check runs where a changed path lies in it or matches its `reads`. A test that lists a folder
  or opens a path named any other way is reached only by that table.
- **A narrowed project's test file runs** where it changed itself, reaches a changed file by what it imports
  or reads by URL, or is one a `test_reads` table of the project names whose paths a changed path matches.
  All of them run where the change touches what they all stand on: the project's `package.json`, lockfile or
  runner's configuration, a file that configuration preloads or anything it loads, any `tsconfig*.json` or
  `jsconfig*.json` inside the project, or the project's own path where a submodule's pin moved.
- **A crate whose only changed paths are its test files runs those tests alone,** a step of its own for
  each test target they reach, read from `cargo metadata`; any other path of the crate, or one its `reads`
  match, runs the crate's tests whole. Both layouts of a crate's tests are read the same way:
  - a changed file that is a test target's own source runs that target whole, `--test <target>`, and
    so does a change to a harness's `main.rs`;
  - a changed `.rs` file in the folder of a harness, a target whose source is a `main.rs`, is that
    harness's module named by the file, or by the folder it stands in below the harness's folder, and runs
    by the module's name filter, `--test <target> -- <module>::`, the filters of one target's modules in one
    step; where several harnesses' folders hold it, the deepest one's;
  - a module whose files carry no test attribute, `#[test]` or one ending in `::test`, or that another
    file under the crate's `tests/` names by a path through it or by a `#[path]` attribute, is shared, and
    runs the crate's tests whole; so does a changed file under `tests/` that is neither, such as a
    fixture or a helper of per-file targets.
- **A failed test step runs once more** where its failures can be named (`docs/suite.md`, 「What failed runs
  once more」). Its first failure is logged and said before the second run starts: a line naming the step, how
  long it ran and what runs once more, and under it what failed, as under a failing step.
- **Every step runs in a fence of its own,** the test files' among them, as a static step does (「The
  static check」).
- **The quick checks come before anything else,** `function-length` of the change with them. The check reads
  them first: ahead of placing the run on another machine, setting the checkout up, starting the test
  database server and building a consumer. A clean answer says nothing but its notices and the check goes on.
  A fault cuts the check to its quick check step, run on this machine, and it ends as any failed check does,
  exit code 1.
- **A failed reading step starts no heavy one.** The steps that read the tree alone (the quick checks, the
  Cargo workspace's formatting, a declared step the declaration says reads the tree alone) run first, every
  one of them; where one fails, no step that runs part of the tree starts. Otherwise each of those runs to
  its end, the heavy ones waiting for the testbed's turn. Every step, a declared one that runs where it
  stands among them, is watched for silence and ended as hung once it neither writes nor works for the
  silence limit.
- **While a step runs it says so** on standard error, once a minute by the policy: the step's name and how
  long it has run, and in a second run that it is the second and how long that one has run. A step's own
  output is taken into its log, and a step waiting for its turn or run on a
  placed machine writes next to nothing here, so without the line the check would stand silent for as long
  as the step lasts, and a caller watching its output could not tell it from a hung one. The line says
  nothing of the step's health, which is why every step is watched for silence: a silent step is ended by
  the check itself, never left to a watcher above it, which hears the check speak all the while.
- **Where the machine's order names this machine and placed ones, the check runs here and its heavy steps
  move:** the test
  files' steps and the steps naming a lane run as `step` verbs (`docs/boundary.md`, 「`step`」), and a Cargo
  command as the Cargo verb, each waiting on all of them on its own, so no machine stands idle while the
  check's steps queue on another. A check stopped ends a moved step with it. Where the order leaves this
  machine out, the steps naming no lane run as `step` verbs too (`docs/boundary.md`, 「Placement」).
- **All the output goes to one log,** one per run under the data root's `testbed/` unless `--log` names
  another, named by the checkout and by when the run started, so a later run never writes over the log an
  earlier one named. What it prints, each line as it is made, is a line per step with its outcome and times,
  and the tests' totals and failures as the `log` verb reads them where test files ran.
- **A passing step says what it skipped:** where the step's output counts skipped tests, an indented line
  under its step line gives their number.
- **Under a failing step stands what failed,** read out of the step's own output by every language at once,
  for a crate's tests, a project's or a tool's check and a static step alike: its totals where a language
  reads them, then what the languages name, each failed test with the lines its panic left under it and each
  compiler error with its place; where no language names anything, its last lines. As many lines stand as
  the policy names, and those left to the log are counted in a line of their own. The failing test files'
  own step is the `log` verb's to name.
- **A file past the measure of a file's length is told, and fails nothing.** The measure is the policy's
  number of lines, something to judge by and no cap. A code file the change names that holds more lines than
  it, and more than it did at the commit the change is read since (the default one where files are given),
  gets a line opening `notice: ` with its path and both counts, the longest first, as many as the policy
  names and the rest counted. A renamed file is held to what it was under its old name, and a new one to
  none. Generated files, told by a mark in their first lines, vendored folders, recorded input and
  submodules are left out; a since this checkout's history does not hold tells nothing. The lines stand in
  the log too, before the `failing log kept:` and `log:` lines, and change no outcome, exit code or member.
- **A test run grown past the measure of a test run's time is told, and fails nothing.** What is timed is
  each passed step whose output counts tests: by the times its runners print, or by the step's run where they
  print none; the Cargo test steps count as one. A check that passes keeps those times in the record on its
  commit, where the checkout's tracked files stood unchanged. A step is held to the longest it took on a
  commit that the commit the change is read since holds. Where every step passed, the timed steps together
  took past the policy's seconds, and those timed before grew past the policy's share over what they took, lines
  opening `notice: ` say the time of the whole and of those steps before and now, the slowest steps, and the
  tests heard to run long, each with its seconds. A step with nothing to be held to is kept only. The steps timed are those the
  change check ran, never the whole suite's.
- **A failing check's log is kept apart** beside the log, named as the log is with `failed` before its
  extension. The check says where it is kept on a line before the log's own last line. A placed change
  check keeps it on the machine it ran on, and its lines, which come back, carry what failed and that path;
  the machine that placed it then brings the file here and names the copy on a line of its own
  (`docs/testbed.md`, 「A run on another machine」).
- **Every log path a check prints is an absolute path of the machine that prints it:** the data root is
  expanded to an absolute path as the verb reads it (`BMO_DATA_DIR`, else under the home directory), and
  the `failing log kept:` and `log:` lines name the file under it whole, never a path the caller has to
  work out the standing of. A placed check's `log:` line names the copy of its log brought here.
- **A step not run for want of a program** (「The static check」) is said `not run` in place of `FAILED`, the
  last lines of its output under it. It stops no step after it, and the log is not kept apart for it.
- **It ends 1 where any step failed, 2 where the change could not be read,** and 75 where the checkout's
  setup failed (「The checkout's setup」), where a step is handed the test database and its server does not
  stand (`docs/suite.md`, 「The test database」), with no step started, or where no step failed and one was
  not run for want of a program.

## The checkout's setup

- **A checkout is set up before its first step,** wherever a change check has a step to run in it and the
  quick checks have not refused it: its setup
  lines run at its top in order, each with `sh -c`, as a step that runs where it stands, watched for silence
  and said once a minute while it runs. A fresh worktree made for a job is checked as a checkout long worked
  in is.
- **The setup lines are the projects' installs, then the declared steps.** For each project of its own, each
  declared language whose lockfile stands in the project's folder installs exactly the locked packages there
  (Bun by `bun install --frozen-lockfile`, Node by `npm ci`), so no declaration names them; the
  declaration's `[test].setup` lines follow. The root workspace's packages are a declared step's.
- **A ready checkout runs nothing.** Once every line passes, a mark kept under the data root's `testbed/`,
  named by the checkout as its log is, records what the setup was run against: its lines and the content of
  every tracked file named as one a language's package installs read (`package.json` and its lockfile among
  them), and the ignored paths the setup made. The next check reads the mark and runs nothing while those
  are the same and those paths stand; an edited setup line, a changed lockfile or a folder of installed
  packages taken away sets it up again. A setup reading any other file is run again only by one of those.
- **Checks started side by side in one checkout set it up once:** the setup runs holding a lock beside the
  mark, and a check that waited for the lock reads the mark again and finds the checkout ready.
- **A setup leaves the working tree as git sees it:** git's status, its ignored paths aside, is read before
  and after, and a setup that changed it fails, naming each path, and is not marked ready. A path first
  changed by hand while the setup runs is counted as the setup's.
- **A failed setup is no failed test:** nothing is tested and no test run is kept, the check ends 75 and its
  first line opens `setup FAILED, nothing was tested:`, naming the line, how it ended and the checkout, with
  its output's last lines under it. The next check runs the setup again.
- **`placed --setup` sets the bench up the same way,** every time it is asked, and marks it ready, so the check
  it runs there sets up nothing again (`docs/boundary.md`, 「`placed`」). Each of its setup lines runs in a step
  fence of its own (「The static check」), and one that reached a ceiling says so.

## The main copies

- **A main copy is a work tree of a base checkout that other repositories read by path,** told by the file
  `bmo-main-copy` in its git directory. A work tree without that file is never moved: a job's checkout, a
  borrowed one and a base checkout are not. The copies known are those of the checkouts the registry names.
- **A check, `suite` and every Cargo command that compiles bring them up before they read anything,** the
  copies behind checked out there, their submodules brought to their pins. A run that has already begun, in a
  bench or inside another run, moves none; a check's steps are told so.
- **A close's check and a check of several checkouts bring them to the remote main,** every remote asked at
  once. Any other run asks no remote and takes the main git on this machine knows, which a merge made here moves
  as it pushes.
- **What a checkout reads is learnt only where it matters,** where a copy is busy, was moved or waits for its
  setup, or a branch may have to be told it is behind; the answer is kept under the data root until a manifest,
  a lock or the declaration of the checkout or of a tree it reads says otherwise.
- **A run in its checkout sets up the copies it reads that it moved, and those another's move left behind their
  setup,** as a checkout is set up before its check. A copy never set up is set up by the run that moves it.
- **A run in its checkout that failed while a copy it reads moved runs once more,** saying which moved, and the
  second answer is the answer. A run that ended not run is not run again.
- **A branch behind its own main that reads commits newer than its base is told so,** as the run starts and,
  where it failed, as it ends; nothing is refused for it.
- **The file is the lock:** a copy is moved while it is held alone and read while it is held shared. Nothing
  asks to hold a copy alone while holding one shared. A close's benches and a run's bench are laid with the
  copies they read held shared, so a bench holds one commit of each; a run that works in its checkout holds
  none.
- **Where a check that asks the remotes reads a repository whose close line is held,** the line is waited for, so a push under way
  ends; the check's own checkouts' lines are not. Past the wait, one line says so and the remote main of that
  moment is taken.
- **A close's check ends not run where a repository it reads cannot be brought up,** its remote not answering or
  its copy's lock not free in time, the last line naming the repository and what was said; nothing moves where a
  remote cannot be asked. Any other check says so and goes on with the main this machine already knows. A
  repository the check does not read is passed over.

## The change check over several checkouts

- **One call checks a change that spans several repositories:** the `check` verb given a repeated
  `--checkout`, each naming a checkout by its path, read from the directory the verb runs in, and
  optionally the commit its change is read since, written after the path and an `@`: `<path>@<rev>`. A
  word naming a directory that stands is a path with no since; any other word is split at its first `@`,
  so a revision holding an `@` of its own, such as `HEAD@{1}`, keeps it. A checkout given no since reads
  its change since its merge base with the main branch its own declaration names, as the check of one
  checkout does. With no `--checkout` the change check is the one above, over the checkout the verb runs
  in, and `--checkout` is never given with `--since` or with files.
- **Every checkout is read before anything runs:** its top level as git names it, its own declaration, and
  its since resolved to the commit itself. A path that names no checkout, two words naming one checkout,
  a since that names no commit, and a since that is not an ancestor of the checkout's `HEAD`, which a
  placed bench could never read since it holds the history of `HEAD` alone, end the call 2 with a line
  naming the word, and nothing runs.
- **A shared version moves with its use:** the set holds the `shared-versions` check to the file of the
  checkout of the set that moved it (「The quick checks」), so the change that moves a pin and the change
  that takes it are checked and closed as one.
- **Each checkout is planned by its own declaration,** exactly as the check of one checkout is planned
  (「The change check」): its quick checks, its declared steps, the formatting and lints of its own Cargo
  workspace, the test files, crates, projects and tools its change touches. Nothing is planned across them:
  what one checkout's change touches in another is that other checkout's change only where it is changed
  there too.
- **A checkout that passed before is checked over that pass.** Its pass is its newest run of kind `check`
  in this machine's record that passed from a clean tree with no untracked file and told the trees outside
  it that its build reads by a path. A tree outside is told by its commit and, where it holds changes or
  untracked files, by their content; its repository, and that of each declared sibling tree, is recorded
  with both by name. A pass under other toolchains than the checkout's now (`docs/boundary.md`,
  「`toolchain`」), or one that recorded none, is no pass to stand on. A step runs only where both the change since the checkout's since and
  the paths that differ from the passed commit, the working tree's own with them, reach it; a path of the
  change that the passed run did not read counts as differing.
  - A crate of the change is tested where what differs reaches it, through a dependency as much as by its
    own paths; test targets narrow what differs only where nothing but the crate's own paths reached it.
  - The quick checks are read before anything else whatever differs, and their step runs wherever any step
    does. No step runs where nothing differs and the pass left no browser file out. A browser file it left out runs whatever differs.
  - Where nothing that differs is a path of the change, the commits under it alone moved, and a reached crate
    owes only the tests of the test files the change wrote, none where it wrote none, and its tests whole where
    one of those files owes them whole. A moved repository outside that a crate under test depends on counts as
    everything moved. The quick checks and lints run as above. This no longer catches, at the merge, a test that
    breaks only where the change meets the new commits in different files; the deployment gate's whole suite does.
  - What moved outside the checkout's own paths is what a build reads of the repositories outside and the
    packages its root lock takes from a source. Where anything of it moved, the change's Cargo lints and every
    declared step it touches run whole, and a crate of the change is tested where its own paths differ or it
    depends, along the lock, on what moved.
    - In a repository outside, a file of a crate moves that crate, its `tests/`, `benches/` and `examples/`
      aside; a file in no crate, or in the package at the root of a folder read, moves every crate read; its
      `docs/` and lockfiles move nothing. A repository holding changes or untracked files that differ from the
      pass's counts as moved whole.
    - In the root lock, the lines of a path package count for nothing but a dependency resolved to another
      version.
    - Where a root lock does not read, or differs outside its packages, the change is checked whole.
    - Where a repository outside cannot be told (a commit or a manifest that does not read), every crate of the
      change counts as reached.
    - A declared sibling tree that moved, or a repository read that came or went, leaves no pass to stand on. A
      pass that recorded no repositories tells only whether a tree moved, and counts every crate as reached.
  - Where the declaration, a test language's root configuration or the Cargo workspace's own (its root
    manifest, its toolchain, format and lint files, anything under `.cargo/`) differs, the change is
    checked whole. A root lock the declaration or a manifest names as read, one the passed run's change
    never covered, or one judged against a pass that recorded no repositories counts as a differing path of that
    kind.
  - The heading names the passed commit. `--whole` checks every change whole.
  - A close's check runs in benches of its own, at one path a repository (`docs/boundary.md`, 「The close's
    benches」).
  - A set placed on another machine is narrowed by what the placing machine read, handed on with it; a placed
    machine handed nothing, or too much to hand on, checks whole.
- **`--leave-browser` leaves the browser test files owed for later:** they get no step, a line after the
  heading names them, and the run keeps them. The next check of the checkout owes them whatever differs. A
  project's own check script and a tool's check run whole, whatever browser tests they drive. A run that left
  some out still answers `passed --check`.
- **The language check runs beside the quick checks** whether or not the declaration enables it.
- **The quick checks come before anything else,** the language check and `function-length` among them, right
  after the checkouts are read. Where any checkout's fail, the set is those checkouts alone, each cut to its quick check step
  and run on this machine: no setup, no database server, no placement and no consumer build.
- **The steps that read the tree alone come first, over every checkout.** Each plan holds steps that read
  the tree and steps that run part of it: the quick checks, the Cargo workspace's formatting, and a declared
  step the declaration says reads the tree alone are the first kind; every other step, the workspace's lints,
  a declared step, a test file, a crate's tests, a project's or a tool's check, the second. The set runs the
  first kind of every checkout, in the order the checkouts were given, before it runs one step of the second
  kind of any of them, so a fault a checkout commits in seconds ends the set while a build of any of them is
  still words in a plan. Within a checkout each kind keeps the order its plan gave it, and a step left out
  because the workspace's check covers it says so wherever it falls.
- **The steps that run the tree go checkout by checkout, as many checkouts at once as the wide lane has
  seats.** A checkout's steps that run the tree go in two strands beside one another, the workspace's lints and
  crates' tests in one and every other such step in the other, each in its plan's order, and what the seats
  bound is how many checkouts are under way. A step's lines and its part of the log are written whole as it
  ends. The set takes no seat of its own, so every heavy command under a
  step waits for its seat in the machine's line as it does in the check of one checkout, and a command beside a
  running one takes its seat only while the machine has the memory for it (`docs/testbed.md`, 「The turn」). A caller
  standing next, a close among them, is handed `BMO_TESTBED_NEXT` and comes ahead of
  ordinary waiters.
- **A failing step ends the set.** The moment a step of any checkout stands failed, after the second run a
  failed test step gets, the set's stop is raised: every command under way is ended with everything under it, a
  wait for a turn is given up, and no further step or checkout starts. A step ended so is said `stopped`, is
  not run again and is not counted as failed, and its checkout ends not run. The last lines name the
  repository of every checkout that failed and every step of it that failed. A set of one checkout is not
  stopped by its own failure: it goes as the check of one checkout does (「The change check」). A set stopped from outside,
  by a consumer that does not build (「The consumer check」) among them, with no failed step of its own ends
  not run, exit code 75.
- **Where `order` and `combined_order` each name this machine and a placed one, the set runs on this
  machine** with each
  heavy step moving on its own as the check of one checkout's does (「The change check」); a close's runs so in
  its benches here.
- **Otherwise, where the settings name a placed machine, it runs on one of them** (`docs/boundary.md`,
  「Placement」, `combined_order`): the whole set goes there as one run, every checkout laid in one bench at the
  place it has under this machine's home, so the checkouts stand there as they stand to one another here and a
  path one names to another resolves there as it does here. Where every machine of the order is full it waits
  in the line of one however long that takes, and it runs on this machine where `combined_order` names this
  machine and comes to it, or where no machine of the order takes it, each loaded past its share, short of disk
  or out of reach. Where the settings name no placed machine, the set runs on this machine, each checkout where
  it stands.
- **Every line of a checkout's check names its repository:** the heading of its change, each step's line
  as the step ends, printed as it ends, what failed under a failing step, the lines a step's first failure
  says as it is about to run once more, the line a running step says every minute, and its own log's line, each opening with the name of the repository its declaration gives. Where
  several checkouts are under way their lines come between one another, each carrying its own repository's
  name. The set's own lines name none: the line it opens with, the last lines below, and what the placement
  says. It opens with one line naming how many checkouts it was given and how many of them may be under way
  at once. Each checkout writes its own log as the check of one checkout does, and the set writes one log
  holding every checkout's log, each added as that checkout ends, under the data root's `testbed/` named for
  the set and by when the run started unless `--log` names another.
- **The last lines name what failed:** a line for each repository with a failed step, in the order the
  checkouts were given, naming the repository and every step of it that failed; then, where any failed, the
  set's log kept apart as one checkout's is, on its `failing log kept:` line; then a line for each repository
  with a step not run for want of a program, naming those steps; and last the set's `log:` line.
- **Each checkout's test times are told and kept as one checkout's are** (「The change check」), kept only
  where the whole set passed. A checkout checked in part (narrowed by a pass, browser files left out, or
  nothing to run) keeps none and is held to none.
- **Each checkout begun is one test run in the record** of the machine the steps ran on
  (`docs/boundary.md`, 「The record」): kind `check`, its checkout, its repository's name and its commit,
  begun as that checkout's own check begins and ended with the counts its own test files and crates came to.
  A checkout the stop never let start is written nowhere, and one the stop left a step of without a result,
  with no failed step of its own, ends not run. Every run of a check carries beside it the checkouts its set saw, each by its
  repository's name and the commits it stood on, which is what tells a later reading what the pass was read
  against (`docs/boundary.md`, 「`passed`」).
- **A step not run for want of a program** raises no stop: every other step and checkout runs to its end, its
  checkout ends not run where no step of it failed, and the set ends 75 where no step of it failed.
- **It ends 0 where every step of every checkout passed;** 1 where any failed, or where the placement
  refuses to run the set here; 2 where a checkout could not be read; and 75 where the set never ran because
  a placed machine could not be reached or brought to the live release, or was stopped from outside before
  anything failed; 75 too where no step failed and one was not run for want of a program.

## The consumer check

- **A change of shared crates is built where it is used.** The change check over several checkouts also
  compiles every consumer: a registered checkout (`docs/suite.md`, 「The dependents of a major change」)
  whose build reads, by a path, a crate the change touched in another repository. It is found in the
  manifests as git holds them, not in `upstreams`: a changed repository's at the change's commit, any other's
  at its main's head, its own crates followed with their development dependencies and every crate passed
  through without them.
- **A crate counts as touched** by a Rust file outside its `tests/`, `benches/` and `examples/`, by its
  manifest, or by a file removed or renamed outside those folders; a repository's root manifest touches all
  of its crates. A change that reaches no consumer fetches, locks and lays nothing.
- **It is made by the machine holding the registry,** beside the set, wherever the set runs: that machine
  selects the consumers, keeps their passes and says the closing lines. It builds in a consumers folder of a pool under the data root, `testbed/consumers/`, then
  `testbed/consumers-2/` and so on, one more than the wide lane has seats at the time, a waiting check following that number, and each used by one check at a time, where every
  repository a consumer's build reads stands as a worktree at its own path below it. Every registered
  checkout's main is fetched first, the turn of the wide lane is had next and the folder is taken inside it, so
  a check waiting for its turn holds no folder; the consumers are then selected anew.
- **A consumer already checked as it stands is not built again.** A consumer that builds leaves a pass under
  `testbed/consumer-passes/`, which stands for 7 days while all of this is the same: where it and every
  repository its build reads stand and the whole tree of each, the changed repositories' locks, the shared
  versions its declaration holds it to, the toolchain and the testbed's version. No failure leaves a pass.
  Where every consumer has one, no turn and no folder is taken.
- **It waits on the placed machines too** where that machine's order names them and this machine, or leaves
  this machine out, and no
  placement endpoint is named (`docs/testbed.md`, 「A run on another machine」), and is built where a seat frees
  first. The whole check moves as one: the consumers are selected anew, their trees sent (`docs/boundary.md`,
  「The placed machine」) and `dependents --build` run there, whose progress lines are said here, whose passes are kept here as they come and whose log is brought
  here. Where what comes back is no result of the consumers', the check is built here from its beginning:
  the machine out of reach, the trees unsent, a testbed there that does not know the words, a broken
  connection, a log that cannot be brought or an answer that does not read. A broken connection first races the
  check again over the other machines. Where the order leaves this machine out and `last_resort` is `wait`, it is not built here: it waits for a
  placed machine, a sending that does not start there is tried again as to a machine out of reach, and a build
  there that comes back with no result ends it not run. It is never sent to the runners.
- **Each consumer's lock is mended first:** path packages and dependency entries follow the manifests, a
  package may enter or leave, and no locked registry or git package moves. One that enters at a newer version
  is taken to a version the changed repositories' locks hold, and what the newer one brought in leaves with
  it; a locked package the resolution pushed up goes back to its version. The mending is refused only where
  no such version fits, naming each package and its way in from a path package. A mended lock is said on one
  line and holds to the shared versions where the consumer's declaration checks them. The consumer's own
  checkout is never written.
- **Then its own packages are compiled,** `cargo check --locked` over the targets the static check's lints
  name, and no test runs. The consumers of a check take one turn of the wide lane and build one after another, each after those it reads,
  in the build directory of its folder (`docs/deploy.md`, 「The Cargo build directory」). Checks in different
  folders build side by side as the machine's seats and memory allow.
- **A turn's builds stand in one fence,** as a check step does (「The static check」), so what they take counts
  against its ceilings and not against whoever asked for the check. **A build that reaches the ceiling ends
  alone:** its line names the consumer, the ceiling and the fence, the change is not built before it for that
  consumer, a consumer reading it is not built, the others still are, the set beside the check goes on, and
  the check fails. A build during which the kernel may have killed a process of its own for
  memory, judged by its own groups (`docs/testbed.md`, 「Memory」), is never told as broken before the change.
- **A consumer that does not build fails the check** on a line naming it, the changed repositories and their
  commits, and the first error with its place; a consumer reading it is not built and is told so, and no
  further consumer is built. One that
  does not build before the change either, with the changed repositories at the commits their changes are
  read since, is told on a `notice:` line and blocks nothing. A build ended as silent, and a check that could
  not be made, always fail.
- **A failure on either side ends the other.** The moment a step of the set stands failed,
  in a set of one checkout too, the consumer build under way is ended with everything under it, the waits for
  a turn and for a consumers folder are given up, and no further consumer is built; a checkout's failed
  setup and a failed set run elsewhere, once it has ended, do the same. A consumer that does not build, or a
  consumer check that could not be made, stops the set as a failed step does, wherever it runs; a build past
  its fence's ceiling alone does not. What was ended
  this way is not counted as failed, and the consumers never built because a check had already failed are
  named on one `notice:` line.
- **A set running elsewhere is let go.** On a placed machine and in the close benches of this one, the set is a
  run held by its standard input, which is closed, so everything there ends; a set still waiting for a slot
  gives the wait up, one not yet started does not start, and none is sent again. The call says on a line that
  the set was ended. A set ended so prints no `--json` answer of the run there. A set failing elsewhere ends
  the consumer build once the run there has ended.
- **The record holds the worse of the two:** a checkout's run that passed is written failed where a consumer
  blocks, and not run where the consumers were not all built.
- A lock the check mends is not committed by it. Once the change is on main, `dependents --locks`
  commits it onto that repository's main (`docs/boundary.md`, 「`dependents`」).

## The removed-names check

- **A repository names what finds the uses of what it removes.** Its root `package.json` declares under
  `bmo.consumers` a `command`, a program and its arguments, and `paths`, globs over its own tree; no other
  key. The change check over several checkouts runs the command of each changed repository that declares one
  where a file committed since it left its main matches a path, a removed or renamed file among them.
- **It runs on the machine holding the registry,** in the changed checkout once that is set up, beside the set
  wherever the set runs, after every registered checkout's main has been fetched.
- **The command is handed one JSON object on its standard input:** `since`, the commit the change left its
  main at, and `consumers`, each with its `name`, `checkout` and `commit`: every other repository of the set
  at the change's head, then every other registered one at its main's head. A registered one whose main does
  not read is told on a `notice:` line and left out.
- **It runs in a step fence** (「The static check」). One that reached the fence's memory ceiling fails the
  check, however it ended, naming the repository, the fence and the ceiling.
- **It ends 0 where no consumer uses what was removed, and 1 with one line a use on its standard output,**
  each a `check FAILED: ` line. Any other end, an end of 1 with no line, and a declaration that does not read
  fail the check with what the command wrote on its errors.
- **A command that fails ends a set of several checkouts** as a failing step does, where the set runs on this
  machine.
- **The record holds the worse of the two,** as for the consumer check.

## Imports a move left behind

- **The `imports` verb** finds every relative import that names nothing, in the files named or in
  every code file the checkout tracks or holds untracked: a static or type import, an `export from`, a
  bare import, a dynamic import, a `require()` and a test's module mock. Only an import standing in
  code is one, read off the parsed source.
- **Where a broken one goes:** to the one file whose path ends the way the import's path ends, tried
  whole first and then one leading directory shorter at a time; the first length that matches anything
  decides.
- **How it is spelled:** relative, where the file is in the same workspace package; the package's name
  and the module's path inside it, where it is in another. An extension the import spelled is kept.
- **It refuses rather than guesses.** An import whose tail more than one file ends with, or nothing
  ends with, is named and not rewritten.
- **Without `--fix` it only says,** a line per broken import, and ends non-zero while any is there.
  **`--fix` writes, all or nothing:** where any import is refused, nothing is written.

## The test count

- **A change may not remove a test unnoticed.** The `count` verb counts the tests a range removed over
  the test files it changed. A test is one call of `test` or `it`, known by its file and its title,
  read off the source by oxc's parser; a test file inside a submodule is read at the commit each end
  of the range pins it to.
- **What is not a removal:** a title that stands in another test file at the range's end, a moved test;
  and as many of a file's removed titles as the file gained new ones, rewritten in place.
- **What accounts for a removal:**
  - a Rust test that replaces it, naming the removed title word for word in a tracked `.rs` file;
  - a commit of the range carrying a trailer line `Retired-test: <title> — <reason>`, the reason saying
    why the behaviour is no longer anyone's. The line's last dash parts the two.
- **A removal nothing accounts for fails,** naming each title and its file, exit code 1.
