//! The consumer check's kept passes (docs/checks.md, 「The consumer check」): one record for each consumer that
//! built, named by the digest of what its build read, so the same content is not built again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bmo_testbed_core::command_record::keep_record;
use bmo_testbed_core::declaration::Declaration;
use bmo_testbed_core::digest::digest_of;
use bmo_testbed_core::policy::declaration::DECLARATION;
use bmo_testbed_core::policy::dependents::DEPENDENTS;
use bmo_testbed_core::turn::Env;
use bmo_testbed_core::version::VERSION;
use bmo_testbed_suite::consumers::{Changed, Consumer, Reached, Source};
use bmo_testbed_suite::quick::shared_versions::{main_shared_text, shared_checkout};
use bmo_testbed_suite::toolchain::{toolchain_text, toolchains};
use serde_json::json;

use crate::consumers::{LOCK, git_said};

/// The record each consumer of one selection has its pass under; none for one whose content does not all read,
/// which is built as though never checked.
#[derive(Default)]
pub(crate) struct Passes(BTreeMap<String, PathBuf>);

impl Passes {
  /// Read before any tree is laid, from the commits `reached` has the trees laid at.
  pub(crate) fn of(changed: &[Changed], reached: &Reached, data_root: &Path, env: &Env) -> Self {
    let folder = data_root.join("testbed").join("consumer-passes");

    Self(
      reached
        .consumers
        .iter()
        .filter_map(|consumer| {
          let key = key_of(changed, consumer, &reached.sources, env)?;

          Some((consumer.name.clone(), folder.join(key)))
        })
        .collect(),
    )
  }

  /// Whether the consumer built as it stands within the days a pass is kept.
  pub(crate) fn covers(&self, name: &str) -> bool {
    let keep = Duration::from_secs(DEPENDENTS.consumers.pass_days * 24 * 60 * 60);

    self
      .0
      .get(name)
      .and_then(|record| record.metadata().and_then(|meta| meta.modified()).ok())
      .and_then(|written| written.elapsed().ok())
      .is_some_and(|age| age <= keep)
  }

  pub(crate) fn keep(&self, name: &str) {
    if let Some(record) = self.0.get(name) {
      keep_record(record, name, DEPENDENTS.consumers.pass_days);
    }
  }
}

fn key_of(changed: &[Changed], consumer: &Consumer, sources: &[Source], env: &Env) -> Option<String> {
  let source = |name: &str| sources.iter().find(|one| one.name == name);
  let own = source(&consumer.name)?;
  let read = std::iter::once(&consumer.name)
    .chain(&consumer.reads)
    .map(|name| {
      let one = source(name)?;
      let tree = git_said(&one.checkout, &["rev-parse", "--verify", &format!("{}^{{tree}}", one.commit)]);

      Some(json!([one.name, one.root.to_string_lossy(), tree.ok()?]))
    })
    .collect::<Option<Vec<_>>>()?;
  // The changed repositories' locks are what a package entering the consumer's lock follows.
  let locks = changed
    .iter()
    .map(|one| Some(json!([one.name, blob_at(&one.checkout, &one.head, LOCK)?])))
    .collect::<Option<Vec<_>>>()?;
  let key = json!({
    "testbed": VERSION,
    "read": read,
    "locks": locks,
    "shared_versions": shared_versions_of(own, env)?,
    "toolchain": toolchain_text(&toolchains(&own.checkout)),
  });

  digest_of(key.to_string().as_bytes()).ok().map(|digest| digest.sha256)
}

// The object `commit` holds `file` as, none inside where it holds no such file; none where git cannot tell.
fn blob_at(checkout: &Path, commit: &str, file: &str) -> Option<Option<String>> {
  let listed = git_said(checkout, &["ls-tree", "--format=%(objectname)", commit, "--", file]).ok()?;

  Some(Some(listed).filter(|name| !name.is_empty()))
}

// The shared versions the consumer's declaration at its commit holds it to, none inside where it names none.
fn shared_versions_of(own: &Source, env: &Env) -> Option<Option<String>> {
  let file = &DECLARATION.file;

  if blob_at(&own.checkout, &own.commit, file)?.is_none() {
    return Some(None);
  }

  let text = git_said(&own.checkout, &["cat-file", "blob", &format!("{}:{file}", own.commit)]).ok()?;
  let declaration = Declaration::parse(file, &text).ok()?;
  let Some(declared) = declaration.check.shared_versions else {
    return Some(None);
  };
  let shared = shared_checkout(&declared.repository, env).ok()?;

  main_shared_text(&shared).ok().map(Some)
}
