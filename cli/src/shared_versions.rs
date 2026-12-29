//! `shared-versions` (docs/boundary.md, 「`shared-versions`」): `take` brings checkouts to the shared versions,
//! and `move` takes the shared versions and every checkout that holds them to one new table. Both solve in a
//! scratch tree (`laid`) and write only once every checkout resolves.

mod laid;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use bmo_testbed_core::answer::{Cut, cap_items};
use bmo_testbed_core::cargo_lock::{Taken, Versions, line_of, registry_versions, take_versions};
use bmo_testbed_core::declaration::{Repository, SharedException, SharedVersions};
use bmo_testbed_core::policy::fill_marks;
use bmo_testbed_core::policy::quick_checks::QUICK_CHECKS;
use bmo_testbed_core::policy::verbs::VERBS;
use bmo_testbed_core::turn::{Env, process_env};
use bmo_testbed_core::verb::{REFUSED_EXIT_CODE, data_root};
use bmo_testbed_suite::dependents::{read_registry, registry_path};
use bmo_testbed_suite::quick::shared_rewrite::{excepted, line_at, lined, raised, tabled};
use bmo_testbed_suite::quick::shared_versions::{
  Shared, exception_line, main_shared_text, read_shared, shared_checkout,
};
use semver::Version;
use serde_json::json;

use crate::own::called_from;
use crate::said::Said;
use crate::words::{SharedVersionsArgs, SharedVersionsWord};

// How often a move is solved anew before the table counts as never settling.
const ROUNDS: usize = 8;

/// A semver line of a crate: its name and the line of its versions.
type Line = (String, (u64, u64, u64));

/// What a solve is told to hold to: whether it moves the table, versions by crate, and the lines the new table
/// leaves out.
#[derive(Debug, Default)]
struct Asked {
  moving: bool,
  named: BTreeMap<String, Version>,
  without: BTreeSet<Line>,
}

/// One checkout given to be written, and its place in the scratch tree.
struct Given {
  name: String,
  repo: Repository,
  declared: SharedVersions,
  tree: PathBuf,
  files: Vec<String>,
}

/// A registered checkout that holds to the shared versions and was not given: its name and the registry
/// packages of its main branch's locks.
struct Holder {
  name: String,
  held: Vec<(String, Version)>,
}

struct Ground {
  given: Vec<Given>,
  holders: Vec<Holder>,
  shared: String,
  scratch: tempfile::TempDir,
}

impl Ground {
  // Cargo's words with each laid tree named as the checkout it stands for.
  fn real(&self, said: &str) -> String {
    said.replace(&*self.scratch.path().to_string_lossy(), "")
  }
}

type Refused = Vec<String>;

/// `shared-versions`: its lines and the code it ends with.
pub fn shared_versions(args: &SharedVersionsArgs) -> u8 {
  let env = process_env();
  let done = match &args.word {
    SharedVersionsWord::Take { checkouts } => take(checkouts, &env, args.json),
    SharedVersionsWord::Move {
      specs,
      without,
      checkouts,
    } => moved(specs, without, checkouts, &env, args.json),
  };

  let mut said = done.unwrap_or_else(|err| Said {
    err,
    code: REFUSED_EXIT_CODE,
    ..Said::default()
  });

  if !args.json {
    said.out = cut(said.out);
  }

  said.err = cut(said.err);
  said.print()
}

// The lines that fit a verb's answer, the cut said.
fn cut(lines: Vec<String>) -> Vec<String> {
  let render = |kept: &[String]| kept.join("\n");
  let capped = cap_items(&lines, render, Cut::new(&words().unit, &words().how));
  let mut kept = capped.kept.to_vec();

  kept.extend(capped.note);
  kept
}

fn words() -> &'static bmo_testbed_core::policy::verbs::SharedVerbWords {
  &VERBS.shared_versions
}

fn read(path: &Path) -> Result<String, Refused> {
  std::fs::read_to_string(path).map_err(|why| {
    vec![fill_marks(
      &words().unread,
      &[("path", &path.to_string_lossy()), ("why", &why.to_string())],
    )]
  })
}

fn write(path: &Path, text: &str) -> Result<(), Refused> {
  std::fs::write(path, text).map_err(|why| {
    vec![fill_marks(
      &words().unread,
      &[("path", &path.to_string_lossy()), ("why", &why.to_string())],
    )]
  })
}

// Every checkout the machine's registry lists, its root made canonical.
fn registered(env: &Env) -> Result<Vec<Repository>, Refused> {
  let registry = registry_path(&data_root(), env).map_err(|why| vec![why])?;
  let roots = read_registry(&registry, env).map_err(|fault| {
    vec![fill_marks(
      &words().unread,
      &[("path", &registry.to_string_lossy()), ("why", &fault.why)],
    )]
  })?;

  roots
    .iter()
    .filter(|root| root.is_dir())
    .map(|root| {
      let mut repo = Repository::read(root).map_err(|refusal| vec![refusal.to_string()])?;

      repo.root = std::fs::canonicalize(&repo.root).unwrap_or(repo.root);
      Ok(repo)
    })
    .collect()
}

// The checkouts given, each declaring the one shared repository they all name.
fn given_checkouts(checkouts: &[String]) -> Result<(Vec<(Repository, SharedVersions)>, String), Refused> {
  let base = called_from();
  let here = [".".to_owned()];
  let named = if checkouts.is_empty() { &here[..] } else { checkouts };
  let mut given: Vec<(Repository, SharedVersions)> = Vec::new();

  for word in named {
    let mut repo = Repository::read(&base.join(word)).map_err(|refusal| vec![refusal.to_string()])?;

    repo.root = std::fs::canonicalize(&repo.root).unwrap_or(repo.root);

    let Some(declared) = repo.declaration.check.shared_versions.clone() else {
      return Err(vec![fill_marks(&words().undeclared, &[("name", &repo.name())])]);
    };

    if !given.iter().any(|(known, _)| known.root == repo.root) {
      given.push((repo, declared));
    }
  }

  let shared: BTreeSet<&str> = given.iter().map(|(_, declared)| declared.repository.as_str()).collect();
  let names: Vec<&str> = shared.iter().copied().collect();

  match names.as_slice() {
    [one] => {
      let one = (*one).to_owned();

      Ok((given, one))
    }
    _ => Err(vec![fill_marks(&words().two_shared, &[("names", &names.join(", "))])]),
  }
}

// The scratch tree laid: each given checkout's working tree at the place the registry gives its name, every
// other registered checkout's main beside them.
fn ground(checkouts: &[String], env: &Env) -> Result<Ground, Refused> {
  let (asked, shared) = given_checkouts(checkouts)?;
  let roster = registered(env)?;
  let folder = data_root().join("testbed");
  let scratch = std::fs::create_dir_all(&folder)
    .and_then(|()| tempfile::Builder::new().prefix("shared-versions-").tempdir_in(&folder))
    .map_err(|why| {
      vec![fill_marks(
        &words().unread,
        &[("path", &folder.to_string_lossy()), ("why", &why.to_string())],
      )]
    })?;
  let mut given = Vec::new();

  for (repo, declared) in asked {
    let name = repo.name();
    let places: Vec<&Repository> = roster.iter().filter(|one| one.name() == name).collect();

    if places.len() > 1 {
      let roots: Vec<String> = places.iter().map(|one| one.root.to_string_lossy().into_owned()).collect();

      return Err(vec![fill_marks(
        &words().unlisted_twice,
        &[("name", &name), ("roots", &roots.join(", "))],
      )]);
    }

    let place = places.first().map_or(&repo.root, |one| &one.root);
    let tree = laid::mirrored(scratch.path(), place);
    let files = laid::lay_working(&repo.root, &tree).map_err(|why| vec![why])?;

    given.push(Given {
      name,
      repo,
      declared,
      tree,
      files,
    });
  }

  let mut holders = Vec::new();

  for repo in &roster {
    let name = repo.name();

    if given.iter().any(|one| one.name == name) {
      continue;
    }

    let tree = laid::mirrored(scratch.path(), &repo.root);
    let declared = repo.declaration.check.shared_versions.as_ref();

    match declared.filter(|declared| declared.repository == shared) {
      Some(declared) => {
        let files = laid::lay_main(repo, &tree)
          .map_err(|why| vec![fill_marks(&words().unread, &[("path", &name), ("why", &why)])])?;
        let mut held = Vec::new();

        for lock in laid::locks(&files, &declared.exclude) {
          held.extend(registry_versions(&read(&tree.join(lock))?).unwrap_or_default());
        }

        held.retain(|(name, version)| !is_excepted(&declared.exceptions, name, version));
        holders.push(Holder { name, held });
      }
      // A checkout holding to nothing is laid only for what may read it by path.
      None => {
        if laid::lay_main(repo, &tree).is_err() {
          laid::lay_working(&repo.root, &tree).map_err(|why| vec![why])?;
        }
      }
    }
  }

  Ok(Ground {
    given,
    holders,
    shared,
    scratch,
  })
}

fn is_excepted(exceptions: &BTreeMap<String, SharedException>, name: &str, version: &Version) -> bool {
  exceptions.get(name).is_some_and(|one| one.locked.contains(&version.to_string()))
}

fn hold_line<'a>(table: &'a mut Versions, name: &str, version: &Version) -> Option<&'a mut Version> {
  table.get_mut(name)?.iter_mut().find(|one| line_of(one) == line_of(version))
}

fn set_line(table: &mut Versions, name: &str, version: Version) {
  match hold_line(table, name, &version) {
    Some(held) => *held = version,
    None => table.entry(name.to_owned()).or_default().push(version),
  }
}

// The table a checkout's locks are held to: the versions its exceptions name stand in for their lines.
fn table_for(given: &Given, table: &Versions) -> Versions {
  let mut table = table.clone();

  for (name, exception) in &given.declared.exceptions {
    for version in exception.locked.iter().filter_map(|one| Version::parse(one).ok()) {
      set_line(&mut table, name, version);
    }
  }

  table
}

// The lines a checkout's manifests are held to: its exceptions' lines stand in, which a move takes to the
// table's versions as it does the shared ones.
fn lines_for(
  given: &Given,
  lines: &BTreeMap<String, String>,
  table: &Versions,
  asked: &Asked,
) -> Result<BTreeMap<String, String>, Refused> {
  let mut lines = lines.clone();

  for (name, exception) in &given.declared.exceptions {
    let Some(mut line) = exception.line.as_deref().and_then(|line| exception_line(name, line).ok()) else {
      continue;
    };

    if asked.moving {
      line = line_at(&line, name, table, &asked.named).map_err(|why| vec![why])?;
    }

    lines.insert(name.clone(), line);
  }

  Ok(lines)
}

// Every manifest of every given checkout brought to its lines, then every lock to its table. Manifests come
// first, since a lock resolves against its siblings' manifests too.
fn solve(
  ground: &Ground,
  lines: &BTreeMap<String, String>,
  table: &Versions,
  asked: &Asked,
) -> Result<Vec<(usize, String, Taken)>, Refused> {
  let mut refused = Vec::new();

  for given in &ground.given {
    let lines = lines_for(given, lines, table, asked)?;

    for manifest in laid::manifests(&given.files, &given.declared.exclude) {
      let path = given.tree.join(manifest);
      let said = |why: String| {
        fill_marks(&words().refused, &[("name", &given.name), ("path", manifest), ("why", &why)])
      };
      let text = raised(&read(&path)?, &asked.named).map_err(|why| vec![said(why)])?;

      match lined(&text, &lines) {
        Ok(text) => write(&path, &text)?,
        Err(each) => refused.extend(each.into_iter().map(said)),
      }
    }
  }

  if !refused.is_empty() {
    return Err(refused);
  }

  let env = process_env();
  let program = env.get("CARGO").cloned().unwrap_or_else(|| "cargo".to_owned());
  let cargo = || Command::new(&program);
  let mut taken = Vec::new();

  for (at, given) in ground.given.iter().enumerate() {
    let table = table_for(given, table);

    for lock in laid::locks(&given.files, &given.declared.exclude) {
      let path = given.tree.join(lock);
      let dir = path.parent().unwrap_or(&given.tree);
      let mut one = take_versions(dir, &cargo, &table, &asked.without).map_err(|why| {
        let why = ground.real(&why);

        vec![fill_marks(&words().unresolved, &[("name", &given.name), ("path", lock), ("why", &why)])]
      })?;

      one.said = one.said.map(|said| ground.real(&said));

      taken.push((at, lock.to_owned(), one));
    }
  }

  Ok(taken)
}

fn unheld_lines(line: &str, given: &Given, lock: &str, taken: &Taken) -> Vec<String> {
  let mut lines: Vec<String> = taken
    .unheld
    .iter()
    .map(|one| {
      fill_marks(
        line,
        &[
          ("name", &given.name),
          ("path", lock),
          ("crate", &one.name),
          ("found", &one.found.to_string()),
          ("wanted", &one.wanted.to_string()),
        ],
      )
    })
    .collect();

  lines.extend(taken.said.clone().filter(|_| !taken.unheld.is_empty()));
  lines
}

// The files of the given checkouts that the scratch tree now holds otherwise than the checkouts do.
fn rewritten(ground: &Ground) -> Result<Vec<(usize, String, String)>, Refused> {
  let mut writes = Vec::new();

  for (at, given) in ground.given.iter().enumerate() {
    let exclude = &given.declared.exclude;

    for path in laid::manifests(&given.files, exclude)
      .into_iter()
      .chain(laid::locks(&given.files, exclude))
    {
      let text = read(&given.tree.join(path))?;

      if text != read(&given.repo.root.join(path))? {
        writes.push((at, path.to_owned(), text));
      }
    }
  }

  Ok(writes)
}

// Every file written, or every file as it was.
fn put(ground: &Ground, writes: &[(usize, String, String)]) -> Result<(), Refused> {
  let mut found: Vec<(PathBuf, String)> = Vec::new();

  for (at, path, text) in writes {
    let path = ground.given[*at].repo.root.join(path);
    let written = read(&path).and_then(|old| {
      found.push((path.clone(), old));
      write(&path, text)
    });

    if let Err(why) = written {
      for (path, old) in &found {
        let _ = std::fs::write(path, old);
      }

      return Err(vec![fill_marks(
        &words().unwritten,
        &[("path", &path.to_string_lossy()), ("why", &why.join("; "))],
      )]);
    }
  }

  Ok(())
}

fn wrote_lines(ground: &Ground, writes: &[(usize, String, String)]) -> Vec<String> {
  writes
    .iter()
    .map(|(at, path, _)| fill_marks(&words().wrote, &[("name", &ground.given[*at].name), ("path", path)]))
    .collect()
}

fn answered(
  ground: &Ground,
  writes: &[(usize, String, String)],
  moved: &[(String, Vec<String>, Vec<String>)],
  off_table: &BTreeSet<(String, String, String)>,
  json: bool,
) -> Said {
  let words = words();

  if json {
    let value = json!({
      "written": writes.iter().map(|(at, path, _)| json!({"checkout": ground.given[*at].name, "path": path})).collect::<Vec<_>>(),
      "moved": moved.iter().map(|(name, from, to)| json!({"crate": name, "from": from, "to": to})).collect::<Vec<_>>(),
      "offTable": off_table.iter().map(|(checkout, name, version)| json!({"checkout": checkout, "crate": name, "version": version})).collect::<Vec<_>>(),
    });

    return Said {
      out: vec![value.to_string()],
      ..Said::default()
    };
  }

  let listed = |versions: &[String]| if versions.is_empty() { "-".to_owned() } else { versions.join(", ") };
  let mut out: Vec<String> = moved
    .iter()
    .map(|(name, from, to)| {
      fill_marks(&words.moved, &[("crate", name), ("found", &listed(from)), ("wanted", &listed(to))])
    })
    .collect();

  out.extend(wrote_lines(ground, writes));

  if writes.is_empty() {
    out.push(words.unchanged.clone());
  }

  out.extend(off_table.iter().map(|(name, krate, version)| {
    fill_marks(&words.off_table, &[("name", name), ("crate", krate), ("found", version)])
  }));

  Said {
    out,
    ..Said::default()
  }
}

// The shared versions' text: of the shared repository's checkout where it is given, else of its main.
fn shared_text(ground: &Ground, env: &Env) -> Result<(Option<usize>, String), Refused> {
  let at = ground.given.iter().position(|one| one.name == ground.shared);
  let text = match at {
    Some(at) => read(&ground.given[at].repo.root.join(&QUICK_CHECKS.shared_versions.file))?,
    None => shared_checkout(&ground.shared, env)
      .and_then(|checkout| main_shared_text(&checkout))
      .map_err(|why| vec![why])?,
  };

  Ok((at, text))
}

fn parsed_shared(text: &str) -> Result<Shared, Refused> {
  read_shared(text).map_err(|why| {
    vec![fill_marks(
      &words().unread,
      &[("path", &QUICK_CHECKS.shared_versions.file), ("why", &why)],
    )]
  })
}

fn take(checkouts: &[String], env: &Env, json: bool) -> Result<Said, Refused> {
  let ground = ground(checkouts, env)?;
  let shared = parsed_shared(&shared_text(&ground, env)?.1)?;
  let taken = solve(&ground, &shared.lines, &shared.snapshot, &Asked::default())?;
  let unheld: Vec<String> = taken
    .iter()
    .flat_map(|(at, lock, taken)| unheld_lines(&words().unheld, &ground.given[*at], lock, taken))
    .collect();

  if !unheld.is_empty() {
    return Err(unheld);
  }

  let off_table = taken
    .iter()
    .flat_map(|(at, _, taken)| {
      let name = &ground.given[*at].name;

      taken
        .off_table
        .iter()
        .map(move |(krate, version)| (name.clone(), krate.clone(), version.to_string()))
    })
    .collect();
  let writes = rewritten(&ground)?;

  put(&ground, &writes)?;
  Ok(answered(&ground, &writes, &[], &off_table, json))
}

fn spec(word: &str) -> Result<(String, String), Refused> {
  word
    .split_once('@')
    .map(|(name, version)| (name.to_owned(), version.to_owned()))
    .ok_or_else(|| vec![fill_marks(&words().bad_spec, &[("found", word)])])
}

// The line `0.6` or `3` names.
fn line_named(word: &str, text: &str) -> Result<(u64, u64, u64), Refused> {
  let mut numbers = text.split('.').map(str::parse::<u64>);
  let mut next = || numbers.next().unwrap_or(Ok(0));
  let parts = next().and_then(|major| Ok((major, next()?, next()?)));
  let (major, minor, patch) = parts.map_err(|_| vec![fill_marks(&words().bad_spec, &[("found", word)])])?;

  Ok(line_of(&Version::new(major, minor, patch)))
}

fn asked(specs: &[String], without: &[String]) -> Result<Asked, Refused> {
  let mut asked = Asked {
    moving: true,
    ..Asked::default()
  };

  for word in specs {
    let (name, version) = spec(word)?;
    let version =
      Version::parse(&version).map_err(|_| vec![fill_marks(&words().bad_spec, &[("found", word)])])?;

    asked.named.insert(name, version);
  }

  for word in without {
    let (name, line) = spec(word)?;

    asked.without.insert((name, line_named(word, &line)?));
  }

  Ok(asked)
}

// The table a move starts from: the shared versions and every version the given locks hold, the highest of
// each line, the named ones written as a lock writes them where one does.
fn start_table(ground: &Ground, shared: &Shared, asked: &mut Asked) -> Result<Versions, Refused> {
  let mut table = shared.snapshot.clone();
  let mut held = Vec::new();

  for given in &ground.given {
    for lock in laid::locks(&given.files, &given.declared.exclude) {
      let versions = registry_versions(&read(&given.repo.root.join(lock))?).unwrap_or_default();

      held.extend(
        versions
          .into_iter()
          .filter(|(name, version)| !is_excepted(&given.declared.exceptions, name, version)),
      );
    }
  }

  for (name, version) in &held {
    if hold_line(&mut table, name, version).is_none_or(|one| *one < *version) {
      set_line(&mut table, name, version.clone());
    }
  }

  for (name, version) in &mut asked.named {
    let written = held.iter().find(|(one, held)| one == name && held.cmp_precedence(version).is_eq());

    if let Some((_, written)) = written {
      *version = written.clone();
    }

    set_line(&mut table, name, version.clone());
  }

  for (name, line) in &asked.without {
    if let Some(versions) = table.get_mut(name) {
      versions.retain(|one| line_of(one) != *line);
    }
  }

  Ok(table)
}

// The table changed by what a round left over: a line it did not name joins it at the highest version found,
// and a line a lock cannot take moves to where Cargo put it, unless it was named.
fn learned(
  ground: &Ground,
  asked: &Asked,
  table: &mut Versions,
  taken: &[(usize, String, Taken)],
) -> Result<bool, Refused> {
  let mut changed = false;

  for (at, lock, taken) in taken {
    let given = &ground.given[*at];

    for (name, version) in &taken.off_table {
      if asked.without.contains(&(name.clone(), line_of(version))) {
        return Err(vec![fill_marks(
          &words().without_needed,
          &[("name", &given.name), ("path", lock), ("crate", name), ("found", &version.to_string())],
        )]);
      }

      if hold_line(table, name, version).is_none_or(|one| *one < *version) {
        set_line(table, name, version.clone());
        changed = true;
      }
    }

    for one in &taken.unheld {
      let named = asked.named.get(&one.name).is_some_and(|named| line_of(named) == line_of(&one.wanted));

      if named || given.declared.exceptions.contains_key(&one.name) {
        return Err(unheld_lines(&words().unheld_named, given, lock, taken));
      }

      set_line(table, &one.name, one.found.clone());
      changed = true;
    }
  }

  Ok(changed)
}

fn lines_at(shared: &Shared, table: &Versions, asked: &Asked) -> Result<BTreeMap<String, String>, Refused> {
  shared
    .lines
    .iter()
    .map(|(name, line)| {
      let line = line_at(line, name, table, &asked.named).map_err(|why| vec![why])?;

      Ok((name.clone(), line))
    })
    .collect()
}

// The registry versions every given lock holds as solved, and every other holder's main does, by line: the
// given locks' where both hold one.
fn in_use(ground: &Ground) -> Result<BTreeMap<Line, Version>, Refused> {
  let mut used: BTreeMap<Line, Version> = ground
    .holders
    .iter()
    .flat_map(|holder| &holder.held)
    .map(|(name, version)| ((name.clone(), line_of(version)), version.clone()))
    .collect();

  for given in &ground.given {
    for lock in laid::locks(&given.files, &given.declared.exclude) {
      let versions = registry_versions(&read(&given.tree.join(lock))?).unwrap_or_default();

      used.extend(versions.into_iter().map(|(name, version)| ((name, line_of(&version)), version)));
    }
  }

  Ok(used)
}

// Each holder not given whose main stands at another version of a line the move changes.
fn left_behind(ground: &Ground, old: &Versions, new: &Versions, without: &BTreeSet<Line>) -> Vec<String> {
  let at = |table: &Versions, name: &str, version: &Version| {
    table
      .get(name)
      .and_then(|held| held.iter().find(|one| line_of(one) == line_of(version)).cloned())
  };
  let mut behind = BTreeSet::new();

  for holder in &ground.holders {
    for (name, version) in &holder.held {
      if without.contains(&(name.clone(), line_of(version))) {
        behind.insert(fill_marks(
          &words().left_without,
          &[("name", &holder.name), ("crate", name), ("found", &version.to_string())],
        ));
        continue;
      }

      let Some(wanted) = at(new, name, version) else {
        continue;
      };

      if at(old, name, version).as_ref() != Some(&wanted) && !wanted.cmp_precedence(version).is_eq() {
        behind.insert(fill_marks(
          &words().left_behind,
          &[
            ("name", &holder.name),
            ("crate", name),
            ("found", &version.to_string()),
            ("wanted", &wanted.to_string()),
          ],
        ));
      }
    }
  }

  behind.into_iter().collect()
}

fn moves(old: &Versions, new: &Versions) -> Vec<(String, Vec<String>, Vec<String>)> {
  let shown = |held: Option<&Vec<Version>>| {
    let mut held: Vec<Version> = held.cloned().unwrap_or_default();

    held.sort();
    held.iter().map(Version::to_string).collect::<Vec<_>>()
  };
  let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();

  names
    .into_iter()
    .map(|name| (name.clone(), shown(old.get(name)), shown(new.get(name))))
    .filter(|(_, from, to)| from != to)
    .collect()
}

fn moved(
  specs: &[String],
  without: &[String],
  checkouts: &[String],
  env: &Env,
  json: bool,
) -> Result<Said, Refused> {
  let mut asked = asked(specs, without)?;
  let ground = ground(checkouts, env)?;
  let (Some(at), text) = shared_text(&ground, env)? else {
    return Err(vec![fill_marks(&words().shared_not_given, &[("name", &ground.shared)])]);
  };
  let shared = parsed_shared(&text)?;
  let mut table = start_table(&ground, &shared, &mut asked)?;
  let found: Vec<(PathBuf, String)> = ground
    .given
    .iter()
    .flat_map(|given| {
      let exclude = &given.declared.exclude;

      laid::manifests(&given.files, exclude)
        .into_iter()
        .chain(laid::locks(&given.files, exclude))
        .map(|path| given.tree.join(path))
    })
    .map(|path| read(&path).map(|text| (path, text)))
    .collect::<Result<_, _>>()?;
  let mut round = 0;
  let lines = loop {
    for (path, text) in &found {
      write(path, text)?;
    }

    let lines = lines_at(&shared, &table, &asked)?;
    let taken = solve(&ground, &lines, &table, &asked)?;

    if !learned(&ground, &asked, &mut table, &taken)? {
      break lines;
    }

    round += 1;

    if round == ROUNDS {
      let left: Vec<String> = taken
        .iter()
        .flat_map(|(at, lock, taken)| unheld_lines(&words().unheld, &ground.given[*at], lock, taken))
        .collect();

      return Err(vec![fill_marks(&words().unsettled, &[("why", &left.join("; "))])]);
    }
  };

  let used = in_use(&ground)?;

  // A lock's own words for a version, its build metadata among them, are what the check reads the table by.
  for (name, versions) in &mut table {
    versions.retain_mut(|one| {
      let Some(held) = used.get(&(name.clone(), line_of(one))) else {
        return false;
      };

      if held.cmp_precedence(one).is_eq() {
        *one = held.clone();
      }

      true
    });
  }

  table.retain(|_, versions| {
    versions.sort();
    !versions.is_empty()
  });

  let mut behind = left_behind(&ground, &shared.snapshot, &table, &asked.without);

  if !behind.is_empty() {
    behind.push(words().left_out.clone());
    return Err(behind);
  }

  let mut writes = rewritten(&ground)?;

  for (at, given) in ground.given.iter().enumerate() {
    let path = &bmo_testbed_core::policy::declaration::DECLARATION.file;
    let old = read(&given.repo.root.join(path))?;
    let new = excepted(&old, &table, &asked.named).map_err(|why| vec![why])?;

    if new != old {
      writes.push((at, path.clone(), new));
    }
  }

  let new = tabled(&text, &lines, &table).map_err(|why| vec![why])?;

  if new != text {
    writes.push((at, QUICK_CHECKS.shared_versions.file.clone(), new));
  }

  put(&ground, &writes)?;
  Ok(answered(&ground, &writes, &moves(&shared.snapshot, &table), &BTreeSet::new(), json))
}
