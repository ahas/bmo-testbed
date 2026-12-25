//! The tool's reading of its request: the base's, with this tool's two sentences from its policy.

use bmo_app_call::{Handed, PROTOCOL, Unread};
use bmo_testbed_core::policy::deploy_tool::DEPLOY_TOOL;
use bmo_testbed_core::policy::fill_marks;
use serde_json::Value;

/// The request read off `input`, or why it does not read: an object that is no request, or one in a
/// protocol version this tool does not speak. The record's variables reach the call in its own
/// environment, so the record is read for who asks alone.
pub fn read_handed(input: impl std::io::Read) -> Result<Handed<Option<Value>>, String> {
  let said = &DEPLOY_TOOL.lines;

  bmo_app_call::read_handed(input).map_err(|unread| match unread {
    Unread::Request(why) => fill_marks(&said.request, &[("why", &why.to_string())]),
    Unread::Protocol(asked) => {
      fill_marks(&said.protocol, &[("asked", &asked.to_string()), ("ours", &PROTOCOL.to_string())])
    }
  })
}
