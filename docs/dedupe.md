# Identical files merged into one

## What it is

- **The `dedupe` verb keeps one copy on disk of files whose bytes are identical** under a data root: the
  copies become names of one file (hard links). Every path stays, with its owner, group and read
  permissions.
- **A shared file carries no write permission,** so a program that rewrites it in place fails with a
  permission error and the other names keep their bytes. Deleting a name, and replacing it by renaming
  another file over it, work as before. A program that keeps files under a merged folder replaces them
  that way.
- **A file down to one name gets its mode back.**

## What may be merged

- A regular file of a set's globs, of 4,096 bytes or more, on the root's disk and of the running account.
- It has rested for its set's `settle_minutes` since its last modification, and was not modified more than
  ten minutes after its birth.
- Every name of it was seen by the survey.
- Two files are merged only with the same bytes, owner, group, read and execute permissions and access
  list. A file of a `keep_times` set merges only with files of its own modification time.

## How a run works

1. What a run cut short left standing is taken down.
2. The sets are surveyed, and files whose size another file shares are hashed. Hashes are kept in
   `testbed/dedupe/dedupe.sqlite` under the data root, so an unchanged file is read once. Reading is paced
   at 60 MB a second and dropped from the page cache.
3. A pair is merged while both files are held by read leases, which nobody writing to either allows: the
   bytes are compared, and each name is exchanged with a link to the file kept. A writer arriving during
   the merge ends it, and what it writes stays in its own file.
4. Files already under several names are kept from being written, and files down to one name get their
   mode back.

## The settings

`env/dedupe.toml` under the data root. Where no file stands, a run merges nothing. A key that is not listed
here refuses the run.

| Key | Meaning |
|---|---|
| `root` | The folder merged in, an absolute path |
| `dry_run` | `true` counts what a run would save and changes no file |
| `exclude` | Globs of files and folders left out: one with no `/` matches a name at any depth, one with a `/` a path from the root |
| `[[set]] files` | Globs of paths from the root; `*` stays within a folder, `**` crosses folders. The first set that matches takes a file, and a file in no set is not touched |
| `[[set]] settle_minutes` | How long a file rests unmodified before it may be merged |
| `[[set]] keep_times` | Whether the set's files keep their modification times; `false` where not given |

## When it runs

- `bmo-dedupe.timer` starts `bmo-dedupe.service` every five minutes, in `bmo-upkeep.slice` at idle
  processor priority; every deployment of this repository links and starts them.
- One run stands at a time. A run that failed sends `dedupe-failed` (`docs/boundary.md`, 「Events」).
