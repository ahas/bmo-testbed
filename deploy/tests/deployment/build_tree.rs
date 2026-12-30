//! The build tree: its target directory marked, what a build step places beside it, the releases link and a binary
//! gone before it is placed.

use super::*;

// The scene's declared build step changed by `change`, pushed as a commit of its own.
fn rebuilt(scene: &Scene, change: impl Fn(&str) -> String) {
  let declared = std::fs::read_to_string(scene.source.join("testbed.toml")).unwrap();

  scene.write("testbed.toml", &change(&declared));
  scene.push("rebuilt");
}

// "The build tree's target directory carries the release build's mark, a file the deployment writes into it before
// its build stage begins, every time and whether or not the commit holds a Cargo workspace"
#[test]
fn the_build_tree_s_target_directory_is_marked_before_anything_is_built_into_it() {
  let scene = Scene::new();
  let hands = Hands::default();

  // The step builds only where the mark already stands.
  rebuilt(&scene, |declared| {
    declared.replace(
      "command = \"mkdir -p target/release",
      &format!("command = \"test -f target/{RELEASE_TARGET_MARK} && mkdir -p target/release"),
    )
  });

  let code = scene.run(&hands);

  assert_eq!(code, 0, "{}", said(&hands));
  assert!(
    build_target(&scene.at("live/deploy"), &scene.source)
      .join(RELEASE_TARGET_MARK)
      .is_file()
  );
  assert!(scene.at("live/deploy/bin/app").exists(), "{}", said(&hands));
}

// The scene's build step also writing a page into its own release through the releases folder beside the
// repository's top level, as a declaration placing files into its release names it.
fn placing_a_page(declared: &str) -> String {
  declared
    .replace(
      "command = \"mkdir -p target/release",
      "command = '''site=\"$(git rev-parse --show-toplevel)/../deploy-releases/$(git rev-parse HEAD | cut -c1-12)/site\" && mkdir -p \"$site\" && echo page > \"$site/page\" && mkdir -p target/release",
    )
    .replace("> target/release/app\"", "> target/release/app'''")
}

// "a link of that name is laid in the build tree's parent onto the deploy root's releases folder"
#[test]
fn a_build_step_writing_beside_its_top_level_places_into_its_own_release() {
  let scene = Scene::new();
  let hands = Hands::default();

  rebuilt(&scene, placing_a_page);

  let code = scene.run(&hands);

  assert_eq!(code, 0, "{}", said(&hands));
  assert_eq!(
    std::fs::read_to_string(scene.at("live/deploy/site/page")).ok().as_deref(),
    Some("page\n"),
    "{}",
    said(&hands)
  );
}

// "A release holds no test setup ... the packages it reads at run time are installed into it by a build step"
#[test]
fn a_release_holds_what_its_build_steps_put_there_and_nothing_the_test_setup_made() {
  let scene = Scene::new();
  let hands = Hands::default();

  rebuilt(&scene, |declared| {
    format!("{}\n[test]\nsetup = [\"touch from-setup\"]\n", placing_a_page(declared))
  });

  let code = scene.run(&hands);
  let tree = mirrored(&scene.at("live/deploy-expand"), &scene.source);

  assert_eq!(code, 0, "{}", said(&hands));
  assert!(tree.join("from-setup").is_file(), "the gate's tree is set up: {}", said(&hands));
  assert!(!scene.at("live/deploy/from-setup").exists(), "{}", said(&hands));
  assert!(scene.at("live/deploy/site/page").is_file(), "{}", said(&hands));
}

// "A folder standing there that holds nothing but folders named as releases are ... is taken away through the
// guarded removal and the link laid in its place"
#[test]
fn a_stray_releases_folder_beside_the_build_tree_gives_way_to_the_link() {
  let scene = Scene::new();
  let hands = Hands::default();
  let tree = mirrored(&scene.at("live/deploy-expand"), &scene.source);
  let stray = tree.parent().unwrap().join("deploy-releases");

  std::fs::create_dir_all(stray.join("0123456789ab/site")).unwrap();
  rebuilt(&scene, placing_a_page);

  let code = scene.run(&hands);

  assert_eq!(code, 0, "{}", said(&hands));
  assert!(std::fs::symlink_metadata(&stray).unwrap().file_type().is_symlink());
  assert!(scene.at("live/deploy/site/page").is_file(), "{}", said(&hands));
}

// "anything else standing there stops the deployment before anything is built, the line naming the place"
#[test]
fn something_else_at_the_releases_link_s_place_stops_the_deployment_naming_it() {
  let scene = Scene::new();
  let hands = Hands::default();
  let tree = mirrored(&scene.at("live/deploy-expand"), &scene.source);
  let place = tree.parent().unwrap().join("deploy-releases");

  std::fs::create_dir_all(tree.parent().unwrap()).unwrap();
  std::fs::write(&place, "not a release").unwrap();

  let code = scene.run(&hands);

  assert_eq!(code, 1, "{}", said(&hands));
  assert!(said(&hands).contains(&place.display().to_string()), "{}", said(&hands));
  assert!(!scene.at("live/deploy/bin/app").exists(), "{}", said(&hands));
}

// "A binary that is gone all the same when it is placed fails the deployment with every service untouched, the line
// naming the file it looked for"
#[test]
fn a_binary_gone_from_the_build_before_it_is_placed_fails_the_deployment_naming_it() {
  let scene = Scene::new();
  let hands = Hands::default();

  // The step builds the binary and takes it away again, as a removal between the build and the placing would.
  rebuilt(&scene, |declared| {
    declared.replace("> target/release/app\"", "> target/release/app && rm target/release/app\"")
  });

  let code = scene.run(&hands);
  let gone = build_target(&scene.at("live/deploy"), &scene.source).join("release/app");
  let failed = fill_marks(
    &DEPLOY.run.place_failed,
    &[("why", &format!("{}: No such file or directory (os error 2)", gone.display()))],
  );

  assert_eq!(code, 1, "{}", said(&hands));
  assert!(said(&hands).contains(&failed), "{failed}\n{}", said(&hands));
  assert!(!scene.deploy_dir().exists(), "{}", said(&hands));
  assert!(scene.names().iter().any(|name| name == "deploy-failed"), "{:?}", scene.names());
}
