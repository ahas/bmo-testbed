//! `deploy history`: the machine's deployments as the testbed's record keeps them, newest first, one a line
//! (docs/boundary.md, `deploy`), and `deploy history set` and `deploy history remove`, which refuse, since the
//! history is the system's record that nobody may change.

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_deploy::history::{history_lines, none_line};
use bmo_testbed_record::Record;

use crate::words::{HistoryArgs, HistoryWord};

/// The deployments of the repository named, or of every repository, newest first; 0 where the record was read, 2
/// where it could not be, and 2 for a change asked of it.
pub fn history(args: &HistoryArgs) -> u8 {
  let said = &VERBS.history;

  if let Some(word) = &args.word {
    let asked = match word {
      HistoryWord::Set(_) => "set",
      HistoryWord::Remove(_) => "remove",
    };

    eprintln!("{}", fill_marks(&said.unchanged, &[("asked", asked)]));
    return REFUSED_EXIT_CODE;
  }

  let read = Record::open(&data_root())
    .and_then(|record| history_lines(&record, args.repository.as_deref(), args.limit));
  let lines = match read {
    Ok(lines) => lines,
    Err(why) => {
      eprintln!("{}", fill_marks(&said.unread, &[("why", &why)]));
      return REFUSED_EXIT_CODE;
    }
  };

  if lines.is_empty() {
    println!("{}", none_line(args.repository.as_deref()));
  }

  for line in lines {
    println!("{line}");
  }

  0
}
