//! What a repository's `[artifact]` declaration alone says of packing it (docs/artifacts.md, 「What it
//! refuses」).

use crate::declaration::Repository;
use crate::policy::artifacts::ARTIFACTS;
use crate::policy::fill_marks;

/// Every sentence `pack` refuses the declaration with: each deploy step that builds or reads a checkout, then
/// each runtime the policy does not carry; none where the declaration has no `[artifact]` table.
pub fn pack_refusals(repository: &Repository) -> Vec<String> {
  let declaration = &repository.declaration;
  let Some(artifact) = &declaration.artifact else { return Vec::new() };
  let name = repository.name();
  let said = &ARTIFACTS.said;
  let steps = declaration.deploy.steps.iter().filter_map(|step| {
    let word = ARTIFACTS.refused.words.iter().find(|word| step.command.contains(word.as_str()))?;

    Some(fill_marks(
      &said.building_step,
      &[("name", &name), ("id", &step.id), ("word", word.trim())],
    ))
  });
  let runtimes = artifact
    .runtimes
    .iter()
    .filter(|runtime| !ARTIFACTS.runtimes.contains_key(*runtime))
    .map(|runtime| fill_marks(&said.unknown_runtime, &[("name", &name), ("runtime", runtime)]));

  steps.chain(runtimes).collect()
}
