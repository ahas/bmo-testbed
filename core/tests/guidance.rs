//! The words the testbed's lines open on stand in the piece it declares for the agents' prompts.

const TAGS: &str = include_str!("../../deploy/guidance/chat-tags.md");

#[test]
fn every_tag_of_a_deployment_is_told() {
  for said in ["[deploy]", "[deployments]"] {
    assert!(TAGS.contains(said), "{said} is not told");
  }
}
