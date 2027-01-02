//! The build tree (docs/deploy.md, 「The releases」): a detached worktree moved to each commit deployed,
//! standing inside `deploy-expand` beside the deploy tree at the source checkout's own path, where the release
//! build runs, so its own target directory keeps the build warm from one deployment to the next, until the
//! prune takes it once the last deployment has outlived its span.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use bmo_testbed_core::declaration::{Repository, root_of};
use bmo_testbed_core::main_branch::MainBranch;
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_shown;
use bmo_testbed_core::worktrees::locked;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::deployment::DeployPlaces;
use crate::progress::read_deploy_progress;
use crate::release::{beside, is_release_name, put_link, releases_dir};
use crate::remove::remove_tree;
use crate::run::{Ran, command, words};
use crate::tree::{read_deploy_record, short};
use crate::unit::first_chars;

/// Runs one command to its end in a directory: whether it passed, and what it printed on both streams.
pub type CommandRun<'a> = &'a dyn Fn(&[String], &Path) -> Ran;

/// The folder the build tree and the trees laid for it stand in: beside the deploy tree, named after it with
/// `-expand`.
pub fn expansion_folder(deploy_dir: &Path) -> PathBuf {
  beside(deploy_dir, "-expand")
}

/// The build tree of the deploy tree's deployments from `source`: inside its folder at the source's own path.
pub fn expansion_tree(deploy_dir: &Path, source: &Path) -> PathBuf {
  mirrored(&expansion_folder(deploy_dir), source)
}

/// Where a tree standing for `checkout` inside `folder` stands: at the checkout's own absolute path below the
/// folder, so every tree laid for it at the path it has from the checkout stands inside the folder at its own
/// path, and a path any manifest names resolves to one place (docs/deploy.md, 「The releases」).
pub fn mirrored(folder: &Path, checkout: &Path) -> PathBuf {
  let mut at = folder.to_path_buf();

  at.extend(checkout.components().filter(|part| matches!(part, Component::Normal(_))));
  at
}

/// The folder a tree standing for `checkout` was mirrored into, as `mirrored` puts it; none where the tree
/// does not stand at the checkout's path.
pub fn mirror_folder(tree: &Path, checkout: &Path) -> Option<PathBuf> {
  let mut parts: Vec<Component<'_>> =
    checkout.components().filter(|part| matches!(part, Component::Normal(_))).collect();
  let mut folder = tree.to_path_buf();

  while let Some(part) = parts.pop() {
    if folder.file_name() != Some(part.as_os_str()) {
      return None;
    }

    folder.pop();
  }

  Some(folder)
}

/// A folder a tree is to be mirrored into that stands as a worktree itself taken away through the repository
/// it belongs to, so the tree is made inside an empty folder rather than inside another worktree; what git
/// cannot take away goes through the guarded removal. A folder that is no worktree is left as it stands.
pub fn clear_mirror_folder(folder: &Path, data_root: &Path, run: CommandRun<'_>) -> Result<(), String> {
  if !folder.join(".git").exists() {
    return Ok(());
  }

  discard_build_tree(folder, data_root, run)
}

/// The deploy root's releases folder reached from beside the build tree as from beside the deploy tree: a
/// link named as that folder laid in the tree's parent onto it, the folder made where it does not stand yet
/// (docs/deploy.md, 「The releases」). A folder of release-named folders a step wrote there before the link
/// stood is taken away through the guarded removal; a link into the committed trees or anything else
/// standing there refuses.
pub fn link_releases(deploy_dir: &Path, tree: &Path, data_root: &Path) -> Result<(), String> {
  let releases = releases_dir(deploy_dir);
  let (Some(parent), Some(name)) = (tree.parent(), releases.file_name()) else {
    return Ok(());
  };
  let place = parent.join(name);
  let said = &DEPLOY.expansion;
  let unlinked = |why: &str| {
    fill_shown(
      &said.releases_unlinked,
      &[("at", &place.display()), ("releases", &releases.display()), ("why", &why)],
    )
  };

  match std::fs::symlink_metadata(&place) {
    Ok(meta) if meta.file_type().is_symlink() => {
      let named = std::fs::read_link(&place).unwrap_or_default();

      if named.starts_with(committed_trees(deploy_dir)) {
        return Err(unlinked(&said.releases_blocked));
      }
    }
    Ok(meta) if meta.is_dir() && releases_only(&place) => {
      remove_tree(&place, data_root).map_err(|why| unlinked(&why))?
    }
    Ok(_) => return Err(unlinked(&said.releases_blocked)),
    Err(_) => {}
  }

  std::fs::create_dir_all(&releases).map_err(|why| unlinked(&why.to_string()))?;
  std::fs::create_dir_all(parent).map_err(|why| unlinked(&why.to_string()))?;
  put_link(&place, &releases).map_err(|why| unlinked(&why.to_string()))
}

// Whether a folder holds nothing but folders named as releases are.
fn releases_only(folder: &Path) -> bool {
  std::fs::read_dir(folder).is_ok_and(|mut entries| {
    entries.all(|entry| {
      entry.is_ok_and(|entry| {
        entry.file_type().is_ok_and(|kind| kind.is_dir())
          && is_release_name(&entry.file_name().to_string_lossy())
      })
    })
  })
}

/// The name of the build tree's target directory, which a move to another commit leaves standing.
const TARGET_DIR: &str = "target";

/// The build tree's target directory, where the release build keeps its output between deployments.
pub fn build_target(deploy_dir: &Path, source: &Path) -> PathBuf {
  expansion_tree(deploy_dir, source).join(TARGET_DIR)
}

/// Whether a deployment of the deploy root is running: its progress record holds a run with no ending whose
/// process still stands.
pub fn deployment_running(progress: &Path) -> bool {
  read_deploy_progress(std::fs::read_to_string(progress).ok().as_deref())
    .is_some_and(|run| run.process_standing())
}

/// When the deploy root's last deployment was laid down, in milliseconds since the epoch, as its deployment
/// record says; none where no record reads.
pub fn last_deployed_ms(record: &Path) -> Option<i64> {
  let record = read_deploy_record(record)?;

  chrono::DateTime::parse_from_rfc3339(&record.at).ok().map(|at| at.timestamp_millis())
}

/// The build tree's target directory of a deployment where it has outlived its span (docs/deploy.md, 「The
/// releases」): the last deployment was laid down more than `span_ms` before `now`, and none is running. None
/// where it stays, or there is none.
pub fn idle_build_target(places: &DeployPlaces, now: i64, span_ms: i64) -> Option<PathBuf> {
  let target = build_target(&places.deploy_dir, &places.source);

  (target.is_dir()
    && last_deployed_ms(&places.record).is_some_and(|at| at < now - span_ms)
    && !deployment_running(&places.progress))
  .then_some(target)
}

/// The build tree's target directory removed through the guarded removal, unless a deployment began since it
/// was found idle.
pub fn remove_build_target(places: &DeployPlaces, target: &Path) -> Result<(), String> {
  if deployment_running(&places.progress) {
    return Err(DEPLOY.expansion.target_in_use.clone());
  }

  remove_tree(target, &places.data_root)
}

/// The build tree put at a commit.
pub struct BuildTree<'a> {
  /// The repository the build tree is a worktree of.
  pub source: &'a Path,
  /// The build tree itself.
  pub tree: PathBuf,
  /// The commit it is put at.
  pub head: &'a str,
  /// The runtime data root, which nothing the build tree takes away may hold.
  pub data_root: &'a Path,
  /// Whether a run starts on the tree, which then holds nothing an earlier run left even at the same commit;
  /// otherwise the tree put again at its own commit keeps what this run's setup laid.
  pub fresh: bool,
}

// Git run through the command runner, in a directory.
fn git(run: CommandRun<'_>, args: &[&str], cwd: &Path) -> Ran {
  let mut line = words(["git"]);

  line.extend(args.iter().map(|arg| (*arg).to_owned()));
  run(&line, cwd)
}

/// Whether the tree is a worktree of the source: the common git directory each names is the one directory.
/// A tree whose git directory cannot be read is none of the source's.
pub fn worktree_of(tree: &Path, source: &Path, run: CommandRun<'_>) -> bool {
  common_dir(tree, run)
    .zip(common_dir(source, run))
    .is_some_and(|(tree, source)| tree == source)
}

// The common git directory a directory names, absolute; none where git cannot read one there.
fn common_dir(dir: &Path, run: CommandRun<'_>) -> Option<PathBuf> {
  let read = git(run, &["rev-parse", "--path-format=absolute", "--git-common-dir"], dir);
  let named = read.out.trim();

  if !read.ok || named.is_empty() {
    return None;
  }

  let named = PathBuf::from(named);

  Some(std::fs::canonicalize(&named).unwrap_or(named))
}

// A build tree that is not the source's taken away through the repository it does belong to, so its
// registration there goes with it; what git cannot take away goes through the guarded removal.
fn discard_build_tree(tree: &Path, data_root: &Path, run: CommandRun<'_>) -> Result<(), String> {
  let removed = locked(tree, || {
    git(run, &["worktree", "remove", "--force", "--force", &tree.to_string_lossy()], tree)
  });

  if removed.ok && !tree.exists() {
    return Ok(());
  }

  remove_tree(tree, data_root)
    .map_err(|why| fill_shown(&DEPLOY.expansion.not_discarded, &[("tree", &tree.display()), ("why", &why)]))
}

/// Puts the build tree at the commit, made where it is not there yet, with the submodules the commit pins
/// brought to their pins, every file a tree moved from another commit holds beyond the commit's own taken
/// away but its target directory, and every file the commit moved made new to the clock a build reads. A tree made
/// from another checkout, or one whose git directory cannot be read, is discharged and made again from the
/// source, so a checkout the deployment's source has moved away from leaves no stale tree behind. A source
/// whose own git directory cannot be read says nothing about whose tree it is, so the tree is left as it
/// stands and nothing is put.
pub fn put_build_tree(build: &BuildTree<'_>, run: CommandRun<'_>) -> Result<(), String> {
  let tree = &build.tree;
  let Some(source_dir) = common_dir(build.source, run) else {
    return Err(fill_shown(
      &DEPLOY.expansion.source_unread,
      &[
        ("tree", &tree.display()),
        ("commit", &short(build.head)),
        ("source", &build.source.display()),
      ],
    ));
  };
  let claimed = tree.join(".git").exists();
  let owned = claimed && common_dir(tree, run).is_some_and(|tree_dir| tree_dir == source_dir);

  if claimed && !owned {
    discard_build_tree(tree, build.data_root, run)?;
  }

  let before = if owned {
    let read = git(run, &["rev-parse", "HEAD"], tree);

    read.ok.then(|| read.out.trim().to_owned()).filter(|head| !head.is_empty())
  } else {
    None
  };
  let placed = if owned {
    git(run, &["checkout", "--force", "--detach", build.head], tree)
  } else {
    // A worktree taken away by hand is still registered, and git refuses to make a second one under a
    // name it thinks it already has; the prune forgets only registrations whose directory is gone.
    locked(build.source, || git(run, &["worktree", "prune"], build.source));
    locked(build.source, || {
      git(
        run,
        &["worktree", "add", "--force", "--force", "--detach", &tree.to_string_lossy(), build.head],
        build.source,
      )
    })
  };

  if !placed.ok {
    return Err(fill_shown(
      &DEPLOY.expansion.not_placed,
      &[
        ("tree", &tree.display()),
        ("commit", &short(build.head)),
        ("said", &first_chars(&placed.out, DEPLOY.numbers.quoted_chars)),
      ],
    ));
  }

  // A tree moved from another commit holds that commit's leftovers, and one a run starts on holds what an
  // earlier run at the same commit left: either is judged without them.
  if owned && (build.fresh || before.as_deref() != Some(build.head)) {
    clean(tree, run)?;
  }

  if let Some(before) = &before.filter(|before| before.as_str() != build.head) {
    refresh(tree, before, build.head, run)?;
  }

  bring_submodules(tree, build.data_root, run)
}

// Every file the tree's commit does not track taken away, untracked and ignored alike, nested repositories
// with them, all but the target directory the release build keeps warm between deployments.
fn clean(tree: &Path, run: CommandRun<'_>) -> Result<(), String> {
  let kept = format!("/{TARGET_DIR}");
  let cleaned = git(run, &["clean", "-ffdxq", "--exclude", &kept], tree);

  if !cleaned.ok {
    return Err(fill_shown(
      &DEPLOY.expansion.failed,
      &[
        ("what", &"the files the commit does not hold"),
        ("said", &first_chars(&cleaned.out, DEPLOY.numbers.quoted_chars)),
      ],
    ));
  }

  Ok(())
}

// Every path the commit moved in the tree, stamped with the moment the tree was put at it: a build reads a
// source by its modification time against what it built before, and a file the checkout leaves older than
// that build is one the build counts as built already. A path the commit removed, and a folder standing for
// a submodule, have nothing to stamp.
fn refresh(tree: &Path, from: &str, to: &str, run: CommandRun<'_>) -> Result<(), String> {
  let moved = git(run, &["diff", "--name-only", from, to], tree);

  if !moved.ok {
    return Err(fill_shown(
      &DEPLOY.expansion.failed,
      &[
        ("what", &"the files the commit moved"),
        ("said", &first_chars(&moved.out, DEPLOY.numbers.quoted_chars)),
      ],
    ));
  }

  let now = std::time::SystemTime::now();

  for name in moved.out.lines().map(str::trim).filter(|name| !name.is_empty()) {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(tree.join(name)) {
      let _ = file.set_modified(now);
    }
  }

  Ok(())
}

/// Every submodule a tree's commit pins brought to its pin, whatever was changed in it discarded. A folder
/// the commit turned into a submodule, standing with the files it held before, is emptied first, since git
/// checks no submodule out over a folder that holds anything.
pub fn bring_submodules(tree: &Path, data_root: &Path, run: CommandRun<'_>) -> Result<(), String> {
  let declared = git(
    run,
    &["config", "--file", ".gitmodules", "--get-regexp", r"^submodule\..*\.path$"],
    tree,
  );

  // No `.gitmodules`, or one declaring nothing: git answers no, and there is nothing to bring.
  if !declared.ok {
    return Ok(());
  }

  // Each line git prints is the key, one space, then the value: the submodule's path.
  for path in declared.out.lines().filter_map(|line| line.split_once(' ').map(|(_, path)| path)) {
    let pinned = git(run, &["ls-files", "--stage", "--", path], tree).out.starts_with("160000 ");
    let at = tree.join(path);

    if pinned && !at.join(".git").exists() {
      empty_folder(&at, data_root).map_err(|why| {
        fill_shown(&DEPLOY.expansion.not_emptied, &[("at", &at.display()), ("why", &why)])
      })?;
    }
  }

  let fault = |ran: Ran, what: &str| {
    (!ran.ok).then(|| {
      fill_shown(
        &DEPLOY.expansion.failed,
        &[("what", &what), ("said", &first_chars(&ran.out, DEPLOY.numbers.quoted_chars))],
      )
    })
  };

  if let Some(fault) = fault(
    git(run, &["submodule", "sync", "--quiet", "--recursive"], tree),
    &DEPLOY.expansion.no_addresses,
  ) {
    return Err(fault);
  }

  match fault(
    git(run, &["submodule", "update", "--quiet", "--init", "--recursive", "--force"], tree),
    &fill_shown(&DEPLOY.expansion.not_pinned, &[("tree", &tree.display())]),
  ) {
    Some(fault) => Err(fault),
    None => Ok(()),
  }
}

// Whatever a folder holds taken away through the guarded removal, the folder itself left; a folder not
// there is empty already.
fn empty_folder(folder: &Path, data_root: &Path) -> Result<(), String> {
  let Ok(entries) = std::fs::read_dir(folder) else {
    return Ok(());
  };

  entries.flatten().try_for_each(|entry| remove_tree(&entry.path(), data_root))
}

/// How far a laying follows the trees a workspace names outside itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
  /// The trees the workspace's own manifests name, for a tree no Cargo build resolves in: a release, whose
  /// binaries the build tree builds.
  Named,
  /// Those and every tree they name in turn, for a tree a Cargo build resolves in, standing at its checkout's
  /// own path among the trees laid for it.
  Chained,
}

/// The trees outside the repository a build of its workspace reads by a path, each as the root laid for it:
/// those its manifests name and, where the reach is chained, followed until none is new, those the packages in
/// them name in turn. A
/// member of another Cargo workspace is laid as its workspace root, a standalone package as itself; a tree
/// inside another is reached through it and is not among them. Read from the checkout's workspace and its
/// surroundings for the tree given.
pub fn outside_roots(tree: &Path, checkout: &Path, reach: Reach) -> Result<Vec<PathBuf>, String> {
  let mut laid: Vec<PathBuf> = Vec::new();

  for named in outside_trees(tree, checkout, reach)? {
    let target = std::fs::canonicalize(&named).map_err(|why| {
      fill_shown(
        &DEPLOY.expansion.tree_absent,
        &[("at", &named.display()), ("tree", &tree.display()), ("why", &why.to_string())],
      )
    })?;

    laid.push(workspace_root(&named, &target, checkout));
  }

  laid.sort();
  laid.dedup();

  // A tree inside another laid one resolves through that one's link and is laid no further.
  let mut kept: Vec<PathBuf> = Vec::new();

  for one in laid {
    if !kept.iter().any(|outer| one.starts_with(outer)) {
      kept.push(one);
    }
  }

  Ok(kept)
}

/// The trees `outside_roots_at` finds at a commit, as paths from the checkout, read from a worktree named by
/// `mark`, so a reading of the same commit under another mark may stand beside it.
pub fn outside_roots_ahead(
  mark: &str,
  checkout: &Path,
  commit: &str,
  data_root: &Path,
  run: CommandRun<'_>,
) -> Result<Vec<PathBuf>, String> {
  let roots = roots_read_at(mark, None, checkout, commit, Reach::Chained, data_root, run)?;

  Ok(
    roots
      .iter()
      .filter_map(|source| upward(checkout, source))
      .map(|relative| normalize(&checkout.join(relative)))
      .collect(),
  )
}

/// The trees outside the repository its workspace names at a commit, as `outside_roots` reads them, read from
/// a detached worktree of the commit made beside the checkout for the reading and taken away after it
/// (docs/deploy.md, 「The releases」): a tree's own manifests resolve nothing until the trees they name stand,
/// and beside the checkout the paths the commit's manifests name reach what they reach from the checkout. A
/// commit with no Cargo manifest at its root names none. `tree` is the tree a failure names.
pub fn outside_roots_at(
  tree: &Path,
  checkout: &Path,
  commit: &str,
  reach: Reach,
  data_root: &Path,
  run: CommandRun<'_>,
) -> Result<Vec<PathBuf>, String> {
  roots_read_at("at", Some(tree), checkout, commit, reach, data_root, run)
}

fn roots_read_at(
  mark: &str,
  tree: Option<&Path>,
  checkout: &Path,
  commit: &str,
  reach: Reach,
  data_root: &Path,
  run: CommandRun<'_>,
) -> Result<Vec<PathBuf>, String> {
  // A commit carrying no Cargo manifest at its root names no tree to read a workspace for.
  if !git(run, &["cat-file", "-e", &format!("{commit}:Cargo.toml")], checkout).ok {
    return Ok(Vec::new());
  }

  let name = checkout.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
  let reading = checkout.with_file_name(format!(".{name}.{mark}-{}", short(commit)));

  take_reading_away(&reading, checkout, data_root, run)?;
  // A reading taken away by hand is still registered, and git refuses a second worktree under its name.
  locked(checkout, || git(run, &["worktree", "prune"], checkout));

  let added = locked(checkout, || {
    git(
      run,
      &[
        "worktree",
        "add",
        "--quiet",
        "--force",
        "--force",
        "--detach",
        &reading.to_string_lossy(),
        commit,
      ],
      checkout,
    )
  });

  if !added.ok {
    let _ = take_reading_away(&reading, checkout, data_root, run);

    return Err(fill_shown(
      &DEPLOY.expansion.reading_not_made,
      &[
        ("commit", &short(commit)),
        ("checkout", &checkout.display()),
        ("said", &first_chars(&added.out, DEPLOY.numbers.quoted_chars)),
      ],
    ));
  }

  // The reading holds the commit's own files, its submodules left out: a workspace's members stand in the
  // repository itself, and bringing a submodule would clone it again for a reading of manifests alone.
  let read = outside_roots(tree.unwrap_or(&reading), &reading, reach);
  let taken_away = take_reading_away(&reading, checkout, data_root, run);
  let roots = read?;

  taken_away.map(|()| roots)
}

// A reading of a commit's workspace taken away through the repository it was made from, so its registration
// goes with it; what git cannot take away goes through the guarded removal. A reading not there is gone already.
fn take_reading_away(
  reading: &Path,
  checkout: &Path,
  data_root: &Path,
  run: CommandRun<'_>,
) -> Result<(), String> {
  if std::fs::symlink_metadata(reading).is_err() {
    return Ok(());
  }

  locked(checkout, || {
    git(run, &["worktree", "remove", "--force", "--force", &reading.to_string_lossy()], checkout)
  });

  if std::fs::symlink_metadata(reading).is_ok() {
    remove_tree(reading, data_root).map_err(|why| {
      fill_shown(&DEPLOY.expansion.reading_not_removed, &[("at", &reading.display()), ("why", &why)])
    })?;
    locked(checkout, || git(run, &["worktree", "prune"], checkout));
  }

  Ok(())
}

/// The committed trees beside the deploy tree: one detached worktree for each repository holding a tree
/// the workspace names outside the repository, which the release and the build tree read such a tree from.
pub fn committed_trees(deploy_dir: &Path) -> PathBuf {
  beside(deploy_dir, "-trees")
}

/// A tree outside the repository as a deployment reads it: the repository holding it, the head of the main
/// branch that repository's declaration names, and the tree's path inside the repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedTree {
  pub repository: PathBuf,
  pub head: String,
  pub inside: PathBuf,
}

impl CommittedTree {
  /// The worktree under `store` this tree's repository stands in: its folder's name with a short digest of
  /// its path, so two repositories of one name stand apart.
  pub fn worktree(&self, store: &Path) -> PathBuf {
    let digest = Sha256::digest(self.repository.as_os_str().as_encoded_bytes());
    let hex: String = digest.iter().take(4).map(|byte| format!("{byte:02x}")).collect();
    let name = self
      .repository
      .file_name()
      .map(|name| name.to_string_lossy().into_owned())
      .unwrap_or_default();

    store.join(format!("{name}-{hex}"))
  }

  /// Where the tree itself stands in its repository's worktree under `store`: the worktree where the tree is
  /// the repository's top, the path inside it otherwise.
  pub fn within(&self, store: &Path) -> PathBuf {
    let worktree = self.worktree(store);

    if self.inside.as_os_str().is_empty() { worktree } else { worktree.join(&self.inside) }
  }
}

/// The committed tree a deployment reads in place of `tree`, a tree outside the checkout: the repository
/// holding it at the head of the main branch its declaration names (docs/declaration.md, 「The main branch's
/// head」), its remote asked first, read through git and never from the working tree. A tree no repository
/// holds, one whose repository holds the checkout as well, and one whose repository's main branch does not
/// stand refuse it, naming the tree and why.
pub fn committed_tree(tree: &Path, checkout: &Path) -> Result<CommittedTree, String> {
  let (repository, inside) = holding_repository(tree, checkout)?;
  let head = head_of_main(tree, &repository)?;

  Ok(CommittedTree {
    repository,
    head,
    inside,
  })
}

fn not_committed(tree: &Path, why: &str) -> String {
  fill_shown(&DEPLOY.expansion.not_committed, &[("tree", &tree.display()), ("why", &why)])
}

// The repository holding a tree outside the checkout, and the tree's path inside it.
fn holding_repository(tree: &Path, checkout: &Path) -> Result<(PathBuf, PathBuf), String> {
  let refused = |why: &str| not_committed(tree, why);
  let target = std::fs::canonicalize(tree).map_err(|why| refused(&why.to_string()))?;
  let top = root_of(&target).ok_or_else(|| refused(&DEPLOY.expansion.no_repository))?;
  let top = std::fs::canonicalize(&top).unwrap_or(top);
  let checkout = std::fs::canonicalize(checkout).unwrap_or_else(|_| checkout.to_path_buf());

  if checkout.starts_with(&top) {
    return Err(refused(&DEPLOY.expansion.holds_checkout));
  }

  let inside = target.strip_prefix(&top).map(Path::to_path_buf).unwrap_or_default();

  Ok((top, inside))
}

/// The repository holding the tree at `source` and the head of its main branch, which a laying puts it at.
pub fn committed_head(source: &Path, checkout: &Path) -> Result<(PathBuf, String), String> {
  let (repository, _) = holding_repository(source, checkout)?;
  let head = head_of_main(source, &repository)?;

  Ok((repository, head))
}

fn head_of_main(tree: &Path, top: &Path) -> Result<String, String> {
  let repository = Repository::read(top).map_err(|refusal| not_committed(tree, &refusal.0))?;
  let main = MainBranch::new(top, &repository.declaration.check.main);
  // A remote that cannot be asked leaves the head to what this machine already knows of it.
  let _ = main.fetch();

  main.head().map_err(|why| not_committed(tree, &why))
}

/// A tree laid beside another: the repository holding it, by its canonical root, and the commit it was laid at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaidTree {
  pub repository: PathBuf,
  pub commit: String,
}

/// The commit to lay each repository at, by its root's canonical path, in place of its main branch's head.
pub type PinnedHeads = BTreeMap<PathBuf, String>;

/// Where a laying puts the committed trees and what it may take away: the committed trees' folder, and the
/// runtime data root, which nothing taken away may hold; and the repositories laid at a commit given ahead.
pub struct TreeStore<'a> {
  pub store: &'a Path,
  pub data_root: &'a Path,
  pub heads: &'a PinnedHeads,
}

/// The trees outside the repository a release build reads by a path — the base libraries and the sibling
/// repositories' crates its manifests name, and, where the reach is chained, every tree those name in turn —
/// laid beside `tree` where
/// those paths point, out of the checkout at the same place, each as a link into its repository's committed
/// tree. A worktree of the repository carries nothing beside it, so a release built in one reads such a tree
/// from a path only a link laid there makes.
///
/// A deployment builds committed trees only (docs/deploy.md, 「The releases」): each repository holding such
/// a tree is put in the store at the head of its main branch, and the link reaches into that worktree, never
/// into the checkout's working tree, where another job may be half way through an edit.
///
/// A tree that is a member of another Cargo workspace is laid at that workspace's root, through which
/// the named path resolves and the member finds the root it inherits from; the trees named inside one
/// workspace share that one link. A standalone package is laid by itself.
///
/// The list comes from the checkout's own workspace and the trees beside it: a release or a build tree reads
/// no manifest until the trees its manifests name stand, and the checkout's surroundings are the one place
/// they do.
///
/// A tree a Cargo build resolves in stands at its checkout's own path inside a folder of its own (`mirrored`),
/// so each tree laid at the path it has from the checkout stands at its own path, and a tree two manifests
/// name is one path; `reach` says whether the trees named in turn are laid too.
///
/// Each tree laid, with its repository and the commit it was laid at.
pub fn lay_outside_trees(
  tree: &Path,
  checkout: &Path,
  reach: Reach,
  store: &TreeStore<'_>,
  run: CommandRun<'_>,
) -> Result<Vec<LaidTree>, String> {
  let mut laid = Vec::new();
  // A release and the build tree are worktrees of the checkout's repository at the commit they stand on, whose
  // workspace is what names their trees; a tree that is none names no commit of it.
  let head = git(run, &["rev-parse", "HEAD"], tree);
  let roots = if head.ok && worktree_of(tree, checkout, run) {
    outside_roots_at(tree, checkout, head.out.trim(), reach, store.data_root, run)?
  } else {
    outside_roots(tree, checkout, reach)?
  };

  for source in roots {
    let Some(relative) = upward(checkout, &source) else {
      continue;
    };

    laid.push(lay_committed_tree(
      tree,
      &normalize(&tree.join(relative)),
      &source,
      checkout,
      store,
      run,
    )?);
  }

  Ok(laid)
}

/// The trees outside the repository its tests read by a path no manifest names — the declaration's `[test]
/// sibling_trees`, each a path from the checkout — laid beside `tree` at the same paths, each as a link into
/// its repository's committed tree at the commit `lay_outside_trees` would lay a tree a manifest names
/// (docs/declaration.md, `sibling_trees`). A tree that does not stand beside the checkout, or that no
/// repository holds, refuses the laying, naming it.
///
/// Each tree laid, with its repository and the commit it was laid at.
pub fn lay_sibling_trees(
  tree: &Path,
  checkout: &Path,
  siblings: &[PathBuf],
  store: &TreeStore<'_>,
  run: CommandRun<'_>,
) -> Result<Vec<LaidTree>, String> {
  siblings
    .iter()
    .map(|sibling| {
      lay_committed_tree(
        tree,
        &normalize(&tree.join(sibling)),
        &checkout.join(sibling),
        checkout,
        store,
        run,
      )
    })
    .collect()
}

// One tree outside the checkout, standing at `source`, laid at `place` beside `tree` as a link into its
// repository's worktree in the store, put at the commit the store pins for that repository, else at its main
// head: the head it was laid at. A tree already standing at the place is left as it is, unless it is an
// earlier laying's folder of links.
fn lay_committed_tree(
  tree: &Path,
  place: &Path,
  source: &Path,
  checkout: &Path,
  store: &TreeStore<'_>,
  run: CommandRun<'_>,
) -> Result<LaidTree, String> {
  let (repository, inside) = holding_repository(source, checkout)?;
  let head = match store.heads.get(&repository) {
    Some(pinned) => pinned.clone(),
    None => head_of_main(source, &repository)?,
  };
  let committed = CommittedTree {
    repository,
    head,
    inside,
  };
  let worktree = committed.worktree(store.store);
  let laid = LaidTree {
    repository: committed.repository.clone(),
    commit: committed.head.clone(),
  };

  put_build_tree(
    &BuildTree {
      source: &committed.repository,
      tree: worktree,
      head: &committed.head,
      data_root: store.data_root,
      fresh: false,
    },
    run,
  )?;

  let unlinked = |why: String| {
    fill_shown(
      &DEPLOY.expansion.tree_unlinked,
      &[("at", &place.display()), ("tree", &tree.display()), ("why", &why)],
    )
  };

  if let Some(parent) = place.parent() {
    std::fs::create_dir_all(parent).map_err(|why| unlinked(why.to_string()))?;
  }

  // What is not the laying's own is nobody's to replace.
  if std::fs::symlink_metadata(place).is_ok_and(|meta| !meta.file_type().is_symlink()) && !links_only(place)
  {
    return Ok(laid);
  }

  put_link(place, &committed.within(store.store)).map_err(|why| unlinked(why.to_string()))?;

  Ok(laid)
}

// The tree to lay for one a manifest names: the root of the Cargo workspace it is a member of, on
// Cargo's own word asked from the checkout's copy of it, or the tree itself when it stands alone. A root
// that holds the checkout is no sibling's to lay, and the tree is laid by itself.
fn workspace_root(named: &Path, target: &Path, checkout: &Path) -> PathBuf {
  let read = command(
    &words(["cargo", "locate-project", "--workspace", "--message-format", "plain", "--offline"]),
    Some(target),
  )
  .output();
  let Some(read) = read.ok().filter(|read| read.status.success()) else {
    return named.to_path_buf();
  };
  let manifest = PathBuf::from(String::from_utf8_lossy(&read.stdout).trim());
  let Some(root) = manifest.parent().and_then(|root| std::fs::canonicalize(root).ok()) else {
    return named.to_path_buf();
  };
  let Ok(below) = target.strip_prefix(&root) else {
    return named.to_path_buf();
  };
  let mut at = named.to_path_buf();

  for _ in below.components() {
    at.pop();
  }

  if checkout.starts_with(&at) {
    return named.to_path_buf();
  }

  at
}

// Whether a folder holds nothing but folders and links, all the way down.
fn links_only(folder: &Path) -> bool {
  let Ok(mut entries) = std::fs::read_dir(folder) else {
    return false;
  };

  entries.all(|entry| {
    entry
      .and_then(|entry| entry.file_type().map(|kind| (entry.path(), kind)))
      .is_ok_and(|(path, kind)| kind.is_symlink() || (kind.is_dir() && links_only(&path)))
  })
}

// Every tree outside the checkout a build of its workspace reads by a path, read off Cargo's own word, as the
// path it names from the checkout's surroundings: each path dependency of the checkout's own members that
// points outside it, then each path dependency the package standing in such a tree names in turn, followed
// until no new tree turns up. A tree reached that way is built as a dependency, whose dev-dependencies Cargo
// never reads, so those are not followed. The checkout is what is read: `tree`'s own manifests resolve
// nothing until the trees they name stand. A named reach follows nothing.
pub fn outside_trees(tree: &Path, checkout: &Path, reach: Reach) -> Result<Vec<PathBuf>, String> {
  if !tree.join("Cargo.toml").exists() {
    return Ok(Vec::new());
  }

  let mut pending = Vec::new();

  for package in workspace_packages(checkout, None, tree)? {
    let in_checkout = package["manifest_path"]
      .as_str()
      .and_then(|manifest| Path::new(manifest).parent())
      .is_some_and(|dir| dir.starts_with(checkout));

    if in_checkout {
      pending.extend(path_dependencies(&package, true).filter(|at| !at.starts_with(checkout)));
    }
  }

  let mut outside: Vec<PathBuf> = Vec::new();

  while let Some(at) = pending.pop() {
    if outside.contains(&at) {
      continue;
    }

    outside.push(at.clone());

    if reach == Reach::Named {
      continue;
    }

    // A tree standing nowhere has nothing to follow; the laying names it as absent.
    let manifest = at.join("Cargo.toml");
    let Ok(own) = std::fs::canonicalize(&manifest) else {
      continue;
    };
    let packages = workspace_packages(&at, Some(&manifest), &at)?;
    let standing = packages.iter().find(|package| {
      package["manifest_path"]
        .as_str()
        .is_some_and(|path| std::fs::canonicalize(path).is_ok_and(|path| path == own))
    });

    if let Some(package) = standing {
      pending.extend(path_dependencies(package, false).filter(|next| !next.starts_with(checkout)));
    }
  }

  Ok(outside)
}

// The packages of the Cargo workspace read in `dir`, of the manifest given or the one Cargo finds there, its
// members alone; a reading that fails names `named` as the tree whose outside trees went unread.
fn workspace_packages(dir: &Path, manifest: Option<&Path>, named: &Path) -> Result<Vec<Value>, String> {
  let unread = |said: String| {
    fill_shown(&DEPLOY.expansion.trees_unread, &[("tree", &named.display()), ("said", &said)])
  };
  let mut asked = words(["cargo", "metadata", "--no-deps", "--offline", "--format-version", "1"]);

  if let Some(manifest) = manifest {
    asked.push("--manifest-path".to_owned());
    asked.push(manifest.display().to_string());
  }

  let read = command(&asked, Some(dir)).output().map_err(|why| unread(why.to_string()))?;

  if !read.status.success() {
    return Err(unread(String::from_utf8_lossy(&read.stderr).trim().to_owned()));
  }

  let mut metadata: Value = serde_json::from_slice(&read.stdout).map_err(|why| unread(why.to_string()))?;

  match metadata["packages"].take() {
    Value::Array(packages) => Ok(packages),
    _ => Ok(Vec::new()),
  }
}

// The paths a package's dependencies name, normalized; its dev-dependencies among them only where asked.
fn path_dependencies(package: &Value, with_dev: bool) -> impl Iterator<Item = PathBuf> + '_ {
  package["dependencies"]
    .as_array()
    .into_iter()
    .flatten()
    .filter(move |dependency| with_dev || dependency["kind"].as_str() != Some("dev"))
    .filter_map(|dependency| dependency["path"].as_str())
    .map(|path| normalize(Path::new(path)))
}

/// The path from one absolute directory to another, a step up for each folder between them.
pub fn upward(from: &Path, to: &Path) -> Option<PathBuf> {
  let from: Vec<Component<'_>> = from.components().collect();
  let to: Vec<Component<'_>> = to.components().collect();
  let shared = from.iter().zip(&to).take_while(|(one, other)| one == other).count();

  // Two paths of different roots share no step to count.
  if shared == 0 {
    return None;
  }

  let mut relative = PathBuf::new();

  for _ in shared..from.len() {
    relative.push("..");
  }

  for part in &to[shared..] {
    relative.push(part.as_os_str());
  }

  Some(relative)
}

/// A path with its `.` and `..` taken out, no link resolved, an absolute path keeping its root.
pub fn normalize(path: &Path) -> PathBuf {
  let mut out = PathBuf::new();

  for part in path.components() {
    match part {
      Component::CurDir => {}
      Component::ParentDir => match out.components().next_back() {
        Some(Component::Normal(_)) => {
          out.pop();
        }
        _ => out.push(".."),
      },
      other => out.push(other.as_os_str()),
    }
  }

  out
}
