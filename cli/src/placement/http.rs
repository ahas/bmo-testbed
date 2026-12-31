//! The placement endpoint asked over HTTP: the ask, its answer and the run's event stream.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use bmo_testbed_core::call_runs;
use bmo_testbed_core::placement::{PlaceAsk, PlacedRun, Placement};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::turn::{Lane, stands_at_front, stands_next};
use futures_util::StreamExt as _;
use serde::Serialize;
use sse_stream::SseStream;

use super::connection::{LetGo, connect_pauses};
use super::{
  Answer, BenchSource, Ended, OUTPUT_EVENT, RESULT_EVENT, dropped, git, kept_outside_copy,
  place_in_checkout, reachable_remote, ready_bench, says_begun, says_turn_came, standing,
};

/// The placement endpoint asked over HTTP.
pub struct HttpPlacement {
  pub endpoint: String,
}

// What a run posts to the endpoint.
#[derive(Serialize)]
struct Asked<'a> {
  checkout: String,
  remote: String,
  commit: String,
  command: &'a [String],
  directory: String,
  lane: Lane,
  front: bool,
  next: bool,
}

impl HttpPlacement {
  // The endpoint's answer to the run, or why there is none that reads.
  async fn asked(&self, client: &reqwest::Client, asked: &Asked<'_>) -> Result<Answer, String> {
    let answered = client
      .post(&self.endpoint)
      .json(asked)
      .send()
      .await
      .and_then(reqwest::Response::error_for_status)
      .map_err(|why| why.to_string())?;

    answered.json::<Answer>().await.map_err(|why| why.to_string())
  }

  // The run read off its stream: its output to standard error, its result line to standard output.
  async fn streamed(
    client: &reqwest::Client,
    machine: &str,
    run: &str,
    placed: &PlacedRun<'_>,
    heard: &AtomicU64,
  ) -> u8 {
    let said = &LANES.placed;
    let opened = client.get(run).send().await.and_then(reqwest::Response::error_for_status);
    let response = match opened {
      Ok(response) => response,
      Err(why) => return dropped(machine, &fill_marks(&said.unread, &[("why", &why.to_string())])),
    };
    let mut events = std::pin::pin!(SseStream::from_bytes_stream(response.bytes_stream()));

    while let Some(event) = events.next().await {
      let Ok(event) = event else { break };
      let data = event.data.unwrap_or_default();

      heard.fetch_add(1, Ordering::Relaxed);

      match event.event.as_deref() {
        Some(OUTPUT_EVENT) if says_turn_came(data.as_bytes()) => placed.turn_came(),
        // The run there is not followed over this road, and its path is none of this machine's.
        Some(OUTPUT_EVENT) if says_begun(data.as_bytes()).is_some() => {}
        Some(OUTPUT_EVENT) => eprintln!("{data}"),
        Some(RESULT_EVENT) => match serde_json::from_str::<Ended>(&data) {
          Ok(ended) => {
            println!("{}", ended.line);
            return u8::try_from(ended.code).unwrap_or(1);
          }
          Err(why) => return dropped(machine, &fill_marks(&said.unread, &[("why", &why.to_string())])),
        },
        _ => {}
      }
    }

    dropped(machine, &said.no_result)
  }

  pub(super) async fn placed(&self, ask: &PlaceAsk<'_>, heard: &AtomicU64) -> Option<u8> {
    let found = git(&ask.cwd, &["rev-parse", "--show-toplevel"]);
    let checkout = if found.is_empty() { ask.cwd.clone() } else { PathBuf::from(found) };
    let remote = reachable_remote(&checkout);
    let asked = Asked {
      checkout: checkout.to_string_lossy().into_owned(),
      remote: remote.clone(),
      commit: git(&checkout, &["rev-parse", "HEAD"]),
      command: ask.command,
      directory: place_in_checkout(&ask.cwd),
      lane: ask.lane,
      front: stands_at_front(ask.env),
      next: stands_next(ask.env),
    };
    // The endpoint is named by the deployment: a loopback one is reached by its socket where one
    // answers beside its port on this machine, an endpoint elsewhere by the address itself.
    let client = bmo_app_transport::client(&self.endpoint).unwrap_or_default();
    let local = |why: &str| {
      eprintln!("{}", fill_marks(&LANES.placed.local, &[("endpoint", &self.endpoint), ("why", why)]));
      None
    };

    // The endpoint may start the run on being asked.
    call_runs::started(ask.env);

    match self.asked(&client, &asked).await {
      Ok(Answer::Local) => None,
      Ok(Answer::Remote {
        machine,
        bench,
        run,
      }) => {
        let placed = PlacedRun::stand(ask, &checkout, &machine);
        let pauses = connect_pauses();
        let source = BenchSource {
          checkout: &checkout,
          remote: &remote,
          commit: &asked.commit,
          open_files: true,
          trees: Vec::new(),
          laid: Vec::new(),
          pauses: &pauses,
          let_go: &LetGo::default(),
        };

        if let Err(said) = ready_bench(&bench, &source) {
          return Some(dropped(&machine, &said));
        }

        eprintln!(
          "{}",
          fill_marks(&LANES.placed.running, &[("machine", &machine), ("bench", &bench.path)])
        );

        // The run's address is the endpoint's answer, so its client is built from it.
        let following = bmo_app_transport::client(&run).unwrap_or_default();

        Some(Self::streamed(&following, &machine, &run, &placed, heard).await)
      }
      Err(why) => local(&why),
    }
  }
}

impl Placement for HttpPlacement {
  fn stays(&self, line: &str) -> Option<String> {
    Some(line.to_owned())
  }

  fn place(&self, ask: &PlaceAsk<'_>) -> Option<u8> {
    if kept_outside_copy(ask) {
      return None;
    }

    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
    let heard = AtomicU64::new(0);

    // The endpoint names the machine only once it answers, so the line names the endpoint.
    standing(&self.endpoint, &heard, &|| true, || runtime.block_on(self.placed(ask, &heard)))
  }
}
