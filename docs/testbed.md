# The testbed: a machine's heavy commands in line

## What it is

- **The queue every heavy test and build command on a machine stands in,** whatever harness runs it and
  whatever repository the harness works in: a whole suite, a Cargo build or test, a package script that
  tests, checks or builds, a browser run.
- **Two lanes** (「The lanes」): the wide lane, a few seats sharing the machine's width, and the
  narrow lane beside it, two seats sharing a quarter of it. A command takes one seat and runs on its share
  of the lane's width; a deployment stands ahead of every other command and has a seat of its own in
  each lane besides. A command beside a running one takes its seat only while the machine has the memory
  for it (「Memory」), so commands side by side never run it out of memory and into swap, where a sound
  change fails its check for a run it never saw.
- **A seat's holder runs on its share of the threads.** Each language's runner is handed the share
  (「The width」), so commands that use a few threads each run side by side instead of one after the
  other.
- **A deployment stands at the front, in a seat of its own** (「The front of the line」), so it never
  waits behind the line, is never kept out for memory, and waits for a running command only where
  another deployment holds its seat.
- **A close stands next** (「Next after the front」), behind a
  deployment and ahead of every other caller.
- **Only what needs the machine stands in line.** A light command runs where it stands, beside any
  holder (「What goes through it」).
- **Callers still work side by side.** Only their heavy commands queue; editing, reading and light checks
  go on while another harness's tests run.

```mermaid
flowchart TD
  A[a heavy command] --> B{inside a held turn?}
  B -- yes --> R[runs at once]
  B -- no --> P{placed elsewhere?}
  P -- yes --> E[runs on another machine, result comes back]
  P -- no --> Q[stands a ticket in its lane]
  Q --> F{a deployment?}
  F -- yes --> FT[ticket at the front]
  F -- no --> N{a close's command?}
  N -- yes --> NT[ticket next after the front]
  N -- no --> OT[ticket at the back]
  FT --> W{turn come?}
  NT --> W
  OT --> W
  W -- yes --> H[holds a seat, a deployment its own first]
  H --> R
  W -- harness gone --> K[ends: not run]
  W -- not yet --> W
  R --> V[runs to its end, or is ended once silent too long: one result line, log kept]
```

## What goes through it

- **Taken by the testbed's own verbs with no word from the caller:** a run of the suite
  (`docs/suite.md`), the Cargo verb where its Cargo command compiles, and a deployment's build steps
  (`docs/deploy.md`). Formatting and Cargo's reading verbs run where they stand.
- **Never through it: the prune of the shared Cargo build directory.** It takes Cargo's own build
  lock only to move one thing out of a directory and only where no build holds it, waiting for none, and does no work the
  machine's threads are wanted for; behind the wide lane's queue it would wait out every heavy command
  while the disk fills (`docs/deploy.md`, 「The Cargo build directory」).
- **The narrow lane** is for a heavy command that takes gigabytes but only a few threads: a front-end
  type check or production build. A declared check step names the narrow lane for itself
  (`docs/declaration.md`), and a project's check script run by the change check takes it
  (`docs/checks.md`, 「The change check」).
- **Any other heavy command is run through the testbed by its caller,** in the wide lane, or in the
  narrow one with `--narrow`: the `run` verb (`docs/boundary.md`).
- **Which commands are heavy** is each language's own answer (「Languages」): a build or test run of
  Cargo, a `bun test` over more than one file, a directory, a name that may match several or a
  browser test, a package script that tests, checks or builds, a type check, a front-end build,
  `node --test`, Vitest, Jest and Playwright.
- **What is not heavy:** a `bun test` of one named test file that opens no browser, run once or again
  and again with `--rerun-each`, the quick checks, a format check, and Cargo's
  reading verbs. Queuing a one-second check behind a three-minute suite costs a harness more than the memory it
  saves.
- **A close's heavy commands take their seats as any caller's do,** standing next after the front, its
  checks run while it stands in its repository's close line (「The close line」).

## A shell hook sends a harness's heavy command to it

- **A harness's shell hook asks the `classify` verb** whether a command line holds a heavy command
  (`docs/boundary.md`). The line is read as the shell splits it, by a shell-language parser: a
  variable the line itself assigned is read as its value, and text run as a command (a string handed
  to `eval`, `source` or a shell's `-c`, a command substitution in the command position) is read as a
  command too. A line the parser cannot read is no command at all.
- **A package script whose name says nothing is read by its text,** taken from the nearest `package.json`
  at or above the folder it runs in: the hook's own folder, moved by the line's `cd` and by the manager's
  `--cwd`, `-C`, `--dir` or `--prefix`. A script holding a heavy command makes the command that runs it
  heavy. Where the folder cannot be told (`cd -`, a variable the line did not assign, `--filter`,
  `--workspace`) or no manifest holds the script, the name alone judges.
- **A heavy command started outside the testbed is refused by the hook,** and the answer names the
  line to run instead: the same command after the testbed's `run` and `--`, with `--narrow` where all it
  holds are front-end type checks and builds.
- **What is let through:** a light command no language claims, a run of the testbed itself, and a
  command the hook's own consumer names as one that takes the turn itself (`--takes-turn`).

## The lanes

- **The wide lane** is the machine's whole width, shared by its seats: this machine's lane settings'
  `seats`, else `seats` in the lane policy, three, and `BMO_TESTBED_SEATS` names another number for a
  machine or a test. A calm machine opens its calm seats beside them (「This machine's lane settings」). A
  command takes one seat.
- **The narrow lane** runs beside it on a quarter of the width, shared by its seats, `narrow_seats` in the
  lane policy, two.
- **Each lane has a deployment's seat besides,** which only a caller at the front takes (「The front of
  the line」). It is not counted among the lane's seats: not in the share of the width a holder runs
  on, and not where a lane is asked whether every seat is held.
- **Why seats:** most heavy commands are a check or a build of one repository that keeps one or two
  threads busy for seconds, so holding the whole machine for each leaves most threads idle while a
  line of the same waits for minutes. A few seats side by side keep the threads busy; the memory gate
  (「Memory」) keeps them from running the machine out of memory.
- **A short command has a line of its own,** with `seats` of `[short_runs]` in the lane policy, four, whichever
  of the two lanes it asks for, so it never waits behind the heavy commands of either. A command the same
  repository has run before in the same folder is short where none of its kept turns (「The result」) ran past
  `seconds`, ten, or `type_check_seconds`, twenty, for a command a language reads as a type check, and no
  peak kept of it (「Memory」) is past `gigabytes`, two; a command too short to have been measured passes. A
  command running whole test files it names, a `bun test` over files that stand, is held by its usual time
  instead: the middle one of its kept turns, the lower of two middle ones, is at most `test_seconds`, thirty,
  so a few slow runs on a busy machine leave it short. A
  deployment's and a turn handed a lock of its own stand in the lane asked for. So does a seat a close holds
  through its check, which its own kept turns say nothing about.
- **A `cargo test` is judged by its own words too,** since its time turns on what is left to compile and on
  whether it names tests more than on the name every run of it shares. The test time and the peak of a run that
  passed are kept by repository, folder and whole words under the data root's `testbed/test-runs/`, the last
  `kept_file_runs`: counted from the last look before a test process was seen, so a build before the tests
  counts in neither, and from the turn taken where no look saw one. A run made again, one of a `suite` share
  and a `--no-run` keep none. One whose words usually ran longer than `test_seconds` or held more than
  `gigabytes` is not short by its name. One not short by its name is short where its words usually ran within
  both, or, never run, it names a test or says `--no-run`, and only where nothing is left to compile (below).
  It is expected to take the largest peak of its words' last `recent_file_runs`, and leaves its seat after
  `test_leave_seconds`.
- **Whether a test build is left to compile is asked of Cargo,** with the command's words, `--no-run` and
  `--locked`, in no turn, through a wrapper that refuses every compile Cargo asks for. An answer not had
  within `built_ask_seconds`, five, ends Cargo with everything it started, and counts as something left, as
  does a lock behind its manifests; either way the run stands in the lane asked for. It is asked only where
  the words' record or the words themselves leave the run short, and once for a run: placing it and taking its
  turn share the answer.
- **The build of a checkout's own testbed binary has a line of its own** (`docs/boundary.md`, 「The
  binary」), with `seats` of `[own_builds]` in the lane policy, two, so it never waits behind the heavy commands
  of either lane, full or not, and takes no short command's seat. It is not judged short, and it takes a seat's
  share of the wide lane's width. A deployment's stands in the wide lane.
- **A short command past its time leaves its short command's seat,** still running: after `seconds`,
  `type_check_seconds` for a type check or `test_leave_seconds`, sixty, for one running test files or judged
  by its test times, of its
  turn (`BMO_TESTBED_OVERRUN_SECONDS` names another number for a
  machine or a test) it takes a seat of a line of its own, `over_seats` in `[short_runs]`, eight, and only
  then lets the short one go; while none is free it keeps the short one. There it no longer counts as short,
  and it is expected to take at least `seat_free_gigabytes`.
- **The wide lane starts that many fewer:** while its own running commands and those come to its seats, its
  next one waits; with none of its own running it starts all the same, and a deployment's seat is not
  touched by it. A run's placement counts them among the seats taken.
- **A command never run is judged by the test files it names,** a `bun test` over files that stand: it is
  short where together they are expected to take at most `test_seconds` and, as far as
  they were measured, at most `gigabytes`. A file with no kept run is taken to run as long as the file at the
  `unknown_file_percent` place, ninety, of the usual times of the files of its folder that have run, its memory
  unsaid; in a folder where none has, the command stands in the lane asked for. One after another the times add up and the memory is the largest
  file's; with `--parallel` the time is the longer of the longest file and the sum over the number at once,
  and the memory is the sum of that many of the largest. A file whose memory was never measured leaves the
  command's expected memory unsaid. Anything else stands in the lane asked for: a folder, a file that is
  not there, no file at all, or words under which a file does not run whole (`-t`, `--test-name-pattern`,
  `--rerun-each`, `--shard`, `--coverage`, `--watch` and the like).
- **Each test file's runs are kept** by repository and path from the checkout's top, under the data root's
  `testbed/file-runs/`, the last `kept_file_runs`, ten: its seconds, the peak of the command that ran it
  where one was measured, whether it ran alone, and when. A file's time is the middle one of the kept runs,
  the lower of two middle ones; its memory the largest peak of its last `recent_file_runs`, three, runs alone,
  else the smallest peak
  of the commands that held it. A `run`, a check's step and a change check's test files read them off the
  runner's time report; a suite keeps the seconds of each test file that passed. A file that failed or ran
  no test is not kept, and a report or record that does not read says nothing.
- **Why a narrow lane beside it:** a front-end build keeps two or three threads busy for a minute and
  takes three to six gigabytes, so it stands apart, two at a time, out of the wide lane's line.
- **Each lane has one queue,** in the order asked, with its own front; each seat is a lock of its own
  with its own holder.

## This machine's lane settings

- **Each machine keeps its own numbers for its lanes** in `<data root>/env/lanes.toml`, every key optional: a key
  left out is the lane policy's, and a variable of the run's environment stands over both. A run's environment naming no data root, neither `BMO_DATA_DIR` nor `HOME`, is refused on the line
  naming both, as the binary refuses to start without one.
  - `seats`: the wide lane's own seats.
  - `calm_percent` and `calm_seats`: while the machine's load figure stands below that share of its threads it is
    calm, and its wide lane opens that many seats beside its own, so a machine with room takes more runs at once.
    A load that does not read is not calm. None are opened by default.
  - `loaded_percent`: the share of its threads at or above which the machine is loaded and takes no placed run
    (「A run on another machine」).
  - `hold_minutes`: how long a run may hold a seat. A run waiting for one, each time it says where it stands, ends
    a holder that has held its seat that long, with every process below it, sent TERM and then KILL past the
    silence grace, and says so naming it: a run whose caller is long gone, or whose command hangs where silence
    does not reach it, never keeps the line waiting. A wide lane's waiter ends so a short command past its time
    too. None by default.
  - `ahead_minutes`: the head start of a run from a checkout others wait for (「The turn」); 0 for none.
- **The number of seats is followed while a run waits:** a run waiting for the wide lane asks it
  anew at every look, so a raised number lets the waiting runs in, in their order, and a lowered one leaves every
  running one to its end and holds those that start from then on to it.
- **A file that does not read** leaves what the process last read from it, and the lane policy's numbers where it
  has read none. A file once read that stands blank or gone for `settings_settle_seconds` of `[numbers]` in the
  lane policy, two, is the policy's.
- **A placed machine reads its own,** so each machine's seats and limits are set where it stands.

## The turn

- **A seat is one lock in the machine's temporary directory.** The wide lane's first seat is
  `bmo-testbed.lock`, its further seats `bmo-testbed-seat2.lock` and on beside it, and the narrow
  lane's `bmo-testbed-narrow.lock` and `bmo-testbed-narrow-seat2.lock`, and the short commands'
  `bmo-testbed-short.lock`, `bmo-testbed-short-seat2.lock` and on, those of the short commands past their time
  `bmo-testbed-over.lock` and on, and those of the own binary's builds `bmo-testbed-own.lock` and
  `bmo-testbed-own-seat2.lock`. A lane's deployment's seat stands beside its first seat
  with `-front` before `.lock`: `bmo-testbed-front.lock` and `bmo-testbed-narrow-front.lock`.
  `BMO_TESTBED_LOCK` names another first wide seat, the
  rest beside it, which is how a test holds a turn of its own. A taker of the first seat's lock alone,
  outside the seats, never marks its ticket seated, so everyone behind it waits until it lets go.
- **The lane's one queue hands its seats out in the order asked.** A ticket that has taken its seat is
  marked seated and stands ahead of nobody. A waiter short of memory (「Memory」) marks its ticket with the
  moment it was first so, and for `pass_seconds` of `[memory_gate]` in the lane policy, 120, from then stands
  ahead of nobody either, so the waiters behind it that fit start; past that it keeps them waiting again
  until it starts. The first ticket neither seated nor passed so takes any free seat open to it, where the
  memory gate lets it. A seat of the lane held past the number it now has counts against that number, the
  deployment's seat not counted.
- **A job keeps its place for its next short test.** A turn of at most `place_run_seconds`, twenty, leaves
  its checkout, under the data root's `testbed/places/`, when it first stood in line and how long it has run
  from there, while that sum stays at most `place_total_seconds`, sixty; a longer one ends the place. A test
  asked within `place_seconds`, sixty, of its end, naming test files or a `cargo test` with a filter, stands
  as of that first moment, so it goes ahead of what asked since; one such caller alone takes it. Its wait and
  its notices are counted from when it really asked. A deployment's turn, a close's and a turn held for others
  neither leave a place nor take one.
- **A checkout others wait for is given a head start.** `bmo-testbed ahead` names the checkouts, and an ordinary
  run from one of them stands as if asked `ahead_minutes` of `[numbers]` in the lane policy, twenty, earlier:
  it goes ahead of what asked since then and stays behind what has waited longer, so nothing is passed for
  ever. A deployment's turn and a close's stand as they do without it, a run already in line keeps where it
  stands, and waits are counted from when a run really asked. A run sent to another machine takes the mark
  `BMO_TESTBED_AHEAD` with it.
- **Each waiter's ticket says who it is:** the caller's opaque scope where `BMO_TESTBED_SCOPE` names
  one, its checkout, the command, its process and when it asked.
- **A ticket stands and moves in one step each.** Its words are written beside the queue and renamed in, so
  a reader never finds a ticket empty or half written; a waiter moved ahead renames its ticket to its new
  place and then replaces its words, keeping the marks under them, so the queue is never read holding one waiter
  twice or not at all.
- **The holder writes a record beside each seat it holds** naming itself, its process and the machine's
  mark for it, and when the turn came, and takes them away when it lets go. A record whose process is
  gone is read as nobody's and taken away.
- **A command started inside a held turn runs at once.** The holder hands its children
  `BMO_TESTBED_HELD`, its own process number, and a command that finds that number holding a seat of
  either lane, a short command's, past its time or not, or an own build's, takes the turn as its own: in the holder's seats of its lane, else as
  one seat of the lane it asks for. So a deployment's suite, a build inside a static check and a package script's inner
  `cargo test` never wait behind the turn their own caller holds, and the two lanes never wait on each
  other. A turn handed a lock of its own looks at that lock's seats alone.

## The front of the line

- **A deployment stands at the front of every lane,** it and everything it starts. Its ticket stands
  ahead of every other ticket; deployments among themselves keep the order they asked in.
- **It takes the lane's deployment's seat first,** which no other caller takes, so the commands holding
  the lane's seats never stand in its way: each heavy command of a deployment, its static check's steps
  and its suite among them, finds that seat free and runs at once. Where another deployment holds it, it
  takes the next of the lane's own seats that frees, ahead of everyone.
- **The memory gate never keeps it out** (「Memory」). What its commands are expected to take counts
  against the commands asking after them.
- **The holders are never cut.** A deployment runs beside them, on one seat's share of the width
  (「The width」).
- **A deployment says so through `BMO_TESTBED_FRONT`,** set by the deployment's verbs for themselves;
  a caller inside a harness's call is never stood at the front, whatever it sets.

## Next after the front

- **A caller standing next stands behind every deployment and ahead of every other ticket:** the
  close, its hold on the wide lane and every heavy command it starts. Callers standing next keep among themselves the order they asked in.
- **It takes one seat,** as an ordinary caller does: closes of several repositories check side by
  side, and none holds the whole machine through its check.
- **The holders are never cut,** as for the front.
- **A change check's second run of a failed step stands next too,** set for that run alone, so it does not
  wait behind every run asked since the first began.
- **A close says so through `BMO_TESTBED_NEXT`,** set for its own commands, the check it runs before it
  stands in the close line among them. Unlike the front, a caller inside a harness's call may stand next,
  since a close runs in
  one.
- **A caller standing next waits its turn out** (「Waiting never fails a command」).

## The close line

- **One line per repository on a machine,** every close of that repository standing in it in the order it
  asked, from whichever clone or worktree of it the close runs. Its lock stands under the
  data root's locks, keyed by the name the repository's declaration gives it (`docs/declaration.md`), so
  every clone and every worktree of one repository shares it. A checkout whose declaration names none,
  or does not read, is keyed by its common git directory, which its worktrees share and a separate clone
  does not.
- **A close stands in the lines of all its repositories at once,** so two closes are in one order in every
  line they share, and closes sharing none never wait for each other.
- **A close checks while it waits** (`docs/boundary.md`, 「`close-queue`」), on the commits of the closes ahead it
  stands on, or on the remote's main where it stands on none. Taken oldest first, a close ahead is stood on only
  where all of its repositories are among this one's, and in each of its lines the closes picked so far are just
  those its own commits stand on; a doubted one only once its check passed. While one that would be picked has
  said no commit, the close is told nothing. The pick is kept while the closes picked stand at the same commits.
- **A close passes those ahead of it that are not ready.** Its check passed and everything it stands on gone, it
  takes all its lines' locks, or none, unless a close still ahead holds the line, lands next, its check passed
  with nothing under it left, or has been passed as often as the line allows, which is twice. Every close it
  passes is marked, and one passed that often stands on main alone, so a close of many repositories lands in the end.
- **A close may step aside** where what it stands on fails it: it keeps its place, is doubted, so it stands on
  main alone and nothing stands on it until its check passes, and counts as one nothing has passed.
- **A lock commit of `dependents --locks` and a push by hand stand in the line as a close does, and pass
  nobody.** Any close may pass them, however often, and none stands on one while a close it does not stand on is
  ahead of it.
- **A close that has ended holds nobody:** the passes marked on it go with its tickets, and what stood on it
  picks again.
- **A deployment takes a passed whole suite of its commit as its own.** A whole suite is a
  test run in the record of the machine it ran on, with the commit and whether the tree was clean as it
  began; where it passed, the deployment's gate runs its static check and leaves its suite out
  (`docs/deploy.md`, 「What the deploy run does, in order」, step 3), so the suite runs once per commit.
- **A close waits its turn out** while its harness lives, and leaves the line once its harness is gone.
- **While it waits it says where it stands** every thirty seconds: how long it has waited, the close it waits
  for, by its scope and checkout, and why. A wait begins as its check has passed, or as a close it would stand on
  has still to say its commit; the time it checks is not counted.
- **What a close waited behind is recorded** with it as it ends, and also where its input closes or its harness
  goes without it saying how it ended.
- **A wait that lasts is told.** Behind one close for twenty minutes, `close-queue` sends `close-line-held` to the
  machine's event hook (`docs/boundary.md`, 「Events」), once for the close waited behind, whoever waits.
- What a close does inside its turn is its consumer's; the testbed supplies the line, the hold on the
  wide lane and the status.
- **A close run outside the testbed holds its line through the `close-line` verb** (`docs/boundary.md`), whose
  process holds the line until the close lets it go, so the line goes the moment that process ends.
- **`status` tells a close still checking from one waiting for its turn** (`docs/boundary.md`, 「`status`」).

## Waiting never fails a command

- **Every caller waits for its turn however long the line takes:** a caller inside a harness's call, a
  deployment, the daily whole run and a person's shell alike. A caller is inside a harness's call where
  `CLAUDE_PID` names the harness's process.
- **A waiter whose harness is gone leaves the line,** since nobody is left to run what it waits for. Its
  command does not run, and says so: a line naming its place and the holders, a verdict of not run with
  nothing tested and nothing failed, and exit code 75. That is the one way a waiter leaves the line without
  its turn.
- **A waiter whose order names placed machines too may move to one** (「A run on another machine」): it
  leaves this machine's line only once it has a seat there.
- **While it waits it says, every thirty seconds, its place in the line and who holds the lane's
  seats,** so a reader sees it is queued and not stuck.

## A holder that dies lets go

- **A holder process that dies lets its seats go with it:** each seat's lock goes the moment the
  process holding it ends, and the next in line takes it.
- **A process number is the entry's process only while the entry's own process stands behind it.** Every
  entry of the lanes, every ticket of a deployment line, and every test run and deployment the record keeps
  names the machine's mark for its process as well: the machine's boot and the kernel's own moment for the
  start of that process, taken as the entry is stood. A reader that finds the number carried by a process of another mark, or by one that has ended and
  stands only because nothing has collected it, reads the entry as nobody's, whatever a later process of
  the same number is doing. An entry that carries no mark is read by the same rule from the number's own
  start: a process that began later than the entry by more than the lane policy's
  `process_start_slack_seconds` is a different process. Where the machine will not tell a number's mark at
  all, the entry keeps its process, so a holder the reader cannot read is never cut.
- **Whoever reads a lane takes the entries of gone processes away as it reads them:** a seat's holder
  record, a waiter's ticket, a placed run's entry, a close line's record and a deployment's ticket alike,
  in the machine's deployment line and for a deploy root's turn. A line therefore
  holds nobody it cannot name a standing process for, and a number taken up by a later process never
  hands its turn, its seat or its line to that process.
- **A record matches what it holds to the machine's processes as it is written to,** and ends a test run or
  a deployment its own process never ended: `killed` where the machine stood the while and so saw its
  process go, `lost` where the machine's own boot began after the entry was written, so nothing says how it
  ended (`docs/boundary.md`, 「The record」).
- **A tied placed run leaves nothing behind:** its `placed` verb ends everything the run started before it
  ends itself, and a turn of that run whose `placed` is gone is given up, in line or held for the go.
  A caller that said it still waits and then falls silent counts as gone, so a connection that died without
  the input ending holds nothing either (`docs/boundary.md`, 「`placed`」).
- **What a gone `placed` left is found and ended.** A process carrying the mark of a tied run of this data root
  whose `placed` stands no more is ended as that run would have ended it, each such run leaving a
  `<start>-leftover-<pid>.log` under the data root's `testbed/` naming every process, when it began and whether
  TERM or KILL ended it. A waiter in a lane looks at each notice, whatever the lane settings say, and the timed
  prune looks each time it runs; one sweep runs at a time, and a run whose `placed` stands is left.
- **A harness that dies holding the turn lets it go too.** The holder of a harness's turn watches the harness's
  process named in `CLAUDE_PID`; once that process is gone the watch kills the holder and every process
  under it at once, since nobody is left to read what they would answer, and its seats go with them.

## Test scratch

- **A test run writes its temporary files in a folder of the testbed's own,** made once for each testbed
  process under the machine's temporary folder and shared by the runs under it. `run` of a test command, the
  Cargo verb's `test`, the change check's test steps and every suite unit are handed it as `TMPDIR`.
- **A sync of a file in that folder is answered at once.** A small library built with the testbed is
  preloaded into what the run starts and answers `fsync` and `fdatasync` for files under
  `BMO_TESTBED_SCRATCH` alone. Every other file is synced as ever, so what a service keeps is as safe as
  without it. Nothing but a test run is handed the library.
- **Where the library cannot be preloaded,** the run goes as it would without the folder, and one line says
  why.
- **The folder goes as its testbed ends.** Its process holds a lock on it; a folder whose lock is free is
  taken away when the next one is made and by the sweep of gone runs.
- **What outlives a run stays on the machine's own temporary folder:** the lanes' locks, the database pools'
  claims and the compile cache's server.

## A holder whose command falls silent lets go

- **A command holding a lane's turn that neither writes nor works for the silence limit is ended as hung,**
  and its seats pass on. Its length alone never cuts it: a command that keeps writing or working runs until
  it ends, however long that takes, and a person who wants it gone stops it.
- **The silence limit is ten minutes,** or the seconds a repository's declaration names in `[test]
  silence_seconds` (`docs/declaration.md`): every watch over a command run for that repository, in its
  checkout or a bench copy of it, keeps to the declared number.
- **A slow command is not a silent one, and the limit is never stretched for a slow one.** A static check
  or a deployment's gate gets no longer limit than any other command, and a check needs no warm build
  directory to stay under it. A command that computes without a word, such as a typechecker that speaks
  only once it ends or a bundler transforming its modules, asks for a processor the whole while, so it is
  working, however slow the machine and however long it lasts. A command that neither writes nor works for
  ten minutes is waiting on something, a lock, the network or a process that will not end, and that wait is
  the hang the limit is there to end. A repository whose own work waits longer by its nature, and not
  because something it waits on never comes, names its `silence_seconds`.
- **The holder watches where its command's output goes,** every three seconds: the log of a `run`, the
  files a check step's output is taken into, the pipes a suite's unit, a deployment's heavy step or a placed
  run's command is read through, and the files the Cargo verb's own standard output and error stand in.
- **At every look it also reads the processor time the command's processes have used and waited for,** the
  command it started and every process under it, as the kernel counts each one's time: the time it ran, and
  the time it stood ready to run with no processor free. Where together they came to at least the lane
  policy's share of one processor since the last look, the command is working, so a computing command a
  crowded machine gives little of a processor is working still. A process blocked on a lock, a socket or a
  child neither runs nor stands ready, so a blocked command stays silent however many processes stand under
  it; one that waits by asking again and again stands ready each time it asks, so on a crowded machine it may
  count as working until the crowding eases. A command spinning with nothing to show is working by this reading, and runs until a person stops it.
- **Once none of its output has grown and it has not worked for the limit, the command is hung.**
- **A command under it that is watched in turn speaks for it.** The holder hands its command
  `BMO_TESTBED_HEARD`, a file of its own; a watch under it, such as a suite's over a unit whose output it
  holds back until the unit ends, touches that file while its own command writes, and the holder counts the
  touch as its command writing. A command waiting for memory to free before it runs again
  (「Memory」) touches the file each time it looks, so the wait is never taken for silence.
- **A run placed on another machine is watched where it runs** (「A run on another machine」). The
  `placed` verb there passes its command's standard output and error on as they come, through pipes of its
  own, counts every byte as the command writing, reads its command's processor time as every holder does,
  and hands the command `BMO_TESTBED_HEARD`; so a placed command whose own output is that pipe, such as the
  Cargo verb's, is ended as hung on that machine at the limit, its seats there pass on, and the line and
  code 124 come back over the connection. The setup a placed run starts with is watched the same
  way.
- **What the `placed` verb hears without a byte passing it says over the connection:** while its command
  works or the file it handed it is touched, and nothing of the command's own output has come through for
  a minute by the lane policy, it writes one line on its standard error saying the command still works
  there. So a watch on the calling machine over the connection, such as a deployment's over its heavy step
  run there, hears a placed command that computes or holds its output back as working.
- **The caller passes a placed run's output on the same way,** and while bytes come over the connection it
  touches the file its own holder handed it in `BMO_TESTBED_HEARD`. It ends nothing itself: a placed
  command that holds its output back, a `run` writing to its log there or a check whose step still runs, is
  heard only by the watches on that machine, and the caller says once a minute that it still runs there
  (「A run on another machine」).
- **A hung command is ended whole:** its process group where it heads one, and every process under it, are
  sent a TERM, and whatever still stands ten seconds later a KILL.
- **It says so in one line,** `testbed:` first, naming the command, where its output went, the limit and
  what still stood under it as it was found silent: each process of its tree that had started nothing
  further, by its command line, four at most, since the process at the end of a chain is the one that waits
  and the command the watch started is only where the chain begins. It ends as failed with exit code 124, never as passed: a `run` on that code, a check's step and a suite's
  unit as failed with it.
- **A person's command whose output is a terminal or a pipe is not watched:** the Cargo verb whose
  standard output or error is a screen, another program or anything but a file runs until it ends, since
  nothing the testbed reads says whether it still writes there. On a placed machine the `placed` verb
  above it is that watch.
- The default limit, the pause before the KILL and how often the holder looks stand in the lane policy.

## Open files

- **Every verb raises its own limit on open files to the machine's ceiling** as it starts: the soft limit
  is set to the hard one, so a run, a suite, a change check, a placed run and everything each starts
  inherit it. A shell's own soft limit, a thousand files on a WSL machine, is far below what a suite of
  servers and clients standing side by side holds open, and a test that meets it fails with "Too many open
  files" for no fault of its commit. A limit that cannot be raised is left as it stands.

## Memory

- **A ticket with a free seat and no ticket keeping it back (「The turn」) starts by these rules, the first
  that applies:**
  1. A deployment's command starts, and so does every command where `BMO_TESTBED_SEAT_FREE_GB` is `0`.
  2. It gives way where the first ticket of another line, a lane's, the short commands' or the own builds', that is
     neither seated nor to be passed for want of memory (「The turn」) asked ahead of it and that line has a
     seat free: a caller at the front ahead of one standing next, that one ahead of the rest, each in the
     order they asked. A short command and an own build look at the foremost such ticket alone, and give way
     only where that one would start by these rules were no short command running, their memory and what they still have to
     take left out.
  3. It starts where no seat of any line is held, so a lone command always runs.
  4. It waits while the machine is thrashing: the memory pressure, a `some avg10`, at or above
     `thrashing_percent` in the lane policy, ten. The pressure is that of `/proc/pressure/memory`, or, where
     a control group is held to a `memory.high`, the largest of the groups beside the held ones, since a held
     group stalls on its own limit and pressures cannot be subtracted.
  5. It starts where the memory available, as the kernel's `MemAvailable` says it, less what the running
     commands still have to take, is at least the larger of what it is expected to take and
     `seat_free_gigabytes` in the lane policy, four. An own build whose memory was measured needs only what it
     is expected to take.
  6. A short command whose memory was measured starts besides where the memory available, less what the other
     running short commands still have to take, is at least what it is expected to take and
     `seat_free_gigabytes` together: it ends long before the large ones take the rest.
- **Ahead of all of these a full wide lane keeps its next command waiting** (「The lanes」), the memory gate on
  or off.
- **One waiter on the machine is judged at a time:** from the judgement until its ticket is marked seated it
  holds the gate's lock, `bmo-testbed-gate.lock` beside the wide lane's first seat, so no two waiters count the
  same memory as free. A waiter that finds it held looks again at its next look; a deployment never takes it.
- **What the running commands still have to take** is summed by holding process: what its seats' commands
  are expected to take as their tickets say, a command never measured taken as `seat_free_gigabytes`, less the
  anonymous memory its tree holds resident, another seat's holder under it left out with its own tree, and
  never less than nothing. Swapped out memory is wanted back, so it is still to take.
- **`BMO_TESTBED_SEAT_FREE_GB` names another amount** than `seat_free_gigabytes` for a machine or a test.
  A reading the machine does not give keeps nobody out. A turn handed a lock of its own reads that lock's
  queue alone.
- **A waiter the gate holds back says why** on its line: the memory available, what the running commands
  may still take and what it needs, or the memory pressure.
- **The machine's memory is the reading, not the ceiling of the unit the caller stands in,** since a
  close's heavy work stands in fences of its own outside the caller's unit: a suite run (`docs/suite.md`,
  「A fence of its own」), every check step (`docs/checks.md`, 「The static check」), the consumers' builds
  (`docs/checks.md`, 「The consumer check」) and the step fences below.
- **A step fence also holds** the build of the checkout's own testbed binary, each setup step of
  `placed --setup`, a repository's consumers command (`docs/checks.md`, 「The removed-names check」) and a
  deployment's build steps (`docs/deploy.md`, 「Where a deployment runs」).
- **A `run`, a Cargo verb and `pack` stand in a scope of their own,** `bmo-run-<pid>.scope` in `bmo-check.slice`,
  under a check step's ceilings, so what they take counts there and not against whoever asked. One already
  in a run's, a check step's or a suite run's scope stays there, as does a deployment's, and one the service
  manager gives no scope runs where it is.
- **A line stalled for memory is told.** The stall begins when a waiter is refused for memory, short or
  thrashing, and ends when a waiter starts, a deployment, a short command and an own build aside; one no
  waiter has looked at for `held_gap_seconds`, a minute, is over too. Once it has stood `held_tell_seconds`, five minutes, one waiter
  sends `memory-line-held` to the machine's event hook (`docs/boundary.md`, 「Events」), once a stall, naming
  the groups that hold the most memory. Its mark is `testbed/memory-held/` under the data root.
- **What a command holding a seat takes is measured while it holds it:** the anonymous and swapped memory
  of every process under its holder, summed, or under the holding thread alone where one process holds
  several seats, a process holding a seat of its own left out with everything under it. The largest sum is its
  peak, kept by repository, folder and command under the data root's `testbed/memory-peaks/`, the last ten; the
  largest of them is what its next run is expected to take, and stands on its ticket as it waits.
- **A command's expectation drops once its tests start.** The first look that finds a process under the holder
  running tests (「Languages」) begins a second peak, taken to the end of the run and kept the same way under
  `testbed/test-peaks/`. That look lowers the seat's ticket to the largest of the second peaks kept before,
  where that is below what the ticket says, so the build's share is no longer counted as still to take. A
  command whose tests were never measured keeps its expectation, as does a short command.
- **A command the kernel killed for want of memory runs again,** at most four runs in all: before each
  further run the testbed waits at least thirty seconds, then until six gigabytes are free, however long
  that takes, saying every minute that it still waits. The Cargo
  verb and a declared check step that asks for it do so (`docs/declaration.md`); a plain `run` does
  not. A command ended as hung is not run again, since it would hang again.
- **A kill is judged by the groups the command stands in:** its fence, and this process's group where it
  did not get into one, each by the kernel's count of the processes of that group alone. A failed run is
  taken for the command's own kill where that count rose in a `bmo-run-` or `bmo-check-` scope; for a
  kill of unknown owner where it rose in a shared group, or could not be read while the machine's count
  rose; and otherwise for the command's own failure, which ends after that one run. Both kinds of kill
  run again, and the lines say which it was.
- **A failed run during which a ceiling was reached is not run again,** since the same run would meet it
  again. The ceiling of a group holding the command counts whether or not a kill was counted; one above
  it counts only where a process of the command's group was killed. The line names the fence, its ceiling
  and how the run ended.
- **A run a signal ended and nothing took for a memory kill says so** on a line naming the signal and
  the exit code it ends on, 1, so a command killed from outside never reads as one that failed.

## The width

- **The wide lane's width is the machine's thread count.** `BMO_TEST_PARALLEL` sets another;
  anything that is not a positive whole number means the default.
- **The narrow lane's width is a quarter of it,** and never less than one.
- **A holder runs on its share of the lane's width:** the width divided by the lane's seats, never
  less than one, for each seat it holds, a deployment's seat counted as one of them. A command
  inside a held turn runs on its holder's share, or on one seat's share of its own lane where its caller's
  seat is the other lane's. A short command runs on one seat's share of the lane it asked for.
- **Each language hands the share to its runner its own way** (「Languages」): a `bun test` worker
  count, Cargo's jobs, Node's test concurrency, Vitest's and Jest's workers. A command that already
  names its own number keeps it. The Cargo verb hands Cargo its share as its jobs where neither its
  words nor its environment name them, and a whole run of the suite sizes its sweep by its share.
- **Browsers run narrower:** Playwright is handed a quarter of the width, since every worker drives a
  browser of several hundred megabytes.

## The result

- **A run ends on one line,** opening with `testbed:`: whether it passed, the language that read it,
  how many tests passed, failed and were skipped, the seconds it ran, the seconds it waited for its
  turn, and the log. A command that is not a test run says its exit code instead of counts.
- **Under a failure it prints what failed,** read out of the output by the language that ran it: the
  failing tests, each with the lines its panic left under it where the language reads them, or a
  compiler's errors, at most sixty of them.
- **A command that was not there is named first,** with the machine it is missing on, on one line opening
  with `testbed: missing command on`: where a run exits 127 with a shell's words for it, or its program is
  not there to start.
- **A run whose output is a file says its log there as the command starts,** so whoever reads that file, or
  waits on it with `wait log`, reaches what the command writes while it still runs.
- **The whole output goes to the log,** under `testbed/` in the data root, one file per run, never to
  the caller's screen. Logs older than a week go when the next run starts, and `delete-log` removes one
  by name. A line that names a run's log names one that stands: a run whose log went names none.
- **A test run whose runner writes a time report is started asking for one,** unless the command chooses a
  reporter itself; its output and exit code are the command's own, and the report is removed once read
  (「The lanes」).
- **Every heavy command says how long it waited and how long it ran.**
- **A caller that wants them written down names a file in `BMO_TESTBED_TIMES`:** every turn taken
  under it adds one line there: the command, its lane, its wait and its run. A run that waits on several
  machines and goes to a placed one adds its line too, its wait lasting until its turn there came, and a run
  placed straight away adds one with no wait. A line of a placed run names its machine. A static check reads its
  steps' waits back that way, and a change check where a failed step ran.
- **Every turn taken is remembered by its repository, its folder from the checkout's top and its command,**
  under `testbed/turn-runs/` in the data root, whatever checkout it ran in: what it waited and ran, whether it ran in a short command's seat, whether it built from nothing, the checkout, the placed machine that ran it, and when
  it ended, however short it was, the last ten of each machine, those that built from nothing counted apart. A
  turn the machine failed is not remembered. A record no run has written for thirty days is taken away. A run
  that went to a placed machine is remembered once, by the machine that sent it, its wait lasting from when it
  was asked for until its turn there came; one whose answer could not be read is not remembered.

## A run on another machine

- **A heavy run that can be placed may run on another machine** before it asks for its turn. Where it
  goes is the machine's placement (`docs/boundary.md`, 「Placement」): the placed machines its settings
  name, reached over `ssh`, or the placement endpoint's answer; with neither, or an endpoint that does
  not answer, the run stays on the machine it was started on.
- **The settings put the machines in order,** this machine among them (`docs/boundary.md`, 「The placed
  machine」, `order`). A run that can be placed goes to the first machine in the order that takes a run now:
  a seat of its lane free with nobody waiting for one, and the machine not loaded (below). Where none does, it
  waits in the line of the last one in the order that answered and is not loaded (a run that waits on several
  machines, below, stands in this machine's line beside the lines there), and a run no machine of the order takes
  runs where it was started, in this machine's line. Several placed machines are asked at once, and one slow to
  answer is passed over (`docs/boundary.md`, 「Placement」). So the order says whose seats are used first, where
  a run waits behind a machine that is merely full, and where a loaded machine sends it back instead. That is the order
  with `balance` at `order`; by default the run goes where it is expected to end first (`docs/boundary.md`,
  「Placement」). GitHub Actions' runners named ahead of another place take a run at their turn, before the
  places after them are looked at (`docs/boundary.md`, 「Placement」).
- **Under an order naming this machine and placed ones, a `run`, a `suite`, a compiling Cargo command and the
  consumer check (`docs/checks.md`, 「The consumer check」) waiting here look at each placed machine.** A thread
  a machine beside the line looks once the run has waited three seconds, or the machine's `after_seconds`, then
  every five, one waiter of this machine at a time at each machine in the order they asked, sharing that
  machine's answer for a few seconds. A machine takes it where a seat of its lane is free there, a run sent
  there and not yet started counted as holding one, the machine is not loaded, its disks stand above the floor
  and its free memory is at least the larger of the command's expected peak and a seat's least. Where several
  have room, those still being asked are waited for a second and the run goes to the first of the order, or
  with an even placement the least full, or by default the one the run is expected to end on first. It then makes the bench ready and stands there too, holding its place
  here until the seat there is had; only where it has not started within the head start is it sent to a second
  machine as well. A try that failed, the machine out of reach, the bench unready or in use at another state,
  or the far side ending before its turn, rests that machine sixty seconds.
- **A step needing a program a machine lacks is not sent to it,** and one this machine lacks it for leaves for
  a machine that has it rather than wait in this machine's line (`docs/boundary.md`, 「Placement」).
- **A second run of a failed step goes back to where its first ran** (`docs/boundary.md`, 「Placement」): the
  build stands there, so neither load nor a full lane sends it to another machine, and it uses the bench as
  the first run left it.
- **A short command whose seat here is free does not walk the order** (「The lanes」): sending it away costs
  more than the seconds it runs. Where the order leaves this machine out, it goes out as any other.
- **A loaded machine takes no run wherever it stands in the order.** A machine is loaded where its load
  figure, the larger of the last-minute and last-five-minute averages as the kernel counts them, stands at or
  above a share of its threads: `loaded_percent` in the lane policy, sixty-seven, and
  `BMO_TESTBED_LOADED_PERCENT` names another whole number for a machine or a test. The share answers to what a
  seat asks of the machine: a run in the wide lane expects a seat's share of the threads, one third of them
  with three seats, so a machine already two thirds loaded has less than one run's share to give. The seats
  count the testbed's own commands alone, and a machine that carries other work besides, a fleet of agents or a
  person's desktop, can stand with a seat free while every thread is busy; a run sent there takes many times
  what it takes on a calm machine, and a test bounded in time fails there where it passes elsewhere. A machine
  reads its own load; a placed machine answers for its own through `status --free`, whose code names the
  reason and whose line the caller passes on. A run already placed on a machine keeps its seat there whatever
  its load becomes.
- **A placed machine out of reach or behind is passed over:** a run that comes to one that does not answer, or
  whose testbed cannot be brought to the live release (below), goes on to the rest of the order, and runs where
  it was started where no machine takes it. A run that waits on several machines (below) is in this machine's line
  already: a placed machine that does not answer or cannot be made ready leaves it there.
- **What can be placed:** a `run` of a heavy command holding no front-end build, in either lane, a Bun
  test, a type check, a package script or a browser test among them; a whole run of the suite; the consumer
  check of a change; `test`, `check` and `clippy`, and a command given `--compile-only`,
  through `bmo-testbed cargo`, which run there as the same verb of that machine's testbed; and the change
  check, `bmo-testbed check` with no part named, which, where its heavy steps do not move, is placed
  whole and runs there as that machine's
  own change check over the same commit and open files, its steps in that machine's turn, its log brought
  here once it ended and named in the lines that come back as the copy here, and a failing log it keeps
  there brought here (below). The commit its `--since` names is resolved here and handed over as the commit itself, since a name such as `origin/main` names a commit only in this
  checkout and the bench there holds none of its references.
- **Where the order names this machine and placed ones, or leaves this machine out, a change check runs here**
  and each heavy step of it
  waits on all of them on its own (`docs/boundary.md`, 「Placement」).
- **A change check over several checkouts is otherwise placed whole as one set** (`docs/checks.md`, 「The change
  check over several checkouts」): every checkout laid in one bench there at the place it has under this
  machine's home, the set run there as that machine's change check, its checkouts sharing the wide seats of
  that machine's line. It goes
  by the settings' `combined_order`, whose default is every placed machine and not this one, so where every
  one of them has every seat of the lane held or waited for, the set waits in the line of one all the same;
  where none takes it, loaded or out of reach, it is checked here, where it was started. It runs here too where that order names
  this machine or the settings name no placed machine at all, and the placement endpoint refuses it rather
  than running it here (`docs/boundary.md`, 「Placement」). Once it ends there, this machine's record holds
  each checkout's run too, so `passed --check` here answers it.
- **What stays here, whatever the order says:**
  - a `run` holding a front-end build, in its words, its shell's `-c` text or a package script the names
    say nothing of, since the files it writes would not come back;
  - a run started inside a turn already held, since its holder's seat is here and it stands in it;
  - a run inside a deployment's or a whole run's unit, since those hold their own place in this
    machine's line, and a deployment's own heavy work goes to a placed machine by its own rule
    (below);
  - a run started on a placed machine, which is never placed again;
  - a run started in a checkout holding a file its declaration names as reaching what only this machine
    reaches, `[runner] local_files`, such as a test environment kept out of git that points at servers
    on this machine's loopback, since the copy carries no file git ignores and the servers stand here;
  - a run whose environment sets a variable the checkout's declaration names as reaching what only this
    machine reaches, the address of a console standing on this machine's loopback among them, since a
    placed run carries none of the caller's environment;
  - a run started in a folder the bench copy leaves out, said on a line naming it: a folder git
    ignores in its checkout, or one inside such a folder, since the bench would not hold the folder the
    command runs in;
  - a Cargo verb whose output this machine reads afterwards: a build, a run or any other subcommand that
    is not `test`, `check` or `clippy`, and a `--no-run`, unless the caller gave `--compile-only`;
  - a Cargo command or a step naming what only this machine holds: a path outside its checkout, or a
    file of it that git ignores, written as an absolute path. A path into the checkout is written there as
    the bench's own (`docs/boundary.md`, 「Placement」);
  - a change check with a part named: the quick checks are light, and the static check alone is the part
    a deployment's gate runs in its own bench;
  - the light commands no lane takes, which cost less where they stand than the copy a placed run makes.

  A run of an order that leaves this machine out, which no place takes, stays here or ends not run as
  `last_resort` says (`docs/boundary.md`, 「Placement」).

  A run that could have gone says on one line why it stays and how to start it so it may go
  (`docs/boundary.md`, 「Placement」).
- **A connection refused or dropped is tried again a few times** before the machine counts as out of reach
  (`docs/boundary.md`, 「The placed machine」).
- **Callers asking how the machine stands share one answer** for a short while, so `status` asked from
  many places at once opens one connection; bringing the testbed there to a release drops it
  (`docs/boundary.md`, 「The placed machine」).
- **The testbed there is brought to this machine's live testbed release before anything runs there.**
  The live release is the one the testbed's deploy tree names now, read at the moment of asking, never
  the release of the process that asks: a process started from an older release, such as a deployment
  that began before the testbed's own deployment went live, sees the newer release live and never brings
  that machine back to its own. Where the commit the `built-from` beside that machine's testbed names
  differs from the live release's, or none reads there, the live release's testbed is copied there and
  run there once, so a copy that does not run there is found at once, and only then its `built-from`,
  which is read back; it is said on a line naming the machine and the commit. One
  process of this machine compares and copies at a time, under one lock, the live release read again
  once the lock is held, so a copy of a release no longer live never lands over a newer one. A testbed
  running from no release, such as a checkout's own build, compares nothing (`docs/boundary.md`,
  「The placed machine」).
- **Where the testbed there cannot be brought to the live release while the machine answers,** the run
  says so on a line naming the machine, both commits and what the machine answered, sends
  `placed-release-failed` once for that live release (`docs/boundary.md`, 「Events」), and passes on down
  the order. A deployment's gate and build fail their stage instead (`docs/deploy.md`, 「Where a deployment
  runs」).
- **A placed machine that cannot be reached passes the run on.** The run says on a line that the machine
  does not answer and what its `ssh` said, and goes on down the order, to the next machine that takes it
  or here; nothing waits for a machine to come back. A run whose connection breaks under it once it has
  begun passes on the same way and starts again from its beginning. A deployment's work comes here or
  waits by its own rule (`docs/deploy.md`, 「A connection that breaks under the placed machine」).
- **A placed run says it still runs while nothing comes back.** From the moment a run goes to a placed
  machine until it ends there, every minute in which no byte of its output came over the connection (the
  lanes policy's, or the milliseconds `BMO_TESTBED_PLACED_STANDING_MS` names for a test), the
  caller says on standard error that it still runs there and for how long so far: through the wait for the
  machine to answer, the lock and the copy that bring its testbed to the live release, the copies that make
  its bench ready, its wait for its turn there and a command there that holds its output back, such as a
  `run` writing to its log there. A caller waiting on another machine burns next to nothing here, so
  without the line a watcher of its output could not tell it from a hung one. A run whose output keeps
  coming back says nothing more. The line says nothing of the run's health: a hung command is ended by the
  watches there (「A holder whose command falls silent lets go」).
- **A failing log a placed run keeps there is brought here.** Where a line of the output that comes back
  names a failing log kept apart (`docs/checks.md`, 「The change check」), this machine reads that file
  from that placed machine over the same `ssh` once the run has ended, writes it under the data root's
  `testbed/placed/<machine>/` by the file's own name, and says on standard error, on a line naming the
  copy here, that it was brought. A caller, or a close that runs the check, reads what failed in full
  without reaching that machine. A copy that cannot be made is said on a line naming what `ssh` answered,
  and changes nothing of the run's result.
- **Every log path a placed run prints is one of this machine.** Where the caller's output is a file, the
  run's own log there is followed into a copy here while it runs, and that copy is named as the command
  starts. The whole log is brought the same way once the run has ended, and the line that names it, held back until then, names the copy; a log
  that cannot be brought is named as that machine's, never as a path here.
- **An outage is told once, and its end once.** The first run that gives up on a machine sends
  `placed-unreachable`, and the runs that give up after it in the same outage send nothing more; the first
  process that finds the machine answering again sends `placed-recovered`. Both go to the machine's own
  hook, the one `env/testbed.env` names where the caller names none, and where neither names one, to the
  owner's supervisor as a notice through the receiver (`docs/boundary.md`, 「Events」, 「The placed
  machine」, 「`notice`」). `status` shows when a standing outage began.
- **There it runs in a bench copy of the caller's checkout under that machine's own testbed:** the
  caller pushes its commit into a clone of the checkout's remote in the bench, the remote a support
  checkout's main checkout names where the support checkout's own is a path on this machine, copies its
  open files over, and copies every tree the checkout's workspace names outside the repository to its
  own place under the bench root; the checkout's setup then runs there, installing each project's locked
  packages ahead of the declared steps, and the command in that
  machine's own turn, on its own seats and its own memory gate. Its output and its one result line come
  back to the caller.
- **The copy carries what git itself sees in the tree:** git names the paths it ignores there, by its
  own rules, every `.gitignore` with its `!` lines, the repository's exclude file and the account's,
  and those alone are left out. So an untracked file a `!` line takes back reaches the bench, and a file
  deleted here is deleted there. What the bench's own git ignores there stays, such as an installed
  package or a build's output, whether or not the checkout here holds it. The copy of an outside tree
  there keeps what git ignores in the tree here, and the rest of it is what the tree holds here. A run's
  copy is a repository without commits, so git lists its files there; a close's check's copy holds no
  repository. A tree that no git repository holds has no ignore rules to read, and the run
  ends as not run on a line naming it rather than copying it whole.
- **The command runs where the caller stands in its checkout:** a run started in a folder below the
  checkout's top runs in the same folder of the bench, so a package script, a test path or a language
  read from that folder means there what it means here; the setup still runs at the bench's top. A
  suite, a change check and a Cargo verb start from the checkout's top here, and so they do there.
  The folder a run is sent from is one the copy carries, since a folder it leaves out keeps the run
  here (above); a bench that holds no such folder all the same runs nothing and says so on a line
  naming the folder (`docs/boundary.md`, 「`placed`」).
- **A deployment's gate and its Cargo release build go first to the machine of the line's seat it holds:** a
  placed machine for each seat the settings write one for, this machine for the last (`docs/deploy.md`, 「The
  deployment line」), whatever the order says; a placed machine that is away passes them to the next
  (`docs/deploy.md`, 「Where a deployment runs」). A release build whose binaries ask for a newer C library than this
  machine's runs here again (`docs/deploy.md`, 「Where a deployment runs」).
- **A caller keeps its place in the line there:** one standing at the front (「The front of the line」) or
  next (「Next after the front」) here stands the same on a placed machine, the line run there carrying
  `BMO_TESTBED_FRONT` or `BMO_TESTBED_NEXT` as it stands here. A deployment's gate and release build
  therefore take that machine's turn ahead of every run placed there that is no deployment's.
- **The machine that placed it still names it** while it lasts: an entry of its lane's placed runs,
  naming the machine and whether it waits there or its turn there has come, which `status` prints and
  the service answers (`docs/boundary.md`, 「A run placed elsewhere stands here too」). It holds no seat
  here.
- **A run started on a placed machine stays there.**
- **A machine that drops it** ends the run as not run, exit code 75, and the same command run again
  goes where the placement sends it next. A deployment's gate and release build there are tried again
  instead (`docs/deploy.md`, 「A connection that breaks under the placed machine」).

## Seeing the queue

- **The `status` verb** prints each lane: its width, who holds each seat held and since when, a line
  for each seat, or nobody, and who waits behind them in order, with the front and the next marked, the own
  builds' and the short commands' holders and waiters after the wide lane's own, the short ones marked as short;
  each waiter with why it waits: every seat held, others ahead, memory short with what it needs, what is free and what the running
  commands may still take, or the machine's memory pressure; and
  each run this machine placed on another in that lane, waiting or running there; then the close line of
  the repository it is run in, its holder and who waits behind it; then the deployment line in the order it
  will serve its deployments, those waiting for their deploy root's turn included (`docs/deploy.md`, 「The
  deployment line」); then each placed machine the settings
  name, whether it answers, the release its testbed is built from and whether that is this machine's live
  testbed release, its seats and what runs on them, and why it takes no run where it takes none. `--json`
  gives the same as structure (`docs/boundary.md`).
- **Where the placement order leaves this machine out,** what keeps a run here is one set of kinds
  (`docs/boundary.md`, 「`status`」): a run that stays carries its kind to its turn, `status` lists them all,
  and a waiter for a place off this machine carries why each place took none.

## Languages

- **A language is one member of the language type in `core`:** a module of its own, answering what
  the common type asks, and named once in the list of members beside it. The run, its result and the
  `classify` verb ask that one list, so nothing else names the languages.
- **What a language answers:**
  - its name, which the result line shows and `--adapter` forces;
  - whether it claims a command, read from the program and the words after it as the shell split them;
  - the command as it runs in its turn: its share of the width handed to the runner, through an
    argument or the environment;
  - what a run's output adds up to: how many tests passed, failed and were skipped;
  - what failed, as short lines out of the output;
  - for a language that runs test files, its own naming of a test file, and the command that runs
    test files, handed the caller's words, with no per-test limit of its runner's own standing, and each
    file by its path from the folder the command runs in;
  - for a language whose runner takes a per-test limit, the words that hand it one, which the suite and the
    change check add to the caller's words unless those name a limit already or the files they run hold a
    browser file (`docs/suite.md`, 「How long a unit and a test may run」);
  - for a language whose runner also reads the words of a per-test limit from an environment variable, that
    variable's name, which is handed to the suite's units, the steps and a `run` command;
  - for a language whose runner says, while a test runs, that the test has been running long, that line
    read as the test and how long it had run, and its result line read as the test ended;
  - for a language that runs tests, whether a running process, by its program's path and its words, is its
    runner running tests already built (「Memory」);
  - for a language whose runner names, in its output, the test files that held a failed test, those
    files, and for one whose runner ends its output on a result of its own, the tests that result names
    as failed, none where no result stands, with the words that run only those tests, each matched by
    its full name (`docs/suite.md`, 「What failed runs once more」);
  - for a language whose runner reads a configuration file of its own from the folder it starts in,
    that file's name, which decides the folder its test files run from (`docs/suite.md`, 「Which
    files run」);
  - for a language whose runner writes a time report, the test files a command names and how many run at
    once, whether it runs each file whole, the command that writes the report, and the report read as each
    file's seconds;
  - for a language that runs package scripts, the command that runs a project's script;
  - for a language whose runner stands in a directory under the account's home, that directory, which a
    unit that runs its suites puts on `PATH`;
  - for a language whose toolchain a machine installs apart from the repository, the command that says
    which toolchain it is, which the `toolchain` verb runs (`docs/boundary.md`, 「`toolchain`」);
  - for a language whose commands may name a toolchain of their own, the toolchain a command names and the
    component of it the command runs that a toolchain may be installed without. Before such a command
    runs, the machine's toolchain installer is asked whether that component runs on that toolchain, with
    its own installing on demand held off so the asking changes nothing, and where it does not, the
    toolchain is installed with its minimal profile and that component alone, said on a line before it
    and on another where the install fails, the command then left to say why it cannot run. A machine
    with no installer is left as it stands;
  - for a language of a package workspace, its root configuration, the files at the repository's root
    a change to which reaches every package, and the name of its lockfile, which marks a folder
    carrying it beside a package manifest as a project of its own (`docs/checks.md`, 「Which tests a
    change runs」).
- **The ones there are:**
  - `bun`: `bun test` over anything but one test file; its test files are named `*.test.ts`, run by
    `bun test` handed each file as a path from where it runs (a word that is not written as a path
    is a filter bun matches within every test file's path) and `--timeout 0`, which lifts bun's own
    per-test limit unless the words name one; it hands a per-test limit as `--timeout` in milliseconds, in its
    words or in `BUN_OPTIONS`,
    it names a test file holding a failed test by the file's own heading above the test's `(fail)` line, its
    configuration is `bunfig.toml`, and
    it runs a project's script with `bun run`. Its root configuration is `package.json`, `bun.lock`,
    `bunfig.toml` and `tsconfig.json`, and its lockfile `bun.lock`;
  - `cargo`: build, check, clippy, test, bench, doc and nextest; it reads Rust's test harness saying a test
    has been running for over a number of seconds, and a test's `ok`, `FAILED` or `ignored` result line;
    its failed tests are the `FAILED` ones above the harness's `test result:` line, and it runs only
    named tests by handing them after `--exact`. What failed names each failed test with the lines of its
    own `---- <test> stdout ----` section from the panic, or from the section's first line where nothing
    panicked, to the first blank line or note, at most as many as the policy names, and each compiler error
    with the place it names. A command names its toolchain with a leading `+`, and `fmt` runs that
    toolchain's rustfmt;
  - `node`: package scripts that test, check or build under npm, pnpm, yarn or bun; `node --test`;
    Vitest; Jest; type checks and front-end builds, which it tells apart. A type check is `tsc`,
    `vue-tsc`, `nuxi` or `nuxt` `typecheck`, `astro check` or a script named `typecheck`, `type-check` or
    `check:types`; a build is `nuxi` or `nuxt` `build`, `generate` or `analyze`, `vite build`, `astro
    build` or a script named `build` or `bundle`, each name with any suffix after `:`, `-` or `_`. A tool
    is read run directly, through `npx`, `bunx`, `pnpx`, `bun x`, `exec` or `dlx`, or named to `bun`,
    `yarn` or `pnpm`. `bun build`, a watching command and a `tsc` asked only for its version, its help,
    its configuration or a new one are none of these. Its test files are named `*.test.js`, `*.test.mjs` and `*.test.cjs`, run by
    `node --test`, and it runs a project's script with `npm run`. Its root configuration is
    `package.json`, `package-lock.json` and `tsconfig.json`, and its lockfile `package-lock.json`;
  - `browser`: Playwright, and a `bun test` file under a `browser` directory, which it runs as bun
    does, by bun's configuration;
  - `cargo` and `node` read no configuration file of their own, so their test files run from the
    repository's root; `cargo` and `browser` name no root configuration and no lockfile, since a
    Cargo workspace is read through `cargo metadata` and a browser file stands in bun's workspace;
  - their toolchains are said by `rustc -vV` for `cargo`, `bun --version` for `bun` and
    `node --version` for `node`; `browser` names none, since it runs on bun and its browsers are the
    packages the lockfile pins. `cargo`'s and `bun`'s runners stand in `.cargo/bin` and `.bun/bin`
    under the home, and `node`'s in the system's own directories.
- **A command no language claims** still runs through the testbed when it is started there, read by
  the plain language, `plain`: its exit code, its time, and the last lines of its output on a
  failure.

### Adding a language

1. Write one module in `core`'s languages, named after the language, a member of the common language
   type, and add it to the list beside them.
2. Claim only what is heavy: a run that compiles a project or runs many tests. A light command claimed
   there is refused by the hook and queued behind every suite on the machine.
3. Widen through the runner's own handle and leave a number the command already names alone.
4. Read counts from the runner's own summary lines and sum every block, since many runners print one
   per file or binary.
5. Where it runs test files or package scripts, answer its naming and its commands for them, and
   where its runner reads a configuration file of its own, that file's name; for a package
   workspace, its root configuration and its lockfile; for a toolchain the machine installs, the
   command that says it.
6. Put a test in `core`'s tests that holds a claimed command, an unclaimed one, the widening, a
   summary read back, and its naming, commands, configuration and workspace files where it has them.
7. Nothing else changes: `classify`, the run, its result, the suite, the check and `toolchain` read the list.
   Adding a language is a minor version (`docs/boundary.md`, 「Versions」).
