//! What the install verb says and paces by (docs/install.md): its usage, each line's detail and next step, and
//! its refusals, with the `{name}` marks each names.

use serde::Deserialize;

/// The install declaration's name at a repository's root.
pub const FILE: &str = "install.toml";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Install {
  pub usage: String,
  pub upgrade_usage: String,
  pub extension_usage: String,
  pub numbers: Numbers,
  pub token: TokenWords,
  pub machine: Machine,
  pub next: Next,
  pub detail: Detail,
  pub upgrade: Upgrade,
  pub missing: Missing,
  pub refusal: Refusal,
}

/// What is said of a settings file that is absent and was not written (docs/install.md, 「A settings file that is
/// absent」).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Missing {
  pub unknown: String,
  pub waiting: String,
  pub old: String,
  pub old_unknown: String,
  pub set: String,
  pub write: String,
  pub failed: String,
  pub ports_unread: String,
  pub others_unread: String,
  pub live_unread: String,
}

/// How the install writes a token it makes (docs/install.md, 「Tokens」).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenWords {
  /// What a hexadecimal token's text opens with.
  pub prefix: String,
  /// The data root's folders whose files a rotation also carries a token's new value into, where they hold the old
  /// one: copies a deploy step or an earlier install wrote outside the declared files.
  pub copy_folders: Vec<String>,
  /// The fewest random bytes a hexadecimal token may declare, so the shared secret shapes find it whole.
  pub least_hex_bytes: usize,
  /// The declaration's refusal of a hexadecimal token declared below `least_hex_bytes`.
  pub short_hex: String,
}

/// What the install says of the machine it runs on (docs/install.md, 「A CPU feature the machine must hold」).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machine {
  /// The CPU features the install names on its line, in the order it names them.
  pub reported_features: Vec<String>,
}

/// What the `upgrade` verb's lines say (docs/install.md, 「Upgrading: `upgrade`」).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upgrade {
  pub target_release: String,
  pub target_nightly: String,
  pub not_live_yet: String,
  pub held: String,
  pub release: String,
  pub nightly: String,
  pub checkout_stands: String,
  pub checkout_moved: String,
  pub checkout_planned: String,
  pub checkout_absent: String,
  pub checkout_dirty: String,
  pub checkout_branch: String,
  pub checkout_diverged: String,
  pub checkout_no_release: String,
  pub checkout_failed: String,
  pub checkouts_stopped: String,
  pub deploy_live: String,
  pub deploy_done: String,
  pub deploy_planned: String,
  pub deploy_failed: String,
  pub message: String,
  pub message_release: String,
  pub message_nightly: String,
  pub done: String,
  pub done_planned: String,
  pub done_failed: String,
  pub rerun: String,
  pub rerun_nightly: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Numbers {
  pub deployment_poll_seconds: u64,
  pub token_bytes: usize,
  pub quoted_chars: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Next {
  pub rerun: String,
  pub set: String,
  pub choose: String,
  pub read_declaration: String,
  pub add: String,
  pub builds_against: String,
  pub cpu_missing: String,
  pub mend_and_rerun: String,
  pub journal: String,
  pub open: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Detail {
  pub preset: String,
  pub choice_open: String,
  pub clone_made: String,
  pub clone_stands: String,
  pub clone_planned: String,
  pub clone_failed: String,
  pub checkouts_stand: String,
  pub checkouts_planned: String,
  pub checkouts_made: String,
  pub checkouts_failed: String,
  pub declaration: String,
  pub declaration_missing: String,
  pub declaration_unread: String,
  pub testbed_unread: String,
  pub name_twice: String,
  pub need_stands: String,
  pub need_resting: String,
  pub need_got: String,
  pub need_get_planned: String,
  pub need_get_failed: String,
  pub left: String,
  pub left_missing: String,
  pub need_missing: String,
  pub need_built: String,
  pub need_build_planned: String,
  pub need_build_failed: String,
  pub builds_none: String,
  pub builds_stands: String,
  pub builds_missing: String,
  pub cpu_holds: String,
  pub cpu_holds_none: String,
  pub cpu_unnamed: String,
  pub cpu_needed_stands: String,
  pub cpu_needed_lacks: String,
  pub port_free: String,
  pub port_kept: String,
  pub port_moved: String,
  pub place_outside: String,
  pub port_taken: String,
  pub input_given: String,
  pub input_default: String,
  pub input_optional: String,
  pub input_needed: String,
  pub input_refused: String,
  pub token_made: String,
  pub token_stands: String,
  pub token_planned: String,
  pub token_failed: String,
  pub rotate_done: String,
  pub rotate_planned: String,
  pub copy_done: String,
  pub copy_planned: String,
  pub copy_failed: String,
  pub database_made: String,
  pub database_stands: String,
  pub database_planned: String,
  pub database_failed: String,
  pub settings_written: String,
  pub settings_stands: String,
  pub settings_planned: String,
  pub settings_waiting: String,
  pub settings_unknown: String,
  pub settings_failed: String,
  pub line_added: String,
  pub line_stands: String,
  pub line_planned: String,
  pub line_waiting: String,
  pub features_written: String,
  pub features_stands: String,
  pub features_planned: String,
  pub deploy_none: String,
  pub deploy_live: String,
  pub deploy_held: String,
  pub deploy_done: String,
  pub deploy_planned: String,
  pub deploy_failed: String,
  pub deploy_no_record: String,
  pub deploy_other_record: String,
  pub deploy_ended: String,
  pub deploy_ended_only: String,
  pub owed_paid: String,
  pub owed_left: String,
  pub status_owed: String,
  pub status_unproven: String,
  pub restart_done: String,
  pub restart_failed: String,
  pub restart_none: String,
  pub after_done: String,
  pub after_ran: String,
  pub after_planned: String,
  pub after_failed: String,
  pub health_ok: String,
  pub health_none: String,
  pub health_failed: String,
  pub verify_ok: String,
  pub verify_failed: String,
  pub verify_planned: String,
  pub verify_resting: String,
  pub silent: String,
  pub silent_exit: String,
  pub status: String,
  pub status_cloned: String,
  pub status_absent: String,
  pub status_deployed: String,
  pub status_undeployed: String,
  pub status_held: String,
  pub hold_done: String,
  pub hold_released: String,
  pub done: String,
  pub done_planned: String,
  pub done_waiting: String,
  pub done_failed: String,
  pub set: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refusal {
  pub no_index: String,
  pub presets_unread: String,
  pub no_preset: String,
  pub no_repository: String,
  pub extends_ring: String,
  pub choice_many: String,
  pub no_install: String,
  pub not_installed: String,
  pub no_input: String,
  pub set_failed: String,
  pub set_empty: String,
  pub set_refused: String,
  pub not_brought: String,
  pub not_later: String,
  pub later_deployed: String,
  pub no_token: String,
  pub token_absent: String,
  pub words: String,
  pub no_package: String,
}

super::part!(pub INSTALL: Install = "install.toml");
