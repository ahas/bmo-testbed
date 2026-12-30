- **A job never deploys.** The supervisor puts a repository live. A batch deployment that fails names the commit
  that broke it, and that item comes back to be mended. A check that needs the commit live is named in the report
  as still waiting on it.
- **A job never installs.** `bmo install --add`, `--preset` and `--set` are the supervisor's alone; `--status`
  and a `--dry-run` change nothing.
