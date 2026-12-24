//! The tie to a run held elsewhere: its standard input, never written, at whose end the `placed` verb there
//! ends everything below it.

use std::io;
use std::process::{Child, ExitStatus};

use bmo_testbed_core::stop::Stop;

/// The child's end, waited for with its standard input held until it ends or `stop` is raised.
pub(super) fn waited(child: &mut Child, stop: &Stop) -> io::Result<ExitStatus> {
  let tie = child.stdin.take();

  while !stop.raised() {
    if let Some(status) = child.try_wait()? {
      return Ok(status);
    }

    std::thread::sleep(Stop::look_every());
  }

  drop(tie);
  child.wait()
}
