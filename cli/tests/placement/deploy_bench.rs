//! A deployment's bench standing apart from a run's copy of the same tree, its sweep keeping a laid sibling that
//! shares the deployed repository's root commits while the bench another checkout left goes, the making of the
//! bench blaming itself naming the tree where a laid sibling does not stand, and an outside tree no repository
//! holds refused.

use super::*;

// A checkout holding one package, its manifest naming the dependency given by a path, committed.
fn package_checkout(dir: &Path, name: &str, dependency: Option<&str>) {
  checkout(dir, &format!("testbed = 0\nname = \"{name}\"\n"));
  package_on(dir, name, dependency);
}

// "A deployment's bench stands apart from every run's": a run copying the deployed repository's working
// tree beside its own checkout writes nothing into the deployment's tree, and the deployment's bench made
// ready again leaves the run's copy as it stood.
#[test]
fn a_deployments_bench_stands_apart_from_a_run_copying_the_same_tree() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let base = dir.join("base");
  let consumer = dir.join("consumer");

  package_checkout(&base, "base", None);
  package_checkout(&consumer, "consumer", Some("../base"));

  let machine = released(&dir, None, None);
  let deployed = git(&base, &["rev-parse", "HEAD"]);
  let bench = machine.ready(&base, &deployed, BenchFor::Deployment("base")).unwrap();
  let deployed_tree = dir.join("deploy-bench/base/base");

  assert_eq!(Path::new(&bench.path), deployed_tree);
  assert_eq!(git(&deployed_tree, &["rev-parse", "HEAD"]), deployed);

  // The deployed repository's working tree moves on, and a run of the checkout naming it copies it as it
  // stands.
  std::fs::write(base.join("src/lib.rs"), "pub fn moved() {}\n").unwrap();

  let run = git(&consumer, &["rev-parse", "HEAD"]);
  let ran = machine.ready(&consumer, &run, BenchFor::Run).unwrap();
  let copied = dir.join("bench/base");

  assert_eq!(Path::new(&ran.path), dir.join("bench/consumer"));
  assert!(ran.checkouts.contains(&copied.to_string_lossy().into_owned()), "{:?}", ran.checkouts);
  assert_eq!(std::fs::read_to_string(copied.join("src/lib.rs")).unwrap(), "pub fn moved() {}\n");
  assert_eq!(std::fs::read_to_string(deployed_tree.join("src/lib.rs")).unwrap(), "");
  assert_eq!(git(&deployed_tree, &["status", "--porcelain"]), "");

  machine.ready(&base, &deployed, BenchFor::Deployment("base")).unwrap();

  assert_eq!(std::fs::read_to_string(copied.join("src/lib.rs")).unwrap(), "pub fn moved() {}\n");
}

// "A tree that no git repository holds has no ignore rules to read, and the run ends as not run on a line
// naming it rather than copying it whole."
#[test]
fn a_run_s_bench_refuses_an_outside_tree_no_repository_holds_naming_it() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let loose = dir.join("loose");
  let consumer = dir.join("consumer");

  std::fs::create_dir_all(loose.join("src")).unwrap();
  std::fs::write(
    loose.join("Cargo.toml"),
    "[package]\nname = \"loose\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
  )
  .unwrap();
  std::fs::write(loose.join("src/lib.rs"), "").unwrap();
  package_checkout(&consumer, "consumer", Some("../loose"));

  let machine = released(&dir, None, None);
  let run = git(&consumer, &["rev-parse", "HEAD"]);
  let Err(said) = machine.ready(&consumer, &run, BenchFor::Run) else {
    panic!("a tree no repository holds was copied");
  };
  let named = fill_marks(&LANES.placed.tree_uncopied, &[("tree", &loose.to_string_lossy()), ("said", "")]);

  assert!(said.starts_with(named.trim_end()), "{said}");
  assert!(!dir.join("bench/loose/src").exists());
}

// "For a deployment it lays no working tree: the repository holding each tree is ... pushed the head of the
// main branch its declaration names ... checked out detached and its untracked files taken away": a base
// library's checkout mid-work, on a job's branch with an edit half written over it, reaches a deployment's
// bench at its main head alone, while a run's bench copies it as it stands.
#[test]
fn a_deployments_bench_lays_each_dependency_at_its_main_head_never_its_working_tree() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let base = dir.join("base");
  let consumer = dir.join("consumer");

  package_checkout(&base, "base", None);
  std::fs::write(base.join("src/lib.rs"), "pub fn committed() {}\n").unwrap();
  git(&base, &["commit", "-q", "-am", "on main"]);
  package_checkout(&consumer, "consumer", Some("../base"));

  let main = git(&base, &["rev-parse", "main"]);

  git(&base, &["checkout", "-q", "-b", "job"]);
  std::fs::write(base.join("src/lib.rs"), "pub fn on_the_branch() {}\n").unwrap();
  git(&base, &["commit", "-q", "-am", "on the job's branch"]);
  std::fs::write(base.join("src/lib.rs"), "pub fn half_written(\n").unwrap();
  std::fs::write(base.join("untracked.rs"), "left by the job\n").unwrap();

  let machine = released(&dir, None, None);
  let deployed = git(&consumer, &["rev-parse", "HEAD"]);
  let bench = machine.ready(&consumer, &deployed, BenchFor::Deployment("consumer")).unwrap();
  let laid = dir.join("deploy-bench/consumer/base");

  assert!(bench.checkouts.contains(&laid.to_string_lossy().into_owned()), "{:?}", bench.checkouts);
  assert_eq!(git(&laid, &["rev-parse", "HEAD"]), main);
  assert_eq!(std::fs::read_to_string(laid.join("src/lib.rs")).unwrap(), "pub fn committed() {}\n");
  assert!(!laid.join("untracked.rs").exists());
  assert_eq!(git(&laid, &["status", "--porcelain"]), "");

  // A file an earlier laying or run left there goes with the next deployment's bench.
  std::fs::write(laid.join("stray.rs"), "an earlier copy").unwrap();
  machine.ready(&consumer, &deployed, BenchFor::Deployment("consumer")).unwrap();

  assert!(!laid.join("stray.rs").exists());

  let ran = machine.ready(&consumer, &deployed, BenchFor::Run).unwrap();
  let copied = dir.join("bench/base");

  assert!(ran.checkouts.contains(&copied.to_string_lossy().into_owned()), "{:?}", ran.checkouts);
  assert_eq!(std::fs::read_to_string(copied.join("src/lib.rs")).unwrap(), "pub fn half_written(\n");
}

// "The list of trees is read off Cargo's word from the workspace at the commit deployed, never from a checkout's
// working tree": a checkout left behind the deployed commit, which adds a path dependency, still has that
// dependency laid beside the deployment's bench.
#[test]
fn a_deployments_bench_lays_the_dependency_its_commit_adds_where_the_checkout_stands_behind() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let base = dir.join("base");
  let consumer = dir.join("consumer");

  package_checkout(&base, "base", None);
  package_checkout(&consumer, "consumer", None);
  package_on(&consumer, "consumer", Some("../base"));

  let deployed = git(&consumer, &["rev-parse", "HEAD"]);

  git(&consumer, &["checkout", "-q", "--detach", "HEAD~1"]);

  let machine = released(&dir, None, None);
  let bench = machine.ready(&consumer, &deployed, BenchFor::Deployment("consumer")).unwrap();
  let laid = dir.join("deploy-bench/consumer/base");

  assert!(bench.checkouts.contains(&laid.to_string_lossy().into_owned()), "{:?}", bench.checkouts);
  assert_eq!(git(&laid, &["rev-parse", "HEAD"]), git(&base, &["rev-parse", "main"]));
}

// "Each repository's deployments keep one bench there, at one path, whichever of the repository's checkouts a
// deployment is taken from"; "A bench another checkout of the repository left there goes ... The trees laid
// beside the bench are other repositories', whose roots differ, and stay."
#[test]
fn a_worktree_deploys_from_its_repositorys_one_bench_and_the_bench_another_checkout_left_goes() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let base = dir.join("base");
  let consumer = dir.join("consumer");
  let worktree = dir.join("consumer-w2");

  package_checkout(&base, "base", None);
  package_checkout(&consumer, "consumer", Some("../base"));
  git(&consumer, &["worktree", "add", "-q", "--detach", &worktree.to_string_lossy()]);

  let machine = released(&dir, None, None);
  let deployed = git(&worktree, &["rev-parse", "HEAD"]);
  let left = dir.join("deploy-bench/consumer/consumer-w3");

  git(&dir, &["clone", "-q", &consumer.to_string_lossy(), &left.to_string_lossy()]);

  let bench = machine.ready(&worktree, &deployed, BenchFor::Deployment("consumer")).unwrap();
  let one = dir.join("deploy-bench/consumer/consumer");
  let laid = dir.join("deploy-bench/consumer/base");

  assert_eq!(Path::new(&bench.path), one);
  assert_eq!(git(&one, &["rev-parse", "HEAD"]), deployed);
  assert_eq!(
    bench.heads.iter().map(|tree| tree.commit.clone()).collect::<Vec<_>>(),
    [git(&base, &["rev-parse", "main"])]
  );
  assert!(!left.exists());
  assert_eq!(git(&laid, &["rev-parse", "HEAD"]), git(&base, &["rev-parse", "main"]));
  assert!(!dir.join("deploy-bench/consumer/consumer-w2").exists());
}

// "The sweep never takes a tree laid for this deployment ... it is the laid list that keeps them apart": two
// repositories split from one history share their root commits, so a deployment of the consumer keeps the
// sibling laid as its dependency beside the one bench while the clone an earlier checkout left goes.
#[test]
fn a_deployments_bench_keeps_a_laid_sibling_sharing_its_root_commits() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let root = dir.join("root");
  let base = dir.join("base");
  let consumer = dir.join("consumer");

  // One history, split into two repositories that each hold one package: their root commits are the same.
  checkout(&root, "testbed = 0\n");
  git(&dir, &["clone", "-q", &root.to_string_lossy(), &base.to_string_lossy()]);
  git(&dir, &["clone", "-q", &root.to_string_lossy(), &consumer.to_string_lossy()]);
  package_on(&base, "base", None);
  package_on(&consumer, "consumer", Some("../base"));

  let machine = released(&dir, None, None);
  let deployed = git(&consumer, &["rev-parse", "HEAD"]);
  let left = dir.join("deploy-bench/consumer/consumer-w3");

  git(&dir, &["clone", "-q", &consumer.to_string_lossy(), &left.to_string_lossy()]);

  let bench = machine.ready(&consumer, &deployed, BenchFor::Deployment("consumer")).unwrap();
  let one = dir.join("deploy-bench/consumer/consumer");
  let laid = dir.join("deploy-bench/consumer/base");

  assert_eq!(Path::new(&bench.path), one);
  assert_eq!(git(&one, &["rev-parse", "HEAD"]), deployed);
  assert!(bench.checkouts.contains(&laid.to_string_lossy().into_owned()), "{:?}", bench.checkouts);
  assert_eq!(git(&laid, &["rev-parse", "HEAD"]), git(&base, &["rev-parse", "main"]));
  assert!(!left.exists());
}

// "where one does not once the bench is made ready, the bench is at fault and not the commit": a
// stand-in node that answers the laid tree's checkout as done without running it leaves the bench without
// that working tree, and the making of the bench fails naming the tree and blaming the bench.
#[test]
fn a_deployment_blames_its_bench_when_a_laid_sibling_does_not_stand() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let base = dir.join("base");
  let consumer = dir.join("consumer");
  let ssh = dir.join("ssh");
  let place = dir.join("deploy-bench/consumer/base");

  package_checkout(&base, "base", None);
  package_checkout(&consumer, "consumer", Some("../base"));

  let machine = released(&dir, None, None);

  // The stand-in `ssh` runs every line but the laid tree's checkout, which it answers as done; the tree's
  // repository stands from the push with no commit checked out.
  install(
    &SSH.replace(
      "exec sh -c",
      &format!(
        "case \"$*\" in *\"{}\"*\" && git checkout\"*) exit 0 ;; esac\nexec sh -c",
        place.display()
      ),
    ),
    &ssh,
  );

  let deployed = git(&consumer, &["rev-parse", "HEAD"]);
  let why = machine
    .ready(&consumer, &deployed, BenchFor::Deployment("consumer"))
    .map(|bench| bench.path)
    .unwrap_err();

  assert_eq!(
    why,
    fill_marks(
      &LANES.placed.trees_gone,
      &[("machine", "machine-2"), ("names", &place.to_string_lossy())]
    )
  );
}

// "a tree no repository holds ... fails the step"
#[test]
fn a_deployments_bench_refuses_a_dependency_no_repository_holds() {
  let dir = tempfile::tempdir().unwrap();
  let dir = std::fs::canonicalize(dir.path()).unwrap();
  let base = dir.join("base");
  let consumer = dir.join("consumer");

  package_checkout(&base, "base", None);
  package_checkout(&consumer, "consumer", Some("../base"));
  std::fs::remove_dir_all(base.join(".git")).unwrap();

  let machine = released(&dir, None, None);
  let deployed = git(&consumer, &["rev-parse", "HEAD"]);
  let why = machine
    .ready(&consumer, &deployed, BenchFor::Deployment("consumer"))
    .map(|bench| bench.path)
    .unwrap_err();

  assert!(why.contains("no git repository holds it"), "{why}");
}
