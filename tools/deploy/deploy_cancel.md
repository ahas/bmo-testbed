# testbed/deploy_cancel

Cancel one deployment that still waits in the deployment line, before its gate begins. Only a session that may use
`testbed/deploy` may call it; the shell's `deploy cancel` refuses an agent's shell.

## The call

- `bmo use testbed/deploy_cancel --room <room> --agent <you> --json '{"repository": "bmo-job", "commit": "<the
  waiting commit>", "why": "The batch is held for #4102"}'`.
- `repository` and `commit` name the waiting deployment as it was asked; `why` is English. You are recorded as who
  cancelled it.
- The call waits until the deployment has ended, at most about a minute.

## The answer

- `cancelled: ...` where it ended with nothing built or written.
- An error where nothing of that commit waits, or where it had already begun: a deployment under way is never
  cancelled and runs to its own end. To take one back once it is live, go back to the release before it with
  `testbed/deploy_rollback`.
