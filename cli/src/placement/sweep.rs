//! The sweep of the placed machine's benches that nothing stands on any more.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_suite::cargo::CACHE_PROGRAM;

use super::{
  BENCH_SECTION, CACHE_BROKEN_MARK, CACHE_MISS_MARK, CLOSE_SECTION, DEPLOY_SECTION, MachinePlacement,
  SWEEP_CHUNK, far_path, quoted, said, succeeded,
};
use crate::compile_cache::BROKEN_FILE;

impl MachinePlacement {
  // The benches other checkouts of the repository left beside its one deployment bench there taken away: each
  // repository in the bench's folder whose root commits are the commit's own, but for the bench itself and for
  // every folder `laid` names or holds one of; said on a line, and failing nothing (docs/boundary.md,
  // 「A deployment's bench stands apart」).
  pub(super) fn remove_stale_benches(&self, checkout: &Path, commit: &str, bench: &str, laid: &[String]) {
    let words = &LANES.placed;
    let roots = Command::new("git")
      .args(["rev-list", "--max-parents=0", commit])
      .current_dir(checkout)
      .stdin(Stdio::null())
      .stderr(Stdio::null())
      .output()
      .ok()
      .filter(|done| done.status.success())
      .map(|done| {
        let mut roots: Vec<String> =
          String::from_utf8_lossy(&done.stdout).split_whitespace().map(str::to_owned).collect();

        roots.sort();
        roots.iter().map(|root| format!("{root} ")).collect::<String>()
      })
      .filter(|roots| !roots.is_empty());
    let (Some(roots), Some((folder, name))) = (roots, bench.rsplit_once('/')) else {
      return;
    };
    // A tree laid for this deployment is kept, and so is the folder of the bench's folder holding one deeper
    // down: a sibling repository whose history was split from the deployed repository's shares its root
    // commits, so the roots alone would take that dependency for another checkout's leftover.
    let mut kept = vec![name.to_owned()];
    let below = format!("{folder}/");

    for place in laid {
      if let Some(rest) = place.strip_prefix(&below) {
        let first = rest.split('/').next().unwrap_or_default();

        if !first.is_empty() && !kept.iter().any(|kept| kept == first) {
          kept.push(first.to_owned());
        }
      }
    }

    let skips = kept
      .iter()
      .map(|kept| format!("[ \"$d\" = {} ] && continue;", quoted(kept)))
      .collect::<Vec<String>>()
      .join(" ");
    // Each folder's root commits are read as git lists them, sorted and each followed by a space, as `roots` is.
    let line = format!(
      "cd {} 2>/dev/null || exit 0; for d in */; do d=${{d%/}}; {skips} \
       [ -e \"$d/.git\" ] || continue; \
       r=$(git -C \"$d\" rev-list --max-parents=0 HEAD 2>/dev/null | sort | tr '\\n' ' '); \
       [ \"$r\" = {} ] || continue; rm -rf -- \"$d\" && echo \"$d\"; done; exit 0",
      far_path(folder),
      quoted(&roots),
    );
    let done = self.ran_there(&line);
    let machine = self.settings.label();

    match done {
      Ok(done) if done.status.success() => {
        let names: Vec<String> = String::from_utf8_lossy(&done.stdout).lines().map(str::to_owned).collect();

        if !names.is_empty() {
          eprintln!(
            "{}",
            fill_marks(&words.stale_removed, &[("machine", machine), ("names", &names.join(", "))])
          );
        }
      }
      done => eprintln!(
        "{}",
        fill_marks(&words.stale_unremoved, &[("machine", machine), ("said", &said(&done))])
      ),
    }
  }

  /// The superseded benches taken away there and the compile cache read, once a run the caller placed there
  /// has ended and once where the machine turns a run away for a disk below the settings' free floor
  /// (`takes_run`; docs/boundary.md, 「The placed machine」): every tree under either bench root whose place is
  /// one this machine lays trees at and whose counterpart no longer stands here is removed, the trees it took
  /// said on a line; where the machine's `ssh` finds no compile cache on its search path, `cache_there` says
  /// and tells it, and where its `compile-cache` wrote that the cache stays broken, `cache_broken` does. Nothing here fails a run: a listing the machine will not answer is said on a line, and a
  /// tree that stands under a checkout or tree which stands here is left whatever else it holds.
  pub fn sweep_benches(&self) {
    // One command lists both roots, each tree relative to its root so its place maps back to this machine
    // without knowing that machine's home, and the cache questions are asked in the same `ssh` the builds
    // there answer from. The sentinels divide the answers; a relative path never begins with one.
    let listing = format!(
      "{{ command -v {program} >/dev/null 2>&1 || echo {missing}; \
       f=\"${{BMO_DATA_DIR:-$HOME/.local/share/bmo/data}}\"/{broken_file}; \
       [ -f \"$f\" ] && printf '%s%s\\n' {broken} \"$(tr '\\n' ' ' <\"$f\")\"; echo {runs}; \
       {{ cd {bench} 2>/dev/null && find . -mindepth 2 -name .git -prune -print; }} 2>/dev/null; \
       echo {deploys}; \
       {{ cd {deploy} 2>/dev/null && find . -mindepth 3 -name .git -prune -print; }} 2>/dev/null; \
       echo {closes}; {close_trees} true; }}",
      program = quoted(CACHE_PROGRAM),
      closes = quoted(CLOSE_SECTION),
      close_trees = self.close_listing(),
      missing = quoted(CACHE_MISS_MARK),
      broken_file = BROKEN_FILE,
      broken = quoted(CACHE_BROKEN_MARK),
      runs = quoted(BENCH_SECTION),
      bench = far_path(self.settings.bench.trim_end_matches('/')),
      deploys = quoted(DEPLOY_SECTION),
      deploy = far_path(self.settings.deploy_bench.trim_end_matches('/')),
    );
    let read = self.ran_there(&listing);

    if !succeeded(&read) {
      eprintln!(
        "{}",
        fill_marks(
          &LANES.placed.swept_unswept,
          &[("machine", self.settings.label()), ("said", &said(&read))]
        )
      );
      return;
    }

    let listing = read.map(|done| String::from_utf8_lossy(&done.stdout).into_owned()).unwrap_or_default();

    self.cache_there(!listing.lines().any(|line| line == CACHE_MISS_MARK));
    self.cache_broken(listing.lines().find_map(|line| line.strip_prefix(CACHE_BROKEN_MARK)));

    let mut section = "";
    let mut runs: Vec<String> = Vec::new();
    let mut deploys: Vec<String> = Vec::new();
    let mut closes: Vec<String> = Vec::new();

    for line in listing.lines().filter(|line| !line.is_empty()) {
      if line.starts_with('#') {
        section = line;
        continue;
      }

      let Some(tree) = line.strip_suffix("/.git").map(|rest| rest.trim_start_matches("./")) else {
        continue;
      };

      if section == CLOSE_SECTION {
        closes.push(tree.to_owned());
        continue;
      }

      if !self.superseded(section, tree) {
        continue;
      }

      match section {
        BENCH_SECTION => runs.push(tree.to_owned()),
        DEPLOY_SECTION => deploys.push(tree.to_owned()),
        _ => {}
      }
    }

    self.sweep_root(self.settings.bench.trim_end_matches('/'), &runs);
    self.sweep_root(self.settings.deploy_bench.trim_end_matches('/'), &deploys);
    self.sweep_root(self.settings.close_bench.trim_end_matches('/'), &self.superseded_slots(&closes));
  }

  // The repositories under the close benches' root, one `.git` a slot's bench.
  fn close_listing(&self) -> String {
    format!(
      "{{ cd {} 2>/dev/null && find . -mindepth 3 -name .git -prune -print; }} 2>/dev/null;",
      far_path(self.settings.close_bench.trim_end_matches('/'))
    )
  }

  // The close benches alone swept, for this machine, whose other bench roots may hold another machine's.
  pub(super) fn sweep_close(&self) {
    let listed = self.ssh().arg(format!("{{ {} true; }}", self.close_listing())).output();

    if !succeeded(&listed) {
      eprintln!(
        "{}",
        fill_marks(
          &LANES.placed.swept_unswept,
          &[("machine", self.settings.label()), ("said", &said(&listed))]
        )
      );
      return;
    }

    let trees: Vec<String> = listed
      .map(|done| String::from_utf8_lossy(&done.stdout).into_owned())
      .unwrap_or_default()
      .lines()
      .filter_map(|line| line.strip_suffix("/.git").map(|rest| rest.trim_start_matches("./").to_owned()))
      .collect();

    self.sweep_root(self.settings.close_bench.trim_end_matches('/'), &self.superseded_slots(&trees));
  }

  // The slots, each `<repository>/<number>`, none of whose repositories stands here any more.
  fn superseded_slots(&self, trees: &[String]) -> Vec<String> {
    let mut slots: std::collections::BTreeMap<String, bool> = std::collections::BTreeMap::new();

    for tree in trees {
      let mut parts = tree.splitn(3, '/');
      let (Some(repository), Some(number), Some(place)) = (parts.next(), parts.next(), parts.next()) else {
        continue;
      };
      let gone = self.superseded(BENCH_SECTION, place);

      *slots.entry(format!("{repository}/{number}")).or_insert(true) &= gone;
    }

    slots.into_iter().filter_map(|(slot, gone)| gone.then_some(slot)).collect()
  }

  // Whether the tree the sweep found under `section` at `tree`, relative to its bench root and without its
  // `.git`, is superseded: the counterpart of its place — this machine's home before it, or the whole path it
  // mirrors where that never stood under home — no longer exists here. A listing of a section the sweep did
  // not ask for names nothing.
  fn superseded(&self, section: &str, tree: &str) -> bool {
    // A deployment's trees stand under the folder of the repository's name, which maps to no place here.
    let place = match section {
      DEPLOY_SECTION => tree.split_once('/').map_or("", |(_, rest)| rest),
      BENCH_SECTION => tree,
      _ => return false,
    };

    if place.is_empty() {
      return false;
    }

    // The counterpart either where a tree under home is laid or where one outside it is laid as its whole
    // path from the root; superseded where neither stands.
    let under_home = self.home.join(place);
    let from_root = PathBuf::from(format!("/{place}"));

    !(under_home.exists() || from_root.exists())
  }

  // The listed trees of one bench root taken away, in chunks, each `cd`ed into its root first so the
  // relative places carry that machine's own expansion of it; what it took, or what it said, on a line.
  fn sweep_root(&self, root: &str, trees: &[String]) {
    if trees.is_empty() {
      return;
    }

    let mut taken: Vec<&str> = Vec::new();

    for chunk in trees.chunks(SWEEP_CHUNK) {
      let removal = format!(
        "cd {root} && rm -rf -- {trees}",
        root = far_path(root),
        trees = chunk.iter().map(|tree| quoted(tree)).collect::<Vec<_>>().join(" ")
      );
      let done = self.ran_there(&removal);

      if succeeded(&done) {
        taken.extend(chunk.iter().map(String::as_str));
      } else {
        eprintln!(
          "{}",
          fill_marks(
            &LANES.placed.swept_unswept,
            &[("machine", self.settings.label()), ("said", &said(&done))]
          )
        );
      }
    }

    if taken.is_empty() {
      return;
    }

    eprintln!(
      "{}",
      fill_marks(&LANES.placed.swept, &[("machine", self.settings.label()), ("names", &taken.join(", "))])
    );
  }
}
