- **`bmo check` checks a change in one call:** the quick checks, the static steps, formatting and lint, and the
  tests the change touches. The whole suite is the batch deployment's. Once the last commit is made, run
  `bmo check --checkout <each checkout you changed>`, with `--leave-browser` where parts follow yours: a
  `bmo check` without `--checkout` leaves no record that can be read, and `bmo job done` is refused where a
  configured check fails, with the words of what to mend.
- **Screens and browser tests come once, at the end.** A failed browser test is mended from its own failure and
  run once more; no older code is stood up to compare with. A part that others follow takes no screen look and
  runs no browser test: it ends with its fast tests and one `bmo check --leave-browser --checkout <each checkout
  you changed>`. The last part takes both once for the whole job, the screens earlier parts changed in other
  repositories among them, and its check names every checkout the job changed.
