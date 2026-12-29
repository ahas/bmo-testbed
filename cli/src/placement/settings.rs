//! The placed machines as the settings name them, and the state their placement is in.

use std::path::Path;

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::prune::PRUNE;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::{Bench, BenchFor};

/// One placed machine as the settings name it (docs/boundary.md, 「The placed machine」): the top-level keys of
/// `<data root>/env/placement.toml`, or one of its `[[machines]]` tables.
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
  /// The seconds a run waits here before it looks at this machine, and no run is sent here before it stands
  /// here; the lanes policy's wait, and a machine sent to first, where none is named.
  #[serde(default)]
  pub after_seconds: Option<u64>,
  /// Whether a `[[machines]]` table named it, which its state files here are told apart by.
  #[serde(skip)]
  pub listed: bool,
}

/// The settings file: the machines it places, in the order it writes them, and how a run chooses among them.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementSettings {
  /// The top-level keys, which are the first machine where they name a `destination`, and what this machine's
  /// own benches read.
  pub own: MachineSettings,
  /// Every machine placed; none where placement is paused.
  pub machines: Vec<MachineSettings>,
  /// The machines a run that can be placed goes to, first choice first, by name; every machine, then this one,
  /// where none is named (docs/boundary.md, 「Placement」).
  order: Option<Vec<String>>,
  /// The machines a change check over several checkouts goes to, first choice first, by name; every placed
  /// machine where none is named (docs/boundary.md, 「Placement」).
  combined_order: Option<Vec<String>>,
  /// How a run chooses among the machines of its order: `order`, the first that takes it, where none is named;
  /// or `even`, the one whose lane stands least full, so the machines share the runs (docs/boundary.md,
  /// 「Placement」).
  balance: Option<String>,
}

/// A machine of the placement order: this one, or a placed machine by its place among the settings' machines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ordered {
  Here,
  Placed(usize),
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
    match PlacementSettings::read(data_root) {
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

impl PlacementSettings {
  /// The settings under a data root: none where no file stands there, the reason where one does not read.
  pub fn read(data_root: &Path) -> Option<Result<Self, String>> {
    let file = data_root.join("env").join(PLACEMENT_SETTINGS);
    let text = std::fs::read_to_string(&file).ok()?;

    Some(Self::parsed(&text).map_err(|why| {
      fill_marks(&LANES.placed.unsettled, &[("file", &file.to_string_lossy()), ("why", &why)])
    }))
  }

  // The file's text read; why it does not read where it does not.
  fn parsed(text: &str) -> Result<Self, String> {
    let words = &LANES.placed;
    // The keys of the whole file are taken out first: what is left is one machine's, which denies any other.
    let mut table: toml::Table = toml::from_str(text).map_err(|why| why.to_string())?;
    let listed: Vec<toml::Table> = taken(&mut table, "machines")?.unwrap_or_default();
    let order = taken(&mut table, "order")?;
    let combined_order = taken(&mut table, "combined_order")?;
    let balance = taken(&mut table, "balance")?;
    let own: MachineSettings = read_as(toml::Value::Table(table))?;
    let mut machines = Vec::with_capacity(listed.len() + 1);

    if own.destination.is_some() {
      machines.push(own.clone());
    }

    for table in listed {
      let machine: MachineSettings = read_as(toml::Value::Table(table))?;

      if machine.destination.is_none() {
        return Err(words.machine_unreachable.clone());
      }

      machines.push(MachineSettings {
        listed: true,
        ..machine
      });
    }

    for machine in machines.iter().chain([&own]) {
      if machine.disk_free_gigabytes.is_some_and(|floor| !floor.is_finite() || floor < 0.0) {
        return Err(words.negative_floor.clone());
      }
    }

    for (at, machine) in machines.iter().enumerate() {
      let name = machine.label();

      if name == words.here {
        return Err(fill_marks(&words.machine_here, &[("here", &words.here)]));
      }

      if machines[..at].iter().any(|other| other.label() == name) {
        return Err(fill_marks(&words.machine_twice, &[("name", name)]));
      }
    }

    let settings = Self {
      own,
      machines,
      order,
      combined_order,
      balance,
    };

    settings.order()?;
    settings.combined_order()?;

    Ok(settings)
  }

  /// Whether a run chooses the least full machine of its order rather than the first that takes it.
  pub fn even(&self) -> bool {
    self.balance.as_deref().map(str::trim) == Some("even")
  }

  /// The placement order, first choice first: the machines the settings' `order` names, each by its label or
  /// this machine's name, or every placed machine then this one where it names none. Why it does not read where
  /// it is empty, names a machine twice or names one that is neither.
  pub fn order(&self) -> Result<Vec<Ordered>, String> {
    match &self.order {
      Some(names) => self.ordered(names),
      None => Ok(self.every_machine().chain([Ordered::Here]).collect()),
    }
  }

  /// The order a change check over several checkouts walks, first choice first: the machines the settings'
  /// `combined_order` names, read as `order` is, or every placed machine where it names none, so the set never
  /// falls to this machine.
  pub fn combined_order(&self) -> Result<Vec<Ordered>, String> {
    match &self.combined_order {
      Some(names) => self.ordered(names),
      None if self.paused() => Ok(vec![Ordered::Here]),
      None => Ok(self.every_machine().collect()),
    }
  }

  /// Whether `order` names this machine and a placed one both, the case work waits on the two at once in.
  pub fn names_both(order: &[Ordered]) -> bool {
    order.contains(&Ordered::Here) && order.iter().any(|ordered| matches!(ordered, Ordered::Placed(_)))
  }

  /// Whether a change check over several checkouts runs here with each heavy step waiting on this machine and a
  /// placed one: both orders name both.
  pub fn set_steps_move(&self) -> bool {
    self.combined_order().is_ok_and(|order| Self::names_both(&order))
      && self.order().is_ok_and(|order| Self::names_both(&order))
  }

  /// Whether placement is paused: the settings name no machine, so every run runs here, the rest of the file
  /// read all the same (docs/boundary.md, 「The placed machine」).
  pub fn paused(&self) -> bool {
    self.machines.is_empty()
  }

  fn every_machine(&self) -> impl Iterator<Item = Ordered> {
    (0..self.machines.len()).map(Ordered::Placed)
  }

  // The machines named, each by a placed machine's label or this machine's name; why the names do not read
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
      } else if let Some(at) = self.machines.iter().position(|machine| machine.label() == name) {
        Ordered::Placed(at)
      } else {
        let labels = self.machines.iter().map(MachineSettings::label).collect::<Vec<_>>().join(", ");

        return Err(fill_marks(
          &words.order_unknown,
          &[("name", name), ("machine", &labels), ("here", &words.here)],
        ));
      };

      if order.contains(&ordered) {
        return Err(fill_marks(&words.order_twice, &[("name", name)]));
      }

      order.push(ordered);
    }

    Ok(order)
  }
}

// A key of the whole file taken out of its table and read; none where it is not written.
fn taken<T: DeserializeOwned>(table: &mut toml::Table, key: &str) -> Result<Option<T>, String> {
  table
    .remove(key)
    .map(|value| read_as(value).map_err(|why| format!("{key}: {why}")))
    .transpose()
}

fn read_as<T: DeserializeOwned>(value: toml::Value) -> Result<T, String> {
  value.try_into().map_err(|why: toml::de::Error| why.to_string())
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

  /// The machine as this machine's `ssh` reaches it; empty for this machine's own benches, which name none.
  pub fn destination(&self) -> &str {
    self.destination.as_deref().unwrap_or_default()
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
