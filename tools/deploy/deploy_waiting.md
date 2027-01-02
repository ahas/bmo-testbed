# testbed/deploy_waiting

Put every repository's waiting main branch live in one call. A repository waits where its main branch's head is
not the commit live on this machine; one that differs from it in the root `Cargo.lock` alone, with no locked
registry or git package moved, does not wait and goes live with the next change, unless its sources changed.

A repository built from another repository's code also waits where files its release was built from changed
there. Its line says why: it follows at the next hourly run, and this call starts that follow-up without waiting
for it; it waits for the daily run at the time named; it waits for a source that is not live yet; or its last
follow-up failed and the sources have not changed since. A follow-up deploys only where the program differs, and
tells nobody when it goes live. `testbed/deploy_history` shows it; `bmo-testbed deploy sources` shows what each
service was built from, and `bmo-testbed deploy --follow` in a checkout starts one at once. Only a session that may use `testbed/deploy` may call it, and the same rules
hold: never through the shell, and only commits you may put live.

## The call

- `bmo use testbed/deploy_waiting --async --room <room> --agent <you> --json '{"why": "Batch carrying #4100 and
  #4101"}'`. Call it with `--async`: it waits for every deployment it starts, but not
  for one a hold keeps.
- `why` is English and names the items the batch carries.
- `dry_run: true` lists what waits, each repository with its live commit and its main branch's head, and starts
  nothing. Read it first. This call reads no goal and puts every repository it lists live, so call it only when none of
  them waits for a goal, or when a person says to deploy all of them, and none is under the owner's own hold.
  Otherwise put the repositories that may go one by one with `testbed/deploy`.
- A repository with nothing live on this machine is never put live by it: adding a service is `bmo install --add`,
  which only the owner approves.

## The answer

- A line for each repository, in name order: `<repository>: live: ...` where it went live,
  `<repository>: unchanged: ...` where nothing was laid down, `<repository>: not live: ...` with why where it
  did not, `<repository>: held: ...` where a hold keeps its deployment, which goes out by itself and is not waited
  for, `nothing waits` where its head is live or only its lock followed, or why it was passed over.
- The answer is marked `isError` true where any deployment failed or was refused; a held one is no error. Handle each repository as
  `testbed/deploy`'s manual says for a deployment that went live or did not.
- The tool host's restart ends no `--async` call: every deployment was started first and goes on, and the call,
  taken up again, wakes you with what came of each without starting anything; a repository it never started
  reads `waits:`. A call without `--async` is answered as failed at the restart: read what came of each with
  `testbed/deploy_history`.
