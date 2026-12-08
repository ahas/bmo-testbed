//! `supervise` (docs/supervise.md): the supervisor served in the foreground, its units' states read, the lines
//! that put a command under it, and its stop.

use bmo_testbed_core::policy::supervise::SUPERVISE;
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_supervise::control::{Request, ask_blocking};
use bmo_testbed_supervise::manager::with_stand_ins;
use bmo_testbed_supervise::places::Places;
use bmo_testbed_supervise::serve::{RUNTIME_VARIABLE, Refused, serve};
use bmo_testbed_supervise::unit::Specifiers;

use crate::words::SuperviseWord;

pub fn supervise(word: SuperviseWord) -> u8 {
  match word {
    SuperviseWord::Serve {
      data_root: given,
      anyway,
    } => {
      let places = match Places::of_this_process(&given.unwrap_or_else(data_root)) {
        Ok(places) => places,
        Err(why) => {
          eprintln!("{why}");
          return 1;
        }
      };
      let binary = bmo_testbed_suite::own_binary::running_testbed();
      let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(why) => {
          eprintln!("{why}");
          return 1;
        }
      };
      let specifiers = match Specifiers::of_this_process() {
        Ok(specifiers) => specifiers,
        Err(why) => {
          eprintln!("{why}");
          return 1;
        }
      };
      let served = runtime.block_on(serve(places, specifiers, &binary, anyway, None, &|line| {
        eprintln!("{line}");
      }));

      match served {
        Ok(()) => 0,
        Err(refused @ (Refused::SystemdStands | Refused::Held(_))) => {
          eprintln!("{}", refused.said());
          REFUSED_EXIT_CODE
        }
        Err(refused) => {
          eprintln!("{}", refused.said());
          1
        }
      }
    }
    SuperviseWord::Status {
      json,
      data_root: given,
    } => {
      let socket = Places::socket_under(&given.unwrap_or_else(data_root));
      let answer = match ask_blocking(&socket, &Request::Show { units: Vec::new() }) {
        Ok(answer) => answer,
        Err(why) => {
          eprintln!("{why}");
          return 1;
        }
      };

      if json {
        println!("{}", serde_json::json!({ "units": answer.states }));
      } else {
        for state in &answer.states {
          println!(
            "{} {}/{} pid {} restarts {} health {}",
            state.id,
            state.active_state,
            state.sub_state,
            state.main_pid,
            state.n_restarts,
            serde_json::to_value(state.health)
              .ok()
              .and_then(|value| value.as_str().map(str::to_owned))
              .unwrap_or_default()
          );
        }
      }

      0
    }
    SuperviseWord::Env { data_root: given } => {
      let root = given.unwrap_or_else(data_root);
      let folder = Places::folder_under(&root);
      let path = std::env::var("PATH").unwrap_or_default();
      let runtime = match Places::runtime_in(&folder, &Specifiers::runtime_of_this_process()) {
        Ok(runtime) => runtime,
        Err(why) => {
          eprintln!("{why}");
          return 1;
        }
      };

      println!("PATH={}", with_stand_ins(&Places::stand_ins_in(&folder), &path));
      println!("{}={}", SUPERVISE.places.variable, Places::socket_under(&root).display());
      println!("{RUNTIME_VARIABLE}={}", runtime.display());
      0
    }
    SuperviseWord::StopAll { data_root: given } => {
      eprintln!("{}", SUPERVISE.said.stopping);

      match ask_blocking(&Places::socket_under(&given.unwrap_or_else(data_root)), &Request::Shutdown) {
        Ok(answer) => {
          eprintln!("{}", answer.out);
          0
        }
        Err(why) => {
          eprintln!("{why}");
          1
        }
      }
    }
  }
}
