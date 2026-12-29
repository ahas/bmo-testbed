//! The check of a deployment that took far longer than it should, told to the owner's supervisor
//! (docs/deploy.md, 「What the deploy run does, in order」). Telling it changes nothing of the deployment.

use bmo_testbed_client::PartTime;
use bmo_testbed_core::events::{Event, Hook};
use bmo_testbed_core::policy::deploy::DEPLOY;
use bmo_testbed_core::policy::fill_marks;
use serde_json::json;

use crate::tree::short;

/// What a deployment's check came to in time: the whole of it from its start to the gate's answer, the steps
/// the gate ran one after another, and the parts inside them.
#[derive(Debug, Default)]
pub(super) struct CheckTime {
  pub whole_seconds: f64,
  pub stepped_seconds: f64,
  pub parts: Vec<PartTime>,
}

/// The `deploy-check-slow` event sent where the check ran past the policy's time.
pub(super) fn tell_slow_check(hook: Option<&Hook>, commit: &str, time: &CheckTime) {
  let limit = DEPLOY.numbers.slow_check_seconds;
  let Some(hook) = hook.filter(|_| time.whole_seconds > limit as f64) else {
    return;
  };
  let mut longest: Vec<&PartTime> = time.parts.iter().collect();

  longest.sort_by_key(|part| std::cmp::Reverse(part.millis));
  longest.truncate(DEPLOY.numbers.slow_check_parts);

  let said = &DEPLOY.run;
  let repository = hook.repository.clone().unwrap_or_default();
  let minutes = in_minutes(time.whole_seconds);
  let preparation = (time.whole_seconds - time.stepped_seconds).max(0.0).round() as i64;
  let longest: Vec<(&str, i64)> = longest
    .iter()
    .map(|part| (part.name.as_str(), (part.millis as f64 / 1000.0).round() as i64))
    .collect();
  let named: Vec<String> = longest
    .iter()
    .map(|(name, seconds)| {
      fill_marks(&said.slow_check_part, &[("name", name), ("seconds", &seconds.to_string())])
    })
    .collect();
  let listed = if named.is_empty() {
    String::new()
  } else {
    fill_marks(&said.slow_check_longest, &[("parts", &named.join(&said.gate_tests_joiner))])
  };

  hook.send(&Event {
    name: "deploy-check-slow",
    commit: Some(commit.to_owned()),
    summary: fill_marks(
      &said.slow_check,
      &[
        ("repository", &repository),
        ("commit", &short(commit)),
        ("minutes", &minutes.to_string()),
        ("limit", &in_minutes(limit as f64).to_string()),
        ("longest", &listed),
        ("preparation", &preparation.to_string()),
      ],
    ),
    detail: json!({
      "minutes": minutes,
      "limit_minutes": in_minutes(limit as f64),
      "longest": longest
        .iter()
        .map(|(name, seconds)| json!({ "name": name, "seconds": seconds }))
        .collect::<Vec<_>>(),
      "preparation_seconds": preparation,
    }),
  });
}

fn in_minutes(seconds: f64) -> f64 {
  (seconds / 6.0).round() / 10.0
}
