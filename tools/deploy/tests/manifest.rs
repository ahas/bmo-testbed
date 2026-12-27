//! The tool's manifest and input schema held to the executable (bmo-pocket's `docs/api.md`, 「The manifest」;
//! docs/deploy.md, 「The hosted deploy tool」): the tool named for its folder, its executable the crate's own
//! binary, its entries the ones the executable answers, and each schema the arguments it reads.

use std::path::{Path, PathBuf};

use bmo_testbed_core::policy::deploy_tool::DEPLOY_TOOL;
use deploy_tool::{
  read_arguments, read_cancel_arguments, read_history_arguments, read_rollback_arguments,
  read_waiting_arguments,
};
use serde_json::{Value, json};

fn folder() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn toml_of(path: &Path) -> toml::Value {
  toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn text<'a>(value: &'a toml::Value, path: &[&str]) -> &'a str {
  path.iter().fold(value, |at, key| &at[*key]).as_str().unwrap()
}

fn words(value: &toml::Value) -> Vec<&str> {
  value.as_array().unwrap().iter().map(|word| word.as_str().unwrap()).collect()
}

fn schema() -> Value {
  let manifest = toml_of(&folder().join("tool.toml"));
  let input = text(&manifest["entry"][0], &["input"]);

  serde_json::from_str(&std::fs::read_to_string(folder().join(input)).unwrap()).unwrap()
}

// "the manifest names the tool for its folder and the crate's binary, and no span a call must end within"
#[test]
fn the_manifest_names_the_tool_for_its_folder_and_runs_the_crates_binary() {
  let manifest = toml_of(&folder().join("tool.toml"));
  let crate_manifest = toml_of(&folder().join("Cargo.toml"));
  let package = text(&crate_manifest, &["package", "name"]);
  let binary = text(&crate_manifest["bin"][0], &["name"]);

  assert_eq!(text(&manifest, &["tool", "name"]), folder().file_name().unwrap().to_str().unwrap());
  assert_eq!(manifest["tool"]["protocol"].as_integer(), Some(i64::from(bmo_app_call::PROTOCOL)));
  assert_eq!(text(&manifest, &["tool", "language"]), "rust");
  assert_eq!(words(&manifest["tool"]["run"]), [binary]);
  assert!(manifest["tool"].get("timeout").is_none());
  assert!(text(&manifest, &["tool", "build"]).contains(&format!("-p {package} ")));
  assert!(text(&manifest, &["tool", "build"]).contains(&format!("/release/{binary}\"")));
}

// "It is one tool, `deploy`, of seven entries under the namespace `testbed`, each shown only to a session whose
// record holds the capability `deploy`"; "Each entry has its own input schema and manual beside the manifest"
#[test]
fn its_entries_are_the_ones_the_executable_answers_each_asking_for_the_capability_deploy() {
  let manifest = toml_of(&folder().join("tool.toml"));
  let entries = manifest["entry"].as_array().unwrap();
  let names: Vec<String> = entries
    .iter()
    .map(|entry| format!("{}/{}", text(entry, &["namespace"]), text(entry, &["name"])))
    .collect();
  let reading = [
    &DEPLOY_TOOL.entries.history,
    &DEPLOY_TOOL.entries.history_set,
    &DEPLOY_TOOL.entries.history_remove,
  ];

  assert_eq!(names, DEPLOY_TOOL.entries.all());

  for (entry, name) in entries.iter().zip(&names) {
    assert_eq!(words(&entry["capabilities"]), ["deploy"], "{name}");
    assert!(entry.get("grant").is_none(), "{name}");
    assert_eq!(entry["hints"]["read_only"].as_bool(), Some(reading.contains(&name)), "{name}");
    // A call may wait on deployments that stop its own host, so it never holds the host's stop.
    assert_eq!(entry["ends_at_stop"].as_bool(), Some(true), "{name}");
    assert!(!text(entry, &["description"]).is_empty(), "{name}");
    assert!(folder().join(text(entry, &["input"])).is_file(), "{name}");
    assert!(folder().join(text(entry, &["manual"])).is_file(), "{name}");
  }

  assert!(manifest.get("resources").is_none());
}

// "only the entries that start nothing when taken up again after the host's restart declare it"
#[test]
fn the_deploying_entries_alone_are_taken_up_again() {
  let manifest = toml_of(&folder().join("tool.toml"));
  let taken_up: Vec<String> = manifest["entry"]
    .as_array()
    .unwrap()
    .iter()
    .filter(|entry| entry["hints"].get("idempotent").and_then(toml::Value::as_bool) == Some(true))
    .map(|entry| format!("{}/{}", text(entry, &["namespace"]), text(entry, &["name"])))
    .collect();

  assert_eq!(taken_up, [DEPLOY_TOOL.entries.deploy.as_str(), DEPLOY_TOOL.entries.waiting.as_str()]);
}

// "the deployment places the binary, the manifest and every entry's schema and manual, allowing the capability
// the entries ask for"
#[test]
fn the_deployment_places_what_the_manifest_names() {
  let manifest = toml_of(&folder().join("tool.toml"));
  let crate_manifest = toml_of(&folder().join("Cargo.toml"));
  let binary = text(&crate_manifest["bin"][0], &["name"]);
  let declaration = toml_of(&folder().join("../../testbed.toml"));
  let steps = declaration["deploy"]["step"].as_array().unwrap();
  let step = steps
    .iter()
    .find(|step| text(step, &["command"]).contains("tools/deploy/.placed"))
    .expect("a step places the tool");
  let command = text(step, &["command"]);

  assert_eq!(text(step, &["phase"]), "before-flip");
  assert!(words(&declaration["build"]["binaries"]).contains(&binary));
  assert!(command.contains(&format!("bin/{binary} ")), "{command}");
  assert!(command.contains("tools/deploy/tool.toml "), "{command}");
  assert!(command.contains("tools/deploy/*.json "), "{command}");
  assert!(command.contains("tools/deploy/*.md "), "{command}");

  for entry in manifest["entry"].as_array().unwrap() {
    for (file, kind) in [(text(entry, &["input"]), ".json"), (text(entry, &["manual"]), ".md")] {
      assert!(file.ends_with(kind) && !file.contains('/'), "{file}");
    }

    for capability in words(&entry["capabilities"]) {
      assert!(command.contains(&format!("--allow {capability}")), "{command}");
    }
  }
}

// The schema of the entry named, as its manifest names it.
fn schema_of(name: &str) -> Value {
  let manifest = toml_of(&folder().join("tool.toml"));
  let entry = manifest["entry"]
    .as_array()
    .unwrap()
    .iter()
    .find(|entry| text(entry, &["name"]) == name)
    .unwrap();

  serde_json::from_str(&std::fs::read_to_string(folder().join(text(entry, &["input"]))).unwrap()).unwrap()
}

fn properties(schema: &Value) -> Vec<&str> {
  let mut properties: Vec<&str> =
    schema["properties"].as_object().unwrap().keys().map(String::as_str).collect();

  properties.sort();
  properties
}

// "each schema takes no argument but those named here": the entries beside testbed/deploy
#[test]
fn the_other_entries_schemas_state_the_arguments_the_executable_reads() {
  let waiting = schema_of("deploy_waiting");
  let cancel = schema_of("deploy_cancel");
  let history = schema_of("deploy_history");
  let rollback = schema_of("deploy_rollback");

  assert_eq!(properties(&waiting), ["dry_run", "why"]);
  assert_eq!(waiting["required"], json!(["why"]));
  assert_eq!(properties(&cancel), ["commit", "repository", "why"]);
  assert_eq!(cancel["required"], json!(["repository", "commit", "why"]));
  assert_eq!(cancel["properties"]["commit"]["pattern"], schema()["properties"]["commit"]["pattern"]);
  assert_eq!(properties(&rollback), ["commit", "repository", "urgent", "why"]);
  assert_eq!(rollback["required"], json!(["repository", "commit", "why"]));
  assert_eq!(rollback["properties"]["commit"]["pattern"], schema()["properties"]["commit"]["pattern"]);
  assert_eq!(properties(&history), ["limit", "repository"]);
  assert_eq!(history["properties"]["limit"]["maximum"], json!(200));

  for schema in [&waiting, &cancel, &rollback, &history] {
    assert_eq!(schema["additionalProperties"], false);
  }

  assert!(read_waiting_arguments(&json!({ "why": "Batch", "dry_run": true })).is_ok());
  assert!(
    read_waiting_arguments(&json!({ "why": " " }))
      .unwrap_err()
      .contains("why must not be empty")
  );
  assert!(
    read_cancel_arguments(&json!({ "repository": "agency", "commit": "abc1234", "why": "Held" })).is_ok()
  );
  assert!(
    read_cancel_arguments(&json!({ "repository": "agency", "commit": "abc", "why": "Held" })).is_err()
  );
  assert!(
    read_rollback_arguments(&json!({ "repository": "sample", "commit": "abc1234", "why": "Breaks" }))
      .is_ok()
  );
  assert!(
    read_rollback_arguments(&json!({ "repository": "sample", "commit": "abc1234", "why": " " }))
      .unwrap_err()
      .contains("why must not be empty")
  );
  assert!(read_history_arguments(&json!({ "repository": "agency", "limit": 5 })).is_ok());
  assert!(read_history_arguments(&Value::Null).is_ok());

  for extra in [
    read_waiting_arguments(&json!({ "why": "Batch", "extra": 1 })).unwrap_err(),
    read_cancel_arguments(&json!({ "repository": "a", "commit": "abc1234", "why": "Held", "extra": 1 }))
      .unwrap_err(),
    read_rollback_arguments(
      &json!({ "repository": "a", "commit": "abc1234", "why": "Breaks", "extra": 1 }),
    )
    .unwrap_err(),
    read_history_arguments(&json!({ "extra": 1 })).unwrap_err(),
  ] {
    assert!(extra.contains("extra"), "{extra}");
  }
}

// "the schema states the arguments the executable reads, and no other"
#[test]
fn the_schema_states_the_arguments_the_executable_reads() {
  let schema = schema();
  let mut properties: Vec<&str> =
    schema["properties"].as_object().unwrap().keys().map(String::as_str).collect();

  properties.sort();

  assert_eq!(schema["type"], "object");
  assert_eq!(schema["additionalProperties"], false);
  assert_eq!(properties, ["attach", "commit", "dry_run", "first", "repository", "urgent", "why"]);
  assert_eq!(schema["required"], json!(["repository", "commit", "why"]));
  assert_eq!(
    schema["properties"]["commit"]["pattern"],
    format!(
      "^[0-9a-fA-F]{{{},{}}}$",
      DEPLOY_TOOL.numbers.commit_shortest, DEPLOY_TOOL.numbers.commit_longest
    )
  );

  let whole = json!({
    "repository": "agency", "commit": "abc1234", "why": "Ship the fix", "dry_run": true, "attach": true
  });

  assert_eq!(read_arguments(&whole).unwrap().dry_run, Some(true));
  assert_eq!(read_arguments(&whole).unwrap().attach, Some(true));

  for required in ["repository", "commit", "why"] {
    let mut without = whole.clone();

    without.as_object_mut().unwrap().remove(required);
    assert!(read_arguments(&without).is_err(), "{required}");
  }

  let mut more = whole.clone();

  more["extra"] = json!(1);
  assert!(read_arguments(&more).unwrap_err().contains("extra"));
}
