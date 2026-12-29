//! What the quick checks say and the fixed words they read the tree by (docs/checks.md, 「The quick
//! checks」), each line with the `{name}` marks its file names.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuickChecks {
  pub head: String,
  pub to_fix: String,
  pub named: String,
  pub no_input: String,
  pub unreadable: String,
  pub wording: Wording,
  pub dashes: Dashes,
  pub language: LanguageWords,
  pub cargo_profile: CargoProfileWords,
  pub shared_versions: SharedVersionsWords,
  pub copies: CopiesWords,
  pub tailored: TailoredWords,
  pub layout: Layout,
  pub dependencies: Dependencies,
  pub personal_data: PersonalDataWords,
  pub rules: RulesWords,
  pub names: NamesWords,
  pub plugged: PluggedWords,
  pub artifact: ArtifactWords,
  pub empty_line: EmptyLineWords,
  pub function_length: FunctionLengthWords,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FunctionLengthWords {
  pub name: String,
  /// The most counted lines a function holds.
  pub limit: usize,
  /// The share of counted lines two functions have in common past which one is the other, moved or renamed.
  pub kept_percent: usize,
  /// The calls whose function value only groups what stands in it.
  pub test_groups: Vec<String>,
  pub clean: String,
  pub new: String,
  pub grown: String,
  pub unread: String,
  pub unread_base: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmptyLineWords {
  pub name: String,
  pub clean: String,
  pub hit: String,
  pub moved: String,
  pub no_reason: String,
  pub stale: String,
  pub package: String,
  pub manifest: String,
  pub package_lists: Vec<String>,
  pub screen_suffix: String,
  pub component: String,
  pub empty_file_prefix: String,
  pub empty_slot: String,
  pub inline_tags: Vec<String>,
  pub block_tags: Vec<String>,
  pub passed_tags: Vec<String>,
  pub excused_classes: Vec<String>,
  pub counted: Vec<String>,
  pub empty_names: Vec<String>,
  pub translators: Vec<String>,
  pub key_shape: String,
  pub empty_key: String,
  pub moved_class: String,
  pub marker: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactWords {
  pub clean: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulesWords {
  pub clean: String,
  pub line_hit: String,
  pub file_hit: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamesWords {
  pub variable: String,
  pub clean: String,
  pub unchecked: String,
  pub hit: String,
  pub not_list: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PluggedWords {
  pub clean: String,
  pub unchecked: String,
  pub hit: String,
  pub gone: String,
  pub not_presets: String,
  pub presets: String,
  pub core_preset: String,
  pub folders: Vec<String>,
  pub manifests: Vec<String>,
  pub prefix: String,
  pub common: Vec<String>,
  pub word_form: String,
  pub common_forms: Vec<String>,
  pub instructions: Vec<String>,
  pub skill_file: String,
  pub skipped: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalDataWords {
  pub clean: String,
  pub hit: String,
  pub mail_kind: String,
  pub home_kind: String,
  pub telephone_kind: String,
  pub token_kind: String,
  pub bearer_word: String,
  pub network_kind: String,
  pub documentation_domains: Vec<String>,
  pub documentation_suffixes: Vec<String>,
  pub neutral_homes: Vec<String>,
  pub neutral_home_prefixes: Vec<String>,
  pub unit_suffixes: Vec<String>,
  pub reserved_blocks: Vec<[u8; 2]>,
  pub forms: Vec<PersonalDataForm>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalDataForm {
  pub kind: String,
  pub pattern: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wording {
  pub clean: String,
  pub hit: String,
  pub stale: String,
  pub not_markdown: String,
  pub unknown_language: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dashes {
  pub clean: String,
  pub hit: String,
  pub excerpt_reach: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LanguageWords {
  pub clean: String,
  pub below: String,
  pub over: String,
  pub not_ledger: String,
  pub areas: String,
  pub files: String,
  pub row: String,
  pub kind: String,
  pub cut: String,
  pub code: Vec<String>,
  /// Files that are translations by nature (a screen's language pack), which the check passes over.
  #[serde(default)]
  pub translation_files: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
  pub clean: String,
  pub readme: String,
  pub table_head: String,
  pub not_markdown: String,
  pub no_table: String,
  pub unnamed: String,
  pub gone: String,
  pub language: String,
  pub repeated: String,
  pub not_member: String,
  pub no_manifest: String,
  pub levels: usize,
  pub languages: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dependencies {
  pub clean: String,
  pub foreign: String,
  pub guarded: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopiesWords {
  pub window: usize,
  pub long_lines: usize,
  pub long_chars: usize,
  pub header_chars: usize,
  pub skip: String,
  pub test: String,
  pub generated: String,
  pub block_opens: Vec<String>,
  pub block_closes: Vec<String>,
  pub languages: Vec<CopyLanguage>,
  pub no_registry: String,
  pub unread_registry: String,
  pub unlooked: String,
  pub told: String,
  pub most_told: usize,
  pub more_told: String,
  pub report_total: String,
  pub report_group: String,
  pub report_product: String,
  pub report_test: String,
  pub report_place: String,
  pub report_more_places: String,
  pub report_unread: String,
  pub most_groups: usize,
  pub most_places: usize,
  pub report_left: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TailoredWords {
  pub names: Vec<String>,
  pub generic: Vec<String>,
  pub name: String,
  pub unwrapped: String,
  pub literal: String,
  pub comparisons: Vec<String>,
  pub clean: String,
  pub told: String,
  pub most_told: usize,
  pub most_chars: usize,
  pub more_told: String,
  pub unlooked: String,
  pub report_line: String,
  pub report_total: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CopyLanguage {
  pub extensions: Vec<String>,
  pub comments: Vec<String>,
  pub import: String,
  pub import_whole: String,
  pub import_end: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedVersionsWords {
  pub file: String,
  pub lines: String,
  pub snapshot: String,
  pub packages: String,
  pub compatible: String,
  pub compatible_unpinned: String,
  pub package_manifest: String,
  pub package_lists: Vec<String>,
  pub file_prefix: String,
  pub lock: String,
  pub registry_sources: Vec<String>,
  pub clean: String,
  pub unread_registry: String,
  pub no_checkout: String,
  pub two_checkouts: String,
  pub not_shared: String,
  pub not_on_main: String,
  pub not_at_head: String,
  pub two_set_checkouts: String,
  pub not_manifest: String,
  pub not_lock: String,
  pub not_package_manifest: String,
  pub not_object: String,
  pub package: String,
  pub package_version: String,
  pub package_other_file: String,
  pub package_missing: String,
  pub package_other_bytes: String,
  pub range_joiner: String,
  pub line: String,
  pub inherited: String,
  pub inherit: String,
  pub inherit_optional: String,
  pub inherit_keys: Vec<String>,
  pub locked: String,
  pub unlisted: String,
  pub not_listed: String,
  pub same_line: String,
  pub not_locked: String,
  pub bad_line: String,
  pub report_clean: String,
  pub report_differs: String,
  pub report_lines: String,
  pub report_locked: String,
  pub report_version: String,
  pub report_others: String,
  pub report_unlisted: String,
  pub report_unlisted_version: String,
  pub report_joiner: String,
  pub report_list_joiner: String,
  pub report_unread: String,
  pub report_package: String,
  pub report_missing_file: String,
  pub report_other_bytes: String,
  pub report_total: String,
  pub report_unit: String,
  pub report_how: String,
}

super::part!(pub QUICK_CHECKS: QuickChecks = "quick-checks.toml");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CargoProfileWords {
  pub manifest: String,
  pub clean: String,
  pub differs: String,
  pub missing: String,
  pub not_manifest: String,
  pub outside_differs: String,
  pub outside_missing: String,
  /// Each profile's settings by key, as the manifest writes them.
  pub wanted: std::collections::BTreeMap<String, std::collections::BTreeMap<String, toml::Value>>,
}
