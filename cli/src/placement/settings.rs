//! The placed machines as the settings name them, and the state their placement is in.

use std::path::Path;

use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::lanes::LANES;
use bmo_testbed_core::policy::prune::PRUNE;
use bmo_testbed_core::policy::runners::RUNNERS;
use bmo_testbed_core::turn::PlaceReason;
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

/// GitHub Actions' runners as the settings' `[runners]` table names them (docs/boundary.md, 「The placed
/// machine」); no table, no runners.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RunnerSettings {
  /// The most runner jobs standing at once.
  #[serde(default = "RunnerSettings::concurrent")]
  pub concurrent: u64,
  /// The seconds a run waits for a seat before it is sent to the runners as well.
  #[serde(default = "RunnerSettings::after_seconds")]
  pub after_seconds: u64,
  /// A file of names, one to a line, none of which may be pushed.
  #[serde(default)]
  pub names_file: Option<String>,
  /// The file holding the GitHub token; what `gh auth token` answers where none is named.
  #[serde(default)]
  pub token_file: Option<String>,
}

impl RunnerSettings {
  fn concurrent() -> u64 {
    RUNNERS.send.concurrent
  }

  fn after_seconds() -> u64 {
    RUNNERS.send.after_seconds
  }
}

/// The settings file: the machines it places, in the order it writes them, and how a run chooses among them.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementSettings {
  /// The top-level keys, which are the first machine where they name a `destination`, and what this machine's
  /// own benches read.
  pub own: MachineSettings,
  /// Every machine placed; none where placement is paused.
  pub machines: Vec<MachineSettings>,
  /// The runners, where the file holds their table.
  pub runners: Option<RunnerSettings>,
  /// The machines a run that can be placed goes to, first choice first, by name; every machine, then this one,
  /// then the runners where their table stands, where none is named (docs/boundary.md, 「Placement」).
  order: Option<Vec<String>>,
  /// The machines a change check over several checkouts goes to, first choice first, by name; every placed
  /// machine where none is named (docs/boundary.md, 「Placement」).
  combined_order: Option<Vec<String>>,
  /// How a run chooses among the machines of its order (docs/boundary.md, 「Placement」).
  balance: Balance,
  /// What a run does where no place off this machine takes it and the order leaves this machine out.
  last_resort: LastResort,
}

/// What a run does where no place off this machine takes it and the order leaves this machine out
/// (docs/boundary.md, 「Placement」).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LastResort {
  /// It runs on this machine.
  #[default]
  Local,
  /// It waits for a place off this machine.
  Wait,
}

impl LastResort {
  // Whether a place that took no run for `why` is still one a run waits for: for this machine as the last resort
  // one that only has no room now, and for waiting every one that may take it yet.
  pub(super) fn waits_for(self, why: &PlaceReason) -> bool {
    match self {
      Self::Local => matches!(why, PlaceReason::Full | PlaceReason::Loaded),
      Self::Wait => !matches!(why, PlaceReason::Lacking { .. } | PlaceReason::Unsendable { .. }),
    }
  }
}

/// How a run chooses among the places of its order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Balance {
  /// The one it is expected to end on first, and the least full one where nothing says how long it takes.
  #[default]
  Soonest,
  /// The one whose lane stands least full, so the machines share the runs.
  Even,
  /// The first that takes it.
  Order,
}

/// A place of the placement order: this machine, a placed machine by its place among the settings' machines,
/// or GitHub Actions' runners, whose place in it `around_runners` reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ordered {
  Here,
  Placed(usize),
  Runners,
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
    let balance = taken(&mut table, "balance")?.unwrap_or_default();
    let runners: Option<RunnerSettings> = taken(&mut table, "runners")?;
    let last_resort = taken(&mut table, "last_resort")?.unwrap_or_default();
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

      if runners.is_some() && name == words.runners {
        return Err(fill_marks(&words.machine_runners, &[("runners", &words.runners)]));
      }

      if machines[..at].iter().any(|other| other.label() == name) {
        return Err(fill_marks(&words.machine_twice, &[("name", name)]));
      }
    }

    if runners.as_ref().is_some_and(|runners| runners.concurrent == 0) {
      return Err(words.no_concurrent.clone());
    }

    let settings = Self {
      own,
      machines,
      runners,
      order,
      combined_order,
      balance,
      last_resort,
    };

    let order = settings.order()?;
    let nowhere = !order.iter().any(|ordered| matches!(ordered, Ordered::Here | Ordered::Placed(_)));

    if last_resort == LastResort::Wait && nowhere {
      return Err(fill_marks(&words.wait_nowhere, &[("here", &words.here)]));
    }

    settings.combined_order()?;

    Ok(settings)
  }

  /// How a run chooses among the machines of its order.
  pub fn balance(&self) -> Balance {
    self.balance
  }

  /// What a run does where no place off this machine takes it and the order leaves this machine out.
  pub fn last_resort(&self) -> LastResort {
    self.last_resort
  }

  /// Whether `order` leaves this machine out: it does not name it, and names the runners or the run waits
  /// rather than fall to it.
  pub fn leaves_here_out(order: &[Ordered], last_resort: LastResort) -> bool {
    !order.contains(&Ordered::Here)
      && (order.contains(&Ordered::Runners) || last_resort == LastResort::Wait)
  }

  /// The placement order, first choice first: the machines the settings' `order` names, each by its label or
  /// this machine's name, or every placed machine then this one where it names none. Why it does not read where
  /// it is empty, names a machine twice or names one that is neither.
  pub fn order(&self) -> Result<Vec<Ordered>, String> {
    match &self.order {
      Some(names) => self.ordered(names),
      None => Ok(
        self
          .every_machine()
          .chain([Ordered::Here])
          .chain(self.runners.is_some().then_some(Ordered::Runners))
          .collect(),
      ),
    }
  }

  /// The order a change check over several checkouts walks, first choice first: the machines the settings'
  /// `combined_order` names, read as `order` is, or every placed machine where it names none, so the set never
  /// falls to this machine; the runners after them where `order` names them and not this machine.
  pub fn combined_order(&self) -> Result<Vec<Ordered>, String> {
    if let Some(names) = &self.combined_order {
      return self.ordered(names);
    }

    let order = self.order()?;
    // With no machine placed the set keeps to this one.
    let runners =
      !self.machines.is_empty() && order.contains(&Ordered::Runners) && !order.contains(&Ordered::Here);
    let mut set: Vec<Ordered> = self.every_machine().chain(runners.then_some(Ordered::Runners)).collect();

    if set.is_empty() {
      set.push(Ordered::Here);
    }

    Ok(set)
  }

  /// Whether `order` names this machine and another place both, the case work waits on them at once in.
  pub fn names_both(order: &[Ordered]) -> bool {
    order.contains(&Ordered::Here) && order.iter().any(|ordered| *ordered != Ordered::Here)
  }

  /// Whether a change check over several checkouts, walking `combined_order`, runs here with each heavy step
  /// waiting on every place of `order`: both name this machine and another, or `order` names the runners, which
  /// take a set's steps one by one, and the set names them too or has this machine alone to run on.
  pub fn steps_move(order: &[Ordered], combined_order: &[Ordered]) -> bool {
    let runners_take = order.contains(&Ordered::Runners)
      && (combined_order.contains(&Ordered::Runners) || combined_order == [Ordered::Here]);

    runners_take || (Self::names_both(order) && Self::names_both(combined_order))
  }

  /// The places of `order` before the runners and after them, where the runners stand ahead of another place;
  /// none where they stand last or nowhere, so their turn there is after every other place.
  pub fn around_runners(order: &[Ordered]) -> Option<(&[Ordered], &[Ordered])> {
    let at = order.iter().position(|ordered| *ordered == Ordered::Runners)?;
    let after = &order[at + 1..];

    (!after.is_empty()).then(|| (&order[..at], after))
  }

  /// `order` without the runners: the places a run can be sent to and wait in line at.
  pub(super) fn machines_of(order: &[Ordered]) -> Vec<Ordered> {
    order.iter().copied().filter(|ordered| *ordered != Ordered::Runners).collect()
  }

  /// Whether a change check over several checkouts runs here with its heavy steps waiting elsewhere too.
  pub fn set_steps_move(&self) -> bool {
    self
      .order()
      .and_then(|order| Ok(Self::steps_move(&order, &self.combined_order()?)))
      .unwrap_or(false)
  }

  /// Whether placement is paused: the settings name no machine and their order no runners, so every run runs
  /// here, the rest of the file read all the same (docs/boundary.md, 「The placed machine」).
  pub fn paused(&self) -> bool {
    self.machines.is_empty() && !self.order().is_ok_and(|order| order.contains(&Ordered::Runners))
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
      } else if self.runners.is_some() && *name == words.runners {
        Ordered::Runners
      } else if self.machines.is_empty() {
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
