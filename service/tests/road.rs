//! The road a call to the testbed service takes (`docs/boundary.md`, 「The HTTP service」): its socket
//! where one answers beside its port on this machine, its address everywhere else.

use axum::routing::get;
use axum::{Json, Router};
use bmo_app_testing::{call_takes_the_address, call_takes_the_socket};
use bmo_testbed_client::{Health, TestbedClient};

/// A stand-in service answering the health route on one road and naming that road by.
fn road(said: &'static str) -> Router {
  Router::new().route(
    "/health",
    get(move || async move {
      Json(Health {
        ready: true,
        reason: None,
        version: said.to_owned(),
      })
    }),
  )
}

// What the service was answered by, to the transport's own client and to the published client.
async fn asked(base: String) -> Vec<String> {
  let plain = bmo_app_transport::client(&base).expect("a client for the address");
  let answered: Health = plain
    .get(format!("{base}/health"))
    .send()
    .await
    .expect("the service answered")
    .json()
    .await
    .expect("the answer reads");
  let published = TestbedClient::new(&base, "a-token").health().await.expect("the service answered");

  vec![answered.version, published.version]
}

#[tokio::test]
async fn a_call_to_the_service_with_a_socket_beside_its_port_is_answered_on_that_socket() {
  call_takes_the_socket(road, asked).await;
}

#[tokio::test]
async fn a_call_to_the_service_with_no_socket_beside_its_port_is_answered_on_its_address() {
  call_takes_the_address(road, asked).await;
}
