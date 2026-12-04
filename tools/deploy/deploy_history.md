# testbed/deploy_history

Read the deployments this machine's testbed record keeps, newest first, one a line: when each started, its
repository, its commit, how it stands (`running`, `live`, `unchanged` where it laid nothing down, `rolled back`, `failed`, `stopped`,
`gone`, `killed` or `lost`) and the sentence beside its outcome.

## The call

- `bmo use testbed/deploy_history --room <room> --agent <you> --json '{"repository": "bmo-job", "limit": 10}'`.
- `repository` keeps one repository's deployments; `limit` is how many, 20 where none is given and 200 at most.

## Changing it

The deploy history is the system's record, written by each deployment as it runs. Nobody may change it or take a
deployment out of it: `testbed/deploy_history_set` and `testbed/deploy_history_remove` refuse every call. To put
another commit live, deploy it with `testbed/deploy`; to take a deployment back, go back to a release that still
stands with `testbed/deploy_rollback`. A rollback's line names who asked it and why.
