# testbed/deploy_rollback

Take a repository back to the release of an older commit that still stands on this machine. Only a session that may
use `testbed/deploy` may call it; the shell's `deploy rollback` refuses an agent's shell.

## The call

- `bmo use testbed/deploy_rollback --room <room> --agent <you> --json '{"repository": "bmo-job", "commit": "<the
  older commit>", "why": "The new release breaks the queue"}'`.
- `commit` names a release that still stands; `why` is English. You are recorded as who asked.
- It runs on the deployment's own road, waiting its turn like any deployment, with no gate, and with no build where
  the release is whole. Every unit of the repository is restarted together. The call waits until it has ended.
- A hold keeps a rollback as it keeps a deployment, and the call then answers `held:` at once. `urgent` with an
  English reason waits on no hold.

## The answer

- What `testbed/deploy` answers of a deployment: `live: ...`, the commit it was taken back from, the reason and the
  unit.
- An error where the release stands no more, naming the releases that still stand; where the commit is already
  live; or where the release being left carries a store migration the older release cannot read, naming each file.

## After it

- A deployment of the commit it was taken back from, or of an older one that commit carries, is refused until a
  newer commit goes live; `testbed/deploy_waiting` passes such a head over with a line.
