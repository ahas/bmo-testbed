---
name: bmo-testbed
description: How the bmo-testbed tools run heavy test and build commands through the machine's one queue and read what they came to (a test run's counts and log, a change check, the lanes and a deployment's steps), and how testbed/deploy puts a pushed commit live.
---

# bmo-testbed

The testbed holds one machine's heavy commands in line. It has two lanes: the wide one, a few seats sharing
the machine's threads, and the narrow one, two seats sharing a quarter of them. A command started through it waits
for a seat, runs on its share of the threads, and leaves a test run in the testbed's record with its counts,
its log and its state. A deployment holds a seat of its own while it runs. The `bmo-testbed` MCP server runs
commands through that queue and reads the record back.

## Running a heavy command

1. Run it with `testbed_run` instead of in a shell:

   ```json
   { "command": ["cargo", "test", "-p", "<crate>"], "checkout": "<absolute path of the checkout>" }
   ```

   Pass `"queue": "narrow"` for a command that takes only a few threads, such as a front-end type check or
   build; default: the wide lane. The answer has `exitCode`, `logPath`, `waitedMs` (the wait for a seat),
   `spentMs` (the run itself) and `testRunId`.
2. Read the result with `testbed_test_run` and `{ "testRunId": <id> }`: `state` (`passed`, `failed`,
   `not-run` or `running`, and for a run whose process went without ending it `killed` or `lost` once the
   record matched it to the machine, or `gone` while that match waits), `passedCount`, `failedCount`,
   `skippedCount` and `logPath`. Read the log file for the failures. Do not run the command again only to see
   its output another way.

A command waits for its seat however long the line takes, and runs until it ends.

## A checkout's checks

- `testbed_check` with `{ "checkout": "<path>" }` runs the change check: the quick checks, the declared
  static steps and the tests the change touches, in one log; a failed step that only reads the tree starts no
  heavy one. Pass `since` to name the commit the change is read from; default: where the branch left the main branch. For a change across
  several repositories, pass `checkouts` instead, each `{ "path": "<path>", "since": "<commit>" }` with
  `since` optional; the set runs as one run, every line naming its repository.
- `testbed_suite` with `{ "checkout": "<path>" }` runs the whole suite. It can take many minutes: call it
  once, wait for its answer and read its log.

Both answer as `testbed_run` does.

## Seeing the machine

- `testbed_queues`: each lane's `width`, its `holders` (one per seat held), and who is `waiting`, in the
  order they will be served; `front` and `next` mark those ahead of the ordinary line. `placed` lists the
  runs this machine sent to another, each with its `machine`, `heldAt` null while it waits there.
- `testbed_test_runs`: the test runs, newest first. Pass `checkout` to narrow them to one checkout. While
  `more` is true, pass the last item's `id` as `after` for the next page.
- `testbed_deployments` and `testbed_deployment` with `{ "deploymentId": <id> }`: each deployment's `state`,
  every step with its exit code and times, and `stoppedFor`, the stage it stopped in when it did not go live.

## Putting a commit live

Put a pushed commit live only with the hosted tool `testbed/deploy`; the shell's `deploy` verb refuses an
agent. Read its arguments with `bmo use testbed/deploy --describe`. Beside it, for the same sessions:
`testbed/deploy_waiting` puts every repository's waiting main branch live in one call, `testbed/deploy_cancel`
cancels a deployment that still waits in the line, and `testbed/deploy_history` lists what went live and what
failed. The deploy history is the system's record: nobody may edit or delete it.

## Refusals

A tool error's text is JSON with `status` (when the service answered), `code` and `error`, an English
sentence, and `next`, the step to take instead, where the service names one. Match on `code`:

| Code | What to do |
|---|---|
| exit code 75 | The harness the command ran for went away before its seat came; nothing ran. Call again with the same arguments. |
| `not-found` | No test run or deployment has that id; the record keeps them for a limited number of days. List them again with `testbed_test_runs` or `testbed_deployments`. |
| `bad-request` | The arguments are not the tool's shape, for example an empty `command`, or `since` given with `checkouts`. Fix what the sentence names and call again. |
| `unauthorized` | The server's token is missing or wrong. Report the sentence; do not retry. |
| no `code` | The service could not be reached, or the verb could not start. Check that the checkout path exists; otherwise report the sentence. |
