//! `delete-log`: past testbed logs under the data root removed by name (docs/boundary.md, 「`delete-log`」),
//! every name or none.

use std::path::Path;

use bmo_testbed_core::logs::{NotRemovable, logs_dir, remove_logs};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::verbs::VERBS;
use serde_json::json;

use crate::said::Said;
use crate::words::DeleteLogArgs;

/// The logs `args` names removed, names read from `base`; 0 where every one was, 1 where a name named no log
/// it may remove, and then nothing is removed.
pub fn delete_log(args: &DeleteLogArgs, data_root: &Path, base: &Path) -> Said {
  let said = &VERBS.delete_log;

  match remove_logs(data_root, base, &args.names) {
    Ok(removed) => {
      let paths: Vec<String> = removed.iter().map(|path| path.display().to_string()).collect();

      if args.json {
        return Said {
          out: vec![json!({ "removed": paths, "refused": [] }).to_string()],
          ..Said::default()
        };
      }

      Said {
        out: paths.iter().map(|path| fill_marks(&said.removed, &[("path", path)])).collect(),
        ..Said::default()
      }
    }
    Err(refused) => {
      let dir = logs_dir(data_root).display().to_string();
      let why = |why: NotRemovable| match why {
        NotRemovable::Missing => (&said.missing, "missing"),
        NotRemovable::Outside => (&said.outside, "outside"),
        NotRemovable::NotLog => (&said.not_log, "not_log"),
      };
      let lines = refused
        .iter()
        .map(|(name, one)| fill_marks(why(*one).0, &[("name", name), ("dir", &dir)]));
      let mut err: Vec<String> = lines.collect();

      err.push(said.nothing.clone());

      if args.json {
        let refused: Vec<_> =
          refused.iter().map(|(name, one)| json!({ "name": name, "why": why(*one).1 })).collect();

        return Said {
          out: vec![json!({ "removed": [], "refused": refused }).to_string()],
          err,
          code: 1,
        };
      }

      Said {
        err,
        code: 1,
        ..Said::default()
      }
    }
  }
}
