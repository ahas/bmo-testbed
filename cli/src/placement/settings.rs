//! The placed machine as the settings name it, and the state its placement is in.

use std::path::Path;

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::prune::PRUNE;
use serde::{Deserialize, Serialize};

use super::{Bench, BenchFor};

/// The placed machine the settings name (docs/boundary.md, 「The placed machine」), read from
/// `<data root>/env/placement.toml`.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MachineSettings {
  /// The machine as this machine's `ssh` reaches it; none where placement is paused (docs/boundary.md, 「The
  /// placed machine」).
  #[serde(default)]
  pub destination: Option<String>,
  #[serde(default)]
  pub machine: Option<String>,
  #[serde(default = "MachineSettings::bench")]
  pub bench: String,
  /// The deployments' bench root there, apart from the runs' (docs/boundary.md, 「A deployment's bench stands
  /// apart」).
  #[serde(default = "MachineSettings::deploy_bench")]
  pub deploy_bench: String,
  /// The root of the benches a close's check runs in, there and on this machine (docs/boundary.md, 「The
  /// close's benches」).
  #[serde(default = "MachineSettings::close_bench")]
  pub close_bench: String,
  /// The root there of the trees a consumer check is built from (docs/boundary.md, 「`dependents`」).
  #[serde(default = "MachineSettings::consumer_bench")]
  pub consumer_bench: String,
  #[serde(default = "Bench::ssh")]
  pub ssh: Vec<String>,
  #[serde(default = "MachineSettings::testbed")]
  pub testbed: String,
  #[serde(default = "MachineSettings::cargo_target")]
  pub cargo_target: String,
  /// The free space in gigabytes below which a disk there sends `placed-disk-low`; the prune policy's where
  /// none is named.
  #[serde(default)]
  pub disk_free_gigabytes: Option<f64>,
  /// The paths there whose disks' free space is read beside the build directory's.
  #[serde(default)]
  pub disk_paths: Vec<String>,
  /// The machines a run that can be placed goes to, first choice first, by name; the placed machine, then this
  /// one, where none is named (docs/boundary.md, 「Placement」).
  #[serde(default)]
  pub order: Option<Vec<String>>,
  /// The machines a change check over several checkouts goes to, first choice first, by name; the placed
  /// machine alone where none is named (docs/boundary.md, 「Placement」).
  #[serde(default)]
  pub combined_order: Option<Vec<String>>,
  /// How a run chooses among the machines of its order: `order`, the first that takes it, where none is named;
  /// or `even`, the one whose lane stands least full, so the machines share the runs (docs/boundary.md,
  /// 「Placement」).
  #[serde(default)]
  pub balance: Option<String>,
}

/// A machine of the placement order: this one, or the placed machine the settings name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ordered {
  Here,
  Placed,
}

/// The filesystem holding a disk path of the placed machine: its source, which for a WSL drive mount is the
/// drive itself, and its free space in bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FarDisk {
  pub source: String,
  pub free_bytes: u64,
}

// `findmnt`'s JSON answer for one target: the filesystems holding it, the deepest mount first.
#[derive(Deserialize)]
pub(super) struct Mounts {
  pub(super) filesystems: Vec<Mount>,
}

#[derive(Deserialize)]
pub(super) struct Mount {
  source: String,
  avail: MountBytes,
}

// A size in `findmnt`'s JSON: a number, or a string of digits where its version writes every column as text.
#[derive(Deserialize)]
#[serde(untagged)]
enum MountBytes {
  Number(u64),
  Text(String),
}

impl Mount {
  pub(super) fn disk(self) -> Option<FarDisk> {
    let free_bytes = match self.avail {
      MountBytes::Number(bytes) => bytes,
      MountBytes::Text(text) => text.parse().ok()?,
    };

    Some(FarDisk {
      source: self.source,
      free_bytes,
    })
  }
}

/// Where the placed machine keeps the user units laid on it, under its home.
pub const FAR_UNIT_DIR: &str = "~/.config/systemd/user";

/// The settings file's name under the data root's `env/`.
pub const PLACEMENT_SETTINGS: &str = "placement.toml";

/// How the placement settings under a data root stand, as `status` names them (docs/boundary.md, 「`status`」).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementState {
  /// They name a placed machine.
  Placed,
  /// They name no destination, so every run runs here.
  Paused,
  /// No settings file stands.
  None,
  /// The file does not read.
  Unread,
}

impl PlacementState {
  /// How the settings under a data root stand now.
  pub fn of(data_root: &Path) -> Self {
    match MachineSettings::read(data_root) {
      None => Self::None,
      Some(Err(_)) => Self::Unread,
      Some(Ok(settings)) if settings.paused() => Self::Paused,
      Some(Ok(_)) => Self::Placed,
    }
  }

  /// The word `status --json` answers it by.
  pub fn word(self) -> &'static str {
    match self {
      Self::Placed => "placed",
      Self::Paused => "paused",
      Self::None => "none",
      Self::Unread => "unread",
    }
  }

  /// The line `status` says of it, where it says one: placement paused, naming the settings file.
  pub fn line(self, data_root: &Path) -> Option<String> {
    let file = data_root.join("env").join(PLACEMENT_SETTINGS);

    (self == Self::Paused).then(|| fill_marks(&LANES.placed.paused, &[("file", &file.to_string_lossy())]))
  }
}

impl MachineSettings {
  pub(super) fn bench() -> String {
    "~/.local/share/bmo/bench".to_owned()
  }

  pub(super) fn deploy_bench() -> String {
    "~/.local/share/bmo/deploy-bench".to_owned()
  }

  fn close_bench() -> String {
    "~/.local/share/bmo/close-bench".to_owned()
  }

  fn consumer_bench() -> String {
    "~/.local/share/bmo/consumer-bench".to_owned()
  }

  pub(super) fn testbed() -> String {
    "~/.local/share/bmo-testbed/deploy/bin/bmo-testbed".to_owned()
  }

  pub(super) fn cargo_target() -> String {
    "~/.local/share/bmo/cargo-target".to_owned()
  }

  /// Whether a run chooses the least full machine of its order rather than the first that takes it.
  pub fn even(&self) -> bool {
    self.balance.as_deref().map(str::trim) == Some("even")
  }

  /// The settings under a data root: none where no file stands there, the reason where one does not read.
  pub fn read(data_root: &Path) -> Option<Result<Self, String>> {
    let file = data_root.join("env").join(PLACEMENT_SETTINGS);
    let text = std::fs::read_to_string(&file).ok()?;

    let unsettled =
      |why: &str| fill_marks(&LANES.placed.unsettled, &[("file", &file.to_string_lossy()), ("why", why)]);

    Some(
      toml::from_str::<Self>(&text)
        .map_err(|why| unsettled(&why.to_string()))
        .and_then(|settings| match settings.disk_free_gigabytes {
          Some(floor) if !floor.is_finite() || floor < 0.0 => Err(unsettled(&LANES.placed.negative_floor)),
          _ => Ok(settings),
        })
        .and_then(|settings| match settings.order().and(settings.combined_order()) {
          Ok(_) => Ok(settings),
          Err(why) => Err(unsettled(&why)),
        }),
    )
  }

  /// The placement order, first choice first: the machines the settings' `order` names, each by the placed
  /// machine's label or this machine's name, or the placed machine then this one where it names none. Why it
  /// does not read where it is empty, names a machine twice or names one that is neither.
  pub fn order(&self) -> Result<Vec<Ordered>, String> {
    match &self.order {
      Some(names) => self.ordered(names),
      None if self.paused() => Ok(vec![Ordered::Here]),
      None => Ok(vec![Ordered::Placed, Ordered::Here]),
    }
  }

  /// The order a change check over several checkouts walks, first choice first: the machines the settings'
  /// `combined_order` names, read as `order` is, or the placed machine alone where it names none, so the set
  /// never falls to this machine.
  pub fn combined_order(&self) -> Result<Vec<Ordered>, String> {
    match &self.combined_order {
      Some(names) => self.ordered(names),
      None if self.paused() => Ok(vec![Ordered::Here]),
      None => Ok(vec![Ordered::Placed]),
    }
  }

  /// Whether `order` names this machine and the placed one both, the case work waits on the two at once in.
  pub fn names_both(order: Result<Vec<Ordered>, String>) -> bool {
    order.is_ok_and(|order| order.contains(&Ordered::Here) && order.contains(&Ordered::Placed))
  }

  /// Whether a change check over several checkouts runs here with each heavy step waiting on both machines:
  /// both orders name both.
  pub fn set_steps_move(&self) -> bool {
    Self::names_both(self.combined_order()) && Self::names_both(self.order())
  }

  /// Whether placement is paused: the settings name no `destination`, so no machine is placed and every run
  /// runs here, the rest of the file read all the same (docs/boundary.md, 「The placed machine」).
  pub fn paused(&self) -> bool {
    self.destination.is_none()
  }

  /// The machine as this machine's `ssh` reaches it, empty where placement is paused; a placement is made only
  /// of settings that name one.
  pub fn destination(&self) -> &str {
    self.destination.as_deref().unwrap_or_default()
  }

  // The machines named, each by the placed machine's label or this machine's name; why the names do not read
  // where they are none, name a machine twice or name one that is neither.
  fn ordered(&self, names: &[String]) -> Result<Vec<Ordered>, String> {
    let words = &LANES.placed;

    if names.is_empty() {
      return Err(words.order_empty.clone());
    }

    let mut order = Vec::with_capacity(names.len());

    for name in names {
      let ordered = if *name == words.here {
        Ordered::Here
      } else if self.paused() {
        return Err(fill_marks(&words.order_paused, &[("name", name), ("here", &words.here)]));
      } else if name == self.label() {
        Ordered::Placed
      } else {
        return Err(fill_marks(
          &words.order_unknown,
          &[("name", name), ("machine", self.label()), ("here", &words.here)],
        ));
      };

      if order.contains(&ordered) {
        return Err(fill_marks(&words.order_twice, &[("name", name)]));
      }

      order.push(ordered);
    }

    Ok(order)
  }

  /// The free space below which a disk there sends `placed-disk-low`, in bytes.
  pub fn disk_floor_bytes(&self) -> u64 {
    let gigabytes = self.disk_free_gigabytes.unwrap_or(PRUNE.placed_disk_free_gigabytes);

    (gigabytes * 1e9) as u64
  }

  /// The paths there whose disks' free space is read: the build directory's, then each the settings name,
  /// once each.
  pub fn disk_paths(&self) -> Vec<String> {
    let mut paths = vec![self.cargo_target.clone()];

    for path in &self.disk_paths {
      if !paths.contains(path) {
        paths.push(path.clone());
      }
    }

    paths
  }

  /// The label the lines name the machine by.
  pub fn label(&self) -> &str {
    self.machine.as_deref().unwrap_or_else(|| self.destination())
  }

  /// Where a tree of this machine stands under the root of a bench made ready for `purpose`: at its path
  /// under this machine's home, or at its whole path where it stands outside it.
  pub fn place_of(&self, purpose: BenchFor<'_>, tree: &Path, home: &Path) -> String {
    let relative = tree.strip_prefix(home).unwrap_or(tree);

    format!("{}/{}", purpose.root(self), relative.to_string_lossy().trim_start_matches('/'))
  }

  pub(super) fn as_bench(&self, path: String) -> Bench {
    Bench {
      destination: self.destination().to_owned(),
      path,
      ssh: self.ssh.clone(),
    }
  }
}
