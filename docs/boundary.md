# The boundary: what the testbed promises its callers

Everything a caller may rely on stands here: the binary's verbs and their exit codes, the structure
`--json` answers carry, the environment the verbs read and hand on, the declaration, the event hook,
the HTTP service and its routes, the harness plugin and its tools, the hosted deploy tool, the
placement endpoint and the crates' public roles. What is not here is internal and may change in any
release. The version rules at the end are over this document.

- **The testbed is an upstream** in the sense of bmo-chat's `docs/conventions.md`: a harness takes it
  as its first entry point through its MCP server, with no other unit running. Its routes, members,
  tools and verbs name no caller; who stands in a lane is the caller's opaque `scope`.
- **The wire format and the API design are the conventions' own,** and are not restated here: keys
  in camelCase, times in epoch milliseconds, pages of `items` and `more`, and one event stream. The error
  shape is the application SDK's refusal (「The HTTP service」).
- **`docs/openapi.json` is the contract of the routes and the tools,** generated from the client
  crate's types and the plugin's tool table; a test fails where the committed document differs from
  what the code generates.

## The binary

- **One binary, `bmo-testbed`,** whose first word is the verb, or a noun `bmo` dispatches to it
  (「The nouns `bmo` serves」). `--help` or `-h`, alone or after a verb, prints the usage and exits 0.
- **Every deployment links `bmo-testbed` into `.local/bin` under the home directory,** before the flip,
  making the folder where it does not stand and replacing whatever stood under that name. `bmo` finds a
  unit command beside itself there first (bmo-cli's `docs/api.md`, 「The unit command」), so every noun
  below is served wherever `bmo` is. The link names the deploy tree's own link, which stands across
  releases, so it names whichever release is live and never dangles once an older one is pruned.
- **Every verb's answer is English,** thin by default; `--json`, where a verb takes it, gives the
  structure instead, and no verb carries a third width between the two.
- **A verb handed the wrong thing** names that one thing in a line, points at `--help`, and exits 2.
- **Called by a stand-in's name,** `systemctl`, `systemd-run` or `journalctl`, as the links in the supervisor's
  folder call it, the binary answers as that program does, through the supervisor (「`supervise`」).
- **A checkout of the testbed runs its own.** Run inside a checkout of this repository, `suite`,
  `check` and `template` hand the same words in the checkout's root to that checkout's own binary,
  the directory they were given in named in `BMO_TESTBED_CALLED_FROM`, so the code that checks a change
  is the code the change carries. Cargo is first asked, in no turn, whether the binary stands built from
  the source as it is (`docs/deploy.md`, 「The Cargo build directory」); only where it does not is it
  built as the Cargo verb builds, in the line of the own builds (`docs/testbed.md`, 「The lanes」), its turn
  named `cargo own-build`. A checkout whose binary does not build ends with a
  failed verdict saying nothing was tested.
- **The ceiling is 30,000 characters.** A verb that would answer with more cuts to whole items and says
  in one line how many of the things asked for are in the answer, how many are not, and how to ask for
  the rest. On a `--json` answer that line goes to standard error, so standard output stays valid JSON.
  Where one item alone is over the ceiling, nothing comes back but the line.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Done, or passed |
| 1 | Ran and failed: a test, a check, a step, a deployment |
| 2 | Refused: words that do not read, a declaration that does not read or names another major, a change that cannot be read, an environment naming neither `BMO_DATA_DIR` nor `HOME`, or no `HOME` where the act reads a place under it (「The environment」), a refusal a verb names |
| 3 | `status --free`: the machine is loaded past its share, so it takes no run (「`status`」); `install`: the install waits for input (`docs/install.md`); `wait log`: the program writing the log ended without what was waited for (「`wait`」) |
| 75 | Not run: the harness it waited for went away before the turn came, or the placement endpoint's stream ended with no result; `wait`: a bound that ran out while its thing was still going, or a run that ended never run. Run the same command again. `check` and `placed --setup`: the checkout's setup failed, so nothing was tested; its line names the step and why, and the declaration or the checkout is mended before the command runs again. `check` and `full`: no step failed and one was not run, a program it names being on no `PATH` it was tried on; its line names the program. `check` too where no step failed and one was not run for want of an input the machine was not handed; its line says why. `suite`, `check`, `step --database`, a `cargo test` and a `run` of a test command: the test database server did not stand, so nothing was tested; its line says why (`docs/suite.md`, 「The test database」) |
| 124 | Ended as hung: the command holding a lane's turn neither wrote nor worked for the silence limit (`docs/testbed.md`, 「A holder whose command falls silent lets go」) |
| any other | `run` only: the command's own exit code, passed through |

## The verbs

### `run`

```
bmo-testbed run [--narrow] [--adapter <name>] [--json] -- <command…>
```

- Runs the command in the wide lane's turn, or the narrow lane's with `--narrow`, read by the language
  that claims it or the one `--adapter` names (`bun`, `cargo`, `node`, `browser`, `plain`), waiting for
  the turn however long the line takes and running the command until it ends, or until it neither writes
  to its log nor works for the silence limit. `--guard <seconds>` and `--wait <seconds>` are read and given no
  effect.
- A command its kept runs, or for one never run its test files' kept runs, or for a `cargo test` its words'
  kept test times, show to be short waits for a
  short command's seat instead of the lane's (`docs/testbed.md`, 「The lanes」).
- A `bun test` that chooses no reporter of its own is started with a JUnit report asked for beside what it
  was given; its output and exit code are unchanged (`docs/testbed.md`, 「The result」).
- Placed first where the machine's placement sends it elsewhere (「Placement」), unless inside a held turn or
  it holds a front-end build.
- Where the caller names no `BMO_TEST_POSTGRES`, hands the command the address of the suite's own test
  server (`docs/suite.md`, 「The test database」): a repository declaring a test database has it stood up
  once the turn has come, and where it does not stand a test command is not started, the verb exits 75 and
  its `testbed:` line says why, while a build, a type check or any other command says why on standard error
  and runs with nothing handed; any other repository is handed it only where it already answers.
- Every run that is not placed elsewhere is a test run of kind `command` in the record (「The
  record」), written as its turn comes and ended with its counts.
- Prints the waits, the one `testbed:` result line, and under a failure at most sixty failure lines.
- **As the command starts,** each of its standard output and error that is a regular file is told the run's
  log on a line of its own, `testbed: running, its output goes to <log>`; one file behind both is told once.
  A terminal, a pipe and `/dev/null` are told nothing, but for the standard error of a run with
  `BMO_TESTBED_PLACED` set, which the machine that placed it reads (「A run placed elsewhere stands here too」).
  `wait log` follows that line (「`wait`」). A run placed on a placed machine names there the copy here of
  its log, which fills while it runs (「The placed machine」).
- **`--json`** prints those lines on standard error instead, and on standard output one command run
  (「Members」) once the run has ended; the exit code is the same. Standard output is never told the log
  as the command starts.
- Exits 0 where it passed, the command's own code where it failed, 75 where it was not run, 124 where it
  was ended as hung, 2 where its words do not read (no `--`, no command, a flag missing its value, an unknown adapter, which the line
  names with the adapters there are), and 1 on an internal error.

### `placed`

```
bmo-testbed placed [--setup] [--tied [--go]] [--database] [--checkout <path>…] [--dir <path>] [--from <path>…] -- <command…>
```

- The far side of a placed run (「Placement」): run in the bench by the placing machine over `ssh`.
  With `--setup` it first runs the checkout's setup in the bench, each project's locked-package install and
  then the declared `[test].setup` steps, in order, so a fresh bench holds what its check and its run read, as the change check sets a checkout up (`docs/checks.md`,
  「The checkout's setup」), every time it is asked and marking the bench ready, so the check run there sets
  up nothing again; a step that fails, or a setup that changes what git does not ignore, exits 75 with a line
  naming it. It then
  runs the words as a command of its own, with `BMO_TESTBED_PLACED` set so the run is never placed
  again, and ends with that command's exit code; the command's output is this verb's.
- **The setup steps and the command search this binary's own folder first:** the `PATH` they are handed is
  that folder ahead of the one the verb was started with, so `bmo-testbed` named there is the running one.
- **`--dir` names the folder of the bench the command runs in,** from the bench's top with `/` between its
  parts: the folder the caller was started in, from its checkout's top. The setup steps still run at the
  bench's top. Where the bench holds no such folder, nothing runs and the verb exits 2 on a line naming
  it.
- **`--from` names a way the command spells the top of the caller's checkout.** In every word of the command
  after its first, that path, where it is followed by the word's end, `/`, a space, a quote or a
  separator, is written as the bench's top before the command starts. The placing machine gives one for
  each such spelling among the words, and none where they hold none.
- **It watches what it runs for silence** (`docs/testbed.md`, 「A holder whose command falls silent lets
  go」): the setup steps and the command pass their output on through pipes it counts, and are handed
  `BMO_TESTBED_HEARD`. A command that neither writes nor works for the bench's silence limit is ended
  whole and the verb exits 124 with the hung line; a setup step ended so fails as any setup step does,
  exit 75. While the command works or touches that file with none of its own output passing for a
  minute, the verb writes one line on standard error saying it still works, so the placing machine hears
  it over the connection.
- **`--tied` ties the run to its caller:** it hands the setup steps and the command `BMO_TESTBED_TIED`, and
  once its standard input ends it ends the run whole, and again each second after, and exits with the code the
  ended command gives, or 75 where the caller was gone before the command started. A run ended whole is every
  process below this verb, every process carrying its mark and every process below any of those, sent TERM and
  then KILL past the silence grace, a script that takes the TERM and goes on included; what a step's fence of the run holds goes with the fence's keeper, which the TERM does not end (`docs/checks.md`, 「The static check」). The verb does the same
  before it ends by any other way, so a tied run that ended leaves nothing running. The placing machine always ties its
  runs and holds the input open until the run ends; so whatever ends the caller there, even a KILL that
  leaves its `ssh` standing, the input ends with it and nothing it started stays running here holding a
  seat. While it waits on a run's end it writes the line `testbed: placed run still wanted` there, at once
  and every `alive_seconds` of the lanes policy after. Once that line has arrived, a caller from which no
  further one arrives for `alive_seconds` times `alive_misses` counts as gone, as at the input's end, so a
  connection that dies without the input ending holds nothing here; an input that never carried the line is
  not timed. Every other line but the go is ignored.
- **`--go` holds the command's seat until the caller says so.** The command's turn says it came as for any
  placed run, then keeps its seat and starts nothing until the line `testbed: placed run go` arrives on this
  verb's standard input; the turns the run takes after that wait for nothing, and a turn the setup takes
  neither says it came nor waits. A standard input that ends before that line ends the run as `--tied` does,
  its command never started. It is given with `--tied` alone.
- **`--database` hands the command the address of this machine's database server of the suite,** started
  first, as `BMO_TEST_POSTGRES`. The placing machine gives it with a Cargo command it was handed such an
  address with; the address itself is never among the words.
- **The checkouts the run knows are the ones `--checkout` names:** the bench and the trees copied beside
  it, as 「The placed machine」 names them. They stand in a registry written for this run alone under the
  data root's `testbed/`, handed to the setup and the command as `BMO_TESTBED_CHECKOUTS`, and taken away
  as the run ends; with none named, the run reads this machine's own registry. A registry that cannot be
  written exits 75.
- The words are a whole command line: `bmo-testbed suite --again`, `bmo-testbed cargo build …`, or
  any program. A testbed verb among them takes its own turn here.
- Exits 2 where its words do not read (no `--`, no command) or the bench holds no folder `--dir` names.

### `runner`

```
bmo-testbed runner --plan <file> --job <number> --out <folder>
```

- One job of a plan on a GitHub Actions runner, run by the workflow a plan is pushed with. Hidden from the
  usage list: nothing on a person's machine runs it.
- **The plan** is JSON: `testbed` (`commit`, `release`), `repositories` (each `url`, `commit` and `at`, a
  folder under `~/bench`), `main` (the `at` the commands run in), `cache` (the
  family of the dependency cache's keys), `tools` (`rust`, `bun`),
  `programs` and `jobs` (each `command`, and optionally `share` and `dir`), optionally `holds`, true where the
  first job brings the list `runner-holds` makes, optionally `browsers`, the versions of `playwright-core` the
  lockfiles of the main repository's commit lock, and optionally `keep`, release tags a build of the testbed's
  binary leaves standing.
- The pushed commit holds the main repository's `testbed.toml` beside the plan, as the commit under test has it.
- Every repository is placed under `~/bench` at its commit with its whole history and `origin/main`, and
  the crates the main repository locks are fetched, the job's command runs through `placed --setup`, with the share as `BMO_TESTBED_SHARE`, one seat of the
  wide lane, and without the workflow's tokens, its command files and the variables that mark a CI run.
- **Every locked crate is fetched before the command:** `cargo fetch --locked`, for every platform, in the
  folder of each `Cargo.lock` the `main` repository tracks or holds at its top with a `Cargo.toml` beside it,
  the lock's path packages brought to their manifests for it and the lock put back after. All of them together
  have the `crates_seconds` of the testbed's policy. Standard error says each lock's seconds.
- **`<folder>/output.log`** holds what the command said, every secret shape taken out, and nothing of it
  is printed. **`<folder>/result.json`** holds `ran`, `code`, `why`, `share`, `commits`, `testbed`,
  `tools`, `prepare_seconds`, `run_seconds`, `lowest_free_bytes`, `lacks_program`, `unfound`,
  `unfound_libraries` and `refused`.
- Before the job, the workflow takes the compile cache's release archive, checked by its hash, lists what the
  runner holds where the plan asks (`runner-holds`, into `<folder>/holds.json`) and sets up what the
  repository names (`runner-tools`). The archives of those tools are restored from a GitHub cache first, by
  the key `runner-tools --key` says, else the newest of the tools' caches, and the first job saves them right
  after they are set up where that key was not restored. A restore or save that fails or passes a minute
  fails nothing. Where a program of the plan, a `[test] packages` name or `libpq-dev` is
  still lacking, it installs the packages `runner-packages` names and `libpq-dev`; else it asks no package
  mirror. Each fetch from a mirror is bounded in time and, failing, made once more without the runner
  provider's own. A list that could not be made fails nothing; an install that could not be made fails the job.
- Where the plan holds `browsers`, the workflow restores the browsers kept for exactly those versions, else
  has each version's own installer fetch Chromium, and the first job keeps what was fetched after its command.
  A version that could not be prepared fails the job before its command, which the sender reads as any other
  such failure.
- Before the command, each package of the main repository's `[test] packages` is asked for its system service
  units (`dpkg-query -L`, templates aside). One that `systemctl` shows enabled, not `oneshot` and not active
  leaves the command unrun. A command ending with any code but 0 is followed by the same look, so a service
  that stopped under it is told the same way.
- Ends with the command's code; 75 where the runner could not run it, `ran` false and `why` saying so: a
  program of the plan missing, too little disk, a repository that could not be placed, a locked crate that was not
  fetched or not within the limit, `why` naming the lock, a declared package's service not running, or a setup
  that failed. Where the command's run ends 75 and names no missing program, `why` is the last line, a `--json` result aside, of the
  output that is neither empty nor indented. `lacks_program` is true where a program of the plan is missing, or the run ended 75 or 127 on a
  line naming a command that was not found, which `why` then is. A command ending with any code but 0 whose
  output holds Playwright's words for a browser it could not start, missing or lacking system libraries, is not
  run either: 75, `lacks_program` true and `why` holding that line. 2 where the plan does not read or holds no such job.
- `unfound` lists, for a command ending with any code but 0, each bare program name that a shell (dash, bash, zsh,
  Bun's), Python, Bun or Node says in the output it could not find and that the runner's `PATH` does not hold.
- `unfound_libraries` lists, for such a command, each shared library named without a path that the output says
  could not be opened for want of its file and that the runner's loader cache does not list.
- `refused` lists, for such a command, each line of the output saying a connection was refused (`Connection
  refused`, `ConnectionRefused`, `ECONNREFUSED`), once, as `line` and `port`, the port where the line names one
  on the loopback (`127.0.0.1:`, `localhost:`, `[::1]:`).

### `runner-packages`

```
bmo-testbed runner-packages --plan <file> --index <file> --declaration <file>
```

- Run by the workflow before `runner`, on the runner. Hidden from the usage list.
- **The index** is the distribution's command index: deb822 paragraphs, each a package's `name` and its
  `commands`, comma separated.
- Prints, one a line and each once, the package giving each program of the plan the `PATH` finds none of: the
  one of the program's own name where several give it, else the first the index lists. A program no package
  of the index gives prints nothing. A program's name is only compared with the index's command names.
- Then prints each package the declaration's `[test] packages` names that is not printed yet. A declaration
  file that does not stand reads as every default.
- Exits 0; 2 where the plan, the index or the declaration does not read.

### `runner-tools`

```
bmo-testbed runner-tools --plan <file> --declaration <file> [--key]
```

- Run by the workflow before `runner`, on the runner. Hidden from the usage list.
- Downloads the archive of each `[[test.tool]]` of the declaration, and of each tool of the testbed's own
  policy (`uv`) that gives a program of the plan and none the declaration's give, and, only where its SHA-256 is the named
  one, unpacks it with the system's `tar` under the data root and links each of its programs into
  `~/.local/bin`; then adds the `[test] rust_targets` with `rustup target add`, to the workflow's default
  toolchain. Where neither the declaration nor the plan asks for any, nothing is asked of the network.
- **Each archive is kept** as downloaded under the data root's `testbed/runner-tools/archives/`, named by its
  SHA-256. One standing there with that hash is used without asking the network; one of another hash is
  removed and downloaded again. Once every tool is set up, what no tool of the run names is removed.
- **A download is bounded:** the archives are downloaded beside each other, each in three tries of 15
  seconds at most, each try over a connection of its own and going on from what the last one received where
  the server answers the range. A 4xx other than 408 and 429 is not tried again.
- **Standard error says** each archive used as kept, each download's start, each stopped try that another
  follows with its seconds, bytes and reason, the seconds and bytes of each download that ended, and the
  address and reason of each that was given up.
- **`--key`** downloads nothing and prints one line, `key=tools-` and a hash of the SHA-256s of the tools it
  would set up, whatever their order, or `key=` where there is none.
- Exits 0; 1 where a download, a hash, an unpacking, a named path, a link or a target failed, the last line of
  standard error saying which; 2 where the plan or the declaration does not read.

### `runner-holds`

```
bmo-testbed runner-holds --index <file> --packages <file>
```

- Run by the workflow on the runner before the repository's tools are set up. Hidden from the usage list.
- Prints as JSON `programs`, the names of the executables its `PATH` finds; `commands`, those the command index
  lists; and `packages`, the lines of the package file.
- Exits 0; 2 where the index or the package file does not read.

### `runner-cache`

```
bmo-testbed runner-cache --plan <file> --restored <key>
```

- Run by the workflow after `runner`, on the runner. Hidden from the usage list.
- Cuts the Cargo build directory, but for `checkouts/` and `compile-cache/`, to the finished registry units, each
  with every unit it was built from, of the crates named by a `Cargo.lock` the plan's `main` repository tracks or
  holds at its top, and removes everything else there and every downloaded `.crate` file no such lock names. Past
  `cached_units_gigabytes` of the testbed's policy the oldest built units go, with those built from them.
- Prints `key=<key>`, the plan's `cache` and a hash of the units left and of the crates those locks take from a
  registry or a git source, or `key=` where none is left, where that is
  the key `--restored` names, the run id after it aside, or where units went for the size both now and from the
  cache restored.
- Exits 0; 2 where `GITHUB_ACTIONS` is not `true`, removing nothing, or the plan or the locks do not read.

### `step`

```
bmo-testbed step --name <name> --dir <dir> [--narrow] [--retry-out-of-memory] [--database] [--program <name>…] [--env <name>=<value>…] -- <command…>
```

- The testbed's own: one step of a change check that waits for a lane's turn, a test files' step or a step
  naming a lane, started by the check at the checkout's top where its heavy steps may move (「Placement」), and
  a step naming a program this machine lacks, in the narrow lane where it names none. Where the order leaves
  this machine out, every declared step is started so, one naming no lane in the narrow one; the testbed's
  own quick checks are not, nor a Cargo build, which the Cargo verb places. A step running this testbed by
  its path is sent naming `bmo-testbed`, which the other machine's run finds on its search path.
- It runs the command in the folder `--dir` names as the check runs a step (`docs/checks.md`, 「The change
  check」): in the turn asked under `--name`, in a fence of its own, watched for silence, and run again after
  an out-of-memory kill where `--retry-out-of-memory` asks. Its output is this verb's, printed once it ends,
  its exit code too, and it ends by the signal that ended the command where one did. Its wait for a turn and
  its run are written into the file `BMO_TESTBED_TIMES` names.
- While it waits it may move to a placed machine as a `run` does, and runs there as this verb on the same
  words. A `--env` never carries `BMO_TESTBED_BACK_ON`, `BMO_TESTBED_NEXT` or `BMO_TESTBED_AHEAD`, which the verb reads off its own
  environment. Its wait and run are then those a moved run has (「The environment」, `BMO_TESTBED_TIMES`).
  **`--database` hands the command the address of the suite's database server of the machine it runs on,**
  started there first, as `BMO_TEST_POSTGRES`; an address is never among the words. Where that server
  does not stand, the command is not started, the line says why and the verb exits 75.
- Handed `--env BMO_TESTBED_TELL_RUNS=1`, which its command never sees, it says each long test of the command on
  a line of its standard error as it is heard of, which the check that started it takes off its output.
- Its command, its `--env` values and its `--dir` are judged for the paths they name (「Placement」): the step
  stays here where one names what only this machine holds. Where the order names the runners, a command
  starting with this testbed's own path goes under the name `bmo-testbed`.
- **`--program` names a program the machine running the command needs on its `PATH`,** given once each. Where
  this machine lacks one, the run goes to a placed machine that has every one, and where none takes it the step
  ends here as one missing a program (`docs/checks.md`, 「The static check」).

### `crate-tests`

```
bmo-testbed crate-tests record <record> <executable> [<argument>…]
bmo-testbed crate-tests run <record> <package>
bmo-testbed crate-tests share <executable> [<argument>…]
```

- The suite's own two halves of a crate's tests (`docs/suite.md`, 「Heavy units run in a lane of one」).
- **`record`** is Cargo's runner while the suite builds the crates' tests: it runs nothing, adds one line
  of JSON to the record naming the executable, its arguments, the folder it was started in and the
  variables Cargo set for it, `CARGO`, `CARGO_MANIFEST_DIR`, `CARGO_MANIFEST_PATH`, every `CARGO_PKG_`
  value and `LD_LIBRARY_PATH`, and exits 0; 1 where the record cannot be written.
- **`run`** runs every executable the record names for the package, by its `CARGO_PKG_NAME`, in the
  order they were written, each to its end, from its folder and with its variables laid over the verb's
  own environment, its output passed through with a line naming it ahead on standard output, where the
  harness writes its results. Exits 0 where every one
  passed or there is none, saying so where there is none; the first failing one's code otherwise, or 1
  where one could not be started; and 1 where the record does not read.
- **`share`** is Cargo's runner for one share of a run (`docs/suite.md`, 「A share of a run」): it runs the
  tests of the executable that fall to the share `BMO_TESTBED_SHARE` names and ends with its code, 0 where
  none falls to it, or runs it whole where the variable names no share.
- Exits 2 where its words do not read.

### `status`

```
bmo-testbed status [--json | --free [--narrow] | --fill [--narrow] [--built <checkout> --build <kind>]]
```

- **`--fill`** prints how full the wide lane stands, its seats held and its waiters together, then its seats, the
  calm seats among them while the machine is calm, then the bytes of memory a command starting now may take
  (what is available less what the running commands still have to take; 0 while the machine thrashes; the
  largest 64-bit number where no command holds a seat or the gate is off), and exits 0; where the machine is
  loaded it prints the line saying so and exits 3. With `--narrow`, the narrow lane's. A reader of a line
  holding the first two numbers alone takes the memory as not told. A run choosing a machine reads a placed
  machine through it (「Placement」). With `--built` and `--build`, given together, the line ends on `built` where
  the checkout at `<checkout>`, taken at its top level, has a build of `<kind>` standing on this machine. `<kind>` is `check` or `build`, a colon, and the
  profile directories the build stands in, comma-separated, as `check:debug`.
- Prints each lane, its width, a `holding it:` line for each seat held, naming its holder, or one
  saying nobody, its waiters in order with their age and their front and next marks, the short commands'
  holders and waiters after the wide lane's own and marked `(a short command)`, the holders of the short
  commands past their time last and marked `(a short command past its time)`, each waiter with why it
  waits once it has looked for a seat, with the gigabytes it needs, those free and those the running commands
  may still take where memory is short, and a `placed on`
  line for each run this machine placed elsewhere in that lane (「Placement」, 「A run placed elsewhere
  stands here too」), naming the machine, whether it waits or runs there and since when; then the close
  line of the repository it is run in; then the deployment line: a `holding it:` line for each seat held,
  naming the deployment holding it, in the order their tickets stand, or one saying nobody, and its waiting
  deployments in the order the line will serve them, those waiting for their deploy root's turn included where they will reach it
  (`docs/deploy.md`, 「The deployment line」), each naming its repository, commit and unit, how long ago it
  asked, `first, by <who>: <why>` where it is marked first, and `for its repository's turn` where it waits
  for its deploy root's turn; then a `held:` line for each hold a deployment past the line waits on, naming the
  deployment, the hold, the repository declaring it and what its command said; then a line for each placed
  machine the settings name, in the order they write them, all asked at once: whether it answers, with when its
  outage began where one stands, and where it does, the commit its testbed is built from and whether that is
  this machine's live testbed release, `current` or `behind` naming the live one, the seats of its wide lane
  held or waited for of all it has, each run holding a seat there with its command, lane, checkout and how long
  since its turn came, then, where it takes no run now, why: loaded past its share, every seat held or waited
  for, not in the placement `order`, or each disk there below the floor with its path, source, free space and the
  floor. A part the machine did not answer is left out, and its answer may be one asked a short while before
  (「The placed machine」). In place of those lines stands one saying placement is paused where the settings name
  no `destination`, or that they do not read, naming the file (「The placed machine」). With `BMO_TESTBED_PLACED`
  set to anything but `here`, as a placing machine sets it on the `status` it asks of a machine, no placed
  machine is asked or listed, so machines that place on each other do not ask in a circle. A machine not in the
  `order` may still take a change check that `combined_order` sends it. Where the placement order leaves this
  machine out (「The placed machine」), the lines end with a list of what stays here all the same, a holder that
  stays says why, and a waiter for a place off this machine says why each place took none, a resting one with
  how long it still rests. Exits 0.
- **`--json`** prints one object:
  - `queues`: the page of both lanes exactly as `GET /queues` answers it (「Members」);
  - `machines`: one object for each placed machine the settings name, in their order, none where they name
    none, with
    `machine` (its label), `reached` (a boolean), `said` (what `ssh` said where it did not answer, else
    null), `outageSince` (when the outage the runs remember began, null where none stands), `release` (the commit its testbed names, null where it was not reached or names none), `live`
    (this machine's live testbed release's commit, null where this testbed runs from no release),
    `current` (whether `release` is `live`), `diskFloorBytes` (the settings' disk floor) and `disks` (each disk
    path there that read, with `path`, `source`, `freeBytes` and `belowFloor`; empty where the machine was not
    reached), `takes` (whether it takes a run now; false too where it did not say), `why` (null, or why it takes
    none: `unreached`, `busy`, `full`, `diskLow` or `notInOrder`), `taken` and `seats` (its wide lane's seats held
    or waited for and all it has, null where not told) and `running` (each run holding a seat there, with
    `command`, `checkout`, `lane` and `startedAt`, epoch milliseconds or null);
  - `placement`: how the settings stand: `placed` where they name a placed machine or the runners, `paused` where they name
    neither, `none` where no settings file stands, and `unread` where it does not read;
  - `runners`: GitHub Actions' runners as this machine sends to them, with `seatsHeld`, `concurrent` and
    `resting` (each rest with `repository`, null where every one rests, `why`, which names the log where one was
    kept, and `until`, epoch milliseconds),
    or null where no `[runners]` table stands. Without `--json` it is a line, and a line for each rest;
  - `closeLine`: the repository's close line, with `holder` (a close entry or null), `checking` (a list of
    close entries whose check has still to pass) and `waiting` (a list of close entries waiting for their turn),
    each list in the order its closes asked, or null outside a repository.
  - `staysHere`: the kinds of run that stay on this machine where the placement order leaves it out (「Members」,
    queue entry), `noPlace` only where `last_resort` is `local`, `combined_order` names this machine or `order` names no
    placed machine; empty where the order leaves this machine in;
  - `deployLine`: the deployment line, with `holders` (a list of deployment tickets, one for each seat held,
    in the order their tickets stand), `holder` (the first of `holders`, or null where no seat is held)
    and `waiting` (a
    list of deployment tickets, in the order they will be served, those waiting for their deploy root's
    turn included) and `held` (a list of the deployments a hold keeps, each a ticket with `holds`, a list of
    holds as the deployment member's `held` names them), each waiting ticket with `waitsFor` beside its fields: `line` where it stands in the
    line, `root` where it waits for its deploy root's turn.
- **A deployment ticket** carries `words` (what the line names it by, its repository, short commit and
  unit), `repository`, `commit` (the whole commit; the short one where a testbed of an earlier revision
  stood the ticket), `root` (the deploy root, null where an earlier revision stood the ticket), `unit` (null
  where the deployment runs in none),
  `askedAt` (epoch milliseconds), `pid`, `beforeStart` (whether it was asked with a command to run before its
  start), and `first`: null, or `by`, `why` and `at` (epoch milliseconds)
  of the mark that put it first. A ticket a testbed of an earlier revision stood carries its `words` and
  `pid` alone, every other field null.
- **The words a ticket stands under name the machine's mark for the process standing it** beside the number
  and the moment its own name carries. No answer of the line gives the mark; it is how whoever reads the
  line tells the ticket's process from the next one to hold its number, and a ticket carried by another
  process is nobody's place in the line, is left out as the line is read and is taken away
  (`docs/testbed.md`, 「A holder that dies lets go」).
- **A close entry** carries `scope`, `checkout`, `askedAt`, `heldAt` and `pid` as a queue entry does.
- **`--free`** prints nothing and exits 0 where this machine takes a run of its wide lane now: a seat free,
  nobody waiting for one, and the machine not loaded (`docs/testbed.md`, 「A run on another machine」). Where it
  takes none it prints one line saying why and ends on the code of that reason: 1 where every seat is held or
  waited for, 3 where the machine is loaded past its share. With `--narrow`, the same of the narrow lane. Every
  machine a placement order names is asked this, of the run's lane, before the run goes (「Placement」).

### `ahead`

```
bmo-testbed ahead [--checkout <path>…]
```

- The checkouts whose runs go ahead in line (`docs/testbed.md`, 「The turn」). Each call replaces the whole
  list, and one naming no checkout empties it. A run from a folder under a listed checkout is one of its runs.
- The list is kept under the data root with the moment it was told, and counts for `ahead_keep_seconds` of
  `[numbers]` in the lane policy, 300.
- Exits 0; 2 where the list cannot be written.

### `runs`

```
bmo-testbed runs --checkout <path>… | --unit <unit> [--since <ms>] [--json]
```

The test runs this machine's record holds for the named checkouts, or for the unit a deployment runs in,
newest first, as many as a page holds: every one still running, however long ago it began, and those ended
that began at `--since` or later. A running run's steps and long tests stand as they have come so far.
`--json` prints one page of **Test run** members (「Members」). It runs and changes nothing. A path that is no
checkout exits 2.

### `close-line`

```
bmo-testbed close-line --checkout <path>…
```

- **Holds the close line of each named checkout's repository** (`docs/testbed.md`, 「The close line」) for a
  push by hand, from the moment every line is its own until its standard input ends. A path is
  read from the directory the verb runs in, given once for each checkout; checkouts of one repository, clones and
  worktrees alike, stand in its one line once.
- **It stands in every line at once,** passing nobody, and takes them all once it is first in each, waiting
  however long that takes and saying where it stands every thirty seconds on standard error.
- **Once every line is held** it prints one line on standard output naming how many it holds and their
  checkouts, and holds them until its standard input is closed or ends; it then lets every line go and exits 0.
- **The lines are held by its process alone,** so they go the moment it ends, however it ends. Its harness's
  process, named in `CLAUDE_PID`, is watched as a close's is: once it is gone the verb is ended and its lines
  go with it.
- Exits 0 once it has let its lines go, 75 where its harness went away before every line came, nothing printed
  on standard output, and 2 where no checkout is given or a path names no checkout of a git repository, the line
  naming the path.

### `close-queue`

```
bmo-testbed close-queue --checkout <path>…
```

- **Stands one close in the close line of each named checkout's repository,** all at once, one checkout to a
  repository (`docs/testbed.md`, 「The close line」). The close starts it as it begins and keeps it until it ends.
- **Both sides write one JSON object to a line.** A `checkout` is the absolute path of a checkout the verb was
  given; a `commit` is a commit id.

  | From | Line | Meaning |
  |---|---|---|
  | verb | `{"onto":{"checkout","commit","from","alsoHolds","passed"}}` | What to stand on in that checkout, said again whenever it changes: `commit` of the newest close it stands on there and `from` its checkout, both null where it stands on none and the remote's main is meant; `alsoHolds` names the repositories the closes it stands on in that line hold, a repository by its declaration's `name`, else its common git directory; `passed` counts the closes that passed this one and have left. Nothing is said while a close it would stand on has said no commit. |
  | verb | `{"clear":true}` | The answer to `aside`, said at once. Every `onto` is said again after it. |
  | verb | `{"held":true}` | The close holds every line (`docs/testbed.md`, 「The close line」), so it may push. |
  | close | `{"stands":{"checkout","commit"}}` | The commit that checkout stands on once rebased. It undoes `checked` and lets held locks go, the place kept. |
  | close | `{"checked":true}` | The check passed. One said before every checkout has a commit is ignored, so it is said again. |
  | close | `{"aside":true}` | The close failed over what it stood on: it keeps its place with no commit, and from then on stands on main alone. |
  | close | `{"ended":{…}}` | The close has ended; the verb leaves the lines, records it and exits. |

- **What `ended` carries** is the close as recorded (「The record」), times in epoch milliseconds and spans in
  milliseconds:

  ```json
  {"outcome": "landed",
   "repositories": [{"name": "…", "base": "…", "landed": "…"}],
   "rounds": [{"onto": "main", "startedAt": 0, "endedAt": 0, "outcome": "passed", "spentMs": 0, "waitedMs": 0}],
   "waitedMs": 0}
  ```

  `outcome` is `landed` or `refused`. Each repository names the commit the close's work stood on (`base`) and the
  commit that landed (`landed`, null where none did). A round is one run of the close's check: `onto` is `main`,
  or `ahead` where any of its repositories stood on a commit not yet landed; `outcome` is `passed`, `failed` or
  `voided`; `spentMs` and `waitedMs` are the check's own `--json` answer, null where it gave none. The last
  `waitedMs` is how long the close waited in line. An `ended` that does not read or cannot be written is said on
  standard error and the verb still exits 0.
- **The verb records what the close waited behind** as `waits`, over anything `ended` carried: one to each close
  and reason, with that close's `scope` (null where it names none) and `checkout`, the `repositories` both hold,
  `why` and `waitedMs`. `why` is `noCommit` (it had still to say its commit), `under` (it had still to leave),
  `protected` (it had been passed as often as the line allows), `landing` (its check had passed and it lands
  next) or `held` (it held the line).
- **A queue that ends without `ended`,** its input closed or its harness gone, records the close with `outcome`
  `stopped`, each repository's `base` and `landed` null, no rounds, and its waits, which `waitedMs` totals.
- **It says where it stands** every thirty seconds on standard error while the close waits: how long, for which
  close and why.
- **A wait behind one close that lasts twenty minutes** is sent to the machine's event hook as `close-line-held`
  (「Events」), by the first waiting close that marks that close's tickets, so it is sent once.
- **It leaves its lines** once its standard input ends or its harness's process, named in `CLAUDE_PID`, is gone.
- Exits 0 after `ended` or the end of its input, 75 where its harness went away, and 2 where no checkout is
  given, a path names no checkout of a git repository, two name one repository, or a line of its input does not
  read, the line on standard error saying which.

### `closes`

```
bmo-testbed closes [--days <n>] [--json]
```

- **Lists the closes this machine recorded** (「The record」), newest first: of the last `--days` days, the
  record's whole span where none is named. One line each says when it ended, whether it landed, its
  repositories, how many checks it ran, how long they ran, how long it waited for a seat inside them and in
  line, how long its rounds took outside the check, and, where it waited behind a close, the one it waited behind
  longest; the last line totals every close listed or cut, with
  the checks to a close.
- **Check time** is each round's `spentMs` less its `waitedMs`, since a check's `spentMs` holds its wait.
- **Outside the check** is each round's `endedAt` less its `startedAt` less its `spentMs`, never below 0, and
  the whole round where `spentMs` is null. The wait for a close bench is in it, being over before the check
  that answers starts. With the check time and the two waits it is the whole of what a close took to check and
  wait.
- **`--json`** prints one object: `closes` (each as recorded, its `waits` among it, with `at`, when it was
  recorded),
  `left` (how many the answer's ceiling cut) and `totals` (`closes`, `checks`, `checkedMs`, `seatWaitedMs`,
  `lineWaitedMs`, `outsideMs`, over every close asked for); each of `closes` carries its own `outsideMs`.
- Exits 0, and 1 where the record does not read.

### `classify`

```
bmo-testbed classify [--json] [--takes-turn <command>]… <shell line>
```

- Reads one shell line, given whole as one word, as the shell splits it (`docs/testbed.md`, 「A shell
  hook sends a harness's heavy command to it」), and answers whether it holds a heavy command started
  outside the testbed. A package script the line runs is read from the `package.json` it belongs to, from
  the directory the verb runs in.
- **`--takes-turn`** names a command that takes the turn itself, as its program and the words it opens
  with, one shell line, say `"tool cargo"`; a command opening that way is let through, with
  everything after it in the same command. It may be given again.
- Thin: `light`; or `heavy <language>` and, on the next line, the line to run instead: the running
  binary's `run --` followed by the heavy command's words, quoted as the shell reads them; `run --narrow --`
  where all that command holds are front-end type checks and builds.
- **`--json`:** `heavy` (boolean), `language` (string or null), `command` (the heavy command's words, or
  null), `instead` (the line to run instead, or null), `stays` (string or null).
- **`stays`** is why a run of the Cargo verb the line holds, as `bmo-testbed cargo`, `bmo cargo` or
  `bmo testbed cargo`, would wait on this machine if the line started now: the line that run itself would
  say on staying (「`cargo`」, 「Placement」), with the `--compile-only` command to run instead where that is
  taken on it. It is told only where every seat of the wide lane here is held or waited for, is that of the
  first such run that stays, and is null for a line that sets `BMO_TESTBED_PLACED`. It changes neither
  `heavy` nor the exit code.
- Exits 0 for light, 1 for heavy, 2 where its words do not read. A line the parser cannot read is light.

### `call`

```
bmo-testbed call [--json] <id>…
```

- A call is an id a caller hands the runs it starts in `BMO_TESTBED_CALL`, of ASCII letters, digits, `_` and
  `-`. Each `run` and `suite` under it stands a record before it waits for anything, under the data root's
  `testbed/calls/<id>/`, and marks it started before its command can begin: here as the command is spawned;
  a suite as its turn comes; on a placed machine as the run is told to go, or before the first `ssh` where it
  is not held for that word; by the placement endpoint before it is asked; on the runners before anything is
  pushed. A run without the variable, or with a word that is no id, stands none.
- Answers each id's runs: the run's words, the folder they were given in and its state. **`waiting`**: not
  started, and its process stands. **`started`**: its command was started, or may have been.
  **`never-started`**: not started, and its process is gone.
- A call with no record, or with a record that does not read, has no runs. Records are kept as long as logs.
- Thin: one line for each run, `<id> <state> <words>`, and a line saying so for a call with no run.
- **`--json`:** `{"calls": [{"id", "runs": [{"words": [..], "cwd", "state"}]}]}`, in the order the ids were
  given. A call the answer's ceiling cuts is left out whole.
- Exits 0, and 2 where a word is no id.

### `suite`

```
bmo-testbed suite [--since <commit>] [--again] [--json] [<word>…]
```

- Runs the repository's units (`docs/suite.md`): all of them, or those the change since `--since`
  reaches. A word naming a path narrows the files; a word that is a unit's name exactly picks that
  unit; every other word goes to each file's runner. `--again` runs what failed once more. Every unit
  runs until it ends, or fails with exit code 124 once it neither writes nor works for the silence limit;
  `--guard`, `--file-guard` and `--turn-wait`, each with seconds, are read and given no effect.
- Writes its `suite:` lines and each unit's output to standard error, to be redirected to a file, and
  the same to a log of its own under the data root's `testbed/`.
- Every run is a test run of kind `suite` in the record (「The record」), its log the run's own.
- **`--json`** prints one command run (「Members」) on standard output once the run has ended, its log
  the run's own; the exit code is the same.
- **With `--again`,** a unit that ran and failed runs once more as soon as it ends, narrowed to what
  failed in it: its first account stands under the `redo` mark, followed by a line opening with
  `suite: once more` naming the unit and what runs, and the unit stands on that second run. The tests
  that passed only the second time are written down and sent as a `suite-flaky` event (`docs/suite.md`,
  「What failed runs once more」). The suite's own flags come before its words.
- Exits 0 where it passed, 1 where anything failed, 75 where it was not run, 2 where its words or the
  declaration do not read. A repository declaring a test database whose server does not stand is not run:
  no unit starts, and the verdict says why.

### `test console`

```
bmo-testbed test console [--checkout <dir>] [--timeout <seconds>] [--restart] [--keep] -- <test files…>
```

- **The platform's one browser-console verb:** bring the console up, wait until it answers ready, run
  the given files, print the results, take the console down. The console is the repository's
  declaration's `[console]` (「The declaration」): the command that brings it up, the command that
  takes it down, the one ready read — a URL the verb reads, ready when it answers HTTP below 400, or a
  loopback port, ready when it accepts a connection — and optionally one restart command.
- **The order is fixed.** Readiness is probed first. Where nothing answers, `up` runs and ready is
  waited for within the bound; a console brought up that does not answer within it is taken down and
  brought up once more before the call gives up: the half-start rule, one retry, never a second one.
  The files then run through the same path `suite` takes — the machine's queue, the repository's own
  runners, the browser tallying and the run's own log (「`suite`」). The tally prints beside the
  absolute local paths of both the run's log and the console log. The console is taken down, unless
  `--keep` or it was declared as standing elsewhere: a `[console]` of the ready read alone is checked,
  never started or stopped here, and `--restart` is refused for it, exit 2.
- **`--checkout`** names the checkout whose declaration is read, from the directory the verb was given
  its words in; the current one by default. **`--timeout`** bounds each wait for ready, the policy's
  300 seconds by default, probed every 500 milliseconds. **`--restart`** goes down and up before the
  files run though the console answers already. **`--keep`** leaves the console standing after them.
  A checkout of the testbed runs its own binary for the verb, as `suite` does.
- **Every failure names the stage that failed** — `ready`, `up`, `restart`, `down` or `run` — and
  prints the console log's absolute path: every line of the call stands there beside the stage
  commands' own output, and the log keeps its place under the data root's `testbed/` as every other
  run's does.
- **Exits 0** where every file passed, the run's own code where they did not — 1 where a test failed,
  75 where the run was not run, 124 where one was ended as hung; 1 where the console would not come
  up, would not answer, or would not go down; 2 where the words or the declaration do not read or the
  repository declares no `[console]`.

### `passed`

```
bmo-testbed passed [--commit <sha>] [--check | --last] [--json]
```

- Answers from this machine's record (「The record」) the run of the repository's whole suite a
  deployment's gate takes in place of its own (`docs/deploy.md`, 「What the deploy run does, in
  order」, step 3): the newest test run of kind `suite` of the repository it is run in that is `whole`,
  begun on the commit, the checkout's `HEAD` by default, with `clean` true, however long ago it began
  while the record keeps it (「The record」), where that run passed. It runs nothing and takes no turn.
- **With `--check`** it answers instead the newest test run of kind `check` of the repository begun on the
  commit with `clean` true that recorded the checkouts its set saw, where that run passed: the change check
  over several checkouts. A caller reads it, with the run's `set` (「Members」), to tell whether a commit was
  checked; browser files the run left out stand in the set and are owed by the checkout's next check. A run
  written
  before the record held the checkouts its set saw is none, whatever its state. It runs nothing and takes no
  turn. It answers the run a placed set left on this machine as it does one run here.
- **With `--last`** it answers instead the newest test run of kind `suite` of the repository that is
  `whole`, begun on the commit with `clean` true, whatever its `state`, `running` among them. It runs
  nothing and takes no turn. It is not taken together with `--check`.
- Prints one line naming the run: its id, the commit, when it began, its checkout and its log, or
  `removed since the run` where the log no longer stands, for
  `--check` how many checkouts the set saw, and for `--last` its state. **`--json`** prints the test run (「Members」) instead, whose
  `set` names each checkout the set saw, its repository, its head and its since.
- Exits 0 where such a run stands, 1 where none does, the line saying so, and 2 where its words or the
  declaration do not read or the commit names none.

### `toolchain`

```
bmo-testbed toolchain [--json]
```

- Answers the toolchains the checkout it runs in is built and tested with, each language's own answer
  (`docs/testbed.md`, 「Languages」): for every language that names a command saying its toolchain, that
  command run in the checkout as the testbed runs the language's commands there, a toolchain the Cargo
  home holds found there first, so a toolchain file the checkout carries is read. It runs nothing else
  and takes no turn. A deployment's gate reads it where the gate runs to know the ground it passed on
  (`docs/deploy.md`, 「What the deploy run does, in order」, step 3).
- Prints, for each such language in the order of their names, a line with its name and a colon, then
  what the command printed, or `none` where it did not start or did not end 0. **`--json`** prints one
  object instead, each language's name to what its command printed, or null.
- Exits 0, and 2 where its words do not read.

### `dependents`

```
bmo-testbed dependents [--run]
bmo-testbed dependents --locks --checkout <path>@<commit>...
bmo-testbed dependents --build <file>
```

- Lists the checkouts in the machine's registry whose declarations name this repository in `upstreams`
  (`docs/suite.md`, 「The dependents of a major change」), each by its declared name and root.
- **`--run`** runs each consumer's suite in turn through the suite runner, one repository at a time in
  the wide lane, with that consumer's own declaration, log and test run.
- Exits 0 where every consumer passed or there is none, 1 where any consumer's suite failed,
  75 where none failed but a consumer's suite did not run, and 2 where the registry or a consumer's
  declaration does not read.
- **`--locks`** is run once a change has reached its remotes' main, each `--checkout` naming a checkout
  of it and the commit that main stood at before it. It commits each mended lock onto the main of the
  repository reading a crate the change touched (`docs/checks.md`, 「The consumer check」): the lock
  file alone, never forced. A line says each commit pushed or why a lock was not.
- **The commit stands in that repository's close line** (`docs/testbed.md`, 「The close line」): it is made on the
  commit of the closes ahead it can stand on, or on the remote's main where there is none, made again where what
  it stands on changes, and pushed once it is first and main is what it was made over. Its caller stands in none of those
  lines, a close having said `ended` before it asks. A consumers folder is held only while the commit is made.
- With `--locks` it exits 0 where every lock that needed a commit has it, 1 where one was not pushed
  or could not be mended, 75 where a line or a consumers folder was not had, and 2 where a
  `--checkout` does not read or names no commit.
- **`--build`** builds a consumer check another machine planned (`docs/checks.md`, 「The consumer
  check」). The folder it is run in holds a clone of each repository at the path that repository has on
  the planning machine. The file is one JSON object: `changed` (each with `name`, `base`, `head`),
  `consumers` (`name`, `reads`, `changed`), `sources` (`name`, `root`, `commit`), `locks` (`head` and
  `base`, the changed repositories' lock texts) and `passed`, the consumers already passed.
- It takes a turn and a consumers folder, and selects and fetches nothing. Standard output is one JSON
  object a line, named by `event`: `said` (`line`), `passed` (`name`) and, last, `ended` (`code`,
  `outcomes` by consumer, `log`). An outcome is `passed`, one of `alreadyBroken`, `failed` and
  `skipped` with its words, or `overCeiling` with the `ceiling` reached and the `fence` it was.
- With `--build` it exits with the `code` of `ended`. Without that line the check was not made: it
  exits 1 where something kept it from being made, 75 where a turn, a folder or a consumer's result was
  not had, and 2 where the plan does not read.

### `count`

```
bmo-testbed count [--since <commit>]
```

- Counts the tests the range removed and whether each is accounted for (`docs/checks.md`, 「The test
  count」), and prints the tests and Rust tests the tree holds. Exits 1 where a removal is not
  accounted for.

### `log`

```
bmo-testbed log <log file> [--json]
```

- Reads a suite's or a single run's log: totals, verdict, the units that failed and never started, and
  each failing test with the unit it stands in. **`--json`:** `passed`, `failed`, `skipped`,
  `verdict`, `failed_units`, `unstarted_units`, and `failures`, each with `test` and `unit`, the unit
  null where the log names none for it. Exits 1 where the log holds a failure.

### `delete-log`

```
bmo-testbed delete-log <log>… [--json]
```

- Removes past testbed logs by name: a bare file name read from the data root's `testbed/`, a path read
  from the directory the verb runs in. **Only a plain `.log` file under the data root's `testbed/`,** its
  folders among it, is removed: never a link, a repository's file, another service's log, the record or a
  mark. It runs nothing and takes no turn.
- **Every name or none:** where any name names no file, a file outside `testbed/` or one that is no log,
  nothing is removed and each such name is said on standard error with why. Otherwise it prints `removed:`
  and the absolute path, one line for each log removed. **`--json`:** `removed`, the paths removed, and
  `refused`, each name with `why`: `missing`, `outside` or `not_log`.
- A run whose log is removed keeps its row in the record, naming no log (「Members」).
- Exits 0 once every log named is removed, 1 where a name was refused, and 2 where its words do not read.

### `wait`

```
bmo-testbed wait run <id> [--timeout <seconds>]
bmo-testbed wait agent <run-id> [--timeout <seconds>]
bmo-testbed wait log <file> [--for <text>] [--lines <n>] [--timeout <seconds>]
bmo-testbed wait process <pid> [--timeout <seconds>]
```

- **The platform's one waiting device:** one thing waited out — a background job's run, a delegated
  run, a log line, or a process the job made — by a verb that reads again on the policy's fixed
  interval, half a second, and sleeps between reads. That sleeping is the device working: the caller
  polls nothing, waits on no hook and holds no tool open.
- **`wait run <id>`** reads this machine's record the way `status` and `GET /test-runs/{testRunId}`
  read it (「The record」) and writes nothing of its own. A run's row stands once its turn has come,
  so an id the record holds nothing for is waited on as a run not begun. Once the run leaves
  `running` the verb prints its end — the state, the counts, the exit code the state answers with and
  the absolute local path of its log — and ends on that code: 0 for `passed`, 1 for `failed`, and the
  ran-out code for `not-run`, `gone`, `killed` and `lost`, which is the answer the same command asked
  over again takes.
- **`wait agent <run-id>`** reads a run of the agency service's ledger over the service's own road:
  `GET /runs/{id}` behind bearer authorization, at the address `AGENCY_ADDRESS` or `BMO_AGENCY_URL`
  names, or where neither is named at the loopback port `AGENCY_CONTROL_PORT` names, each read first
  from the environment and then from `<data root>/env/agency.env`; the bearer is the testbed's own
  identity key (「`identity`」), the agency answering it as the service `testbed`. An agency that refuses
  the key with 401 or 403 is asked once more in that ask under the old token, `AGENCY_CONTROL_TOKEN` or the
  contents of the file `AGENCY_CONTROL_TOKEN_FILE` names, read from the same two places, where one is
  named; where none is, the refusal stands and the run is waited on as a service not heard. The run is
  asked again until it leaves a going state (`open`, `launched`, `stopping`); a run the ledger does
  not hold yet is waited on as absent, and a service not heard is waited through. Its end state is
  printed and the verb ends 0. Where no road is named or the testbed's key does not stand it is refused,
  exit 2.
- **`wait log <file>`** checks the state it waits for before it waits: a line the file already holds
  answering the fixed text `--for` names — a fixed string, never a pattern to match — ends the call at
  once, in the shape a line that answers takes: the line, and 0. Where no line holds it, the verb waits
  for lines new since the call — the file is read only past where it stood when the call began — either a
  line holding the text `--for` names, or `--lines <n>` new lines arrived; given both, the first to come
  answers. A file not there yet is waited for. A file written anew under the same name — emptied where it
  stood, or made again under that name — is read again from its top whatever the length the new writing
  leaves it at, shorter, the same or longer, and whatever bytes it leaves as they were: the read knows the
  file by its device, its number and the moment it was made where the file system gives one, by the bytes
  it last read, and by a length the last look found under another change stamp, which is told a rewriting
  only once the next look finds that very length and stamp again, since a writing in progress shows its
  new stamp before its new length. A file that only grows is read on from where it stood. What was waited
  for is printed: the line, or the count. With neither `--for` nor `--lines` it is refused, exit 2. A line
  that is `run`'s start line (「`run`」) adds the log it names to what is read, and so on through the lines
  of that log, each log once: a log named before the call is read as the file itself is, one named after it
  from its top, `--lines` counts the new lines of all of them, the line that answers is printed with the
  file that holds it, and a wait that ran out names the file it was given. **It ends with its writer:**
  every 2 seconds it looks in `/proc` for another process holding a followed file open for writing; once
  one was seen and two looks in a row find none, the files are read once more, a last unended line with
  them, and where what was waited for is not there the verb says the writer ended without it and ends 3.
  A file no writer was seen on — none yet, another account's, or one opened anew for each line — waits its
  bound out; a writer opening it anew for each line and seen in the act is taken as gone between lines.
- **`wait process <pid>`** reads `/proc` directly until no process of that number stands, counting an
  ended one nothing has collected as gone; a process gone when the call begins answers at once, in the
  shape every end takes: the line naming the process and how long the wait lasted, and 0.
- **Every form takes `--timeout <seconds>`,** the policy's 300 by default. Where a wait runs out the
  verb prints one line naming what was still waited on and its last state and ends 75 — the code this
  machine's queue already answers a ran-out wait with — so a caller tells still going (75) from done
  (0) and from failure (any other code). A number that is no id and a record that cannot be read are
  refused, exit 2; 1 is an internal error.

### `template`

```
bmo-testbed template make|drop|sweep <name>
```

- Makes the named test database template through the declared migrate command, drops it with its pool,
  or sweeps every other template made more than a day ago that no living process holds
  (`docs/suite.md`, 「The test database」). Exits 1 where the server or the migrator fails.

### `setup`

```
bmo-testbed setup [--always]
```

- Makes the checkout it is run in ready by its setup lines, each project's locked-package install and then
  the declaration's `[test].setup` lines, exactly as a change check makes it ready before its first step
  (`docs/checks.md`, 「The checkout's setup」): the same mark, the same lock, the same refusal of a setup that changes what git tracks. A checkout whose mark matches runs nothing,
  and `--always` runs the lines regardless.
- It is how a worktree made for a job is installed before the job's first turn, so the job's dependency
  installs are its projects' lockfiles and the repository's own declaration, and the first check after them
  runs no setup again.
- Says one line, `setup: ...`, of what it came to, and exits 0 ready, 75 where the checkout could not be made
  ready, the failing line and its output's last lines on standard error.

### `check`

```
bmo-testbed check [--since <commit>] [--log <path>] [--json] [<file…>]
bmo-testbed check --checkout <path>[@<rev>]… [--whole] [--leave-browser] [--log <path>] [--json]
bmo-testbed check quick [--language]
bmo-testbed check quick --all [--since <commit>]
bmo-testbed check static [--since <commit>] [--deploying] [--json]
bmo-testbed check wording|layout|dependencies|cargo-profile|personal-data|rules|names|plugged|shared-versions
bmo-testbed check shared-versions --report
bmo-testbed check copies --report [--json]
bmo-testbed check tailored --report [--json]
bmo-testbed check language [--kinds] [--settle] [<prefix>]
bmo-testbed check dashes <file…> [--write]
```

- With no part named, the change check (`docs/checks.md`, 「The change check」): the quick checks and the
  change's `function-length` check (`docs/checks.md`, 「`function-length`」), which `check quick --all` also
  runs over the change since its `--since`, are read before any placement, setup or consumer build, and a fault they find, or a failed step that reads the tree
  alone, starts no step that runs part of the tree. It exits 1 where any step
  failed, 2 where the change could not be read, and 75 where the checkout's setup, run first where
  the checkout is not ready (`docs/checks.md`, 「The checkout's setup」), failed or changed what git does not
  ignore: nothing is tested, the lines on standard error open `setup FAILED, nothing was tested:` and name the
  step, how it ended and its last output, and a `--json` command run carries 75 and no log. It exits 75 too
  where no step failed and one was not run for want of a program it names, `check static` among them: the step
  is said `not run`, never `FAILED`, and a line names the program; so too where one did not run for want of an input the machine was not handed, as the shared versions on a run handed copies, the line saying why. A setup that ran
  says so on one line opening `setup:`. It is 75 too, with no step started, where a step is handed the test
  database, as a declaring repository's tests are, and its server does not stand; the line says why. A
  repository declaring none whose crates' tests find no server is told so and checked. **`--json`** prints its lines on standard error
  instead, and on standard output one command run (「Members」) once the check has ended: its log, the
  waits of its steps added up, and its whole time. While a step runs, a line naming it and how long it has
  run is printed on standard error once a minute, with or without `--json`; in a second run the line says it is
  the second. Before a failed test step runs once more, a line names the step and what runs again, with what
  failed under it. Started outside a held turn, a deployment's or a whole
  run's unit and a placed machine, it is placed first where the machine's placement sends it elsewhere
  (「Placement」) and runs there as that testbed's change check with the same `--since`, `--json` and
  files; `--log` then names nothing here, and the log written there is brought here once the check ended,
  its `log:` line naming the copy (「The placed machine」). Under a passing step whose output counts skipped
  tests it says how many, on an indented line. Under a failing step it prints
  what failed in that step's output, and a failing check's log is kept apart beside the log, its path on a
  line opening `failing log kept:` before the last line, `log:` (`docs/checks.md`, 「The change check」).
  A code file the change took or grew past the measure of a file's length, and a test run grown past the
  measure of its time, are told on lines opening `notice: ` ahead of those two, which change no exit code and
  no member.
- **Added copies** are told before anything else, with `--checkout` too, a line opening `notice: ` for each
  run of lines the change adds that another repository already holds (`docs/checks.md`, 「Code repeated
  across repositories」); with `--json` they are on standard error. They change no exit code and no member.
- **Added tailored lines** are told beside them, of a checkout whose quick checks name `tailored`, a line
  opening `notice: tailored: ` for each line the change adds that compares a name with fixed text (`docs/checks.md`, 「Lines tailored to one」); with `--json` they
  are on standard error. They change no exit code and no member.
- **`tailored --report`** lists every such line of the checkout, whether or not its
  declaration names `tailored`, and exits 0.
- **`copies --report`** measures the lines repeated across the repositories of the machine's registry and
  exits 0, or 2 where the registry cannot be read.
- **`--checkout`**, given once or more, is the change check over several checkouts (`docs/checks.md`,
  「The change check over several checkouts」): each checkout read from the directory the verb runs in, its
  since after an `@` where given, each planned by its own declaration, the steps that read the tree alone run
  over every checkout before any step that runs part of it, and those run checkout by checkout as many
  checkouts at once as the wide lane has seats, the set taking no seat of its own. Beside them the
  repositories whose builds read a changed crate are compiled (`docs/checks.md`, 「The consumer check」): each
  one that the change breaks is a line opening `check FAILED: ` with its name and its first error, and the call
  then ends 1, or 75 where they were not all built. A changed repository whose root `package.json` declares
  `bmo.consumers` has its command run there too (`docs/checks.md`, 「The removed-names check」): each use it
  names is a line opening `check FAILED: `, and the call then ends 1. A failing step ends the
  set: what is under way is ended and nothing further starts, a checkout cut so ending not run, while a set
  of one checkout goes as the check of one checkout does. A failing step of any set also ends the consumer build under way, and a
  consumer that does not build ends the set, wherever it runs, and the consumers left (`docs/checks.md`, 「The
  consumer check」); a set ended so while it ran elsewhere ends not run and prints no `--json` command run. Every line of a checkout's check, its minute line among them,
  opens with its repository's name and the last lines name each failed repository and its failed steps; a
  since that is not an ancestor of its checkout's `HEAD` is refused, exit 2. It is never given with `--since`
  or files. Every checkout is set up as the change check sets one up before any step of the set runs. It exits 1
  where any step failed or the placement refuses the set, 2 where a checkout does not read, and 75 where a
  placed machine could not be reached or brought to the live release, a checkout's setup failed, or the set
  was stopped from outside before anything failed, or no step failed and one was not run for want of a
  program. Started outside a
  held turn, a deployment's or a whole run's unit and a placed machine, it goes where the settings'
  `combined_order` sends it (「Placement」) and runs there as that testbed's change check over the same
  checkouts, each named by its place from the first checkout's bench and its since by the commit itself;
  `--json` then prints that machine's command run, and the log is that machine's. A `--json` command run of
  the set names its log and carries no test run.
  Where the order a check follows names this machine and a placed one, `order` for one checkout and both `order`
  and `combined_order` for several, neither is placed whole: it runs here, and each heavy step waits on every
  machine on its own (「`step`」, 「Placement」).
  A set the quick checks refuse is cut to the checkouts they refuse and run here, with no setup, placement
  or consumer build (`docs/checks.md`, 「The change check over several checkouts」).
- A checkout of a set that passed before is checked over that pass (`docs/checks.md`, 「The change check over
  several checkouts」); **`--whole`**, given with `--checkout` alone, checks every change whole. A set placed
  elsewhere is handed what the placing machine read in `--ground <json>`, a word that is the testbed's own,
  and each checkout that moved the shared versions in `--shared-from <place>`, its place among the
  `--checkout`s, the testbed's own too. A set run on a placed machine, or in a close bench, says each
  checkout's steps and long tests on lines of its standard error that the placing run takes off it.
  **`--leave-browser`**, given with `--checkout` alone, leaves the browser test files owed for a later check.
- **`check quick --language`** runs the enabled quick checks and the language check, declared or not.
- **`static`** is the static check a deployment's gate passes, alone (`docs/checks.md`, 「The static check」):
  the quick checks, the declared steps the change since the commit reaches, then the workspace's formatting
  and lints, and no test; a declared step that only repeats those formatting and lints is left out, said in
  one line and counted as passed, and every other step not owed says why in one line. **`--deploying`**
  leaves out a declared step the deployment's build runs next. **`--json`** prints on standard output one command
  run (「Members」) with each step's time, everything else on standard error. It exits 1 where a step failed, and 75 where none did and one was not run for want of a program or an input. A deployment
  whose gate stands on a placed machine runs it there before the suite, with `--deploying` and `--json` (「The placed
  machine」).
- **`check quick --all`** is the close's pre-check (`docs/checks.md`, 「The close's pre-check:
  `check quick --all`): every enabled quick check, the language check whether or not the declaration
  enables it, `function-length`, and the Cargo workspace's own formatting and lints, over the whole branch
  and with the changed-paths filter ignored; no declared step and no test. `--since` names the branch's
  base, by default its merge base with the declared main, and `function-length` alone judges the change
  since it. It exits 1 where anything failed; plain `quick` does not run `function-length`.
- With a part named, that quick check alone, or for `quick` every enabled one, `artifact`, which every
  declaration with `[artifact]` owes, and `empty-line`, which every repository standing on `bmo-ui` owes
  (`docs/checks.md`, 「The quick checks」). `language --settle`
  lowers the ledger, and `korean` names the same part; `shared-versions` holds the Cargo manifests, the
  lock and the packages the package manifests vendor, both against the shared versions as the main branch
  of the repository holding them has them, whatever branch its checkout stands on;
  `shared-versions --report` holds every checkout of the machine's registry to the shared versions, naming
  beside each pinned package what the checkout writes for it, and changes nothing; `dashes <file…>` rewrites the dashes
  between words in the markdown files named, only with `--write`, and otherwise prints each line it would
  change. Each exits 1 where it finds anything, 75 where it finds nothing and `shared-versions` was not run
  on a run handed copies that do not hold the shared versions, and 2 where the declaration does not enable it or names
  none of its inputs.

### `imports`

```
bmo-testbed imports [<file…>] [--fix]
```

- Names every relative import a move left broken and where it would go; `--fix` rewrites them all or
  none (`docs/checks.md`). Exits 1 while any is broken or refused, 0 where everything resolves.

### `cargo`

```
bmo-testbed cargo [--compile-only] <cargo arguments…>
```

- Runs Cargo in the checkout's own directory under the build root, in the wide
  lane where the command compiles, or in a short command's seat where its kept runs show it to be short, a
  `test` only with nothing left to compile where its words are what show it, which Cargo is asked in no turn
  (`docs/testbed.md`, 「The lanes」), run again where the kernel killed it for want of memory, then
  removes what the build superseded and gives its registry units to the machine's store, from which a
  compiling command is first laid what its lock can use (`docs/deploy.md`, 「The Cargo build
  directory」). Exits with Cargo's own code, 75 where its harness went away
  before the turn came, and 124 where, holding the turn with its standard output and error both files,
  it neither wrote to them nor worked for the silence limit.
- `test` and `t` as the first word, where the caller names no `BMO_TEST_POSTGRES`, hand Cargo the address
  of the suite's own test server on the same terms as `run` (「`run`」), and where a declaring repository's
  server does not stand, Cargo is not started, a line says why and the verb exits 75.
- Given `--locked` or `--frozen`, runs Cargo on a lock whose path packages are brought to the versions
  their manifests name, fetching no package's source, offline or, where the machine's index cache cannot
  answer and the command names neither `--offline` nor `--frozen`, online, only where no registry or git package
  moved, says on its standard error on one line which path packages moved, or why it left them as the lock
  holds them, and puts the lock back as it found it once Cargo ends (`docs/deploy.md`, 「The Cargo build
  directory」).
- Placed first where the machine's placement sends it elsewhere (「Placement」) when its subcommand is
  `test`, `check` or `clippy` with no `--no-run`, or the caller gave `--compile-only`, no word names what
  only this machine holds (「Placement」), and it was
  started outside a held turn, a deployment's or a whole run's unit and a placed machine: it then runs as
  the `cargo` verb of the testbed there, and its output and exit code are that run's.
- `--compile-only`, before the Cargo command, says nothing the build writes is read on this machine. It
  is taken on `check`, `clippy`, `build`, `doc`, and on `test`, `bench` and `nextest` with `--no-run`
  before any `--`; on any other command nothing runs, a line says why and the verb exits 2. It is not
  handed to Cargo or to the testbed the run goes to. Where no other place takes the run it runs here, and
  a command without it keeps the files it builds here.
- Given a toolchain with a leading `+` and a subcommand whose program that toolchain may be installed
  without, `fmt`'s rustfmt, first gives the toolchain that component where the machine's rustup lacks it
  (`docs/testbed.md`, 「Languages」), saying so on its standard error.
- After a passed command that built a profile other than the development one, writes on standard error one
  `notice:` line for each library it compiled past the limit (`docs/deploy.md`, 「The Cargo build
  directory」). The line changes no exit code.
- Before a command that compiles, throws away what a stopped compile left in the profile directories it
  builds in, and runs a command that failed on such state once more (`docs/deploy.md`, 「The Cargo build
  directory」). Each is told on a `notice: left build state:` line on standard error, and the exit code is
  that of the last run.

### `prune`

```
bmo-testbed prune [--when-due] [--dry-run] [--older-than <days>] [--incremental-older-than <hours>]
bmo-testbed prune --all
bmo-testbed prune --trim
bmo-testbed prune --placed
```

- Prunes the shared Cargo build directory (`docs/deploy.md`, 「The Cargo build directory」), leaving every
  profile directory whose build lock a build holds and waiting for none. It chooses what goes holding no lock,
  takes a lock only to move one thing out of its directory, leaves what was built or read since it was chosen,
  and says how many it left so and the longest it held a lock. It also removes the target directory of
  every deployment's build tree whose last deployment is three days old (`docs/deploy.md`, 「The
  releases」). Exits 2 for a unit span of a day or less or a disk that keeps no access times.
- Given `--when-due` and no `--dry-run`, it first ends what a gone tied `placed` run of this data root left,
  due or not, each run logged and said on standard error (`docs/testbed.md`, 「A holder that dies lets go」);
  its exit code is not changed by it.
- First, unless `--all` is given, takes the incremental sessions a later one superseded and holds the idle
  checkouts' incremental state to its limit, the deployments' checkouts to a limit of their own that follows the
  disk's size while the disk has its room free (`docs/deploy.md`, 「The Cargo build directory」); a dry run
  says what it would take.
- Then, while the directory holds more than its ceiling, `BMO_CARGO_TARGET_CEILING_GB` held to what its
  filesystem can hold, removes the rebuildable output its rules name by least recent read until it holds no
  more, and sends `cargo-target-over-ceiling` where it stays over, once as it comes to stand over and again
  only every two hours it stays over (`docs/deploy.md`, 「The Cargo build directory」); a dry run says what
  it would remove and how far over the directory stands, and `--all` enforces nothing.
- After that it says on one line how many of the units in the shared store a new checkout can be laid, of
  how many the store holds; a dry run says the count as it stands, and `--all` says none.
- Once everything it removes is gone, sends `build-disk-low` where the disk holding the build directory has less
  free than the floor laid at the build root, or 50 GB where none is laid: once as it comes below, and again
  only every two hours it stays below. It counts as recovered only once 30 GB above that floor. A dry run and
  `--all` send nothing.
- Then, unless `--when-due` is given, where its last trim began two hours ago or more, none is recorded or it
  ran with `--all`, trims the filesystem
  holding the build directory with the prune policy's trim command, so the blocks it freed go back
  to the drive a virtual disk stands on, and sends `disk-trim-failed` where the trim does not run
  (`docs/deploy.md`, 「The Cargo build directory」). One trim runs at a time: while one does, a prune that would
  trim says so instead. A dry run trims nothing.
- Then, unless `--when-due` is given, on every placed machine the settings name at once, sweeps its superseded
  benches and reads its free disk, the host drive a virtual disk stands on among it, and says each machine's lines in the settings' order; it sends
  `placed-disk-low` for a machine where a disk there stands below its floor, once as one comes to stand below and
  again only every two hours one stays below (「The placed machine」). A machine that cannot be reached is said
  so and keeps the others from nothing. A dry run sweeps nothing, and `--all` neither sweeps nor reads. With
  `--placed`, where the runners are named, it also sees to what pushes to them left (「GitHub Actions'
  runners」). Where it
  is no dry run, it also lays each machine's floor at its build root and starts the prune there where the build
  disk stands below it
  (`docs/deploy.md`, 「The Cargo build directory」).
- Given `--when-due`, as its timer runs it, prunes only where the directory holds more than its ceiling, the
  deployments' checkouts more than theirs, or its last prune ended two hours ago or more, and otherwise says
  on one line what it holds of its ceiling and ends with 0, having removed nothing but that incremental
  state; where the disk has recovered as above, it also forgets that `build-disk-low` went out. With it the prune
  keeps to this machine: it trims nothing, reads no placement settings and reaches no
  placed machine (`docs/deploy.md`, 「The Cargo build directory」).
- Given `--trim`, as its own timer runs it, only trims as above, where its last trim began two hours ago or
  more or none is recorded, and otherwise says when it was last trimmed; where the build directory does not
  exist it says so. It ends with 0, and takes no other flag.
- Given `--placed`, as its own timer runs it, only watches the placed machines: it reads every one's free disk
  as above, first laying its floor and sweeping its superseded benches where the last such sweep, this
  word's or a prune's without `--when-due`, began two hours ago or more or none is recorded. Where the settings
  name no machine it says so and ends with 0; where they do not read it exits 2. It takes no other flag.

### `full`

```
bmo-testbed full [--due <HH:MM>]
```

- Starts the daily whole run of the repository in a unit of its own and ends, or with `--due` only
  where none started since that time of day (`docs/suite.md`, 「The daily whole run」). Inside its own
  unit it runs to its end and exits 1 where it failed, and 75 where its static check did not run for want of
  a program, which it tells no event of. Exits 2 where another run holds the lock.

### `nightly`

```
bmo-testbed nightly [--when-due] [--dry-run]
```

- Runs the nightly round (`docs/suite.md`, 「The nightly round」): for every repository of the set
  `BMO_TESTBED_SET` and `BMO_TESTBED_SET_WITH` name and every checkout of the machine's registry the set did
  not reach, every main branch's head read before the first run, then one at a time, a repository whose declaration gathers no suite passed over, the whole suite at that head in the tree of its daily whole run, the trees of the round's repositories laid beside it at their heads of the same read, a
  repository whose head already has a passed whole run in the record skipped, a suite that failed run a
  second time, and one `nightly-suites-failed` event once the round has ended where any repository failed,
  was not run or passed only on its second run. Run
  anywhere but its own unit, it starts that unit and ends; inside it, it runs to its end. It runs from any
  folder, inside a repository or not.
- A round holds an exclusive `flock` on `locks/nightly-suites.lock` under the data root while it runs,
  released however its process ends, so another program can tell by it whether a round is going. A dry
  run does not take it.
- **`--when-due`** starts a round only where it is due: the time of day `BMO_TESTBED_NIGHTLY_AT` names has
  come today, the policy's window since it has not passed, and no round started since it. Otherwise it
  says on one line why none starts and exits 0.
- **`--dry-run`** prints a line for each repository, whether it would run or be skipped and why, in the
  caller's own process, and runs nothing.
- Exits 0 where every repository passed, at either run, or was skipped, 1 where any failed, 75 where none failed but one
  was not run, and 2 where the registry does not read or another round holds the lock. A dry run exits 0
  wherever the registry reads.

### `deploy`

```
bmo-testbed deploy [--commit <sha>] [--message <why>] [--dry-run] [--no-check] [--before-start <command>] [--force-live] [--local-commit] [--no-settings] [--first <why>] [--urgent <why>] [--by <who>]
bmo-testbed deploy urgent <unit> --why <why> [--by <who>]
bmo-testbed deploy first <unit> --why <why> [--by <who>]
bmo-testbed deploy cancel <unit> --why <why> [--by <who>]
bmo-testbed deploy rollback --commit <sha> --why <why> [--urgent <why>] [--by <who>]
bmo-testbed deploy history [--repository <name>] [--limit <n>]
bmo-testbed deploy history set|remove [<anything>…]
bmo-testbed deploy --follow
bmo-testbed deploy sources [--repository <name>] [--json]
bmo-testbed deploy follow [--repository <name>] [--daily]
bmo-testbed deploy remove [--yes]
bmo-testbed deploy --artifact <file> [--message <why>] [--dry-run] [--urgent <why> [--by <who>]] [--no-settings]
bmo-testbed deploy --artifact <file> --verify
bmo-testbed deploy --artifact <file> --owed
```

- Puts the commit live (`docs/deploy.md`). `--message` is the reason the deploy is made, written into
  the record and the `deployed` event; the commit's subject stands where none is given. Outside a
  deployment's unit it starts one, prints its name
  and the command that reads its journal, and exits 0; where a deployment of the same repository and commit,
  read as commits, already stands for the deploy root, waiting or under way, it starts none, prints that
  deployment's unit, how long ago it asked and the command that reads its journal, and exits 0, unless it
  is asked with `--before-start` or `--no-check`; inside it, it runs and exits 0 where the commit
  went live, or was live already when its turn came, 1 where it failed or was rolled back, 2 where a
  deployment of its commit failed in its gate while it waited or where it was cancelled while it waited.
  Its refusals exit 2 in the caller's own process, among them a commit whose newest ended deployment failed in its gate while the main branch still
  stands on it, unless it is asked with `--first` or `--no-check` (`docs/deploy.md`, 「The deployment
  line」); a gate that ended on a suite which ran nothing is not counted as failed for either.
  Deployments started together each run in their own unit and pass their gate and their build one after
  the other, in the order they asked, through the deployment line under the data root's `locks/`
  (`docs/deploy.md`, 「The deployment line」). A deployment of a repository whose earlier deployment is
  still under way waits, before the line, until that one has ended, so one deployment of a deploy root
  runs at a time.
  From its steps before the flip to the end of its steps after the health, or of its rollback, one deployment
  on the machine is under way at a time, the next one saying whom it waits behind (`docs/deploy.md`, 「The
  restart turn」).
  A console probe or a step after the health that fails while another repository's service is restarting waits
  for it and runs again before the deployment counts as failed; where the wait runs out, the reason its record
  and events carry names the units waited for (`docs/deploy.md`, 「A step that fails while another service
  restarts」).
  `--dry-run` says in the caller's own process what it would do, changes nothing and starts no unit.
  `--force-live` is read and given no effect: no declared `quiet` is asked, and every unit drains what it
  holds at its stop (`docs/deploy.md`, 「What the deploy run does, in order」).
  A deployment a declared hold keeps waits before it swaps releases, saying what it waits on; `--urgent`
  waits on no hold, for the English reason given, and so does every deployment ahead of it for its
  repository's turn (`docs/deploy.md`, 「A deployment that waits on a hold」).
  A commit is deployed where the remote's main branch or a `release/<major>.<minor>` branch holds it, or
  where a release tag names it and any branch of the remote holds it; any other is refused.
  `--local-commit` puts it live all the same, saying one warning line naming the commit and where it
  stands; a release laid from a commit on no branch of the remote cannot be fetched back from it
  (`docs/deploy.md`, 「What it refuses」).
  `--first` marks the deployment first in the deployment line, with the English reason given: it goes
  ahead of every deployment waiting there, never ahead of the one holding it, and those marked first
  go in the order they were marked (`docs/deploy.md`, 「The deployment line」). `--by` names who marked
  it first or urgent, the account the verb runs as where none is given.
  `--no-settings` judges and writes no settings file: an install's and an upgrade's deployments are asked with
  it, those runs filling the files of every repository (`docs/install.md`, 「Upgrading: `upgrade`」).
- `deploy --artifact` puts the release an artifact holds live, as `docs/artifacts.md` 「A deployment from an
  artifact」 states: its digest, signature and floor checked first, then, once its deploy root's turn comes, which
  it waits for with no bound, the deployment from the release onward, with no fetch, gate or build. It exits 0 where the release went live, 1 where it failed or was rolled back, and 2 where
  it refuses the artifact, with nothing changed. A release that passed its health and failed a step after it stays
  live and exits 0, its last line naming the step still owed (`docs/artifacts.md`, 「What a deployment still
  owes」). With `--owed` it lays nothing and runs only the steps the repository's live release still owes, under the
  same turn of the deploy root: it exits 0 where none is owed any more, and 1 where one still is or the release
  has not passed its health. With `--verify` it checks the artifact's digest, signature and
  floor alone and changes nothing: it exits 0 where they hold and 2, saying why, where they do not.
- `deploy --follow` follows the checkout's sources (`docs/deploy.md`, 「Following a source」): it deploys only
  where the program built from them differs. It exits 0 where it went live or nothing had to, 1 where it failed,
  and 2 where it is refused. `deploy sources` prints, for every deployed repository of the registry, its live
  commit, its main head, each source with the commit built from, its main head, its live commit and the files
  changed, and the verdict; `--json` gives the same as an array. `deploy follow` starts the due hourly
  follow-ups, with `--daily` the daily ones inside their window, each in a unit of its own, and prints a line
  for each. All exit 2 where the registry does not read.
- `deploy urgent` makes a deployment that waits, on a hold or for its turn, wait on no hold, by its unit, with
  every one ahead of it for its repository's turn. It prints one line naming the unit, who and why, and exits
  0. It refuses with 2 a harness's shell, a name that is no deployment unit, a unit that is not running and one
  already urgent.
- `deploy first` raises a deployment already waiting, before the line or in it, to first, by its unit,
  with the English reason `--why` gives and who `--by` names, the account the verb runs as where none is
  given. It prints one line naming the unit, who and why, and exits 0. It refuses with 2 a unit that is
  not a running deployment unit, one the testbed's record already holds, the one holding the line and
  one already marked first.
- `deploy cancel` cancels a deployment still waiting, before the line or in it, by its unit, with the English
  reason `--why` gives and who `--by` names, the account the verb runs as where none is given (`docs/deploy.md`,
  「The deployment line」): the deployment ends at its next look, before its gate, with nothing written. It prints
  one line naming the unit, who and why, and exits 0. It refuses with 2 a harness's shell, a name that is no
  deployment unit, a unit that is not running, the one holding the line, one that has begun, one whose commit
  a running deployment has taken and carries, and one cancelled already, each refusal naming who may act and
  the next step.
- `deploy rollback` takes the checkout's repository back to the release of `--commit` that still stands, with
  the English reason `--why` gives and who `--by` names, the account the verb runs as where none is given, as
  `docs/deploy.md` 「Going back: `deploy rollback`」 states: on the deployment's own road, with no gate, and
  with no build where the release is whole. Outside a deployment's unit it judges its refusals, then starts one,
  prints its name and the command that reads its journal, and exits 0; inside it, it exits as a deployment does.
  It refuses with 2, in the caller's own process and again at its turn: a release that stands no more, naming
  the releases that still stand; the commit already live, or nothing live; a migration the release being left
  adds or changes that the older release cannot read, naming each file; and a harness's shell. While a
  rollback holds, a deployment of the commit it left or of one that commit carries is refused with 2.
- `deploy history` prints the machine's deployments as the testbed's record keeps them, newest first, one a
  line: when it started, its repository as the record names it, its commit, how it stands (`running`, `live`, `unchanged` where it
  laid nothing down, `rolled back`, `failed`, `stopped`, `gone`, `killed` or `lost`), who asked a rollback and why where it was one, and the
  sentence beside its outcome. `--repository`
  keeps one repository's, named with or without a leading `bmo-` — the two names are one repository's, whichever
  one the record holds its rows under; `--limit` how many, 20 where none is given and 200 at most. It exits 0, saying so where
  no deployment stands, and 2 where the record cannot be read. `deploy history set` and `deploy history remove`,
  whatever follows them, refuse with 2: the history is the record the testbed's deployments write, which nobody
  may change or take a deployment out of, and the refusal names the next step, a deployment of the wanted commit
  or a rollback to a release that still stands.
- `deploy remove` takes the checkout's repository's deployment off this machine, as `docs/deploy.md`
  「Taking a repository off: `deploy remove`」 states: the live release's `removal` steps, the unit links into
  the deploy tree and the deploy tree, the data root kept. It prints each act `planned` and changes nothing,
  unless `--yes` makes them, each printed `doing`. It exits 0 once every act ran, a removal step that failed
  among them, 1 where the guarded removal refused the deploy root, and 2 where it is refused before anything
  is done: from a harness's shell, or for a repository that deploys nothing.

### `install`

```
bmo-testbed install --preset <name> [--with <repository>]… [<places>] [--dry-run]
bmo-testbed install --add <repository> [<places>] [--dry-run]
bmo-testbed install --later <repository> [<places>] [--dry-run]
bmo-testbed install --status [<places>]
bmo-testbed install --set <input> [<places>]
bmo-testbed install --rotate <token> [<places>] [--dry-run]
bmo-testbed install --hold <repository> [<places>] [--dry-run]
bmo-testbed install --unhold <repository> [<places>] [--dry-run]
bmo-testbed install

<places>: [--from <channel>] [--index <dir>] [--data-root <dir>] [--prefix <dir>] [--postgres-host <host>] [--postgres-port <port>]
          [--valkey <address>]
```

- Installs a set of repositories onto this machine, or continues an install that stopped, as `docs/install.md`
  states whole: the preset an index's `presets.toml` names, each repository's own `install.toml`, one JSON line
  per step with its `step`, `status`, `detail` and `next`, `later` on a line offering to leave a repository, and nothing asked on a terminal. It exits 0 where every
  step is done or planned, 1 where one failed, 2 where it refuses, and 3 where it waits for input.
- `--from` takes every repository from an artifact channel, a package host's folder or a local one, in place of
  a clone, and deploys each from its artifact (`docs/artifacts.md`, 「The channel」).
- `--later` leaves a repository of the preset out of the install until `--add` names it, and refuses with 2 one
  that is live, that the preset does not bring or whose declaration does not allow it (`docs/install.md`,
  「A repository left for later」). `--set` refuses with 2 a value the input does not take.
- `install` named with no mode hands itself to the package's guided install where one stands, and refuses with 2
  where none does (`docs/artifacts.md`, 「The package」).
- It deploys a repository only where its deploy tree does not stand yet, through `deploy` with `--no-check`, and
  hands that first deployment on without the harness's mark (`docs/install.md`, 「Deploying」).
- A program a declaration needs and the machine lacks is built from the source its need names, where it names one,
  cloned under the data root's `install/sources/` (`docs/install.md`, 「A program built from its source」).
- `--rotate` makes one declared token anew where its file stands, carries the new value into every declared
  settings file holding the old one, and restarts each live repository reading it (`docs/install.md`, 「Rotating
  a token」).
- `--hold` keeps an installed repository's live release out of every later `install` and `upgrade` until
  `--unhold` lets it go; it refuses with 2 a repository that is not a unit of the install (`docs/install.md`, 「Holding a
  repository」). `--preset` named again keeps the repositories added and held.
- `--add` on a machine already serving people is the supervising agent's alone, on the owner's approval for that
  repository (`docs/install.md`, 「The words」).

### `extension`

```
bmo-testbed extension list
bmo-testbed extension add <name>…
```

- Hands its words to the package's guided install (`docs/artifacts.md`, 「Extensions」), and refuses with 2 where
  no package stands.

### `upgrade`

```
bmo-testbed upgrade [--nightly] [--from <channel>] [--index <dir>] [--data-root <dir>] [--prefix <dir>] [--dry-run]
```

- Moves the install the data root holds to the newest release tag, or with `--nightly` to the head of each main
  branch, as `docs/install.md` 「Upgrading: `upgrade`」 states whole: every checkout of the install fetched and
  moved forward, never over changes or a diverged branch, then every installed repository deployed, at once,
  without the gate, in rounds that start in the install's order, one that does not go live tried again once another
  has (`docs/install.md`, 「Putting the repositories live」), those never live and ready among them. It prints as
  `install` does and exits 0 where every step is done or planned, 1 where one failed and 2 where it refuses.
  `--from` moves an install from an artifact channel to the channel's newest artifacts, an artifact whose commit
  and digest stand already left as it stands.

### `pack`

```
bmo-testbed pack [--commit <sha>] [--out <dir>]
```

- Builds the repository at the commit into an artifact and its manifest, as `docs/artifacts.md` 「The words」
  states. It exits 0 where the artifact was written, 1 where the build failed, and 2 where it refuses: no
  `[artifact]` table, a deploy step that builds, or a kept file above the floor.

### `supervise`

```
bmo-testbed supervise serve [--data-root <dir>] [--anyway]
bmo-testbed supervise status [--json] [--data-root <dir>]
bmo-testbed supervise env [--data-root <dir>]
bmo-testbed supervise stop-all [--data-root <dir>]
```

- Runs the set's services on a machine with no systemd user manager, as `docs/supervise.md` states whole: the unit
  files a deployment links read and run, each restarted by its own `Restart=`, its output kept under the data
  root's `supervise/logs/`, a control socket at `supervise/control.sock`, and stand-ins for `systemctl`,
  `systemd-run` and `journalctl` in `supervise/bin/` that ask it. `serve` refuses with 2 where a systemd user
  manager answers, unless `--anyway`, and where another supervisor holds the data root.
- `status --json` prints one object whose `units` holds each unit's state: `id`, `description`, `loadState`,
  `activeState`, `subState`, `result`, `mainPID`, `nRestarts`, `execMainStatus`, `unitFileState`, `mark`,
  `health` (`healthy`, `unhealthy` or `unknown`), `activeSinceMs` and `notApplied`.

### `backups`

```
bmo-testbed backups
```

- Sends and rotates the backups (`docs/deploy.md`, 「Sending backups away」). Exits 1 where any backup
  failed to send, the rest sent all the same.

### `backup`

```
bmo-testbed backup snapshot
bmo-testbed backup media
bmo-testbed backup drill [--clear]
bmo-testbed backup prune [--dry-run]
```

- Backs up what the settings file under the data root names (`docs/backup.md`): `snapshot` the
  databases and the data folders, sent and rotated; `media` the media sets and the large files; `drill`
  the newest snapshot restored and counted, giving way to a live talk or a full computer, `--clear` removing
  what a drill that was cut off left where none runs; `prune` the rotation alone, `--dry-run` saying what it would
  remove.
- Thin: a line for each dump, archive, send and removal, with its bytes and seconds, and one closing line.
  A step that failed is said on a line of its own, and a run that failed ends with a line naming its event,
  `data-backup-failed` or `restore-drill-failed`, and the event's summary; where the output goes to the
  journal, those lines are written at its error priority (`docs/backup.md`, 「What it is」).
- Exits 0 where every step passed, and where no settings file stands at all, the machine being set to back
  up nothing, which the run says in one line; 1 where any step failed, the rest done all the same; 2
  where the settings file does not read; and 75 where another run of the same word holds its lock; `prune`
  shares the snapshot's, and `drill --clear` exits 0 where a drill holds the drill's.

### `dedupe`

```
bmo-testbed dedupe [--dry-run]
```

- Merges the files of identical bytes that the settings file under the data root names into one file under
  several names (`docs/dedupe.md`). `--dry-run`, or `dry_run = true` in the settings, counts what a run
  would save and changes no file.
- Thin: a line for each set with its files and its bytes before and after, and one total line. A file that
  failed is said on a line of its own, the lines past the policy's count folded into one, and a run that
  failed ends with a line naming `dedupe-failed`; where the output goes to the journal, those lines are
  written at its error priority.
- Exits 0 where every file was handled, and where no settings file stands at all, which the run says in one
  line; 1 where any failed, the rest done all the same; 2 where the settings file does not read; and 75
  where another run holds the lock.

### `compile-cache`

```
bmo-testbed compile-cache
```

- Probes the compile cache builds share and restarts its server where it stores or finds nothing
  (`docs/deploy.md`, 「The compile cache」). A timer runs it, so it is no noun of `bmo`'s.
- Thin: one line saying the cache is healthy, was revived and after what, or is not brought back and why.
  What stays broken is written to `testbed/compile-cache-broken` under the data root, which stands until a
  run finds the cache healthy, and sent `compile-cache-broken` as it first stands.
- Exits 0 where the cache is healthy or was revived, and where no `sccache` is on the search path, said in
  one line; 1 where it stays broken; and 75 where another run holds the lock.

### `serve`

```
bmo-testbed serve [--listen <address>] [--token <token>]
```

- Serves the HTTP service (「The HTTP service」) at the address, the policy's loopback address where
  none is named, behind the bearer token, `BMO_TESTBED_TOKEN` where `--token` names none. It runs
  until it is stopped, and exits 0 on a stop signal.
- Exits 2 where no token is named or the address does not read, and 1 where the address cannot be
  bound or the record cannot be opened.

### `mcp`

```
bmo-testbed mcp [--service <url>] [--token <token>]
```

- Serves the harness plugin's MCP server on standard input and output (「The harness plugin」): the
  reading tools call the HTTP service at the address, `BMO_TESTBED_SERVICE` where `--service` names
  none and the policy's loopback address where neither does, behind the token, `BMO_TESTBED_TOKEN`
  where `--token` names none; the running tools start this same binary's verbs.
- Exits 0 when the harness closes the session, and 1 where it ends in a failure.

### `shared-versions`

```
bmo-testbed shared-versions take [--checkout <path>]… [--json]
bmo-testbed shared-versions move [<crate>@<version>]… [--without <crate>@<line>]… --checkout <path>… [--json]
```

- **What both write:** each `Cargo.toml` entry of a listed crate as the shared line, and each `Cargo.lock`'s
  registry packages at the snapshot's version of their semver line (`docs/checks.md`, 「The quick checks」,
  `shared-versions`). Every checkout named declares `[check.shared_versions]`, and all name one repository.
  A declaration's exceptions and `exclude` globs hold as they do in the check.
- **`take`** brings the checkouts, the current one where none is named, to the shared versions: read from the
  shared repository's checkout where it is one of them, else from its main branch. A lock's package on a
  line the snapshot does not name stays and is named.
- **`move`** moves the shared versions and the checkouts to one new table, the shared repository's checkout
  among them: the highest version of each semver line the snapshot and the given locks hold, the named
  versions held, the `--without` lines left out. A named crate's requirement that does not take its version
  is raised to it, a listed line and an exception's line follow the table, and a line nobody holds leaves it.
- **A registered checkout left out** that declares the same shared repository refuses the move where its main
  branch holds another version of a line the move changes, or a line `--without` leaves out.
- **Resolution** is Cargo's, in a scratch tree under the data root that lays every registered checkout at its
  place, a given one's working tree and every other's main, so a path dependency reads what is being moved.
- **Every file or none:** where one checkout does not resolve, or an entry cannot be written mechanically,
  nothing is written, Cargo's words are said and the verb exits 2.

### `identity`

```
bmo-testbed identity <namespace> [--json]
```

- Makes the identity key of the unit that keeps its objects under `<namespace>`: a bearer token written in
  the platform's token form (`sk-bmo-` and its bytes in lowercase hexadecimal, docs/install.md, 「Tokens」), at
  `env/identity/<namespace>.token` under the data root, readable by its owner alone. The account service reads
  that folder to know which service a key calls as. The testbed's own key, namespace `testbed`, is made by
  its own deploy step; `notice` and `wait agent` call the receiver and the agency under it first, the brain's
  `holder` verb, run by the testbed's deploy steps, presents it for the testbed's standing line, and the
  console probe's owner key names the testbed's subject, `service:testbed`, never a person.
- **A key that stands is left as it is:** it is neither read nor rewritten, so a deploy step of a repository
  calls the verb on every deployment and only the first makes the key. It runs nothing and takes no turn.
- A namespace is lowercase letters, digits and hyphens, starting with a letter, so it names one file in that
  folder and nothing outside it. **`--json`:** `made`, true where this run made the key, and `path`.
- Exits 0 once the key stands, 1 where it could not be written, and 2 where its words do not read.

### `notice`

```
bmo-testbed notice <event>
```

- Tells the owner's supervisor of an event, taken as a hook takes it (「Events」): the event's name the
  word, its payload on standard input. It is the hook a placed machine's events go to where none is named, and any hook
  setting may name it.
- **The event is queued as a quiet instruction naming no room,** `POST /instructions` (the
  receiver's `docs/api.md`, 「Instructions」). It names no agent either, so the receiver puts it in the
  private room of the default answerer's account and queues it for the agent that answers that room.
  The instruction is said as a fact: `code`, `testbed:` and the event's name, with the payload's fields
  standing beside it. Its `sort` is `notice`, its `summary` the code, its `kind` the code and, where the
  payload names a repository, `:` and that name, and its `publisher` `testbed`. It names no `cause`, so it is a room reply that opens the supervisor's turn as soon as it
  is queued. The receiver keeps one pending instruction of a kind in a room, so a newer notice of the
  same event of the same repository replaces one not yet said.
- **The receiver is found as its own tools find it:** `RECEIVER_ADDRESS` from the environment, else
  from `<data root>/env/receiver.env`, which the receiver writes as it is deployed. It is read out of
  that file as the machine's hook is read out of its own (「Events」), and nothing else of the file. The
  bearer is the testbed's own identity key (「`identity`」), which the receiver answers as the service
  `testbed`. A receiver that refuses the key with 401 or 403 is asked the same request once more under
  its old token, `RECEIVER_TOKEN`, read from the environment else from the same file, where one is
  named; where none is, the refusal stands and is reported as any other. Each credential goes into the
  requests' authorization and nowhere else.
- The receiver is given the policy's twenty seconds to answer each request.
- Exits 0 once the receiver answers that the instruction is queued. Exits 1 where the receiver is not
  found, does not answer or refuses, as it does where that account has no private room: the reason
  goes on a line, then the event's line as an event with no hook writes it, so the event still stands wherever the
  verb's standard error goes. Exits 2 where the payload is not one JSON object.

### The nouns `bmo` serves

`bmo-testbed nouns` prints the nouns `bmo` dispatches to this binary, one a line, each the words a
caller types after `bmo` (bmo-cli's `docs/api.md`, 「The unit command」). A noun is the platform's
name for a verb: `bmo` hands the noun's words on whole, so the binary takes them where it takes the
verb's own name, and each noun takes what that verb takes.

| Noun | Takes | Verb it runs |
|---|---|---|
| `wait` | the words `wait` takes | `wait` |
| `test suite` | the words `suite` takes | `suite` |
| `test console` | the words `test console` takes | `test console` |
| `test count` | the words `count` takes | `count` |
| `test log` | the words `log` takes | `log` |
| `test delete-log` | the words `delete-log` takes | `delete-log` |
| `test template` | the words `template` takes | `template` |
| `test full` | the words `full` takes | `full` |
| `check` | the words `check` takes | `check` |
| `imports` | the words `imports` takes | `imports` |
| `cargo` | the words `cargo` takes | `cargo` |
| `cargo prune` | the words `prune` takes | `prune` |
| `deploy commit` | the words `deploy` takes | `deploy` |
| `deploy backups` | the words `backups` takes | `backups` |
| `deploy history` | the words `deploy history` takes | `deploy history` |
| `deploy cancel` | the words `deploy cancel` takes | `deploy cancel` |
| `deploy sources` | the words `deploy sources` takes | `deploy sources` |
| `deploy follow` | the words `deploy follow` takes | `deploy follow` |
| `backup snapshot` | nothing | `backup snapshot` |
| `backup media` | nothing | `backup media` |
| `backup drill` | the words `backup drill` takes | `backup drill` |
| `backup prune` | the words `backup prune` takes | `backup prune` |
| `dedupe` | the words `dedupe` takes | `dedupe` |
| `install` | the words `install` takes | `install` |
| `upgrade` | the words `upgrade` takes | `upgrade` |
| `extension` | the words `extension` takes | `extension` |
| `remove` | the words `deploy remove` takes | `remove`, the same as `deploy remove` |

## The environment

| Variable | Read by | Meaning |
|---|---|---|
| `AGENCY_ADDRESS`, `BMO_AGENCY_URL` | `wait agent` | The agency service's base address, from the environment or `<data root>/env/agency.env`; where neither names one, `AGENCY_CONTROL_PORT` does |
| `AGENCY_CONTROL_PORT` | `wait agent` | The agency service's port on this machine's loopback, from the environment or `<data root>/env/agency.env`, where no address is named |
| `AGENCY_CONTROL_TOKEN` | `wait agent` | The agency service's old bearer token, optional, from the environment or `<data root>/env/agency.env`; else the contents of the file `AGENCY_CONTROL_TOKEN_FILE` names. Asked with only after the agency refuses the testbed's key |
| `AGENCY_CONTROL_TOKEN_FILE` | `wait agent` | A file whose contents are the agency service's old bearer token |
| `BMO_ALLOW_UNSIGNED_ARTIFACTS` | `deploy --artifact` | Set to `1`, an artifact whose manifest carries no signature is deployed; any other value or none refuses it |
| `HOME` | the acts that read a place under the home | The account's home. Read only where a place stands under it, each refusing on a line naming it where it is unset or empty: a declared, registry or nightly set path beginning `~/`, the data root where `BMO_DATA_DIR` names none, a placed machine's benches, the supervisor's unit directory where `XDG_CONFIG_HOME` names none and its units' `%h`, a deployment's unit directory likewise, the data backup, `pack`'s cache, `install` and `upgrade`. The toolchain's home is the password database's, and `HOME`'s where it names none; a process that finds neither stops on the line naming `HOME`. Where neither it nor `BMO_DATA_DIR` names a data root, the binary and the hosted deploy tool refuse to start, naming both |
| `BMO_NAMES_LIST` | the `names` quick check | A TOML file of the names no file of a checkout may hold (`docs/checks.md`, 「The quick checks」); unset, the check passes and says the names were not checked |
| `BMO_DATA_DIR` | every verb, the hosted deploy tool | The testbed's data root: logs, the record, the commands' memory peaks, each test file's kept runs under `file-runs/`, each Cargo test command's test times under `test-runs/` and the time reports being written under `reports/`, the place each checkout keeps in line under `places/`, the list `ahead` keeps, the consumer check's passes and what stays broken of the compile cache under `testbed/`, locks under `locks/`, the data backup's, the dedupe's and the placement's settings under `env/`, and the install's settings, tokens, inputs and state (`docs/install.md`). Default `$HOME/.local/share/bmo/data` |
| `TMPDIR` | the turn | Where the lane locks stand, inside a test run the folder `BMO_TESTBED_TMPDIR` names. Default `/tmp`. A test run is handed its scratch folder here |
| `BMO_TESTBED_SCRATCH` | every test run, the preloaded library | Set for a test run: its scratch folder, whose files are not synced; a testbed under it uses the same folder (`docs/testbed.md`, 「Test scratch」) |
| `BMO_TESTBED_TMPDIR` | the turn, the compile cache | Set for a test run: the machine's own temporary folder |
| `BMO_TESTBED_LOCK` | the turn | Another first wide seat's lock, the further seats, the narrow lane's, the short commands', that of the short commands past their time (`-over.lock`) and that of the own binary's builds (`-own.lock`) beside it |
| `BMO_TESTBED_SEATS` | the turn | The wide lane's seats, over the lane policy's; anything that is not a positive whole number means the policy's |
| `BMO_TESTBED_SEAT_FREE_GB` | the turn | The gigabytes of memory a command beside a running one needs at least, and one never measured is taken to use, over the lane policy's; `0` turns the memory gate off; anything that is not a whole number means the policy's |
| `BMO_TESTBED_LOADED_PERCENT` | the placement, `status --free` | The share of the machine's threads, in percent, at or above which its load figure, the larger of the last-minute and last-five-minute averages, makes it loaded, over the lane policy's; anything that is not a whole number of 0 or more means the policy's |
| `BMO_TESTBED_HELD` | the turn | Set by a holder for its children: its process number. A command finding it holding a seat of either lane, or a short command's, past its time or not, runs at once: in the holder's seats of its lane, else as one seat of its own lane |
| `BMO_TESTBED_FRONT` | the turn | `1` stands the caller at the front, unless it is inside a harness's call |
| `BMO_TESTBED_NEXT` | the turn | `1` stands the caller next after the front |
| `BMO_TESTBED_AHEAD` | the turn | `1` says the run goes ahead in line, as one from a checkout `ahead` lists does. A run sent to another machine is handed it there |
| `BMO_TESTBED_BACK_ON` | the placement | The machine a second run of a failed step goes back to (「Placement」): a placed machine's name, or `local`. Set by the change check on that run alone, with `BMO_TESTBED_NEXT` |
| `BMO_TESTBED_DRILL_FULL_MINUTES` | `backup drill` | The minutes a full computer may hold one drill, over the backup policy's; anything that is not a whole number means the policy's |
| `BMO_TESTBED_OVERRUN_SECONDS` | the turn | The seconds of its turn after which a short command leaves its short command's seat, over the lane policy's; anything that is not a whole number means the policy's |
| `BMO_TESTBED_HEARD` | the turn | Set by a holder watching its command for silence: a file of its own. A watch under it touches the file while its own command writes, which the holder counts as its command writing |
| `BMO_TESTBED_CLOSE_HELD_MS` | `close-queue` | How long a wait behind one close lasts before it is told, in milliseconds, over the close line policy's `held_tell_seconds`; anything that is not a whole number means the policy's |
| `BMO_TESTBED_WAIT_WRITER_MS` | `wait log` | How often it looks for the log's writer, in milliseconds, over the wait policy's; anything that is not a whole number means the policy's |
| `BMO_TESTBED_TIMES` | the turn | A file each turn taken adds a line to: the command, its lane, its wait and its run. A run that goes to a placed machine or to GitHub Actions' runners adds one too, naming that machine, or `runners`, in `machine`, which a line of a run on this machine leaves out: where it waited here too, its wait lasts from when it was asked until its turn there came and its run the rest, and one sent there straight away waits 0 |
| `BMO_TEST_PARALLEL` | the turn, the suite | The wide lane's width; set by the turn for a language's runner, to the holder's share |
| `BUN_OPTIONS` | bun; the suite, a step, `run` | Handed to what each starts: the per-test limit as `--timeout` in milliseconds, the declaration's `test_timeout_seconds`, else the declaration policy's. Words the caller already holds there stand before it; where they name a `--timeout`, or do not read as shell words, the variable is left as it is. A step that names the variable itself keeps its own value |
| `CLAUDE_PID` | the turn, `deploy`, `install` | The process of the harness whose call the caller runs in: a caller with one is inside a harness's call, its holder is watched, and `deploy` refuses it; `install` hands a first deployment on without it (`docs/install.md`, 「Deploying」) |
| `BMO_INDEX` | `install` | The index checkout, where `--index` names none |
| `BMO_SUPERVISOR` | the stand-ins, every unit the supervisor starts | The supervisor's control socket (`docs/supervise.md`); set by the supervisor for what it starts, and by `supervise env` for a command put under it |
| `USER`, `LOGNAME` | every unit the supervisor starts, an install's commands | The account's name (`docs/supervise.md`, 「How it runs a unit」; `docs/install.md`, 「After-steps」); set where the caller's environment lacks it, from the password database; where neither names it, the supervisor and the install refuse, naming `USER` |
| `XDG_RUNTIME_DIR` | every unit the supervisor starts | The runtime directory (`docs/supervise.md`, 「How it runs a unit」); set by the supervisor for what it starts, and by `supervise env` for a command put under it |
| `PGHOST`, `PGPORT` | `install` | The PostgreSQL server, where `--postgres-host` and `--postgres-port` name none |
| `BMO_INSTALL_VALKEY` | `install` | The Valkey, where `--valkey` names none |
| `BMO_INSTALL_PREFIX` | an install's after-steps, restarts and verifications | Set by `install`: the install prefix |
| `BMO_TESTBED_CALL` | `run`, `suite` | The id of the call a run is started under, whose start the `call` verb answers |
| `BMO_TESTBED_SCOPE` | the turn, the record | The caller's opaque scope, which a ticket, a holder and a test run carry and the testbed never reads |
| `BMO_TESTBED_TOKEN` | `serve`, `mcp` | The HTTP service's bearer token |
| `BMO_TESTBED_SERVICE` | `mcp` | The HTTP service's address the reading tools call |
| `BMO_TESTBED_PLACEMENT` | `run`, `suite`, `deploy` | The placement endpoint, over the settings and the declaration. Set empty for `deploy`, the testbed's deployment leaves every placed machine's testbed as it stands (`docs/deploy.md`, 「Where a deployment runs」) |
| `BMO_TESTBED_PLACED_GAP_MS` | `placed` | How long a tied run's caller may be silent, once it has said it still waits, before it counts as gone, in milliseconds, over the lane policy's; anything that is not a positive whole number means the policy's |
| `BMO_TESTBED_PLACED_STANDING_MS` | every placed run, `placed` | How often a placed run whose output has not come back says it still runs there, and how often the `placed` verb says its command still works while none of its output passes, in milliseconds, over the lane policy's; anything that is not a positive whole number means the policy's |
| `BMO_TESTBED_PLACED_PAUSE_MS` | every command a run or a deployment runs on a placed machine, `status` | The pause between the tries of a command whose connection is refused or breaks, in milliseconds, over each of the lane policy's; anything that is not a whole number means the policy's |
| `BMO_TESTBED_PLACED_ASK_MS` | every run that may be placed, `status` | How long a question of a placed machine is given, in milliseconds, over the lane policy's `ask_seconds`; anything that is not a whole number means the policy's |
| `BMO_TESTBED_PLACED_GRACE_MS` | every run that may be placed | How long the machines still to answer are waited for once one takes a run, and a tie to a run that never went is given to end, in milliseconds, over the lane policy's `survey_grace_milliseconds`; anything that is not a whole number means the policy's |
| `BMO_TESTBED_COMPILE_CACHE_WAIT_MS` | `compile-cache` | A cap on each of its waits, in milliseconds, over the compile cache policy's; anything that is not a whole number means the policy's |
| `BMO_TESTBED_TELL_RUNS` | `check --checkout`, `step` | Set for a run whose caller takes its steps and long tests off its standard error: a close's bench run has it in its environment, and a `step` is handed it as `--env`, which its command never sees. The testbed's own |
| `BMO_TESTBED_PLACED` | the turn, `placed` | Set by `placed` for the run it starts: `1`, and a run finding it is never placed again, and its `status` asks no placed machine; `here` in a close's bench of this machine where a set's heavy steps move, and, where the order leaves this machine out, set by a whole run, a nightly round and `dependents --run` for the suites and steps they start; a run finding `here` may still move, one in a deployment's unit too (「The close's benches」, 「Placement」). Set by a caller, it keeps the run here, which says so (「Placement」) |
| `BMO_TESTBED_MOVE_PACE_MS` | a run that waits on several machines | How long it waits before it looks at a placed machine, unless that machine's `after_seconds` is named, and between two looks, in milliseconds, a quarter of the head start and a twelfth of the rest after a failed try, over the lane policy's; anything that is not a whole number means the policy's |
| `BMO_TESTBED_GO` | the turn | Set by `placed --go` for the run it starts: the file standing once the caller says go, until which a turn holds its seat. Set empty for that run's setup, whose turns neither say they came nor wait |
| `BMO_TESTBED_TIED` | the turn, `placed` | Set by `placed --tied` for the setup steps and the command it starts: its process number, the machine's mark for that process and its data root. A process carrying it is part of that run, and a turn finding its `placed` gone is not taken: the wait in line and the wait for the go end, exit 75. What still carries the mark of a gone `placed` is ended by a waiter's notice or the timed prune (`docs/testbed.md`, 「A holder that dies lets go」) |
| `BMO_TESTBED_CLOSE_BENCH` | the Cargo verb | Set by the placement on the `placed` it runs in a close bench: `1`. A Cargo command finding it marks its build directory as a close bench's (`docs/deploy.md`, 「The Cargo build directory」) |
| `BMO_TESTBED_MACHINE` | every run of a command, `placed` | Set by the placing machine on the `placed` it runs there: the name it knows that machine by, which a missing command is said with (`docs/testbed.md`, 「The result」). Where unset, the machine's host name. A `placed` run handed none is given that host name, so a run finding it was started by a placement |
| `BMO_TESTBED_CHECKOUTS` | `dependents`, `deploy`, `prune`, `check`, `check shared-versions`, `check copies`, `shared-versions`, `nightly`, the hosted deploy tool | The machine's registry of checkouts, over the data root's `testbed/checkouts.toml` |
| `BMO_TESTBED_EVENT_HOOK` | every verb that sends events | The event hook, over the declaration's, and the hook for a verb run outside a repository |
| `RECEIVER_ADDRESS` | `notice` | The receiver's base address, over the one `<data root>/env/receiver.env` names |
| `RECEIVER_TOKEN` | `notice` | The receiver's old bearer token, optional, over the one `<data root>/env/receiver.env` names; asked with only after the receiver refuses the testbed's key |
| `BMO_SUITE_MEMORY_GB` | the suite | The fence's memory ceiling |
| `BMO_TEST_POSTGRES` | the suite, `template`, `run`, `cargo test` | The test database server's address; set by the suite for every process it starts, and by `run` and `cargo test`, on the terms of 「`run`」, for the command they start where the caller names none |
| `BMO_TEST_TEMPLATE` | a consumer's code under test | Set by the suite where migrations are declared: the template whose pool a file claims its slot from |
| `BMO_TEST_TEMPLATE_URL` | the declared migrate command | Set by `template make`: the database to migrate |
| `BMO_TEST_HOME` | a consumer's code under test | Set by a consumer's own tests where they stand in a home of their own: that home. A process that carries it is a test |
| `BMO_FULL_CHECK_DIR` | `full` | The daily whole run's tree |
| `BMO_TESTBED_SHARE` | `cargo`, `suite`, `crate-tests` | `<index>/<count>` from 1: the share of the run's tests to run (`docs/suite.md`, 「A share of a run」). Anything else that is not empty is refused |
| `BMO_TESTBED_MAINS_CURRENT` | every run that brings the main copies up | Set by a change check for its steps, so that a testbed one of them starts moves no copy under it (`docs/checks.md`, 「The main copies」) |
| `BMO_TESTBED_SET_SHARED` | `check quick`, `check shared-versions` | The checkouts of a set whose commit moved the shared versions, paths joined by `:`; set by `check --checkout` for the quick checks of its set |
| `BMO_TESTBED_SET` | `nightly` | The set's folder, the index's, whose repositories directly in its group folders the nightly round reads as a release does, over the one the machine's testbed environment file names; none names no set |
| `BMO_TESTBED_SET_WITH` | `nightly` | The set's checkouts kept outside its folder, paths joined by `:`, over the one the machine's testbed environment file names |
| `BMO_TESTBED_NIGHTLY_AT` | `nightly` | The time of day the nightly round is due at, `HH:MM` on the machine's clock, over the one the machine's testbed environment file names; anything else means the policy's, 03:00 |
| `BMO_TESTBED_FOLLOW_AT` | `deploy` | The time of day the daily follow-ups' window opens at, `HH:MM` on the machine's clock, over the policy's |
| `BMO_DEPLOY_DIR` | every process of a release | The release a process reads; handed on to what it starts. `deploy` never takes its deploy tree from it |
| `BMO_TESTBED_CALLED_FROM` | every verb a checkout runs its own of | Set by the hand-over to a checkout's own binary: the directory the words were given in, which a path among them is read from |
| `BMO_DEPLOY_UNIT` | `deploy`, `full`, `nightly` | Set inside a deployment's, a whole run's or a nightly round's unit: its name. A run finding it runs where it is, unless `BMO_TESTBED_PLACED` is `here` |
| `BMO_DEPLOY_PROGRESS` | `deploy` | Another progress record file |
| `BMO_UNIT` | `deploy` | Another `bot` service unit name, for a rehearsal |
| `BMO_BACKUP_DIR` | `deploy`, `backups` | Another backup directory, over the declaration's |
| `BMO_BACKUP_SNAPSHOT_DIR` | the declared snapshot and verify commands | Set by the backup: the directory to write into or read from |
| `BMO_CARGO_TARGET_DIR` | `cargo`, `prune`, `compile-cache`, the suite | The shared Cargo build directory. Default `$HOME/.local/share/bmo/cargo-target` |
| `BMO_CARGO_TARGET_CEILING_GB` | `prune` | The shared Cargo build directory's ceiling, in gigabytes of a thousand million bytes, never more than its filesystem can hold with the prune policy's room left free, or on a placed machine the floor laid there and the policy's margin where that is more; anything that is not a positive whole number means the policy's, 200 (`docs/deploy.md`, 「The Cargo build directory」) |
| `BMO_CARGO_TARGET_DEPLOYMENT_CEILING_GB` | `prune` | The deployments' checkouts' own ceiling under the shared Cargo build directory, in gigabytes of a thousand million bytes, which the prune holds them to by least recent read; anything that is not a positive whole number means the policy's, 0, which sets none and leaves them to `BMO_CARGO_TARGET_CEILING_GB` alone, which takes from them after every working checkout (`docs/deploy.md`, 「The Cargo build directory」) |
| `XDG_CONFIG_HOME` | `deploy` | Where the user units are installed |

## The declaration

`testbed.toml` at the repository's root, its whole schema in `docs/declaration.md`. In short:

- `testbed`: the major targeted;
- `upstreams`: the repositories this one builds on, by their declared names;
- `[test]` with `[test.database]` and `[[test.reads]]`: the languages, files, fence and setup of the
  suite, the store's migrations and those an older release reads all the same, the sibling trees its tests
  read, the paths test files read beyond their imports, and the silence limit of every command run for the
  repository;
- `[projects]` and `[tools]`: units found by their own files;
- `[check]` with `[[check.step]]`: the quick checks enabled and their inputs, the toolchain the
  workspace's formatting runs on, and the static steps, each with the programs a machine needs to run it;
- `[build]` with `[[build.step]]`: the release build;
- `[deploy]` with `[[deploy.step]]`, `[[deploy.hold]]`, `[[deploy.lean]]`, `[deploy.console]` and
  `[deploy.backup]`: the deploy tree, data root, env links, units, health, declared steps, the holds a
  deployment waits on and who joins them, the console screen the deployment probes and backups;
- `[console]`: the browser console the `test console` verb runs against — the commands that bring it
  up and take it down, the one ready read of URL or port, and an optional restart; the ready read
  alone means the console stands elsewhere;
- `[runner]`: the placement endpoint and the variables and files that keep a run here;
- `[events]`: the event hook.

Units are declared by their files: every unit file the `deploy.units` globs find that carries an
`X-BMO-Deploy=` mark (`bot`, `restart`, `binary`, `timer`, `link`, `retire`) is the deployment's to
keep (`docs/deploy.md`, 「The unit links」).

## Events

- **What the testbed tells instead of telling anyone itself.** A fact the caller should hear,
  a deployment failed, a backup did not send, goes to the event hook; what the hook does with it is the
  consumer's.
- **The hook** is the command `BMO_TESTBED_EVENT_HOOK` or the declaration's `[events] hook` names, run
  through `sh -c` with the event's name as its first argument and the payload as one JSON object on
  standard input. With no hook, the event is written on the verb's standard error as one line, its
  name and its payload, and nothing more.
- **A placed machine's events go to the machine's own hook,** since they are the machine's and no
  repository's: `BMO_TESTBED_EVENT_HOOK` where the caller's environment sets it, else the one
  `<data root>/env/testbed.env` names, the file the timed prune's service reads as its environment
  (`docs/deploy.md`, 「The Cargo build directory」). The testbed reads that one variable out of the file as
  the service manager reads it, the last line assigning it, its value trimmed and a value in quotes
  unquoted, and nothing else of the file. No declaration's hook takes them.
- **A slow check's event goes to the machine's hook too,** though its payload names the repository
  checked: it asks the owner's supervisor to act, not the repository's consumer.
- **The nightly round's event is the machine's too** (`docs/suite.md`, 「The nightly round」): it goes to the
  machine's own hook, as a placed machine's do, whatever repositories the round ran.
- **A stalled line's event is the machine's too** (`docs/testbed.md`, 「Memory」): the line is every
  repository's, so `memory-line-held` goes to the machine's own hook.
- **So is a close kept waiting** (`docs/testbed.md`, 「The close line」): a close may wait behind one of other
  repositories, so `close-line-held` goes to the machine's own hook.
- **Where neither names a hook, the machine's events go to the owner's supervisor:** the hook is
  then the running testbed binary's own `notice` (「`notice`」); a program that calls the placement in its
  own process, such as a test harness, has none, and the event is its line. An outage of a placed machine, or its testbed
  left behind the live release, stops every run placed there, and a repository whose whole suite fails on
  its main branch holds every gate that waits on it, and only the owner can act on either. The
  route that tells him is the receiver's instruction queue, the platform's one road for a system notice
  to the owner: it holds the instruction until his supervisor's session can take it, rather than
  handing it to a session that may be at rest, and the supervisor says it in his private room (the
  receiver's `docs/voiced-notices.md`, 「Delivery」). It calls under the testbed's own identity key, and
  under the receiver's own token, which the receiver writes for every process of the machine, where the
  receiver refuses the key, so no secret stands in the testbed's code, policy or settings. The receiver is named here only as the platform's queue of instructions, by its fixed
  API, and nothing of any repository stands with it.
- **The hook never changes a verb's outcome.** It is waited for up to the policy's time, sixty seconds;
  one still running then has its process group ended, and one that fails or overruns is said on a line
  and the verb goes on. A hook that reaches a peer which is down therefore holds a verb a minute at
  most, and the event is not sent again.
- **A deployment sends its outcome events after its outcome is written.** `deployed`, `deploy-failed`
  and `deploy-rolled-back` are sent once the progress record and the record hold how the deployment
  ended, so a reader of either learns the outcome before any hook runs.
- **The payload:**

  | Field | Type | Meaning |
  |---|---|---|
  | `version` | integer | The payload's shape, 1 |
  | `event` | string | The event's name |
  | `at` | string | When, RFC 3339 |
  | `repository` | string or null | The repository's declared name |
  | `root` | string or null | The checkout or deploy tree it happened in |
  | `commit` | string or null | The commit concerned |
  | `summary` | string | One English line saying what happened |
  | `detail` | object | The event's own fields, below |

- **The events and their `detail`:**

  | Event | `detail` |
  |---|---|
  | `deployed` | `commit`, `message` (the reason, the commit's subject where none was given), `previous`, `flaky` (tests with `test` and `unit`), `warnings` (lines), `rollback` (with `by` and `why` where the deployment was `deploy rollback`'s, else null), `urgent` (with `by` and `why` where it was urgent, else null); a follow-up sends none |
  | `deploy-failed` | `commit`, `stage`, `reason`, `rolled_back` (boolean), `journal` |
  | `deploy-rolled-back` | `failed_commit`, `back_to`, `reason`, `answers` (boolean), `journal` |
  | `backup-upload-failed` | `backups`, each with `name`, `step` and `said` |
| `data-backup-failed` | `verb` (`snapshot`, `media` or `prune`), `failures`, each with `step`, `target` and `said` |
| `restore-drill-failed` | `verb` (`drill`), `failures`, each with `step`, `target` and `said`, a count mismatch naming its database, table and both counts |
  | `dedupe-failed` | `failures`, one line each naming a file or the index and what it said, the lines past the policy's count folded into one |
  | `compile-cache-broken` | `said`, what was wrong with the compile cache and what the restart came to. Sent once, until a run has found the cache healthy (「`compile-cache`」) |
  | `releases-pinned` | `releases`, each with `release` and `processes`, each with `pid`, `unit` and `command` |
  | `cargo-target-over-ceiling` | `bytes` (what the directory holds once the prune's enforcement is done), `ceiling_bytes`, `holders`, each with `path`, `by` (`build-lock` for a profile directory whose build lock a build holds, `deployment` for the directory of a running deployment's checkout or build tree, `program` for a checkout's directory a program built there runs from, `turn` for the directory of a checkout whose command holds or waits for a seat of the machine's turn, or `close-line` for the directory of a checkout whose close stands in its repository's close line) and `bytes`. Sent only where the enforcement could not bring the directory under its ceiling: once as it comes to stand over, and again only every two hours it stays over |
  | `placed-unreachable` | `machine` (that placed machine's label), `since` (when the outage began, RFC 3339), `command` (the words of the run that told it), `said` (what `ssh` said). Sent once for each machine's outage, by the first run that found that placed machine not answering and passed on (「The placed machine」) |
  | `placed-recovered` | `machine`, `since` (when the outage began). Sent once that placed machine answers again after an outage `placed-unreachable` told, by the one process that finds it so |
  | `placed-release-failed` | `machine`, `command`, `live` (the live testbed release's commit), `far` (the commit the testbed there names, or null), `said` (what bringing it came to). Sent once for each machine and live release, by the first run whose placed machine answers but whose testbed could not be brought to that release; that run and every one after it passes on down the order. A run that finds the testbed there at the live release clears this, so a failure after it is sent again (「The placed machine」) |
  | `runners-resting` | `repository` (the one resting alone, or null for every one), `why` (naming the log where one was kept), `until` (when the rest ends). Sent once as a rest of that scope begins (「Placement」) |
  | `placed-disk-low` | `machine` (that placed machine's label), `floor_bytes`, `disks`, each with `path` (as the settings name it), `source` (the filesystem's source, the drive itself for a WSL drive mount) and `free_bytes`. Sent once as a disk there comes to stand below the floor, and again only every two hours one stays below |
  | `placed-compile-cache-missing` | `machine` (that placed machine's label), `program` (the compile cache's program name). Sent once as the sweep of the benches finds that program off the search path there, and again only every two hours it stays off (「The placed machine」) |
  | `placed-compile-cache-broken` | `machine` (that placed machine's label), `said` (what that machine's `compile-cache` wrote of what stays broken). Sent once as the sweep of the benches finds that written there, and again only once a sweep has found it gone (「The placed machine」) |
  | `memory-line-held` | `since` (when the stall began, RFC 3339), `waiting` (how many tickets wait), `needed_bytes`, `available_bytes` and `remaining_bytes` (what the waiter needs, the machine has and the running commands may still take; null where the machine is thrashing), `pressure_percent` (null unless it is), `groups` (those holding the most memory, each with `unit`, `description`, `memory_bytes`, `swap_bytes`, `program` and `pid`, the program its largest by name). Sent once a stall |
  | `close-line-held` | `waiting` (the waiting close, its scope and checkout), `blocking` (the close it waits behind, named alike), `why` (as a recorded wait's), `since` (when the wait behind that close began, RFC 3339), `repositories` (those both hold). Sent once for the close waited behind |
  | `disk-trim-failed` | `path` (the build directory the trim was run on), `said` |
  | `build-disk-low` | `path` (the build directory), `free_bytes`, `floor_bytes`, `bytes` (what the directory holds once the prune's enforcement is done), `ceiling_bytes`, `holders`, as `cargo-target-over-ceiling` names them, empty where the directory is within its ceiling. Sent once as a prune leaves the disk below the floor, and again only every two hours it stays below; it counts as recovered only 30 GB above the floor |
  | `full-suite-failed` | `head`, `log`, `step` (the failing setup or static step, or null), `verdict` (the line saying what failed), `failures`, each with `unit` and `package` |
  | `nightly-suites-failed` | `repositories` (how many the round read, the folders passed over left out), `passed`, `skipped` (each a repository's name), `failed`, each with `repository`, `root`, `commit` (or null), `outcome` (`failed`, `not-run` or `passed-again`), `verdict`, `step` (or null), `log` (or null) and `failures`, each with `unit` and `package`. A `passed-again` repository passed on its second run: it stands in `passed` as well, and its `verdict`, `step`, `log` and `failures` are its first run's. Sent once a round has ended where any repository did not pass at its first run |
  | `suite-flaky` | `tests`, each with `test` and `unit`, `units`, `log` |
  | `deploy-check-slow` | `minutes` (from the start of the deployment's check to the gate's answer), `limit_minutes`, `longest`, each with `name`, `seconds` and `tests`, the three parts that took longest; `tests` are the part's longest three of those heard to run long, each with `name` and `seconds`, and empty where none was heard; `preparation_seconds` (the time outside the gate's steps). Sent once by a deployment whose check ran past the policy's time, passed or not, to the machine's own hook with `repository` and `root` named |

## The record

- **What the verbs did is written into one record** on the machine, `record/record.sqlite` under the
  data root's `testbed/`, which every verb writes and the HTTP service reads: the test runs, the
  deployments with their steps and log lines, the restarts, the events of each, and the closes, which
  `close-queue` writes as each ends and `closes` reads; they are kept as long as test runs are.
- **A test run** is written by every `run` that is not placed elsewhere, kind `command`, and by every
  `suite`, kind `suite`, a deployment's gate, the daily whole run and the nightly round among them. It is written once
  its turn has come and ended with its counts; a run ending not run from there on ends `not-run`. A change
  check over several checkouts writes one test run of kind `check` for each repository, its checkout, its
  repository's name, its commit and the checkouts its set saw, as that repository's own check begins; a
  checkout the set never started is written nowhere, and one its stop left a step of without a result, with no
  failed step of its own, ends `not-run`. A run placed elsewhere is written by the
  machine it runs on, a change check over several checkouts among them: its test runs stand in the record of
  the machine that ran its steps, each naming its checkout as it stands there. A change check over several
  checkouts placed elsewhere is also written on the machine that placed it, one kind-`check` run per
  checkout, as it ended there. Such a run begins as the check there begins the checkout's own, takes its
  steps and long tests as they come from there, its moments on this machine's clock, and ends with the code
  the whole set came to; one whose set came to no end there ends `not-run`.
- **A running test run takes its steps and long tests as they come,** a change check's and a suite's alike,
  with no event of its own.
- **A test run carries what it ran on, read as its turn comes:** the checkout's `HEAD`, whether the
  checkout's tracked files stood unchanged against it (`git status --porcelain --untracked-files=no`
  answering nothing), and whether it was a run of the whole suite. A deployment's gate reads them to
  leave its suite out (`docs/deploy.md`, 「What the deploy run does, in order」, step 3); a run written
  before the record held them holds null, which never stands for a passed whole suite.
- **The record's runs and deployments are matched to the machine's processes as it is written to:** a
  member it still holds `running` whose process has gone is ended in that moment, with its own event (a
  `test-run.ended` for a run, a `deployment.changed` for a deployment), its stages, steps and counts as its
  process left them and its `endedAt` the moment it was found gone. Where the machine saw its process go
  the member ends `killed`; where the machine has restarted since it was written it ends `lost`, since the
  record can say nothing of how it ended, and a deployment names beside its outcome which of the two
  it came to. A member standing behind a process that is living is never ended by the match, and
  one that ends itself afterwards is written as it ended.
- **Beside each test run and each deployment the record keeps the machine's mark for the process that is to
  end it:** the machine's boot and the kernel's own moment for its start (`docs/testbed.md`, 「A holder
  that dies lets go」). No route answers it; it is how a later reading tells that process from the next one
  to hold its number. A record file that stands short of the shape its readers ask is brought up to it as the
  record is opened, under the lock that sets a fresh one up.
- **A gate's pass** is written by a deployment whose gate passed, on the machine the deployment runs on
  whatever machine the gate ran on: the repository, the commit, the commit the gate's range began at,
  the heads of the repositories laid beside the tree it judged, the toolchains `toolchain` answered
  there, that machine's label, and when. A later deployment's gate reads it to leave the whole gate out
  (`docs/deploy.md`, 「What the deploy run does, in order」, step 3). It is no member: no route serves it
  and no event tells of it.
- **A test time** is written by a change check that passed on a checkout whose tracked files stood
  unchanged: the repository, the commit, the step, its seconds and when. A later change check reads it to
  tell a test run grown past its measure (`docs/checks.md`, 「The change check」). It is no member: no route
  serves it and no event tells of it.
- **A deployment** is written as the deploy run begins its progress record and changed with it
  (`docs/deploy.md`, 「What a deployment says of itself as it runs」), and every line the deploy run
  says is one of its log lines.
- **A restart** is written by a deployment for every unit it stops or restarts, before it does: the
  unit, the deployment, and one English sentence of why, so the unit reads why it was stopped as it
  starts again.
- **Writing the record never changes a verb's outcome.** A record that cannot be opened or written is
  said on one line of standard error and the verb goes on.
- **Every opener and every writer waits its turn rather than being refused.** The record is kept in SQLite's
  write-ahead-log mode, set as the file is first made, and turning a fresh file into that mode takes it whole:
  SQLite answers busy at once, without waiting, to a connection whose wait could deadlock with another
  doing the same. So whoever opens the record sets it up holding an exclusive lock on the file
  `record.sqlite.lock` beside it, one opener after another, and every write takes the record's write lock as its
  transaction begins, waiting as long as another writer holds it, rather than reading first and being refused
  when it comes to write.
- **What it keeps:** test runs, deployments, their log lines, restarts, gates' passes and test times for the policy's days, and
  events for the policy's window; older ones go as the next one is written.

## The HTTP service

- **It only reads.** Running anything is the verbs'; the routes serve what the record holds and the
  lanes as they stand. `serve` starts it (「`serve`」).
- **Every route takes the bearer token,** `GET /health` included, and answers 401 `unauthorized`
  without it, its `next` saying to send the token as the bearer. The one token is the service's alone:
  a caller is never told apart from another, and no row it answers is owned by a person or a unit, so
  the delegation chain's reach has nothing to judge here.
- **A failure answers the application SDK's refusal shape:** `code`, `error`, an English sentence saying
  what is wrong, `whoMay`, who may do what was refused, and `next`, the step the caller takes instead,
  each of the last two left out where there is none. `unauthorized`, `no-route`, `not-found`,
  `bad-request` and `gone` each carry a `next`: send the token, call a route this document states, list
  the collection and name a key it answers, ask with the query the route takes, read the collections
  again.

### Routes

| Method and path | Answers | Codes beside `unauthorized` |
|---|---|---|
| `GET /health` | the health | |
| `GET /events` | the event stream, or a page of events to `Accept: application/json` | `bad-request`, `gone` |
| `GET /queues` | a page of the two lanes, the wide one first | `bad-request` |
| `GET /test-runs` | a page of test runs, newest first, narrowed by `checkout` | `bad-request` |
| `GET /test-runs/{testRunId}` | one test run | `not-found` |
| `GET /deployments` | a page of deployments, newest first | `bad-request` |
| `GET /deployments/{deploymentId}` | one deployment | `not-found` |
| `GET /deployments/{deploymentId}/log-lines` | a page of the deployment's log lines, oldest first | `bad-request`, `not-found` |
| `GET /restarts` | a page of restarts, newest first, narrowed by `unitName` | `bad-request` |

- **A list pages by `after` and `limit`.** `after` is the id of the last item of the page before, so
  a list newest first goes on to older ids and one oldest first to newer ones; `limit` is the policy's
  default where none is named and never more than its ceiling. The lanes are always two, and answer
  whole up to the limit.
- **A path that names no route** answers 404 `no-route`; a service failure 500 `failed`.

### Members

Every member has one shape wherever it is answered: alone, in a page, inside an event.

- **Health:** `ready` (boolean), `reason` (string or null, null when ready), `version` (the
  workspace's). It is not ready while the record cannot be opened.
- **Queue:** `name` (`wide` or `narrow`), `width` (integer, the lane's whole width, which a holder of
  every seat runs on), `holders` (a list of queue entries, one for each seat held, in the seats'
  order, the lane's deployment's seat last, so a holder of several seats stands in it once for each; the
  wide lane's lists the short commands' holders after these, then those of the short commands past their
  time, and its `waiting` the short commands' waiters after its own; each lane's `waiting` ends with the runs
  waiting off this machine),
  `holder` (the first of `holders`,
  or null where no seat is held), `waiting` (a list of queue entries, in the order they will be
  served), `placed` (a list of queue entries, one for each run of this lane this machine placed on
  another machine and has not seen end, in the order they were placed; 「A run placed elsewhere stands
  here too」).
- **Queue entry:** `scope` (string or null, the caller's opaque scope from `BMO_TESTBED_SCOPE`),
  `checkout`, `command` (one line), `pid`, `askedAt`, `heldAt` (null while waiting), `machine`
  (string or null: the label of the machine a placed run runs on, null for an entry of this machine's
  own seats and line), and the booleans `front` and `next`, and `kept`, always false, since no place is
  kept for a waiter that left, and `waitingFor`: why it waits, null for a holder, a placed run and a waiter
  that has not looked for a seat yet, else an object whose `reason` is `full` (every seat held), `behind`
  (others go first), `memory` with `neededBytes`, `availableBytes` and `remainingBytes` (what the running
  commands may still take), or `thrashing` with `percent` (the memory pressure); `places`: for a run waiting
  for a place off this machine, an object for each place that took none, with `place` (its label) and
  `refusal`, whose `reason` is `full`, `loaded`, `unreached`, `diskLow`, `lacking` with `programs`, `resting`
  with `untilMs`, or `unsendable` with `why`, empty otherwise; and `staysHere`: under a placement order
  leaving this machine out, why the run is here, null otherwise: `absolutePath` (it names a path outside its
  checkout, or its shell line does not read), `localNeed` (it needs a file or variable of this machine),
  `ignoredFolder` (started in a folder git ignores), `resultFiles` (a build whose result files must stand
  here), `testConsole`, `deployStep` (a deployment's declared build step), `ownSteps` (the testbed's own quick checks and a whole run's setup commands),
  `caller` (its caller keeps it here) or `noPlace` (no other place can take it, or none took it and it is run here).
- **Test run:** `id`, `kind` (`suite`, `command` or `check`), `checkout`, `repositoryName` (string or null),
  `commit` (the checkout's `HEAD` as the run began, or null where git could not tell), `whole` (boolean
  or null: true for a suite run of every unit, with no range, no word naming a path and no word for the
  runner; false for any other run), `clean` (boolean or null: whether the checkout's tracked files stood
  unchanged against its `HEAD` as the run began, null where git could not tell), `set` (a list or null: for a
  run of kind `check`, every checkout its set saw in the order it was given, each with `repository`, the name
  its declaration gives, `head`, the commit its `HEAD` stood on, `since`, the commit its change was read
  from, `left` (a list or null: the browser test files its check left out) and `trees` (a list or null: the
  commits of the trees outside the checkout its build reads by a path, null where they could not be told or
  the checkout held untracked files) and `outside` (a list or null: the repositories of those trees and of the
  declared sibling trees, one each with `repository`, `commit` and `open`, a digest of the changes and untracked
  files it held or null; null where one could not be told); null for a run of any other kind and for a check written before the record held it), `command` (the words
  run, as one line), `scope` (string or null), `unitName` (the unit it runs in, from `BMO_DEPLOY_UNIT`,
  or null), `pid`, `state`, `passedCount`, `failedCount`, `skippedCount`, `logPath` (empty once
  the log no longer stands, removed by the prune or by `delete-log`), `startedAt`,
  `endedAt` (null while it runs), `steps` and `longTests`. `whole` and `clean` are null for a run written
  before the record held them, and both lists are empty for one.
  - `steps` are a change check's steps in the order they began, each with `name`, `state` (`running` or
    `ended`), `exitCode`, `waitedMs`, `spentMs`, `startedAt` and `endedAt` (the first three null until it
    ended). A run of any other kind has none, and a step left out as covered is none.
  - `longTests` are the tests that ran long, the longest first and no more than the policy keeps, each with
    `name`, `seconds` and `runningSince` (null once it ended; until then `seconds` is how long it has run).
    A test is timed where its runner names it: Cargo's once it has run for over 60 seconds, bun's from the
    time on its result line past the policy's seconds.
  - Its `state` is `running`, then one of `passed`, `failed`, `not-run`, `killed` or `lost`. A run whose
    process went without ending it is ended `killed` where the machine saw it go, and `lost` where the
    machine has restarted since the run was written (`docs/testbed.md`, 「A holder that dies lets go」);
    one read before the record matches it to the machine is answered `gone`.
- **Deployment:** `id`, `repositoryName` (string or null), `unitName` (the deployment's unit, or
  null), `pid`, `commit` (string or null), `state`, `plan` (the stages it means to pass), `stages`
  (each with `stage` and `startedAt`), `steps`, `rolledBack` (boolean), `rollback` (with `by` and `why`
  where `deploy rollback` asked it, else null), `urgent` (with `by` and `why` where it waits on no hold, else
  null), `held` (a list, each with `id`, `repository`, `said` and `since`; empty where it waits on no hold),
  `containedIn` (the live commit, already containing the commit
  asked for, where the deployment laid nothing down, else null), `stoppedFor` (string or null), `reason`
  (string or null), `startedAt`, `endedAt` (null while it runs).
  - Its `state` is `running`, then one of `live`, `rolled-back`, `failed`, `stopped`, `killed` or `lost`. A
    deployment whose process went without ending it is ended `killed` where the machine saw it go, and
    `lost` where the machine has restarted since it was written (`docs/testbed.md`, 「A holder that dies
    lets go」); one read before the record matches it to the machine is answered `gone`.
  - `stoppedFor` is the code of why it did not go live: the stage it stopped in (`check`, `backup`,
    `tree`, `build`, `before`, `restart`, `stay-up`), or `refused` for a refusal; null while it runs,
    once it went live, and once the record has ended one whose process went, whose stage it had reached
    stands in `stages`. `reason` is the sentence beside its outcome.
- **Deployment step:** `name` (its declared English id), `stage` (string or null), `part` (`snapshot`,
  `pack`, `check` or null), `state` (`ahead`, `running` or `ended`), `exitCode`, `waitedMs`, `spentMs`
  (each null until it ended), `startedAt` (null while ahead), `endedAt` (null until it ended).
- **Log line:** `id`, `at`, `text`.
- **Restart:** `id`, `unitName`, `deploymentId`, `reason`, `at`.
- **Command run,** what `run`, `check` and `suite` print with `--json` and the running tools answer:
  `exitCode`, `logPath` (the absolute path of the log here: for a run placed elsewhere the copy brought
  here, and empty where it could not be brought),
  `waitedMs`, `spentMs`, and `testRunId` (the test run it wrote, or null for a check or a run placed
  elsewhere). A run that waited on several machines and went to a placed one answers its wait and its run as
  `BMO_TESTBED_TIMES` has them; a run placed without waiting here answers 0 for both. `parts`, on a
  `suite` run here and on `check static`, lists what each part took as `name` and `millis`: each unit of a
  suite and the build before them, each step of a static check. It is left out where there is none. A part
  carries in `longTests`, the longest first, the tests of it heard to run long, each with its `name`, its
  `seconds` and a null `runningSince`; it is left out where none was heard. Only what a test runner says of a
  test's time is heard: Cargo names a test only once it has run past 60 seconds.

### The event stream

- **`GET /events` is the service's one stream,** of these kinds, each event's data the member as a
  `GET` answers it at the time:

  | Kind | Data |
  |---|---|
  | `queue.changed` | the queue whose holders, line or placed runs changed |
  | `test-run.created` | the test run as it began |
  | `test-run.ended` | the test run as it ended |
  | `deployment.created` | the deployment as it began |
  | `deployment.changed` | the deployment after each change of its record |
  | `restart.created` | the restart |

- **A lane's change is seen by the service itself,** which reads the lanes every second of the
  policy's and writes a `queue.changed` event where a holder, a line or a placed run differs from the
  last reading, a waiter's `waitingFor` and `places` alone being no difference. A reading whose events could not be written is said on standard error and does not become
  the last reading, so the next reading writes the change again, as the lanes then stand; no change is
  lost to a record that could not be written for a moment.
- **A reader resumes** with `Last-Event-ID` or `after`, and narrows with `kinds`, a comma-separated
  list. The window is the policy's; a resume from before it answers 410 `gone`.
- **To `Accept: application/json`** the same events are a page by `after` and `limit`.
- **A comment line every fifteen seconds** keeps the stream open.

## The harness plugin

- **`bmo-testbed mcp` is the MCP server and `bmo-testbed` its skill,** under `plugin/skills/`, telling
  a harness how to use it. A harness's first use is to run its heavy test or build command
  through `testbed_run`, so it waits in the machine's one queue, and to read the run's counts and log
  with `testbed_test_run`.
- **Its tools are exactly these,** each a thin call through the client or of one verb, their inputs and
  outputs stated under `x-tools` in `docs/openapi.json`:

  | Tool | Calls | Answers |
  |---|---|---|
  | `testbed_queues` | `GET /queues` | a page of queues |
  | `testbed_test_runs` | `GET /test-runs` | a page of test runs |
  | `testbed_test_run` | `GET /test-runs/{testRunId}` | a test run |
  | `testbed_deployments` | `GET /deployments` | a page of deployments |
  | `testbed_deployment` | `GET /deployments/{deploymentId}` | a deployment |
  | `testbed_run` | `bmo-testbed run --json --`, in the checkout named, in the narrow lane where `queue` names it | a command run |
  | `testbed_check` | `bmo-testbed check --json`, in the checkout named, from `since` where named; over several checkouts, each a `--checkout` with its own `since`, where `checkouts` names them | a command run |
  | `testbed_suite` | `bmo-testbed suite --json`, in the checkout named | a command run |

- **A tool that fails** answers a tool error whose text is JSON: `status` where a route answered,
  `code` and `error`, and the `whoMay` and `next` the route answered. Arguments that are not the tool's
  shape are `bad-request`; a service nothing answers at is an error with no `code`.
- **It sends no notifications,** since the service keeps no subscriptions.

## The hosted deploy tool

- **One tool the tool host runs,** in bmo-pocket's call protocol 1 (bmo-pocket's `docs/mcp-host.md`,
  「Placed tools」): the tool `deploy`, whose entries are each shown to a session whose record holds the
  capability `deploy`, and which act for a session `deploy` refuses (`docs/deploy.md`, 「The hosted deploy
  tool」). It serves no resources. Each entry has its own input schema and manual beside the manifest, and
  each schema takes no argument but those named here.
- **`testbed/deploy`** puts a commit live. Its arguments are `repository`, `commit` and `why`, strings and
  required, `dry_run` and `attach`, booleans, and `first` and `urgent`, strings. Its manual, `manual.md`, says how a
  supervisor calls it and when: the waiting deployments read first, a repository put live once no related
  work is left, and what is done once a deployment went live or did not.
  `attach` starts nothing and answers the outcome of the newest deployment of the commit the testbed's
  record holds. `first` marks the deployment first in the deployment line with that reason, the
  session record's `holderName` as who; where a deployment of the same repository and commit already
  waits, the call raises it and follows it instead of starting another.
- **`testbed/deploy_waiting`** puts every repository's waiting main branch live in one call, each repository
  whose live commit is not its main branch's head (`docs/deploy.md`, 「Every waiting main put live:
  `deploy_waiting`」). Its arguments are `why`, a string and required, and `dry_run`, a boolean.
- **`testbed/deploy_cancel`** cancels a deployment of a repository and commit still waiting, through `deploy
  cancel` (`docs/deploy.md`, 「A waiting deployment cancelled: `deploy_cancel`」). Its arguments are
  `repository`, `commit` and `why`, strings and required.
- **`testbed/deploy_rollback`** takes a repository back to a release that still stands, through `deploy
  rollback`, and follows it as `testbed/deploy` follows a deployment (`docs/deploy.md`, 「A repository taken
  back: `deploy_rollback`」). Its arguments are `repository`, `commit` and `why`, strings and required, and
  `urgent`, a string.
- **`testbed/deploy_history`** reads the deploy history as `deploy history` prints it. Its arguments are
  `repository`, a string, and `limit`, a whole number. It is read-only, reached by `call`.
- **`testbed/deploy_history_set` and `testbed/deploy_history_remove`** take any arguments and refuse every
  call: the deploy history is the system's record, which nobody may change (`docs/deploy.md`, 「The deploy
  history: `deploy_history`」). Both are read-only, reached by `call`.
- **A deployment a hold keeps** answers at once, unless the call asked `attach` or `urgent`: a first line
  beginning `held:`, what it waits on, that it goes out by itself and how to call it urgently or wait for it,
  not marked an error.
- **Its answers** are text. A deployment that went live answers a first line beginning `live:`, naming the
  commit and its subject, and a rollback's second line begins `rollback by`. A deployment that laid nothing
  down answers a first line beginning `unchanged:`, never `live:` for the commit asked, then `live:` naming the
  commit live, which already contains it, and a line naming `testbed/deploy_rollback`; `deploy_waiting` answers a line for each repository, `deploy_cancel` a first line
  beginning `cancelled:`. A deployment that did not go live, a refusal and arguments that do not read
  answer text marked as an error, `isError`; the refusals of `deploy_cancel` and of the history's changes
  say who may act and the next step. A dry run answers what would be done.
- **Its entries declare `ends_at_stop`,** so a call of one does not hold the tool host's stop, and a
  deployment goes on. `deploy` and `deploy_waiting` declare `idempotent` too, so an `--async` call of one is
  taken up again by the next host, starts nothing and answers the outcome (`docs/deploy.md`, 「The hosted
  deploy tool」). Any other call the stop ends is answered as failed.
- **The testbed's own deployment places it** from the release's `tools/deploy/.placed/` into the tool
  host's registry, for the service `testbed`.

## Placement

- **Where a heavy run goes is the machine's placement:** the default is local, so a testbed with no
  placement runs everything where it was started. A placement is one of two members: a placed machine
  the settings name, reached over `ssh`; or a placement endpoint asked over HTTP. The endpoint is
  `BMO_TESTBED_PLACEMENT` where set, else the declaration's `[runner] placement`; the settings are `<data
  root>/env/placement.toml`. The variable is read first, then the settings file, then the
  declaration.
- **A second run of a failed step goes back to where its first ran,** named by `BMO_TESTBED_BACK_ON`, so
  what that run built is built once. Named `local`, it stands in this machine's line alone. Named a placed
  machine of the order, it goes there though that machine is loaded and waits in its line where every seat is
  held, and uses the bench as it was left where it stands at the same state. Where that machine does not
  answer, cannot be brought to the live release, has a disk below the floor, holds the bench at another state
  for others, ends before the run's turn or drops the connection, the run goes by the order without it. A name
  the order does not hold goes by the order, and so does `runners`: what a run built on GitHub Actions'
  runners does not stand once it has ended.
- **A run started on a placed machine is never placed again:** the remote side runs it inside a held
  turn of its own, and the `placed` verb marks its run with `BMO_TESTBED_PLACED`.
- **A run inside a held turn, or inside a whole run's unit, is never placed.** A deployment's own heavy
  work — its gate and its Cargo release build — goes to a placed machine the settings name
  (`docs/deploy.md`, 「Where a deployment runs」), the release build coming back here only where a binary
  built there asks for a newer C library than this machine's, and not at all under an order leaving this machine
  out whose `last_resort` is `wait` (`docs/deploy.md`, 「Where a deployment runs」); anything else a deployment's unit
  runs stays where it is. Where the order leaves this machine out, a whole run's and a
  nightly round's static steps and suites, and the suites `dependents --run` starts, are placed all the
  same: each is started with `BMO_TESTBED_PLACED=here`.
- **A run whose environment sets a variable its checkout's declaration names in `[runner]
  local_variables` is never placed,** said on a line naming the variable. A placed run carries none of
  the caller's environment but its place in the line, and what such a variable names, a server on this
  machine's loopback address among them, only this machine reaches. The variables a repository's runs
  read are that repository's to name, so the platform's own addresses every session carries keep
  nothing here.
- **A run started in a checkout holding a file its declaration names in `[runner] local_files` is never
  placed,** said on a line naming the file. The copy carries no file git ignores, and what such a file
  names, a test environment pointing at servers on this machine's loopback among them, only this machine
  reaches.
- **A run started in a folder the bench copy leaves out is never placed,** said on a line naming the
  folder: one git names as ignored in its checkout, or one inside such a folder, which the copy
  (「The placed machine」) does not carry, so the bench would not hold the folder the command runs in. A
  run placed from any other folder runs in the same folder of the bench (`docs/testbed.md`, 「A run on another
  machine」), the `placed` verb's `--dir` and the endpoint's `directory` naming it.
- **A Cargo command or a `step` naming what only this machine holds is never placed.** Its absolute paths may
  name the top of the checkout it runs from, by any spelling that leads there, and what stands below it: the
  command goes, and each such path is written there as the bench's own (「`placed`」). A step running the testbed
  itself by its path goes too, sent as `bmo-testbed`, which each machine finds as its own. It stays here where a word
  holds any other absolute path but a device's under `/dev/`, a path under this machine's home, a path that
  leaves the checkout through `..` after its top, or a file below the top that git ignores, and where the line
  of its `sh -c` does not read. A relative path is not judged. A `run` is not held by the paths it names; those
  naming its checkout are written as the bench's too.
- **A run kept here for what it is says why before it stands in this machine's line,** on one line of its
  standard error that also says how to start it so it may go. Said for a `run` holding a front-end build; for
  a compiling Cargo command or a `step` naming what only this machine holds; for a Cargo command that
  compiles and whose product is read here, with the `--compile-only` command that may go where that is taken on
  it; and for a `run`, a compiling Cargo command, a `suite` or a change
  check whose caller set `BMO_TESTBED_PLACED` itself, started outside a held turn and a deployment's or a
  whole run's unit. It is written only where the run could have gone: under settings whose order names a
  placed machine or names `runners` ahead of another place, or under a placement endpoint. A run kept by a variable or a file of its declaration says
  its own line. `classify --json` answers a Cargo command's line before it starts
  (「`classify`」), so a caller that filters the output learns it before the wait.
- **A short `run` or Cargo command stays here under a placed machine's settings,** unless the order leaves this
  machine out, while a short command's seat here takes it now: its kept runs on this machine, or a `cargo test`'s kept test times here with nothing left
  to compile, show it to be short (`docs/testbed.md`, 「The lanes」), a
  seat is free with nobody waiting for one, this machine is not loaded and the run is no deployment's. The
  order is not asked. A `suite` and a change check follow the order whatever their records say.
- **The runs that can be placed** are a `run`, a `suite`, the change check and the Cargo verb's `test`,
  `check` and `clippy` and any command given `--compile-only` (`docs/testbed.md`, 「A run on another
  machine」, which also names the runs that stay here and why). The consumer check of a change check moves to a placed machine the settings name
  where their order names this machine too or leaves it out (below), and never to an endpoint (`docs/checks.md`, 「The consumer check」).
- **The settings put the machines in order** (「The placed machine」, `order`): each placed machine and this
  machine, `local`. A run goes to the first in the order that takes a run now, a seat of its lane free, nobody
  waiting for one and the machine not loaded (`docs/testbed.md`, 「A run on another machine」). Where none does,
  it waits in the line of the last in the order that answered and is not loaded, this machine among them.
- **Runners the order names a place after take a run at their place in it.** A run that can be sent to them
  goes first to a place before them that takes it now, chosen by `balance`; else it is pushed to them at
  once, and they have it alone, this machine's line and every other place untouched, until they pass it on or
  their lead after the push is over (`policy/runners.toml`, `lead_seconds`). A run whose jobs are only late,
  every one taken by a runner, none failed and at least half at their command, is theirs until the longer
  `preparing_seconds` after the push, and one line says which job and step it waits on. They pass it on where no
  seat of theirs is free, they rest, their binary is being built, the run cannot be sent, or a job of it fails
  or the run ends before its command. It is then placed and waited for among the places as below, the runners still in the race where
  they may yet take it, and it runs once. A short run that stays here, a caller sending words of its own and,
  where the order names `local`, a run of a program this machine lacks are never sent to them. Each run that
  does not go to them for one of these, or whose wait is over, says why in one line of its standard error,
  jobs no runner has taken told apart from jobs late in preparing.
- **With `balance` at `soonest`, its default, a run goes to the place it is expected to end on first.** Among
  the places that answered, are not loaded and have a seat free, this machine among them, the seconds expected
  at each are the command's usual reused seconds times the machine's pace, plus, where the run makes a Cargo
  build the machine does not hold, the usual seconds such a build from nothing adds, times the pace. Places
  expected alike go to the least full, then the earlier in the order. Where nothing says how long the command
  takes reused, or for one that builds how long from nothing, and where no place has a seat free, the run is
  placed as with `even`. A Cargo verb's command, a suite and a change check of a Rust workspace ask each
  machine, in the same `status --fill`, whether the checkout's build of their kind stands there; this machine
  reads its own (「`status`」).
- **The order leaves this machine out** where it does not name `local`, and names `runners` or the settings'
  `last_resort` is `wait`.
- **Where the order names `local` and no place has a seat free, a run placed by `soonest` stands in this
  machine's line,** looking on as below, and joins no other machine's line.
- **Where the order does not name `local` and holds two machines or more, a run placed by `soonest` that
  finds no seat free on any stands in no machine's line:** it asks them again at the mover's pace, saying every
  half minute that it waits, and is placed as above once one has a seat. A machine that did not take it is gone
  to again once it has rested as a mover's failed try rests. A set walking `combined_order` waits the same way.
- **A run waiting so stands in the lane's line of the runs waiting off this machine,** which holds no seat here
  and closes no lane to anyone; `status` and `GET /queues` list it among the lane's waiting. Its entry keeps,
  for each place, why it last took no run: full, loaded, not reached, a disk below the floor, a program it
  lacks, the runners resting and until when, or the run not sent there.
- **A run of an order that leaves this machine out is waited for as one of an order naming this machine is**
  (below), the line of the runs waiting off this machine standing in place of this machine's line: the runners
  join once it has waited there `after_seconds`, and it runs once, on the place that has a seat first. It is
  waited for so whatever it is, short or of a program this machine lacks. Its standard error says while it
  waits why each place takes it not.
- **Where no place takes such a run, `last_resort` says what becomes of it.** `local`: once every place has
  answered and none is worth waiting for, it runs here; a place only full or loaded, a bench in use among them,
  is worth waiting for, and so is a runners' seat. `wait`: it waits on, and looks at the runners again once a
  rest of theirs ends or after a run of its own there was late; where no place will ever take it, each lacking a program or not sent the run, or each
  has lost it once, it says so and ends not run, code 75. Under either, a run whose harness is gone while it
  waits ends so too. A set walking `combined_order` waits on under `wait` the same way.
- **What says how long is the turns kept on the asking machine** (`docs/testbed.md`, 「The result」): of every run
  it ran or placed, the machine, the checkout, the command, the seconds without waiting and whether it built
  from nothing. A suite is kept under the name its turn is taken under, and a change check placed whole, over
  one checkout or several, under a name of its own. Where nothing told whether a run in a Cargo workspace built
  from nothing, that stays unknown: the run says nothing of a machine's pace nor of a run that builds, and its
  seconds count only for a run of its command that makes no build. A run the machine failed, killed, hung, cut
  off or not run, is not kept. A machine's pace is the median, over the commands two or more machines have run
  often enough, of its usual reused seconds against the command's typical seconds, the median of theirs each
  divided by its machine's pace; paces and typical seconds are settled together in the lane policy's rounds, and
  the middle pace counts as 1, as does a machine with no such record. The median of an even number is halfway
  between its two middle ones. Only turns ended within the lane policy's days are read, so a machine that grew
  slower or faster is seen. A machine found slow still gets the runs the others have no seat for, and once its
  turns are older than that it counts as usual again and is tried anew.
- **A run choosing between places says why on one line of its standard error:** the place, and that it is
  expected to end soonest there with the seconds, beside the next best place and its seconds, stands least
  full, comes first in the order, or is the line to wait in.
- **With one placed machine left to go to, a run making no such build does not ask it before the run is its
  turn;** with two and more they are all asked at once, their `status --fill` of the run's lane, this machine's seats and load read from its
  lanes and its kernel. The choice is made once no answer still to come can change it; a second after a placed
  machine first answers that it takes the run, so one slow to answer holds nothing back; or after the time the
  connection's question is given at the latest. The calls still out are let go. A machine passed over is said
  as it is passed: one full or loaded on the line that it takes no run now, one that did not answer by then as one that
  cannot be reached, which begins its outage (「Events」). A machine before this one in the order that takes a
  run keeps the machines after this one from being asked. Once the chosen machine turns the run away, those found
  loaded or not reached are not tried again; one that had not answered may be, and is then said again.
- **The machine chosen is then asked its `status --free`, of the run's lane, before its bench is made ready;**
  an answer that does not say the machine takes one counts as one saying every seat is held or waited for, the
  line it gave saying why passed on. A machine loaded past its share takes none wherever it stands, and neither
  does one whose disk stands below the settings' free floor: the disks there — the build directory's and each
  the settings name (「The placed machine」) — are read with the lane answer, and one reading below the floor
  first sweeps the benches there (「The placed machine」), which gives space back to the machine turned away for
  want of it, and then passes the run on, and where the build directory's disk is the low one that machine's
  prune is started (`docs/deploy.md`, 「The Cargo build directory」); the line saying why naming the disk, its source and its free space,
  while a disk whose free space does not read counts as above the floor. This machine's own disk stops nothing.
- **A run needing programs goes only to a placed machine whose `PATH` finds every one,** the programs of the
  steps it will run (`docs/declaration.md`, 「`[[check.step]]`」), asked by `command -v` in the `ssh` shell that
  runs it, once the machine is found on the live release; a run needing none asks nothing. A machine lacking one
  is named on a line with what it lacks and passed over; one that does not answer the question is one not
  reached. **A run needing a program this machine lacks never stands in this machine's line:** where the order
  leaves this machine out it is waited for as any other (above), and elsewhere the machines of
  the order are all asked at once what they lack, and it walks those that lack nothing. Where every one of those
  that answers is loaded it says so once and waits for one; where none takes it for any other reason it runs
  here, which says what is missing. A set placed whole needs the programs of every checkout's steps, and where
  no machine has them all it runs here, each such step going on its own. The placement endpoint is told nothing
  of programs.
- **A machine that does not take the run is left out and the choice made again among the rest;** where no
  machine of the order takes it, it runs where it was started. A placed machine whose testbed is not this
  machine's live testbed release is brought to it (「The placed machine」); one that cannot be reached, whose
  testbed cannot be brought there, or whose connection breaks under the run passes the run on, and the first run
  that finds it not answering sends an event (「Events」). The placement endpoint chooses for itself and is told
  nothing of the order.
- **Where the order names this machine and placed ones, a `run`, a `suite` and a compiling Cargo command wait
  on all of them at once,** never in one placed machine's line alone. Where the way the run chooses a machine,
  as the settings choose, names a placed one, and that one has a seat free, takes the run and has the memory
  it needs, it is sent there first, and stands in this machine's line too where it has not started within the
  head start; one that turns it away is left out and the choice made again. Every other such run stands in this
  machine's line at once, and while it waits there it looks at each placed machine of the order and moves
  (`docs/testbed.md`, 「A run on another machine」). Whichever has a seat for it first runs it, once; a far side
  holds its seat until it is told to go (「The placed machine」), and every call to another machine is let go
  once the run is settled. Of the machines that have a seat for a waiting run at once, it goes to the one it is
  expected to end on first, whether each held its build being as the run first chose, nothing asked again, and
  a run that moves says why on the line a choice says (above). A run that went to a machine and lost its connection is raced again from its
  beginning without that machine, and runs here where none is left, or ends not run under `wait` (above). A change check and a set, and every run
  under an order naming one place alone that does not leave this machine out, or the placement endpoint, are
  placed before they stand.
- **With `balance` set to `even` in the settings, a run goes to the least full machine instead:** each machine of
  its order is read for how full its lane stands — its seats held and the runs waiting for one, beside its seats,
  the calm seats among them while it is calm (`docs/testbed.md`, 「This machine's lane settings」) — this machine
  from its own lanes and every placed machine at once from its `status --fill`, each weighed as its share of its
  own seats, so the machines share the runs whatever their sizes. A placed machine that is loaded, or had not
  answered when the choice was made (as above), is passed over, and so is one that cannot be reached where another
  placed machine answers its fill; where none does, it weighs as a full lane, so it is still tried and its outage
  told. This machine, loaded, is passed over only for a placed machine with a seat free, since a run waiting in
  another machine's line starts no sooner than one waiting here; two that stand alike go to the first of the
  order; and a change check, a set and a run that names one machine alone wait in the line of the machine they
  go to. A placed machine whose testbed does not answer `--fill` yet is read from its `status --free`, a free
  seat as an empty lane and a full one as a full lane, until it is brought to the live release. Where every
  machine is passed over, the run runs where it was started. A set chooses among `combined_order` the same way.
- **Where the order names this machine and placed ones, or leaves this machine out, a change check is not
  placed whole:** it runs here, its
  test files' steps and the steps naming a lane as `step` verbs and its Cargo commands as the Cargo verb, each
  waiting on all of them on its own; where the order leaves this machine out, every declared step does. The
  testbed's own quick checks stay here. A change check over several checkouts does so where `order` and
  `combined_order` each name this machine and another place, and where `order` names `runners` and
  `combined_order` names them too or `local` alone; a close's runs so in its benches here (「The close's
  benches」).
- **Otherwise a change check over several checkouts is placed as one set** wherever the settings name a placed
  machine that takes it. It walks `combined_order` (「The placed machine」), whose default is every placed machine
  and not this one, as any run walks `order`: the first that takes it now, else the line of the last that
  answered and is not loaded, however long that takes; a loaded machine or one whose disk stands below the free
  floor turns it away as any run. Where a machine cannot be reached, or its testbed cannot be brought to the
  live release, the set passes on to the rest of `combined_order`, on the line naming the machine, as any placed
  run does. It runs here only where `combined_order` names `local` and the walk comes to it, or where no machine
  of it takes the set; where the order leaves this machine out, `last_resort` is `wait` and `combined_order`
  does not name `local`, such a set waits and is walked again, ending not run where it is let go or no machine
  of it can ever take it.
- **A testbed whose settings name no placed machine runs the set here,** in this machine's own turn, as the
  change check over every checkout by its path, the same check a placed machine runs; so does a set kept
  here by a variable or a file (below) where no placed machine is named.
- **Every other placement refuses the set,** exit code 1, on a line saying why, and runs nothing: the
  placement endpoint, whose request carries one checkout; and, where the settings name a placed machine
  whose `combined_order` does not name `local`, a run whose environment sets a variable one of the
  checkouts' declarations names in `[runner] local_variables`, or a checkout holding a file its
  declaration names in `[runner] local_files`, the line naming the variable or the file. Where
  `combined_order` names `local`, such a set stays here as such a run does.
- **The set is laid in one bench and run there by one `ssh` command:** every checkout made ready at its own
  place under the bench root, its commit with its open files over it, and every tree any of them reads by a
  path laid beside them once; a tree whose place is one of the set's checkouts is that checkout and is not
  copied over it. A checkout with a setup line, a project to install or a `[test].setup` step, has its setup
  run in its own bench through the `placed` verb's `--setup`; the set then runs through the `placed` verb in the first
  checkout's bench, as the testbed's change check there over every checkout by its path from that bench,
  knowing every bench and tree laid, but that a shared repository any checkout of the set declares is known
  once, by the registry's copy: another copy of it is among the run's checkouts for none of them, whichever
  reads it (「The placed machine」). It stands here as one placed run, under the first checkout.
- **In the crates the placement is a trait** in `core`. Two of its methods say whether heavy work waiting here
  may move, a run's and a set's, which the placed machines alone answer with yes; three place. The first is
  asked with the run's words and lane and answers here or elsewhere with an exit code; the local placement,
  always here, is the default, the placement kept here by a variable says so and answers here, and the placed
  machines, which walk their order, and the HTTP placement in `cli` are members of it. A second takes beside
  them the run's own turn here, to be taken while the placement still looks elsewhere; its default places as
  the first does and then takes the turn, and the placed machines alone do both at once. The third is asked
  with a change check's set of checkouts, and its default refuses the set on a line saying the placement
  carries one checkout; the local placement keeps it here, the placement kept here by a variable keeps it here
  where it was made knowing no placed machine is named or that `combined_order` names `local` and refuses it
  naming the variable otherwise, and the placed machines walk `combined_order`. One member stands for every
  placed machine the settings name, holding the orders they are walked in; what one machine does is a type of
  its own, of which it holds one for each.

### The placed machine

- **The settings** are one TOML file, `<data root>/env/placement.toml`, naming any number of machines. The
  top-level keys name the first machine where they hold a `destination`, and each `[[machines]]` table names
  one more, in the order written. A table takes every key below but `order`, `combined_order`, `balance` and `last_resort`,
  which stand at the top level for all of them, and it must name a `destination`. No two machines bear one
  label and none bears `local`; a file that breaks either rule, or holds a table naming no `destination`,
  does not read. A `[runners]` table stands apart from the machines (「GitHub Actions' runners」, below).

  | Key | Type | Default | Meaning |
  |---|---|---|---|
  | `machine` | string | the destination | The label the lines name the machine by |
  | `destination` | string | none: placement paused | The machine as this machine's `ssh` reaches it. Where neither the top level nor a table names one, placement is paused (below) |
  | `bench` | string | `~/.local/share/bmo/bench` | The runs' bench root there: every tree a run copies over stands under it at the path it has under this machine's home |
  | `deploy_bench` | string | `~/.local/share/bmo/deploy-bench` | The deployments' bench root there: every tree a deployment copies over stands under the folder of its repository's name in it, at the path it has under this machine's home, the bench itself at its repository's one place (「A deployment's bench stands apart」) |
  | `close_bench` | string | `~/.local/share/bmo/close-bench` | The root of the benches a close's check runs in, there and on this machine (「The close's benches」) |
  | `consumer_bench` | string | `~/.local/share/bmo/consumer-bench` | The root there of the trees a consumer check is built from: one clone of each repository at the path it has here, handed commits and never checked out, and under `asks/` a folder of each build's plan, removed once a day old (「`dependents`」) |
  | `ssh` | list of strings | `["ssh"]` | The `ssh` program and its options |
  | `testbed` | string | `~/.local/share/bmo-testbed/deploy/bin/bmo-testbed` | The testbed binary there, its `built-from` beside it; the testbed's deployment copies its release's binary of the same name and its `built-from` onto them |
  | `cargo_target` | string | `~/.local/share/bmo/cargo-target` | That machine's shared Cargo build directory; a deployment's build is read back from the bench's own directory under it, the one that machine's Cargo verb builds in (`docs/deploy.md`, 「The Cargo build directory」) |
  | `disk_free_gigabytes` | number | 50, the prune policy's | The free space, in gigabytes of a thousand million bytes, below which a disk of that machine sends `placed-disk-low` from this machine's prune and takes no placed run. It is also laid at the build root there, whose prune then leaves it and the prune policy's margin free where that is more than its own room, and a build disk seen below it starts that prune (「Placement」; `docs/deploy.md`, 「The Cargo build directory」). Not negative |
  | `disk_paths` | list of strings | none | Paths on that machine whose disks' free space the prune reads beside `cargo_target`'s. A machine on a virtual disk names the mount of the host drive the disk file stands on, `/mnt/c` for a WSL machine whose disk file is on `C:`, since the virtual disk's own free space says nothing of that drive |
  | `after_seconds` | whole number | none: 3, and the machine sent to first | The seconds a run waits in this machine's line before it looks at that machine; a run that waits here too is not sent there before it stands here. For a machine that is slow to reach or to build on, so a short wait ends here first |
  | `last_resort` | string | `local` | What a run does where no place off this machine takes it and `order` leaves this machine out: `local`, it runs here; `wait`, it waits for a place off it. It means nothing where `order` names `local`. It decides a deployment's gate and release build too (`docs/deploy.md`, 「Where a deployment runs」). `wait` needs `local` or a placed machine in `order`; any other value does not read |
  | `order` | list of strings | every placed machine as written, then `local`; `local` alone where placement is paused; then `runners` where the `[runners]` table stands | The machines a run that can be placed goes to, first choice first (「Placement」): a placed machine by its label, `machine` or else `destination`, this machine as `local`, and GitHub Actions' runners as `runners` where their table stands. Each at most once and none other; an empty list does not read. A machine it leaves out takes no run. A deployment's release build, and a gate the runners do not judge, go to the placed machines whatever it says, in the order written from the line's seat on (`docs/deploy.md`, 「Where a deployment runs」) |
  | `combined_order` | list of strings | every placed machine as written; `local` alone where placement is paused | The machines a change check over several checkouts goes to, first choice first, read as `order` is (「Placement」), `runners` among them; at its default the runners stand after the machines where `order` names `runners` and not `local` and a machine is placed. Left at its default the set never runs on this machine and waits for a seat (「Placement」), or runs here where no machine is placed; naming `local` lets the set fall to this machine as `order` lets a run |
  | `balance` | string | `soonest` | How a run, or a set, chooses among the machines of its order (「Placement」): `soonest`, the one it is expected to end on first; `even`, the one whose lane stands least full; or `order`, the first that takes it, which also turns off the choice of the place a run is expected to end on first. The runners' turn follows their place in `order` whatever it is. Any other value does not read |

  A `~` opening a path there is that machine's home. A file that does not read is no placement, said
  on a line.
- **A file that names no `destination`, and whose order holds no `runners`, pauses placement,** at the top level and in every table. It reads as
  no placed machine: every run, a deployment's gate and its release build run on this machine, as where no
  file stands, and nothing is said on any run's line. The rest of the file is read all the same, so a
  machine taken out for a while keeps its settings beside the commented-out lines that named it: a key that
  does not read still makes the file not read, and `order` and `combined_order` may name `local` alone,
  since no placed machine stands to be named. `status` says on a line that placement is paused, naming the
  file, and its `--json` answers `placement` `paused` (「`status`」).
- **GitHub Actions' runners** are named by a `[runners]` table; a file without it places nothing there and
  reads as if the runners did not exist. `runners` standing last in the order, as by default, is a place a run
  goes to only while it waits here too, or in the line of the runs waiting off this machine where the order
  leaves this machine out; named ahead of another place, it takes a run at its turn (「Placement」). With no placed machine, an order naming `local` and
  `runners` is placement all the same: it is not paused, a change check over several checkouts runs here, and
  each of its heavy steps waits on its own. A run made as the checkout stands, waiting here
  `after_seconds` or at the runners' turn in the order, is pushed to the runners and runs there once every job of it stands at its command; a seat
  freed earlier takes it and cancels the run there. The run stands in its line under the address of the run
  there, and its output comes back once it has ended; one that failed there is said so with the run's address, which
  the change check's line of the failed step carries too. A step on the test database starts the server on the
  runner. A caller sending words of its own, a `suite --json`,
  a command naming an absolute path, its own checkout's among them, and a testbed running from no live release send nothing. The testbed's own `cargo test`
  and `suite` are split into shares by their past run time, within the free seats and eight; anything else is
  one job. A run there ends successful whatever its jobs came to, so GitHub mails nobody of a failed check; what
  passed and what failed is read from the jobs' results alone. A job's exit code is trusted as one from this
  machine; a result that does not come back whole, or
  of other commits, share or testbed, runs the run again from its beginning without the runners. The
  artifacts of a run that has ended are removed once read, whatever they came to, and a cancelled job uploads
  none. **The dependency cache** holds Cargo's registry and git databases and the built registry units, nothing of
  the repository's own. Its key is the Rust version and the locks' outside packages, which make its family, a hash
  of the units held and the locked crates, and the run; a run restores the newest of its family, else the newest of its Rust. A job saves
  one only where its command ran to its end, its restore did not fail, its units or locked crates differ from the restored one's, and
  no job has saved to the family since it restored. Once a run has ended, the sender removes the repository's
  `runner-` caches of the bench branch past `cache_gigabytes`, the least recently used first, the newest staying;
  a removal that fails is said in a line and changes nothing of the run. Each push is recorded under the data root's `testbed/runners-pushed/`, held by its run's process until
  its artifacts are gone; `prune --placed` sees to the records no process holds, removing an ended run's
  artifacts, cancelling a run still going for the next prune to clear, and dropping a record a day old. After GitHub
  refused (403, 429) or was not reached or a push failed, the runners
  rest ten minutes. **A run whose jobs have not all reached their command in five minutes is late:** it is called
  off and goes on alone, to its next place or, waiting under `wait`, to the runners again. One whose jobs are
  only late rests nothing. The runners rest for
  any other only where no run of this machine has started since it was sent: one minute, doubled with each such rest
  in a row up to ten. **A job that fails before its command** gives the run up at once: it is called off, goes
  on alone and rests its repository ten minutes, `why` naming the failed step as below. A start, a run whose jobs all reached their command, lifts such a rest and begins the
  count anew; any other reason to rest every repository replaces it. The last start and that count are kept in
  the data root's `testbed/runners-starts.json`. A repository whose runner lacks a program it needs, among them one a job's `unfound` names that
  this machine's `PATH` holds or whose job's `unfound_libraries` names one this machine's loader cache lists, rests a day, the run going again from its beginning without the runners, as does one whose job's `refused`
  names a port that answers on this machine. A `refused` line naming no port rests it ten minutes, the run going
  again the same way; one whose port does not answer here either leaves the failure standing. The line of the
  rest quotes the refused line. One whose runner
  could not run a job, or whose run ended without being cancelled before its jobs' commands or without a job's
  result, ten minutes. A
  plan's `programs` are the check steps' declared ones, the `[test] programs` of the declaration, the programs
  of its `[[test.tool]]`, and those its setup lines and the run's command run by name that this machine finds as
  files, a `sh -c` script read as its own lines and `cargo X` as `cargo-X`. Where the command is the suite, or
  the run is a deployment's gate, each project's check script is read so too, and a gate's static steps'
  commands; a name a project's own packages give is not one, nor one `command -v` only asks after. The workflow sets up the declared tools and the
  policy's, and installs the distribution package of each other one its command index gives a package for. **A run needing what no runner has is not
  sent:** where a program of the plan is neither in the kept list nor a declared or policy tool's, or a
  `[test] packages` name is in no package of the list, the line names it and the run waits here, with no rest.
  The list is the data root's `testbed/runners-holds.json`, brought by the first job of a run sent while none
  is kept or the one kept is a day old; with none kept every run goes. What a test or a script starts from
  inside is not read, so a runner lacking that rests the repository as above. Where a job's result says its
  runner ran no command, what it said is kept in a log directly under the
  data root's `testbed/`, with the run, the repository, the job, the whole reason and the result; the rest's
  `why` and the line of the lost run give the reason, cut short, and the log's absolute path. Where a run ended
  without being cancelled before its jobs' commands or without a job's result, `why` names the failed step of the
  first failed job, or of the job whose result is missing, that
  job's log is read from GitHub and kept the same way with every secret shape taken out, and `why` adds its first
  error line, the line above it where that stands outside every group, and the log's path; where the jobs or the
  log were not had, `why` says so and the rest stands the same. Each rest sends
  `runners-resting` once, and a run meanwhile goes as with no runners. The runners' testbed binary is a
  release of the testbed's repository, built there by one push where it is missing: its tag is the one the
  mark kept for the live commit under the data root names, else `runner-<commit>`, and that mark's plan is
  pushed where it holds one, screened like any other. No
  run is sent until it stands: a run or a gate waiting meanwhile says in one line which commit's binary it waits
  for and why, asks every minute and is sent once it
  stands, unless a seat comes here, the runners rest or 45 minutes pass first. The build's run ends successful too.
  One that ended with no release rests every repository ten minutes, `why` naming its failed step and kept log
  as for a run's job, and the binary is built again once that has passed.
  The testbed's own deployment builds its release's binary before the release goes live, so runs go on meanwhile
  on the live release and its binary (`docs/deploy.md`, 「What the deploy run does, in order」). The build begins
  at the gate, under the tag `runner-<commit>-<12 hex>`, the hex a digest of the sibling repositories and their
  commits, and a sibling that moved by the flip is built again under its own tag. It is pushed only where GitHub
  confirms every repository public and the plan passes the names and secret shapes; its plan's `keep` names the
  live release's tag. Until the release is live it rests no runner: one that ended with no release is started once more, and after a second
  the live release builds at once, from the same plan. A close's bench on this machine goes up as the repositories it was laid from
  (「The close's benches」). A checkout goes up as its own commit where
  nothing is open and GitHub's main holds it, else as one commit of its whole tree under a neutral author and
  message; every line and new path it adds to that main is read for personal data, secret shapes and the listed
  names first, a changed file that is not text counts as a finding, and any finding keeps the run here. In a
  changed file's lines, a value set to a secret's name is no secret where it is an expression of names the same
  file uses elsewhere as code; where that is not proven it is one, as it is in the plan, the command, a path and
  the words sent beside them. A finding names the file and the line, never what was found. Only
  repositories GitHub confirms public are sent. A push writes the branch `bmo-bench`, the branch
  `bmo-bench-binary` or a ref under `refs/bmo-bench/`, and any other is refused.
  A deployment's gate is sent too once it has waited `after_seconds` for its seat of the line, or at once where
  `order` names a place after `runners`: the static
  check as one job and the suite in shares, over the commit and its siblings' main heads; a repository whose
  declaration keeps its runs here keeps its gate here (`docs/deploy.md`, 「The deployment line」).
  A run and a gate take the repositories the checkout's manifests name, its declared sibling trees and the
  repository of the shared versions its declaration names, the last at its main branch's head under
  `shared/<name>` unless a tree already goes under that name. Where the file that tree would send is not that
  head's, the run stays here. A run from a close's bench takes the bench's copy of that repository as laid in its
  place, the file it holds there being the one asked.

  | Key | Type | Default | Meaning |
  |---|---|---|---|
  | `concurrent` | whole number above 0 | 20 | The most runner jobs standing at once |
  | `after_seconds` | whole number | 30 | The seconds a run waits for a seat before it is sent to the runners as well, where they stand last in `order` |
  | `names_file` | string | none | A file of names no push may carry: a regular expression to a line, read without regard to case, up to a `=>` where one is written; blank and `#` lines aside, ending at a `[private]` or `[hosts]` line. One that does not read sends nothing |
  | `token_file` | string | none: what `gh auth token` answers | The file holding the GitHub token |
- **A run's bench is held while the run uses it.** This machine keeps a lock for each run bench there, and
  beside it what the bench was laid from: each tree's commit and open files and the texts written over them.
  A run that finds nobody holding the lock lays the bench and holds it shared; one that finds it held, at the
  same state, shares it without laying it again; one that finds it held at another state, or at a state that
  cannot be read, does not go there and waits here. A run sharing a bench runs no setup there, so a checkout
  with setup lines is shared only once the command of the run that laid it has had its turn there. A second run
  of a failed step shares a bench nobody holds the same way where it stands at the same state and is set up, so
  nothing in it is written again. Under an
  order that does not name this machine a run lays the bench all the same, taking the record away first, as a
  set placed whole does. A deployment's and a close's benches take no such lock.
- **The testbed there is this machine's live testbed release.** A testbed running from a release reads,
  before it makes a bench ready, the commit the `built-from` file beside that machine's `testbed` binary
  names, and compares it with the commit of the live release: the release the deploy tree its own
  release stands beside names at that moment, which a process started from an older release reads as
  the newer one. Where they differ, or no such file reads there, it first brings the testbed there to
  the live release, as the testbed's own deployment brings it to a release it puts live (below), with the
  live release as the source, and says so on a line naming the machine and the commit. One process of
  this machine compares and brings at a time for one placed machine, under the lock `placed-testbed.lock`, or
  `placed-testbed-<label>.lock` for a machine of a `[[machines]]` table, under the data root's
  `locks/`, reading the live release again once it holds the lock. Where that does not take while the
  machine answers, a deployment fails its stage, and a `run`, a suite, a change check or a Cargo verb
  passes on down the order and sends `placed-release-failed` where no run sent it for that live release
  (below), each naming both commits and what the machine answered. A deployment whose caller sets
  `BMO_TESTBED_PLACEMENT` empty brings nothing and fails its stage where the releases differ. A testbed
  running from no release, such as a checkout's own build, compares nothing.
- **The testbed's own deployment brings that machine's testbed to its release.** Once the release is
  live and nothing can roll it back any more, after the steps after the health, the releases' prune
  and the units laid there, a deployment whose release's `bin/` holds a file of the name the settings'
  `testbed` ends in copies that binary onto `testbed` there and runs it there once, asking its help, then
  copies the release's `bin/built-from` beside it, reads that `built-from` back and checks it names the
  commit put live, all under the same lock (`docs/deploy.md`, 「Where a deployment runs」, and step 15 of
  「What the deploy run does, in order」). It reads `destination`, `ssh`, `machine` and
  `testbed`. Its failure is a warning, never a failed deployment: a machine that cannot be reached, a copy
  or a read that fails, another commit read back, or a testbed that does not run there is said on a line
  naming the machine and what it answered, and the deployment stays live. Nothing is copied where the
  settings name no machine or the caller sets `BMO_TESTBED_PLACEMENT` empty.
- **The caller makes the bench ready** before it runs: where the checkout's place under the bench root
  holds no repository it clones the checkout's reachable remote there, or makes an empty repository where
  the checkout has none or the clone fails there, the push then carrying the history the bench lacks;
  the reachable remote is the checkout's `origin`, and where that names a repository on this machine, as
  a support checkout cloned from its main checkout does, the `origin` that repository names in turn,
  followed until one names a repository elsewhere, and none where the chain ends on this machine; and
  where the place stands as a folder already — a tree an earlier run copied there beside another
  checkout — it makes the repository in that folder; it pushes the commit there as the branch `bmo-bench` and checks it out detached;
  for a run it copies its open files over with `rsync`, leaving out the `.git` directory and each path
  git names as ignored there by its own rules, a `.gitignore`'s `!` lines among them, so what git takes
  back is copied and what is deleted here is deleted there, and keeping each path the bench's own git
  names as ignored in the bench as it stands there. The copy goes by content, not by time: a file goes over
  only where its content differs from the bench's, and it stands there with the moment of the copy rather
  than its modification time here, while a file whose content the bench already holds keeps the time it has
  there. A build there reads a source by its modification time against what it built before, so a file
  whose time here is older than that build is still one it builds, a file the bench's checkout has just
  written is never set back to an older time, and an unchanged file builds nothing again; and for a deployment it copies none and takes every untracked file away, the ones the
  bench's git ignores among them, so what an earlier run's setup, build or copy left there never stands beside
  the commit, since the release is the commit alone; and it lays
  every tree outside the repository the checkout's workspace reads by a path, for a deployment the
  workspace at the deployed commit, read as a deployment here reads it, the base libraries and
  the sibling crates among them, each tree those name in turn followed until none is new
  (`docs/deploy.md`, 「The releases」), each tree the declaration's `[test] sibling_trees` names by a
  path from the checkout, and the checkout holding the shared versions the declaration names, for a
  deployment the declaration the deployed commit holds and never the checkout's working tree's, found
  through this machine's registry, each at its own place under the bench root, so a path a manifest names
  resolves there as it does here, the quick checks find what they read, and a test opening a file in a
  neighbouring checkout reads what it reads here rather than whatever an earlier run left at that
  place. A sibling tree that is a link is laid at the place of the path it is named by, not the link's
  target, as a tree a manifest names is. A sibling tree that does not stand here fails the step,
  naming it. For a run it copies each tree as it stands, the same way as the open files but for what
  the copy there keeps, which is what git ignores in the tree here; the copy is made a repository
  without commits, so git lists its files there too, while a close's check's copy holds no
  repository; a tree no git repository holds fails the step, since no ignore rules say what to leave
  out of it. For a deployment it lays no working tree: the
  repository holding each tree is made ready at its place as the bench is, from its own reachable
  remote, pushed the head of the main branch its declaration names (`docs/declaration.md`, 「The main branch's
  head」) as `bmo-bench`, checked out detached
  and its untracked files taken away, ignored ones too, since a deployment builds committed trees only (`docs/deploy.md`,
  「The releases」); a tree no repository holds, or whose main branch does not stand, fails the step. The copy of
  the checkout holding the shared versions leaves their file out, and the caller writes it there instead
  as that checkout's main branch holds it, or, from a placed run handed its checkouts, as the copy it was
  handed holds it, whole or not at all, so no copy, its own or another run's
  copying the same tree, puts the working tree's file there; a placed run reads it as it stands
  (`docs/checks.md`, 「The quick checks」, `shared-versions`). The bench and
  every tree laid beside it are the checkouts the run there knows (「`placed`」), but for a checkout that is
  itself one of the repository holding the shared versions, its declaration giving that repository's name:
  the run knows that repository once, by the copy of the checkout found through this machine's registry,
  and the bench is among its checkouts only where it is that copy. A tree laid beside the bench that is
  another checkout of that repository, as a workbench's link to a worker's copy is, or the registry's copy
  itself reached by another path, as a borrowed work tree's link into its base checkout is, is laid where the
  build reads it and is not among the checkouts either. A worker's copy of that repository
  therefore reads the file as the primary checkout's main branch holds it, as it does here, and is never a
  second checkout declaring the name, unless the set moved the file (`docs/checks.md`, 「The quick checks」).
  Over several checkouts sent together, the shared repositories any of them
  declares hold for every bench and tree of the set. A step that fails ends the run as
  not run, exit code 75, with a line naming the step and what it said.
- **A deployment's bench stands apart** from every run's and from every other repository's deployment:
  its checkout and each tree laid beside it stand under the folder of the deployed repository's name
  in `deploy_bench`, at the paths they have under this machine's home, made ready the same way. A run
  copies a sibling repository's tree as it stands into its own place under `bench`, and a deployment of
  another repository lays its committed trees into its own folder, so nothing another run copies is written into a tree a
  deployment's gate or Cargo release build reads while it reads it, and the commit a deployment checks
  out in its bench, with the untracked files it takes away, never reaches a tree a run reads.
- **Each repository's deployments keep one bench there, at one path,** whichever of the repository's
  checkouts a deployment is taken from, so the Cargo build directory that machine's testbed names after
  the bench stays warm from one deployment to the next. The bench stands where the repository's main
  checkout, the work tree its common git directory belongs to, would stand beside the checkout: in the
  folder holding the checkout, under the main checkout's folder name. A worktree standing beside its main
  checkout therefore benches at the main checkout's place, and every path a manifest names upward from
  the checkout resolves there as it does here. A checkout whose common git directory is no work tree's
  `.git` benches under its own folder name.
- **A bench another checkout of the repository left there goes.** Once the bench is ready and every tree
  the deployed repository's manifests name by a path has been laid beside it, each repository standing
  beside it in the same folder there whose root commits are the bench's own is removed: a bench an
  earlier deployment made at another checkout's place, which no deployment reads any more. The sweep
  never takes a tree laid for this deployment, nor a folder holding one deeper down: a sibling repository
  whose history was split from the deployed repository's shares its root commits, so the roots alone do
  not tell another checkout's leftover from a path dependency, and it is the laid list that keeps them
  apart. Every laid tree stands on the bench before any step runs there, and where one does not once the
  bench is made ready, the bench is at fault and not the commit: the making fails naming the missing
  trees, no step runs, and the deployment reports the bench rather than a check the commit never failed.
  A removal that fails is said on a line and fails nothing. The directory that machine's build root kept
  for a removed bench is then the directory of a checkout that no longer exists, which its prune takes
  away (`docs/deploy.md`, 「The Cargo build directory」).
- **A placed machine's superseded benches go at this machine's prune, and when its disk turns a run away.**
  A run does not wait for the sweep. Each time the caller's `prune` runs without `--when-due` or `--trim` (not
  on `--dry-run` or with `--all`; with `--placed` only where the last sweep began two hours ago or more), and
  once before the caller passes a run on for a disk there reading below the settings' free floor
  (「Placement」), the caller sweeps the bench roots there: every tree
  under the runs' bench root, or under one repository's folder of the deployments', standing at a place this
  machine lays trees at whose counterpart no longer stands here is taken away, the trees it took said on a
  line. A slot of the close benches goes whole, and only where none of the repositories under it stands here
  any more. A tree a run there could still be reading stands at a checkout or tree that stands here, so the
  sweep leaves it; a sweep that cannot be read is said on a line and fails nothing. The build directory a
  taken tree leaves behind is then the directory of a checkout that no longer exists, which that machine's
  prune removes at its next prune, and the freed blocks go back to the drive its disk stands on with that trim
  (`docs/deploy.md`, 「The Cargo build directory」).
- **The sweep reads the compile cache there too.** Where that machine's `ssh` finds none of the cache
  programs the Cargo verb there names on its search path — the same search the builds there make — the
  caller says so on a line and sends `placed-compile-cache-missing` (「Events」) to the machine's hook, once
  as the machine comes to lack it and again only every two hours it stays lacking; a machine found to have
  it takes the mark away, so a later lack is told at once. Without the cache every checkout there compiles
  its own dependencies, slow and large, but the run goes there all the same: the cache is the machine's
  care, not the run's.
- **And a compile cache that stays broken there.** Where that machine's `compile-cache` has written
  `testbed/compile-cache-broken` under its data root (「`compile-cache`」), the sweep reads it in the same
  `ssh`, and the caller says so on a line and sends `placed-compile-cache-broken` (「Events」) to the machine's
  hook once, since that machine may have nobody of its own to tell. A sweep that finds the file gone takes
  the mark away, so a later fault is told at once.
- **The run is then one `ssh` command:** the testbed binary there, in the bench, asked the `placed`
  verb with the words. Its standard error is this run's standard error, its standard output its one
  result line, and its exit code this run's exit code. The caller passes both on as they come, but for
  the line saying the run reached the machine and the lines saying its turn there came and naming its log
  there (「A run placed elsewhere stands here too」), touching the file
  its own holder handed it in `BMO_TESTBED_HEARD` while they do; ending a silent command is the `placed`
  verb's there.
- **A failing log kept there comes back.** Each line of either stream that is a change check's `failing log
  kept:` line, whatever repository name opens it, names a file there; once the run has ended
  the caller reads each such file with `cat` over the same `ssh`, writes it under this machine's data root
  at `testbed/placed/<machine>/<file name>`, `machine` the settings' label, and says on standard error
  `testbed: the failing log kept on <machine> is brought here: <path>`. A file that cannot be read there or
  written here is said on standard error with what was answered, and the run's exit code stays the one it
  ended with there. A deployment's gate brings the log of a suite that failed there the same way: it asks
  the suite `--json`, takes the log its last line of standard output names, and names the copy here in its
  reason (`docs/deploy.md`, 「What the deploy run does, in order」).
- **The run's own log there comes back too.** A line of either stream naming the run's log there — a run's
  result line, a change check's `log:` line, or the `logPath` of a `--json` command run — is held back until
  the run has ended; the caller then brings that file as it brings a kept one and passes the line on naming
  the copy here. A log that cannot be brought is said on standard error with what was answered, and its line
  names it as `<path> on <machine>, not brought here`, a command run's `logPath` empty.
- **The run's own log there is copied here while it runs,** where the caller's standard output or error is
  a file: hearing the line that names the log there, the caller starts one more `ssh` that follows that file
  into `testbed/placed/<machine>/<file name>`, and tells that copy on the start line as a run here tells its
  log (「`run`」). The follower's input is held open, so the `tail` there ends however the caller goes. It is
  ended before the whole log is brought over the copy. Where it cannot be started, no start line is written.
- **A machine that cannot be reached passes the run on:** where the machine does not answer, or its
  testbed cannot be brought to the live release, or the machine stops answering while the bench there is
  made ready, the caller says so on a line naming the machine and what it said, and the run goes on down
  the order, to the next machine that takes it or here, as a machine that does not take a run passes it
  on. Nothing waits for a machine to come back: a machine that is down holds no run. A bench that cannot
  be made ready while the machine answers is the bench's fault, and ends the run as not run, exit code 75,
  with a line naming the step and what it said.
- **A connection that dies is found within two minutes:** every command run there over `ssh` asks the
  connection to answer every `alive_seconds` of the lanes policy (30), after the settings' own `ssh`
  options, and `ssh` ends it as broken once `alive_misses` (4) asks in a row go unanswered, so a machine
  that went away under a command writing nothing never holds the run.
- **A connection refused or broken is tried again:** every command run there, the copies making a bench
  ready and the read-back of a build among them, is run again after each of the pauses of the lanes policy's
  `[connection]` (1, 2, 4, 8 and 15 seconds, six tries) where it ends with its connection's code: 255 for
  `ssh`, 255 or 12 for `rsync`, 128 for `git push`. Any other code is the machine's answer. Each connection
  is given `connect_seconds` (10) to come up, after the settings' own `ssh` options, and the question whether
  the machine answers is tried again only within `ask_seconds` (10). Once the tries are spent, what the last
  one said is the reason. The follower of a log still being written is not tried again.
- **A run whose line never reached the machine is started again there:** the line writes a mark there before
  anything else, which the caller does not pass on, and a connection that broke with no mark read back is
  tried again as above.
- **A connection that breaks once the run has begun passes the run on too:** the caller says on a line
  that the connection to the machine broke under the run, and the run starts again from its beginning on
  the next machine in the order that takes it, or here. What the broken run had done there is not counted:
  a check, a test or a gate reads only the run that ends.
- **`status` shares what a machine answers.** Whether it was reached, what `ssh` said, the commit its
  testbed names, the free space of its disks, what its `status --free` ended on, its `status --fill` and the
  runs its `status --json` holds, all asked over one connection to each machine, are kept under the data root's
  `testbed/placed-state/`, one file for each machine, and every `status` of this machine reads it for 15 seconds, while the placement settings' `destination`, `ssh`,
  `testbed`, `cargo_target` and `disk_paths` stand as they were asked under; an answer that the machine was not reached is shared too. One
  caller asks at a time, under the lock `placed-state-<label>.lock` under `locks/`, the others waiting for its
  answer; one that does not get the lock within 30 seconds asks for itself. The question is given ten seconds
  to be tried again in. The kept answer is dropped once the testbed there is brought to a release. The live
  release, whether the two are one, the outage and the disk floor the kept figures are held against are read anew
  at each call, and a run's placement, its
  bringing of the testbed there and its questions of the free seats share nothing.
- **An outage is remembered under the data root's `testbed/placed-outage/`,** one file for the machine,
  made by the first process of this machine that finds it not answering, a run's or a deployment's, and
  holding when that was. The first run that passes on for it sends `placed-unreachable` and marks the outage
  told beside it, so the runs that pass on after it send nothing more. The first process that finds the
  machine answering again takes the outage away, and sends `placed-recovered` where it had been told; an
  outage no run passed on for ends untold. Each mark is made only where it does not stand and taken away
  whole, so of the processes racing over one, one alone sends each event.
- **A testbed there that could not be brought to the live release is remembered too,** under the data
  root's `testbed/placed-release-failed/`: one file for the machine and the live release's commit, made
  by the first run that cannot bring it there. That run sends `placed-release-failed`; the runs after it
  that fail on the same release send nothing more. A run that finds the testbed there at the live
  release takes the machine's files away, so a later failure is told again.

### The close's benches

A change check over several checkouts that stands next in line, as a close's does (`BMO_TESTBED_NEXT`), runs
in benches kept for closes: on a placed machine where it goes there, and on this machine where it runs
here. Every other run keeps its own place.

- **The benches are laid from main copies brought up and held still** until every tree is
  copied, so no bench holds a repository half old and half new (`docs/checks.md`, 「The main copies」).
- **Each repository has two slots on a machine,** `<close_bench>/<repository>/<number>/`, and each checkout
  of the set takes one of its repository's, the first free, held until the run ends under a lock of this
  machine's data root. The slots are waited for in the order of the repositories' names, said on a line while
  every one is held. A set holding two checkouts of one repository takes none, and runs as any set does.
- **The bench stands at one path in its slot,** the path the repository's main work tree, the one the
  checkout's common git directory belongs to, has from home; so a build there goes on from the build of
  whatever checkout closed there before. It is made ready from the closing checkout as a run's bench is, the
  open files with it.
- **Every tree the checkout reads by a path is copied beside it,** at the path from the bench it has from the
  checkout, another checkout of the set among them. A place outside the slot, or on or around the bench, is
  refused and that checkout's bench is not laid. The copy of the checkout holding the shared versions stands apart, in the first
  slot's `shared/`, and the run knows that repository once, by that copy.
- **What the check is narrowed by, and what is recorded of it, are read once the benches are laid,** after
  the wait for a slot. Where the checkout or a tree copied has moved by then, in its commit or its open files, the set is
  laid and read once more, and where it moves again the set ends not run. The run is recorded under each
  closing checkout.
- **On this machine** the bench is made and the run started by this machine's shell, the binary asking running
  the `placed` verb in the bench. Where a set's heavy steps move, the run there is
  told its work may move (`BMO_TESTBED_PLACED=here`), so its heavy steps wait on every machine, and it is
  never placed whole again. A set a file of its own keeps on this machine (「Placement」) runs in its
  checkouts, since git may ignore that file and a bench then lacks it. The close's benches here are swept
  after each such run.
- **A bench of this machine keeps which folder each tree beside it, and itself, was copied from.** A run from
  it sent to another machine or to GitHub Actions' runners takes along the trees it was laid with, the copy
  holding the shared versions aside, and the ones its own manifests name; what the manifests in a copied tree
  name beyond those is not asked for. It takes the shared versions' file as the bench was laid with it, wherever
  their repository's main stands by then. A tree of them that is missing keeps the run here, and one line names it. A
  copy sent to another machine leaves out what the repository it was copied from ignores, and a bench there is
  shared while the copy's files are unchanged.
  Sent to the runners, a copy goes up as it stands in the bench, as commits of the repository it was copied
  from, whose index, branches and working tree stay as they were: a path that was not copied stands as that
  repository's `HEAD` holds it, and what its ignore files name stays out. Which repository it is, whether it is
  public and what its declaration says is no personal data are read from that repository, so a copy of a
  private one, or of one with no remote, keeps the run here, as does the copy of a link to a folder inside a
  repository.

### The placement endpoint

- **Before asking for its turn, a run that can be placed posts one JSON object to the endpoint:**

  | Field | Type | Meaning |
  |---|---|---|
  | `checkout` | string | The caller's checkout |
  | `remote` | string | The checkout's reachable remote (「The placed machine」), empty where it has none |
  | `commit` | string | The checkout's `HEAD` |
  | `command` | list of strings | The command's words |
  | `directory` | string | The folder the command runs in, from the checkout's top with `/` between its parts; empty at the top |
  | `lane` | string | `wide` or `narrow` |
  | `front`, `next` | booleans | Where the caller stands |

- **The answer** is one JSON object. Its `place` is `local`, and the command runs here; or `remote`,
  with `machine`, a placed machine's label, `bench`, where the caller's copy of its checkout stands
  there, and `run`, the address of the run there:

  | Field of `bench` | Type | Meaning |
  |---|---|---|
  | `destination` | string | The machine as the caller's `ssh` reaches it |
  | `path` | string | The bench directory on that machine |
  | `ssh` | list of strings, optional | The `ssh` program and its options; `["ssh"]` where absent |

- **The caller makes the bench ready** the way it does for a placed machine, at the path the answer
  names, its open files copied over.
- **The run address is an event stream,** asked once the bench is ready, which runs the bench's
  setup at the bench's top and the command in the folder `directory` names, in that machine's
  own turn. Each `output` event's data is one line of the run's output, which the caller writes to its
  standard error; one `result` event's data is one JSON object with `line`, the testbed's result line,
  which the caller writes to its standard output, and `code`, the exit code it ends with. A line naming the
  run's log there is not passed on: a run through the endpoint is not copied here while it runs.
- **Anything else is local:** one whose connection is refused or breaks, an error, or an answer that
  does not read. The caller waits for the endpoint's answer however long it takes. The caller says so
  on a line and runs here.
- **A stream that ends with no `result`** ends the run as not run, exit code 75.
- **A deployment never asks the endpoint:** its gate and its build go to a placed machine alone.
- **A Cargo command or a `step` naming an absolute path is not sent to the endpoint,** whose request names no
  path to be written again there; a device's under `/dev/` is no such path.

### A run placed elsewhere stands here too

- **While a placed `run`, `suite`, `check`, Cargo verb or consumer check lasts, it stands on the machine that
  placed it,**
  as a queue entry in the `placed` list of the lane it asked for (「Members」), so `status` and
  `GET /queues` name it beside the lane's own holders and line, and a reader ties it to its caller by
  checkout as it does an entry of this machine's own. The entry carries the caller's scope, its
  checkout (the top of the repository it was started in, as a run here names it), its command, the
  process that placed it, when it was placed (`askedAt`), that placed machine's label (`machine`, the
  label the endpoint answered for a run it placed), and its front and next marks.
- **It stands from the moment the run is placed,** its bench made ready meanwhile, until the run
  ends there, is dropped or does not go; an entry whose process is gone is nobody's, is left out and is
  taken away (`docs/testbed.md`, 「A holder that dies lets go」).
- **`heldAt` is null while the run waits there,** its bench made ready, its setup run and its wait in
  that machine's line, and is the moment its first turn there came once that machine says so. A testbed
  run with `BMO_TESTBED_PLACED` set writes one line on standard error each time a turn it takes comes,
  `testbed: placed run's turn came`; the placing machine reads that line off the run's output, `ssh`'s
  standard error or the stream's `output` events, and does not pass it on. A run whose far side writes
  no such line stands waiting until it ends. Its `run` also writes the line naming its log on standard
  error as its command starts (「`run`」), which the placing machine reads and does not pass on.
- **It takes no seat here:** whether a seat here is free, for `status --free` and for a run walking the
  order (「Placement」), is read from the lane's seats and line and the machine's load alone.
- **A deployment's gate and release build on a placed machine stand as the deployment's stages**
  (「The record」), never in a lane's `placed` list.
- **The entries stand beside the lane's lock,** one file for each run in a directory named for the lock
  with `.placed` after it, so every reader of the lanes reads them the way it reads the line.

## The crates

- **Each crate's package is named for its folder** after `bmo-testbed-`: `bmo-testbed-core`,
  `bmo-testbed-client` and so on. A hosted tool's crate stands under `tools/` and is named
  for its tool with `-tool` after it, as its executable is: `deploy-tool`.
- **`core`:** the lanes, the turn, the queue, the close line, the run and its result, the languages,
  test files' kept runs and the short-run judgement, memory limits, the service manager's scopes and the
  fence a step runs in, the placement, the declaration reader, the set's version names (a tree's declared
  version, the release tag and the nightly), the worktrees lock (`docs/deploy.md`, 「The releases」) and
  the policy loader. Its public types are the
  ones the status fields above serialise: the lane, the queue, the entry, the close line and its entry;
  the turn's ask and the turn held; the run's result; the language type every language is a member of.
  The close line of a repository stands where `core` names it from a data root and any directory of any
  clone or worktree of it, so a consumer holding the line and `status` reading it meet in one file.
- **`cli`:** the `bmo-testbed` binary: each verb's words read and handed to the crates, the
  classification of a shell line, and the HTTP placement.
- **`client`:** `bmo-testbed-client`, the published client: every member, page, query and error code
  of the HTTP service as its types, and the HTTP client calling each route. Its HTTP part is the
  default `http` feature, so a crate taking the types alone builds without it.
- **`record`:** the record (「The record」): opened from a data root, written by the verbs, read by
  the service, each row read back as the client's member.
- **`service`:** the HTTP service over the record and the lanes, which `serve` starts.
- **`plugin`:** the harness plugin: the tool table, the MCP server `mcp` starts, the OpenAPI document
  generated from the client's types and the tool table, and the `bmo-testbed` skill.
- **`suite`:** the whole-suite run, change selection, the static and quick checks, the Cargo verb, the
  superseded removal and the prune.
- **`deploy`:** releases, the link flip, unit links, the deploy run, the progress record, rollback
  through the tree's and the services' hands, backups, the deployment line with its first and cancel
  marks, and the deploy history's lines. The run asks its gate through a trait of its
  own, which the binary answers with the suite crate's static check and suite, so `deploy` depends on
  no other crate of the testbed but `core`, `record` and the types of `client`.
- **`install`:** the install (`docs/install.md`): the presets file read and a preset resolved, a repository's
  install declaration read, a template's marks filled, and the run's stages against a machine of its trait, which
  the binary answers with this machine and a test with one of its own; it depends on no crate of the testbed but
  `core` and `suite`.
- **`supervise`:** the supervisor (`docs/supervise.md`): a unit file read, its processes started, watched,
  restarted and stopped, timers and transient runs, the health of a bot unit, the control socket and its
  requests, and the stand-ins' words and answers; it depends on no crate of the testbed but `core`.
- **`backup`:** the data backup (`docs/backup.md`): the settings read into a plan, the stores a
  destination is reached through, the dumps and their counts, the archives, the snapshot, the media,
  the rotation and the drill.
- **`dedupe`:** the merging of identical files (`docs/dedupe.md`): the settings, the survey and its index,
  the merge of one pair and the whole pass.
- **`tools/deploy`:** `deploy-tool`, the hosted deploy tool (「The hosted deploy tool」): each call
  read and answered by its entry: the checkout found in the registry, the verb run and its unit waited out,
  and the outcome answered.

## Versions

- **One version, the workspace's,** over everything this document states: the crates, the binary, the
  health's `version`, the OpenAPI document and the MCP server all answer it. It is the set's version
  (bmo-chat's `docs/conventions.md`, 「Versions」): it moves only at a release of the whole set the owner
  declares, and between releases a deployment names the day's nightly (`docs/deploy.md`, 「The deployed
  version」).
- **What this document states counts toward the set's next step by semver.** A major release removes or
  renames a verb, a flag, an environment variable, a route, a member's field or a tool; changes what an exit
  code, a field, an event, a payload field or a declaration key means; removes an event, a payload
  field or a declaration key; makes an optional declaration key or a field required; or changes the
  placement endpoint's request or answer incompatibly. A minor release adds a verb, a flag, an
  environment variable, an optional declaration key, a route, a field, an event, a tool, a payload
  field, a language or a quick check, or widens what a verb accepts. A patch release changes nothing
  this document states.
- **The declaration names its schema's major** in `testbed`, which the testbed's policy holds apart from
  the set's version: it moves only with a change to the declaration a declaration written before it cannot
  read, a key removed or one whose meaning changes, so a major release of the set made for any other reason
  leaves every declaration as it stands. A testbed reading another major refuses the declaration with exit
  code 2, naming both, and accepts one of its own whatever release or nightly wrote it, refusing only keys
  it does not know.
- **The payload's `version`** moves only with a major release.
