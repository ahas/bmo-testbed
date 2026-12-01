//! The road a call to the testbed service takes (`docs/boundary.md`, 「The HTTP service」): its socket
//! where one answers beside its port on this machine, its address everywhere else.

use axum::routing::get;
use axum::{Json, Router};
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

async fn answered_by(base: &str) -> String {
  let plain = bmo_app_transport::client(base).expect("a client for the address");
  let answered: Health = plain
    .get(format!("{base}/health"))
    .send()
    .await
    .expect("the service answered")
    .json()
    .await
    .expect("the answer reads");
  answered.version
}

async fn client_answered_by(base: &str) -> String {
  TestbedClient::new(base, "a-token")
    .health()
    .await
    .expect("the service answered")
    .version
}

#[tokio::test]
async fn a_call_to_the_service_with_a_socket_beside_its_port_is_answered_on_that_socket() {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let base = format!("http://{}", listener.local_addr().unwrap());
  // The road is answered by the listener, the path kept by its standing: the test serves on the
  // one and clears the other when its own assertions have run.
  let sockets = bmo_app_transport::beside(&listener);
  let (on_socket, standing) = sockets.into_iter().next().expect("the socket beside the port").into_parts();
  let over_address = tokio::spawn(async move { axum::serve(listener, road("address")).await });
  let over_socket = tokio::spawn(async move { axum::serve(on_socket, road("socket")).await });

  let said = answered_by(&base).await;
  let said_by_client = client_answered_by(&base).await;

  assert_eq!(said, "socket", "the call reached the service by its socket");
  assert_eq!(said_by_client, "socket", "the published client takes the same road");
  over_address.abort();
  over_socket.abort();
  drop(standing);
}

#[tokio::test]
async fn a_call_to_the_service_with_no_socket_beside_its_port_is_answered_on_its_address() {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let base = format!("http://{}", listener.local_addr().unwrap());
  if let Some(standing) = bmo_app_transport::path_for(&base) {
    let _ = std::fs::remove_file(standing);
  }
  let over_address = tokio::spawn(async move { axum::serve(listener, road("address")).await });

  let said = answered_by(&base).await;
  let said_by_client = client_answered_by(&base).await;

  assert_eq!(said, "address", "with no socket the address carries the call");
  assert_eq!(said_by_client, "address", "the published client keeps the address too");
  over_address.abort();
}
