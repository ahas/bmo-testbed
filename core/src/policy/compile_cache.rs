//! The numbers of the gate before the compile cache (docs/deploy.md, 「The Cargo build directory」).

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompileCache {
  pub close_poll_milliseconds: u64,
}

super::part!(pub COMPILE_CACHE: CompileCache = "compile-cache.toml");
