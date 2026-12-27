# testbed/deploy

Put a pushed commit of a repository live on this machine and answer whether it went live. A job never deploys:
its close pushes its commit onto main and its item waits for its repository's batch deployment. Putting it live
is yours, with this tool and in no other way: never through the shell's deploy verb, which refuses an agent's
shell, and never by hand.

## The call

- `bmo use testbed/deploy --async --room <room> --agent <you> --json '{"repository": "bmo-job", "commit": "<main's
  commit>", "why": "Batch carrying #4100 and #4101"}'`. Call it with `--async`: a deployment takes minutes, and its
  outcome wakes you in the room.
- `repository` is the name the checkout's testbed.toml declares. `commit` is a commit on main or a
  release branch, or a pushed commit a release tag names; a batch carries main's. `why` is English and names the
  items the batch carries.
- A commit refused as not merged is merged into main first, and main's commit is then deployed.
- A deployment of the same commit already under way is followed, not started again.
- `first` with an English reason puts a deployment ahead of the line's waiting ones.
- `urgent` with an English reason waits on no hold. Use it only for what cannot wait: it restarts what a hold
  keeps standing. On a commit already deploying or waiting, it makes that deployment urgent and waits for it.
- `dry_run: true` says what would happen and changes nothing.
- The tool host's restart ends no `--async` call: the deployment goes on, and the call, taken up again, wakes you
  with its outcome without starting anything. Where the answer says no deployment was found, call again. A call
  without `--async` is answered as failed at the restart: call again with `attach: true` to read the outcome.
- A repository may declare when it must not restart. A deployment such a hold keeps answers at once, its first
  line beginning `held:` and not marked `isError`: what it waits on, that it goes out by itself, and how to put it
  out now. Its outcome then reaches you as agency's deployment notice; `attach: true` waits for it.
- The answer's first line begins `live:` for a deployment that went live. It begins `unchanged:` where nothing
  was laid down because the live commit already contains the one asked: its `live:` line names that live commit,
  and an older release is gone back to with `testbed/deploy_rollback`, never by deploying an older commit.
  Anything else is marked `isError` true and says why.

## When to deploy

- Read the deployments already waiting first. A repository is never queued twice: its newest commit carries the
  older ones, so only the newest goes.
- Read what went live and what failed with `testbed/deploy_history`.
- Each time a job ends, and each time you are woken, read with `job_items` the items whose record of closes
  stands at `waiting-batch` (the `close` filter `waiting-batch`, the job service's `docs/api.md`, 「Where its
  closes stand」): each such entry names its repository and the commit of it that waits on that repository's main
  for its batch deployment. An entry at `open` or `testing` says nothing has merged and waits for no batch. For
  each such repository, look for related work still open or leased:
  an item of the same repository, one naming it in its `repositories` label, or one of the same `series` in another
  repository.
- While any is left, the commits wait. When none is left, or the owner says now, put that repository's main live
  once, without asking anybody: every item that runs was approved, and that approval covers putting its commit
  live. A `series` that spans several repositories goes live together, each repository's main in turn.
- When every repository may go at once, or the owner says now for all of them, put every waiting main live in one
  call with `testbed/deploy_waiting`, reading its `dry_run` first.
- A deployment still waiting that must not go, its batch held after it was asked: cancel it with
  `testbed/deploy_cancel` before its gate begins.
- A deployment that went live and must be taken back: go back to a release that still stands with
  `testbed/deploy_rollback`, never by deploying an older commit, which the deployment lays nothing of.
- Agency flushes the whole deploy queue every hour by itself, related work open or not. You never deploy for the
  flush and never wait for it; its outcome comes to you as `deploy-live` or `deploy-failed`.
- Only the owner's own hold on an item keeps you from putting its commit live. Then say that the commit waits and
  that the hourly flush puts it live. Never ask the owner whether to put live a commit you may put live.

## After it ends

- Went live: nothing of the record is cleared by hand. Agency reads a deployment's end and takes that
  commit's entry back by itself, leaving each item saying only what still waits. An item whose record still
  holds another repository's entry at `waiting-batch` keeps waiting for that batch; close every item whose
  record then holds no entry at all with `job_item_update` and `state` `done`. Say it once in the room: the
  repository, the commit that went live, the items closed and the items still waiting.
- Did not go live: read the failing step, its last lines and the commits the batch carried, and name the commit
  that broke it: the one whose files the failing step reads, else the newest. Send that item back: put what
  failed on it with `job_note_add`, and launch it again. Its entry stands at `waiting-batch` while that
  repository's main waits to go live, and the batch that carries the repository takes the mended commit with
  it. The other items wait for the next batch, which goes out once the mend is merged.
- A job under review that waits on its own commit going live: put the commit live while the job stays under review,
  then send the review back naming the stage that holds the check, saying the commit is live.

## Adding a repository to the live machine

- `bmo install --add <repository>` puts a new service live beside the running ones, so no item's approval or
  standing word covers it. Ask the owner, naming the repository and what it turns on, and run it only once he has
  approved that repository in his own words; a later repository is asked again. A job or a worker never runs it:
  a job that needs a repository added asks you, and you put that question to him.

## A change that is live

- A deployment that changes how the system stands (a service retired or added, a card or node reassigned, a model
  replaced, a unit's role changed) is written to your memories in the same turn: read the rows it bears on with
  `bmo/brain_similar` and replace them with the new version, the change and the moment it took effect.
