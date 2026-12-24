//! The dependency check (docs/checks.md, 「The quick checks」): where each dependency a manifest names
//! comes from, and which of those from another repository the declaration allows.

use bmo_testbed_suite::quick::dependencies::{
  Dependency, DependencyFindings, Origin, cargo_dependencies, checkout_dependencies,
  checkout_outside_paths, dependency_fault, normal, package_dependencies,
};

use crate::quick::checkout;

fn origins(found: &[Dependency]) -> Vec<(&str, Origin)> {
  found.iter().map(|one| (one.name.as_str(), one.origin.clone())).collect()
}

fn dependency(name: &str, origin: Origin) -> Dependency {
  Dependency {
    manifest: "app/Cargo.toml".to_owned(),
    name: name.to_owned(),
    origin,
    dev: false,
  }
}

fn foreign(source: &str) -> Origin {
  Origin::Foreign(source.to_owned())
}

fn inside(folder: &str) -> Origin {
  Origin::Inside(Some(folder.to_owned()))
}

fn outside(path: &str) -> Origin {
  Origin::Outside(path.to_owned())
}

// "a path is worked out from the root, and one climbing above it or starting elsewhere leads out"
#[test]
fn a_path_is_worked_out_from_the_root_and_one_climbing_above_it_or_starting_elsewhere_leads_out() {
  assert_eq!(normal("crates/a/../b/./c").as_deref(), Some("crates/b/c"));
  assert_eq!(normal("a/..").as_deref(), Some(""));
  assert_eq!(normal("a/../.."), None);
  assert_eq!(normal("/opt/lib"), None);
  assert_eq!(normal("~/lib"), None);
}

// "a crate's dependencies are read from every table, a target's included, renamed ones by their package"
#[test]
fn a_crates_dependencies_are_read_from_every_table_a_targets_included_renamed_ones_by_their_package() {
  let manifest: toml::Table = r#"
[dependencies]
near = { path = "../near" }
far = { path = "../../../far" }
serde = "1"
other = { package = "real-name", git = "https://example.com/other.git" }
[dev-dependencies]
kit = { path = "/opt/kit" }
[target.'cfg(unix)'.build-dependencies]
built = { path = "../../../built" }
"#
  .parse()
  .unwrap();
  let found = cargo_dependencies("crates/app/Cargo.toml", "crates/app", &manifest, None);
  let mut found = origins(&found);

  found.sort_by(|a, b| a.0.cmp(b.0));
  assert_eq!(
    found,
    [
      ("built", outside("../../../built")),
      ("far", outside("../../../far")),
      ("kit", outside("/opt/kit")),
      ("near", inside("crates/near")),
      ("real-name", foreign("https://example.com/other.git")),
      ("serde", Origin::Registry),
    ]
  );
}

// "an entry taken from the workspace is read where the workspace names it, from the workspace's folder"
#[test]
fn an_entry_taken_from_the_workspace_is_read_where_the_workspace_names_it_from_its_folder() {
  let manifest: toml::Table =
    "[dependencies]\nshared.workspace = true\nlib = { workspace = true }\nalias = { workspace = true }\nserde.workspace = true\n"
      .parse()
      .unwrap();
  let workspace: toml::Table = "shared = { path = \"crates/shared\" }\nlib = { path = \"../lib\" }\nalias = { package = \"real-lib\", path = \"../real\" }\nserde = \"1\"\n"
    .parse()
    .unwrap();
  let found = cargo_dependencies("crates/app/Cargo.toml", "crates/app", &manifest, Some(("", &workspace)));
  let mut found = origins(&found);

  found.sort_by(|a, b| a.0.cmp(b.0));
  assert_eq!(
    found,
    [
      ("lib", outside("../lib")),
      ("real-lib", outside("../real")),
      ("serde", Origin::Registry),
      ("shared", inside("crates/shared")),
    ]
  );
}

// "a package's spec is a registry's, a workspace's, a path's or another repository's"
#[test]
fn a_packages_spec_is_a_registrys_a_workspaces_a_paths_or_another_repositorys() {
  let package: serde_json::Value = serde_json::from_str(
    r#"{
      "dependencies": {
        "plain": "^1.2.0",
        "sibling": "workspace:*",
        "near": "file:../near",
        "far": "file:../../far",
        "linked": "link:../../linked",
        "relative": "../../relative",
        "alias": "npm:other@1",
        "hosted": "owner/name",
        "remote": "git+https://example.com/remote.git"
      },
      "devDependencies": { "kit": "file:../../kit" },
      "peerDependencies": { "peer": "*" }
    }"#,
  )
  .unwrap();
  let found = package_dependencies("web/package.json", "web", &package);
  let mut found = origins(&found);

  found.sort_by(|a, b| a.0.cmp(b.0));
  assert_eq!(
    found,
    [
      ("alias", Origin::Registry),
      ("far", outside("../../far")),
      ("hosted", foreign("owner/name")),
      ("kit", outside("../../kit")),
      ("linked", outside("../../linked")),
      ("near", inside("near")),
      ("peer", Origin::Registry),
      ("plain", Origin::Registry),
      ("relative", outside("../../relative")),
      ("remote", foreign("git+https://example.com/remote.git")),
      ("sibling", Origin::Inside(None)),
    ]
  );
}

// "a foreign dependency passes only as a declared base library"
#[test]
fn a_foreign_dependency_passes_only_as_a_declared_base_library() {
  let base = ["bmo-chat".to_owned()];

  assert_eq!(dependency_fault(&dependency("serde", Origin::Registry), &base), None);
  assert_eq!(dependency_fault(&dependency("near", Origin::Inside(None)), &base), None);
  assert_eq!(dependency_fault(&dependency("bmo-chat", outside("../chat")), &base), None);
  assert_eq!(
    dependency_fault(&dependency("stray", foreign("https://example.com/stray.git")), &base).as_deref(),
    Some(
      "app/Cargo.toml: stray comes from another repository (https://example.com/stray.git) and is no declared base library"
    )
  );
}

// "the check reads every manifest of a checkout, crates taking shared entries from their workspace"
#[test]
fn the_check_reads_every_manifest_of_a_checkout_crates_taking_shared_entries_from_their_workspace() {
  let dir = checkout(&[
    (
      "Cargo.toml",
      "[workspace]\nmembers = [\"crates/*\"]\n[workspace.dependencies]\nbmo-chat = { path = \"../chat\" }\nstray = { path = \"../stray\" }\n",
    ),
    (
      "crates/a/Cargo.toml",
      "[package]\nname = \"a\"\n[dependencies]\nbmo-chat.workspace = true\nstray.workspace = true\nb = { path = \"../b\" }\n",
    ),
    ("crates/b/Cargo.toml", "[package]\nname = \"b\"\n"),
    ("web/package.json", "{ \"dependencies\": { \"left\": \"^1\" } }\n"),
    ("broken/package.json", "{ not json"),
  ]);
  let found = checkout_dependencies(dir.path(), &["bmo-chat".to_owned()], &[]);

  assert_eq!(found.dependencies, 4);
  assert_eq!(found.findings.len(), 2);
  assert!(found.findings[0].starts_with("broken/package.json: "));
  // The `stray` path is written in the workspace manifest, which the member only takes, so it is
  // the workspace manifest the finding names.
  assert_eq!(
    found.findings[1],
    "Cargo.toml: stray comes from another repository (../stray) and is no declared base library"
  );
}

// "a checkout naming no manifest has no dependency to fault"
#[test]
fn a_checkout_naming_no_manifest_has_no_dependency_to_fault() {
  let dir = checkout(&[("notes.txt", "")]);

  assert_eq!(checkout_dependencies(dir.path(), &[], &[]), DependencyFindings::default());
}

// "the siblings a checkout builds against are the paths its manifests name outside its own root"
#[test]
fn the_siblings_a_checkout_builds_against_are_the_paths_its_manifests_name_outside_its_root() {
  let dir = checkout(&[
    (
      "Cargo.toml",
      "[package]\nname = \"a\"\n[workspace]\nmembers = [\"crates/b\"]\n[workspace.dependencies]\nbmo-text = { path = \"../../../text/crates/text\" }\n[dependencies]\nbmo-chat = { path = \"../../chat/crates/chat\" }\nserde = \"1\"\nkit = { git = \"https://example.com/kit.git\" }\n",
    ),
    (
      "web/package.json",
      "{ \"dependencies\": { \"ui\": \"file:../../../ui/release/ui.tgz\", \"plain\": \"^1\" } }\n",
    ),
    (
      "crates/b/Cargo.toml",
      "[package]\nname = \"b\"\n[dependencies]\na = { path = \"../a\" }\nbmo-text = { workspace = true }\n",
    ),
  ]);
  let mut found: Vec<(String, String, String)> = checkout_outside_paths(dir.path())
    .into_iter()
    .map(|one| {
      let Origin::Outside(path) = one.origin else {
        panic!("only a path leading outside the root is named here: {:?}", one);
      };

      (one.manifest, one.name, path)
    })
    .collect();

  found.sort();
  assert_eq!(
    found,
    [
      // The workspace-taken entry is named by the workspace manifest, where its path is written.
      ("Cargo.toml".to_owned(), "bmo-chat".to_owned(), "../../chat/crates/chat".to_owned()),
      ("Cargo.toml".to_owned(), "bmo-text".to_owned(), "../../../text/crates/text".to_owned()),
      ("web/package.json".to_owned(), "ui".to_owned(), "../../../ui/release/ui.tgz".to_owned()),
    ]
  );
}

// "a package under a guarded prefix is a declared base library or the repository's own, in a manifest, in
// Rust and in a script alike; with no prefix declared nothing more is refused"
#[test]
fn a_guarded_package_is_refused_in_a_manifest_in_rust_and_in_a_script_unless_base_or_own() {
  let dir = checkout(&[
    (
      "Cargo.toml",
      "[package]\nname = \"bmo-own\"\n[dependencies]\nbmo-base = \"1\"\nbmo-unit = \"1\"\n",
    ),
    (
      "web/package.json",
      "{ \"name\": \"@bmo/own\", \"dependencies\": { \"@bmo/unit\": \"file:vendor/unit.tgz\" } }\n",
    ),
    (
      "src/lib.rs",
      "use bmo_own::a;\nuse bmo_base::b;\nfn f() { bmo_other::c(); bmo_other::d() }\n",
    ),
    ("web/a.ts", "import type { A } from '@bmo/typed/deep'\nimport '@bmo/own'\n"),
    ("web/b.ts", "type B = import('@bmo/queried').B\nimport c = require('bmo-required')\n"),
    ("web/c.vue", "<script setup lang=\"ts\">\nimport d from 'bmo-screen'\n</script>\n"),
    ("tests/fixtures/d.js", "export * from 'bmo-recorded'\n"),
    ("node_modules/x/e.js", "require('bmo-installed')\n"),
  ]);
  let base = ["bmo-base".to_owned()];
  let guarded = ["bmo-".to_owned(), "@bmo/".to_owned()];
  let mut found = checkout_dependencies(dir.path(), &base, &guarded).findings;
  let fault = |path: &str, name: &str| {
    format!(
      "{path}: {name} is a guarded package, neither a declared base library nor a package of this repository"
    )
  };
  let mut expected = [
    fault("Cargo.toml", "bmo-unit"),
    fault("web/package.json", "@bmo/unit"),
    fault("src/lib.rs", "bmo_other"),
    fault("web/a.ts", "@bmo/typed"),
    fault("web/b.ts", "@bmo/queried"),
    fault("web/b.ts", "bmo-required"),
    fault("web/c.vue", "bmo-screen"),
    fault("tests/fixtures/d.js", "bmo-recorded"),
  ];

  found.sort();
  expected.sort();
  assert_eq!(found, expected);
  assert!(checkout_dependencies(dir.path(), &base, &[]).findings.is_empty());
}
