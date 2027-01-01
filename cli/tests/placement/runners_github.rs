//! GitHub asked over its API, against a stand-in served here.

use std::io::{Cursor, Write as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Router;
use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post};
use bmo_testbed_cli::placement::runners::{Fault, Github, Slug, trimmed};
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

async fn served(router: Router) -> String {
  let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
  let at = format!("http://{}", listener.local_addr().unwrap());

  tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
  at
}

fn github(api: &str) -> Github {
  Github::new(api, "test-token".to_owned())
}

fn archive(entries: &[(&str, &str)]) -> Vec<u8> {
  let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));

  for (name, text) in entries {
    zip.start_file(*name, SimpleFileOptions::default()).unwrap();
    zip.write_all(text.as_bytes()).unwrap();
  }

  zip.finish().unwrap().into_inner()
}

const PUBLIC: &str = "https://github.com/one/open.git";

// "a repository that is private, unknown, refused, rate limited, elsewhere or unreached sends nothing"
#[tokio::test]
async fn only_a_repository_confirmed_public_is_sent() {
  async fn repository(Path(name): Path<String>) -> axum::response::Response {
    let found = |private: Value| json!({"full_name": format!("one/{name}"), "private": private});

    match name.as_str() {
      "open" => axum::Json(found(json!(false))).into_response(),
      "closed" => axum::Json(found(json!(true))).into_response(),
      "unsaid" => axum::Json(found(Value::Null)).into_response(),
      "moved" => axum::Json(json!({"full_name": "two/moved", "private": false})).into_response(),
      "forbidden" => StatusCode::FORBIDDEN.into_response(),
      "limited" => StatusCode::TOO_MANY_REQUESTS.into_response(),
      _ => StatusCode::NOT_FOUND.into_response(),
    }
  }

  let api = served(Router::new().route("/repos/one/{name}", get(repository))).await;
  let github = github(&api);
  let asked = async |remote: &str| github.all_public(&[PUBLIC, remote]).await;

  // Put together here, since each reads as a mail address.
  let scp = format!("git@{}", "github.com:one/open");
  let signed = format!("https://x:y@{}", "github.com/one/open");

  assert_eq!(asked(&scp).await.unwrap().len(), 2);

  for name in ["closed", "unsaid", "moved", "absent"] {
    let remote = format!("https://github.com/one/{name}");

    assert_eq!(asked(&remote).await, Err(Fault::NotPublic(format!("one/{name}"))));
  }

  assert!(matches!(asked("/srv/local.git").await, Err(Fault::NotPublic(_))));
  assert_eq!(asked("https://github.com/one/forbidden").await, Err(Fault::Refused(403)));
  assert_eq!(asked("https://github.com/one/limited").await, Err(Fault::Refused(429)));
  assert!(matches!(
    self::github("http://127.0.0.1:1").all_public(&[PUBLIC]).await,
    Err(Fault::Unreached(_))
  ));
  assert_eq!(Slug::of(&signed).unwrap().url(), PUBLIC);
}

// "a run is this push's alone: its commit, event, branch, workflow and repository"
#[tokio::test]
async fn a_run_is_taken_only_where_all_of_it_is_the_push_s_and_read_again_by_its_tag() {
  let asked = Arc::new(AtomicUsize::new(0));
  let counted = Arc::clone(&asked);
  let run = |id: u64, branch: &str, from: &str| {
    json!({"id": id, "status": "queued", "conclusion": null, "html_url": "u", "head_sha": "abc",
      "head_branch": branch, "head_repository": {"full_name": from}, "event": "push",
      "path": ".github/workflows/bench.yml"})
  };
  let listed = json!({"workflow_runs":
    [run(1, "main", "one/open"), run(2, "bmo-bench", "two/open"), run(3, "bmo-bench", "one/open")]});
  let api = served(Router::new().route(
    "/repos/one/open/actions/runs",
    get(move |headers: HeaderMap| async move {
      counted.fetch_add(1, Ordering::SeqCst);

      if headers.contains_key(header::IF_NONE_MATCH) {
        StatusCode::NOT_MODIFIED.into_response()
      } else {
        ([(header::ETAG, "\"first\"")], axum::Json(listed)).into_response()
      }
    }),
  ))
  .await;
  let github = github(&api);
  let slug = Slug::of(PUBLIC).unwrap();

  for _ in 0..2 {
    let found = github.run_of(&slug, "abc", "bmo-bench", ".github/workflows/bench.yml").await;

    assert_eq!(found.unwrap().unwrap().id, 3);
  }

  assert_eq!(asked.load(Ordering::SeqCst), 2);
}

// "an artifact that came only in part, or lacks a file, is no result"
#[tokio::test]
async fn an_artifact_is_a_result_only_whole() {
  async fn artifact(Path(id): Path<u64>) -> Vec<u8> {
    let result = json!({"ran": true, "code": 3, "why": null, "share": "1/2", "commits": [],
      "testbed": "t", "tools": [], "prepare_seconds": 1.0, "run_seconds": 2.0, "lowest_free_bytes": 4})
    .to_string();
    let whole = archive(&[("result.json", &result), ("output.log", "said\n")]);

    match id {
      1 => whole,
      2 => whole[..whole.len() / 2].to_vec(),
      _ => archive(&[("result.json", &result)]),
    }
  }

  let api = served(
    Router::new()
      .route("/repos/one/open/actions/artifacts/{id}/zip", get(artifact))
      .route("/repos/one/open/actions/artifacts/{id}", delete(|| async { StatusCode::NO_CONTENT }))
      .route("/repos/one/open/actions/runs/{id}/cancel", post(|| async { StatusCode::CONFLICT }))
      .route(
        "/repos/one/open/actions/runs/{id}/jobs",
        get(|| async { axum::Json(json!({"total_count": 2, "jobs": []})) }),
      ),
  )
  .await;
  let github = github(&api);
  let slug = Slug::of(PUBLIC).unwrap();
  let (result, output, _) = github.result(&slug, 1).await.unwrap();

  assert_eq!((result.code, output.as_str()), (Some(3), "said\n"));

  for id in [2, 3] {
    assert!(matches!(github.result(&slug, id).await, Err(Fault::Unwhole(_))), "{id}");
  }

  assert!(matches!(github.jobs(&slug, 9).await, Err(Fault::Unwhole(_))));
  assert_eq!(github.remove_artifact(&slug, 1).await, Ok(()));
  assert_eq!(github.cancel(&slug, 9).await, Ok(()));
}

// "a job's log is read from where GitHub sends the asker on, which is never handed the token"
#[tokio::test]
async fn a_job_s_log_is_read_from_another_address_that_gets_no_token() {
  let elsewhere = served(Router::new().route(
    "/log",
    get(|headers: HeaderMap| async move {
      if headers.contains_key(header::AUTHORIZATION) {
        "token handed on"
      } else {
        "said there\n"
      }
    }),
  ))
  .await;
  let to = format!("{elsewhere}/log");
  let api = served(Router::new().route(
    "/repos/one/open/actions/jobs/5/logs",
    get(move || async move { (StatusCode::FOUND, [(header::LOCATION, to)]) }),
  ))
  .await;
  let slug = Slug::of(PUBLIC).unwrap();

  assert_eq!(github(&api).job_log(&slug, 5).await, Ok("said there\n".to_owned()));
}

#[tokio::test]
async fn only_the_least_used_runner_caches_past_the_repository_s_room_are_removed() {
  let cache = |id: u64, branch: &str, key: &str, gigabytes: u64| {
    json!({"id": id, "ref": format!("refs/heads/{branch}"), "key": key,
      "size_in_bytes": gigabytes * 1_000_000_000})
  };
  // As GitHub lists them, the most recently used first.
  let listed = json!({"actions_caches": [
    cache(1, "bmo-bench", "runner-a", 3),
    cache(2, "bmo-bench", "bun-a", 9),
    cache(3, "main", "runner-b", 9),
    cache(4, "bmo-bench", "runner-c", 2),
    cache(5, "bmo-bench", "runner-d", 1),
    cache(6, "bmo-bench", "runner-e", 1),
  ]});
  let removed = Arc::new(std::sync::Mutex::new(Vec::new()));
  let told = Arc::clone(&removed);
  let api = served(
    Router::new()
      .route("/repos/one/open/actions/caches", get(|| async { axum::Json(listed) }))
      .route(
        "/repos/one/open/actions/caches/{id}",
        delete(move |Path(id): Path<u64>| async move {
          told.lock().unwrap().push(id);
          StatusCode::NO_CONTENT
        }),
      ),
  )
  .await;

  trimmed(&github(&api), &Slug::of(PUBLIC).unwrap()).await.unwrap();

  assert_eq!(*removed.lock().unwrap(), [5, 6]);
}
