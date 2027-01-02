//! A lock on a file held for as long as its taker wants it, handed out in the order its takers asked
//! (docs/testbed.md, 「The turn」). The lock is `flock(2)` on the file itself, so it excludes every
//! `flock <file> <command>` run and every other taker of the same file, in whatever language it is
//! written, and it goes the moment the holding process closes it or dies.
//!
//! `flock` alone hands a released lock to whichever waiter the kernel wakes, so every taker first stands
//! a ticket in a queue directory beside the lock and goes for the lock only once no living ticket stands
//! ahead of its own; the ticket stays while the lock is held and goes on release. A ticket's name sorts
//! by when it was stood and ends with the process standing it; a front ticket's name opens with a mark
//! sorting ahead of every time, and a next ticket's with one sorting behind the front's and ahead of every
//! time. A ticket's file holds the name its taker stands under. A taker waiting for a lock or a lane's seats may
//! be moved to the front while it waits: its ticket is renamed to a front one of the moment it was marked.
//!
//! A lane of several seats is several such locks sharing the first one's queue (docs/testbed.md, 「The
//! turn」). A taker that has its seat marks its ticket seated, a line of its own under the name, and a seated
//! ticket stands ahead of nobody taking a seat. A taker the machine lacks the memory for marks its ticket with the
//! moment it was first so, and for the lane policy's seconds from then stands ahead of nobody either; only the
//! first ticket neither seated nor passed so goes for a seat.
//!
//! A close line's ticket is also marked, a line to each, with the ticket of every close that has passed it
//! (「The close line」), and once the wait
//! behind it has been told.
//!
//! A ticket stands for its taker's process alone: whoever reads the queue takes away the tickets whose
//! process is gone, so a number the machine recycled never keeps a place in the line behind it.

use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::policy::lanes::LANES;
use crate::process::process_named;
use crate::turn::{lane_seats, seat_paths};

const FRONT_MARK: &str = "0-";
const NEXT_MARK: &str = "0.";
const SEATED_MARK: &str = "seated";
const BLOCKED_MARK: &str = "blocked ";
const PASSED_MARK: &str = "passed ";
const TOLD_MARK: &str = "told";

static TICKETS: AtomicU64 = AtomicU64::new(0);

/// Milliseconds since the epoch, as the queue's names and records write time.
pub fn now_ms() -> i64 {
  SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64)
}

/// The record a holder writes beside the lock it holds.
pub(crate) fn holder_record_path(path: &Path) -> PathBuf {
  let mut record = path.as_os_str().to_owned();

  record.push(".holder");
  PathBuf::from(record)
}

fn queue_dir_of(path: &Path) -> PathBuf {
  let mut dir = path.as_os_str().to_owned();

  dir.push(".queue");
  PathBuf::from(dir)
}

/// Where a ticket stands among the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Rank {
  /// Behind every ticket stood before it.
  #[default]
  Ordinary,
  /// Ahead of every ordinary ticket, front tickets among themselves in the order of the moments they stand as of.
  Front,
  /// Behind every front ticket and ahead of every ordinary one.
  Next,
}

fn ticket_name(rank: Rank, stood: Option<i64>) -> String {
  let counter = TICKETS.fetch_add(1, Ordering::Relaxed) + 1;
  let mark = match rank {
    Rank::Front => FRONT_MARK,
    Rank::Next => NEXT_MARK,
    Rank::Ordinary => "",
  };

  format!("{mark}{:015}-{counter:06}-{}", stood.unwrap_or_else(now_ms), std::process::id())
}

fn ticket_pid(name: &str) -> i64 {
  name.rsplit('-').next().and_then(|pid| pid.parse().ok()).unwrap_or(0)
}

// When a ticket was stood, as its name carries it: the moment its taker wrote, ahead of the counter and
// its number.
fn ticket_moment(name: &str) -> i64 {
  name
    .trim_start_matches(FRONT_MARK)
    .trim_start_matches(NEXT_MARK)
    .split('-')
    .next()
    .and_then(|moment| moment.parse().ok())
    .unwrap_or(0)
}

// What a ticket's own words say of its process: the machine's mark for it, which words stood as plain
// text, by a taker outside the testbed, do not carry. Its number and the moment it was stood are the
// name's, which every taker writes the same way whatever its words hold.
fn ticket_mark(body: &str) -> Option<String> {
  let claimed: serde_json::Value =
    serde_json::from_str(body.lines().next().unwrap_or_default()).unwrap_or_default();

  claimed.get("process_start").and_then(serde_json::Value::as_str).map(str::to_owned)
}

// Whether the process a ticket stands on is still the one that stood it (docs/testbed.md, 「A holder that
// dies lets go」). Where its words carry no mark, the moment in its name decides.
fn ticket_standing(name: &str, body: &str) -> bool {
  let mark = ticket_mark(body);

  process_named(ticket_pid(name), mark.as_deref(), ticket_moment(name))
}

/// A ticket as the queue holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueTicket {
  /// The name it sorts by, which tells it from every other ticket of its queue.
  pub name: String,
  /// The process standing it.
  pub pid: i64,
  /// The name its taker stands under; empty where it gave none.
  pub holder: String,
  pub front: bool,
  pub next: bool,
  /// It has taken its seat of a lane.
  pub seated: bool,
  /// It waits for memory and may still be passed by the takers behind it.
  pub passable: bool,
  /// The tickets that have passed it in a close line, each once.
  pub passed: Vec<String>,
}

fn sorted_names(queue: &Path) -> Option<Vec<String>> {
  let mut names: Vec<String> = std::fs::read_dir(queue)
    .ok()?
    .filter_map(|entry| entry.ok().map(|entry| entry.file_name().to_string_lossy().into_owned()))
    .collect();

  names.sort();
  Some(names)
}

// A ticket stood under its name with its words in one step: written beside the queue's folder, then renamed in,
// so a reader of the queue never finds it empty or half written, and a ticket standing there already is replaced
// whole.
fn stand_ticket(path: &Path, holder: &str) -> std::io::Result<()> {
  let queue = path.parent().unwrap_or(path);
  let staged = queue.with_file_name(format!(
    ".{}.staged-{}-{}",
    queue.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
    std::process::id(),
    TICKETS.fetch_add(1, Ordering::Relaxed) + 1,
  ));

  std::fs::write(&staged, holder)
    .and_then(|()| std::fs::rename(&staged, path))
    .inspect_err(|_| {
      let _ = std::fs::remove_file(&staged);
    })
}

// A ticket moved to a new name and given new words, never seen twice: the rename takes the old name away as the
// new one stands, then the words are replaced whole, the marks under them kept. Whether it moved; words that could
// not be replaced leave the old ones under the new name.
fn move_ticket(from: &Path, to: &Path, holder: &str) -> bool {
  let moved = std::fs::rename(from, to).is_ok();

  if moved {
    reword_ticket(to, holder);
  }

  moved
}

fn ticket_lines(queue: &Path, name: &str) -> Option<Vec<String>> {
  std::fs::read_to_string(queue.join(name))
    .ok()
    .map(|text| text.split('\n').map(str::to_owned).collect())
}

fn seated(lines: &[String]) -> bool {
  lines.iter().skip(1).any(|line| line == SEATED_MARK)
}

fn passed_by(lines: &[String]) -> Vec<String> {
  let mut names: Vec<String> = lines
    .iter()
    .skip(1)
    .filter_map(|line| line.strip_prefix(PASSED_MARK).map(str::to_owned))
    .collect();

  names.sort();
  names.dedup();
  names
}

// Whether a ticket was first short of memory too recently to keep those behind it waiting.
fn passable(lines: &[String]) -> bool {
  let since = lines
    .iter()
    .skip(1)
    .find_map(|line| line.strip_prefix(BLOCKED_MARK)?.parse::<i64>().ok());
  let window = LANES.memory_gate.pass_seconds.saturating_mul(1000);

  since.is_some_and(|since| now_ms().saturating_sub(since) < i64::try_from(window).unwrap_or(i64::MAX))
}

/// The living tickets of a lock's queue, in the order they stand: the holder's among them while the lock
/// is held. A ticket whose process is gone is taken away as it is read, so nobody waits behind a process
/// that has ended.
pub fn queue_tickets(path: &Path) -> Vec<QueueTicket> {
  let queue = queue_dir_of(path);
  let mut living = Vec::new();

  for name in sorted_names(&queue).unwrap_or_default() {
    let Some(lines) = ticket_lines(&queue, &name) else { continue };
    let holder = lines.first().cloned().unwrap_or_default();

    if !ticket_standing(&name, &holder) {
      let _ = std::fs::remove_file(queue.join(&name));
      continue;
    }

    living.push(QueueTicket {
      pid: ticket_pid(&name),
      holder,
      front: name.starts_with(FRONT_MARK),
      next: name.starts_with(NEXT_MARK),
      seated: seated(&lines),
      passable: passable(&lines),
      passed: passed_by(&lines),
      name,
    });
  }

  living
}

// The living ticket standing ahead of this one, as the name it was stood under (empty where its taker
// gave none), or none where none stands ahead; for a taker of a lane's seats, a seated ticket and one that may
// be passed for want of memory are passed over. A ticket whose process is gone is taken away.
fn ticket_ahead(queue: &Path, ticket: &str, for_seats: bool) -> Option<String> {
  for name in sorted_names(queue)? {
    if name.as_str() >= ticket {
      return None;
    }

    // Let go between the listing and the read: the next look finds the queue as it now is.
    let Some(lines) = ticket_lines(queue, &name) else { return Some(String::new()) };
    let holder = lines.first().cloned().unwrap_or_default();

    if !ticket_standing(&name, &holder) {
      let _ = std::fs::remove_file(queue.join(&name));
      continue;
    }

    if for_seats && (seated(&lines) || passable(&lines)) {
      continue;
    }

    return Some(holder);
  }

  None
}

// The lock on `file`, waited for.
fn flock_waited(file: &File) -> std::io::Result<()> {
  // SAFETY: the descriptor is the open file's own, and flock reads nothing else.
  match unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } {
    0 => Ok(()),
    _ => Err(std::io::Error::last_os_error()),
  }
}

/// The lock at `gate`, waited for and held until dropped. A process holding it must not ask for it again.
pub(crate) fn hold_gate(gate: &Path) -> Option<File> {
  let file = OpenOptions::new().append(true).create(true).open(gate).ok()?;

  flock_waited(&file).ok()?;
  Some(file)
}

/// The ticket of this name in the queue of the lock at `path`.
pub(crate) fn ticket_path(path: &Path, name: &str) -> PathBuf {
  queue_dir_of(path).join(name)
}

/// A standing ticket marked as passed by the ticket named `by`.
pub(crate) fn mark_passed(ticket: &Path, by: &str) {
  mark_ticket(ticket, &format!("{PASSED_MARK}{by}"));
}

/// Marks these tickets of one taker as told of, where none of them is yet: true where this call marked them. A
/// ticket that is gone takes no mark, and with none standing nothing is claimed.
pub(crate) fn claim_told(tickets: &[PathBuf]) -> bool {
  let standing: Vec<(&PathBuf, String)> = tickets
    .iter()
    .filter_map(|ticket| Some((ticket, std::fs::read_to_string(ticket).ok()?)))
    .collect();

  if standing.is_empty()
    || standing.iter().any(|(_, text)| text.lines().skip(1).any(|line| line == TOLD_MARK))
  {
    return false;
  }

  standing.iter().for_each(|(ticket, _)| mark_ticket(ticket, TOLD_MARK));
  true
}

/// A ticket's passed marks taken away, its words and other marks kept.
pub(crate) fn clear_passed(ticket: &Path) {
  let Ok(text) = std::fs::read_to_string(ticket) else { return };
  let kept: Vec<&str> = text
    .split('\n')
    .enumerate()
    .filter(|(at, line)| *at == 0 || !line.starts_with(PASSED_MARK))
    .map(|(_, line)| line)
    .collect();
  let _ = stand_ticket(ticket, &kept.join("\n"));
}

/// One taker's tickets in the queues of several locks, each under its own words, stood as one: under the lock at
/// `gate`, so no other such stand comes between them, and under one name whose moment is later than that of every
/// ticket in those queues. Two takers so standing are in one order in every queue they share.
pub(crate) fn stand_together(gate: &Path, stands: &[(&Path, String)]) -> Vec<PathBuf> {
  let queues: Vec<PathBuf> = stands.iter().map(|(path, _)| queue_dir_of(path)).collect();

  for queue in &queues {
    let _ = std::fs::create_dir_all(queue);
  }

  let _held = hold_gate(gate);
  let latest = queues
    .iter()
    .filter_map(|queue| sorted_names(queue))
    .flatten()
    .map(|name| ticket_moment(&name))
    .max()
    .unwrap_or(0);
  let name = ticket_name(Rank::Ordinary, Some(now_ms().max(latest + 1)));

  queues
    .iter()
    .zip(stands)
    .map(|(queue, (_, words))| {
      let ticket = queue.join(&name);
      let _ = stand_ticket(&ticket, words);

      ticket
    })
    .collect()
}

/// Asked once a wait has run out, with the name of the taker it waits behind: a later moment to wait until,
/// in milliseconds since the epoch, one already passed waiting a look more, or none to give up.
pub type WaitOn<'a> = &'a mut dyn FnMut(Option<&str>) -> Option<i64>;

/// A taker's move to the front: the name it stands under from now on, and the moment it was marked.
pub struct Raised {
  pub holder: String,
  pub at: i64,
}

/// Asked at every look while the ticket stands behind the front: the move where the taker is to stand there,
/// behind every front ticket standing as of an earlier moment; none to keep its place.
pub type Raise<'a> = &'a mut dyn FnMut() -> Option<Raised>;

/// How a taker waits for the lock.
#[derive(Default)]
pub struct LockWait<'a> {
  /// The name this taker stands in the queue under, which a taker behind it is told while it waits.
  pub holder: String,
  /// Asked once the wait has run out, with the name of the taker it waits behind — none where the lock is
  /// held from outside the queue: a later moment to wait until, in milliseconds since the epoch, or none to
  /// give up. A wait that goes on keeps its place in the queue.
  pub wait_on: Option<WaitOn<'a>>,
  pub rank: Rank,
  /// The moment the ticket is stood as, where its taker comes back to the place an earlier one of its held or was
  /// marked for the front before it stood; none stands it as of now. A taker giving one writes its process's mark
  /// in `holder`, without which a reader takes a ticket older than its process for a gone one's.
  pub stood: Option<i64>,
  /// How often a queued taker looks; a test sets it short.
  pub poll: Option<Duration>,
  /// Asked at every look while the taker stands behind the front, where it may be moved there while it
  /// waits.
  pub raise: Option<Raise<'a>>,
}

/// The lock as its taker holds it, let go when this is dropped: the descriptor closed and the ticket taken
/// away.
pub struct HeldLock {
  _file: File,
  ticket: PathBuf,
}

impl HeldLock {
  /// The holder's ticket marked seated, so a listing of the queue tells the ticket holding the lock from those
  /// waiting, wherever the holder's ticket sorts among them.
  pub fn mark_seated(&self) {
    mark_ticket(&self.ticket, SEATED_MARK);
  }
}

impl Drop for HeldLock {
  fn drop(&mut self) {
    let _ = std::fs::remove_file(&self.ticket);
  }
}

/// The lock on the file at `path`, made where it does not stand, or none where another holds it.
pub fn try_flock(path: &Path) -> Option<File> {
  let file = OpenOptions::new().append(true).create(true).open(path).ok()?;

  // SAFETY: the descriptor is the open file's own, and flock reads nothing else.
  let taken = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;

  taken.then_some(file)
}

// A waiting taker's own ticket.
struct OwnTicket {
  name: String,
  path: PathBuf,
  rank: Rank,
}

impl OwnTicket {
  fn stand(queue: &Path, wait: &LockWait<'_>) -> Self {
    let name = ticket_name(wait.rank, wait.stood);
    let path = queue.join(&name);
    let _ = stand_ticket(&path, &wait.holder);

    Self {
      name,
      path,
      rank: wait.rank,
    }
  }

  // Moved to the front where `raise` says so, in one rename, so the ticket is never out of the queue meanwhile
  // and never stands in it twice.
  fn raise(&mut self, queue: &Path, raise: Option<&mut Raise<'_>>) {
    if self.rank != Rank::Front
      && let Some(raised) = raise.and_then(|raise| raise())
    {
      let name = ticket_name(Rank::Front, Some(raised.at));
      let path = queue.join(&name);

      if move_ticket(&self.path, &path, &raised.holder) {
        *self = Self {
          name,
          path,
          rank: Rank::Front,
        };
      }
    }
  }
}

// A look's pace in milliseconds, as a deadline counts it.
fn poll_ms(poll: Duration) -> i64 {
  i64::try_from(poll.as_millis()).unwrap_or(i64::MAX)
}

/// The lock, or none where it could not be had within the wait.
pub fn take_lock(path: &Path, wait_seconds: f64, mut wait: LockWait<'_>) -> Option<HeldLock> {
  let _ = OpenOptions::new().append(true).create(true).open(path);

  let queue = queue_dir_of(path);
  let _ = std::fs::create_dir_all(&queue);
  let mut own = OwnTicket::stand(&queue, &wait);
  let poll = wait.poll.unwrap_or(Duration::from_millis(LANES.numbers.poll_milliseconds));
  let mut deadline = now_ms() + (wait_seconds.max(0.0) * 1000.0) as i64;

  // A taker goes for the lock only while no living ticket stands ahead of its own, and only without
  // waiting on it: a taker blocked inside flock would be handed the lock by the kernel over a ticket stood
  // ahead of it meanwhile.
  loop {
    own.raise(&queue, wait.raise.as_mut());

    let ahead = ticket_ahead(&queue, &own.name, false);

    if ahead.is_none()
      && let Some(file) = try_flock(path)
    {
      return Some(HeldLock {
        _file: file,
        ticket: own.path,
      });
    }

    if now_ms() >= deadline {
      let named = ahead.as_deref().filter(|name| !name.is_empty());
      let later = wait.wait_on.as_mut().and_then(|wait_on| wait_on(named));

      // A moment the answer named has passed where answering took longer than it allowed: the taker still
      // waits, a look at least before it is asked again; only none gives up.
      match later {
        Some(later) => deadline = later.max(now_ms() + poll_ms(poll)),
        None => {
          let _ = std::fs::remove_file(&own.path);

          return None;
        }
      }
    }

    let left = Duration::from_millis((deadline - now_ms()).max(0) as u64);

    std::thread::sleep(poll.min(left).max(Duration::from_millis(1)));
  }
}

/// How a taker waits for a lane's seats.
pub struct SeatWait<'a> {
  /// The name it stands under, how it waits, its rank and how often it looks, as for one lock.
  pub lock: LockWait<'a>,
  /// How many of its own seats the lane has now, asked at every look, a seat held past that number counting
  /// against it; none keeps the seats given.
  pub seats: Option<&'a dyn Fn() -> usize>,
  /// The lane's deployment's seat, made to stand whoever takes, and none for a lane that keeps none.
  pub deployment_seat: Option<&'a Path>,
  /// Whether the taker stands at the front, so it tries the deployment's seat before the lane's own.
  pub front: bool,
  /// Asked with a free seat in hand: whether the machine can start one more.
  pub spare: &'a dyn Fn() -> Spare,
  /// Told what each look found keeping the taker from a seat; answering words, its ticket stands under them
  /// from now on.
  pub looked: Option<&'a dyn Fn(Look) -> Option<String>>,
  /// The lock one taker at a time judges and marks itself seated under, so no two count the same memory as
  /// free; none for a taker the machine's memory never keeps out.
  pub gate: Option<&'a Path>,
}

/// What a taker with a free seat in hand is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spare {
  Start,
  Wait,
  /// It waits for memory, so those behind it may pass it for a while.
  Short,
}

/// What one look found keeping a waiter from a seat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
  /// A ticket ahead of its own.
  Behind,
  /// No seat free.
  Full,
  /// A seat free, and the answer to it was not to start.
  Refused,
}

/// A lane's seat as its taker holds it, let go when this is dropped: the ticket taken away and the seat's
/// descriptor closed.
pub struct HeldSeats {
  seat: PathBuf,
  ordinal: Option<usize>,
  _file: File,
  ticket: PathBuf,
}

impl HeldSeats {
  /// The seat held, by its lock's path.
  pub fn seat(&self) -> &Path {
    &self.seat
  }

  /// Where the seat stands among the lane's own, from 0; none for the deployment's seat.
  pub fn ordinal(&self) -> Option<usize> {
    self.ordinal
  }

  /// The ticket the seat is counted by, standing while it is held.
  pub(crate) fn ticket(&self) -> &Path {
    &self.ticket
  }
}

impl Drop for HeldSeats {
  fn drop(&mut self) {
    let _ = std::fs::remove_file(&self.ticket);
  }
}

// A seat taken: its lock, the descriptor holding it and where it stands among the lane's own.
type FreeSeat = (PathBuf, File, Option<usize>);

// The first of the lane's own seats free to take, let go when its file is dropped.
fn free_seat(own: &[PathBuf]) -> Option<FreeSeat> {
  own
    .iter()
    .enumerate()
    .find_map(|(at, seat)| try_flock(seat).map(|file| (seat.clone(), file, Some(at))))
}

// Whether fewer than `seats` of a lane's own seats are held, those standing past that number counted too.
fn room_among(first: &Path, seats: usize) -> bool {
  lane_seats(first).iter().filter(|seat| try_flock(seat).is_none()).count() < seats
}

// The seat a taker may have now: the deployment's where it is given one and that is free, else one of its own,
// and none of those while a lane asked for its number holds that many.
fn open_seat(deployment: Option<&Path>, own: &[PathBuf], counted: bool) -> Option<FreeSeat> {
  if let Some(seat) = deployment
    && let Some(file) = try_flock(seat)
  {
    return Some((seat.to_path_buf(), file, None));
  }

  if counted && !own.first().is_some_and(|first| room_among(first, own.len())) {
    return None;
  }

  free_seat(own)
}

// Every one of these seats made to stand on the disk, where whoever reads the lane finds it.
fn stand_seats<'a>(seats: impl IntoIterator<Item = &'a Path>) {
  for seat in seats {
    let _ = OpenOptions::new().append(true).create(true).open(seat);
  }
}

// The gate held for one judgement, none where another taker holds it; a taker with no gate has nothing to hold.
fn enter_gate(gate: Option<&Path>) -> Option<Option<File>> {
  match gate {
    Some(path) => try_flock(path).map(Some),
    None => Some(None),
  }
}

/// A ticket stood as of `stood` in the queue of `path` under `words` by a taker that goes for no lock; none where it could not be
/// written. Whoever stood it takes it away.
pub(crate) fn stand_apart(path: &Path, rank: Rank, stood: i64, words: &str) -> Option<PathBuf> {
  let queue = queue_dir_of(path);
  let ticket = queue.join(ticket_name(rank, Some(stood)));

  std::fs::create_dir_all(&queue).ok()?;
  stand_ticket(&ticket, words).ok()?;

  Some(ticket)
}

// A ticket's words replaced, the marks under them kept.
pub(crate) fn reword_ticket(ticket: &Path, words: &str) {
  let Ok(text) = std::fs::read_to_string(ticket) else { return };
  let marks = text.find('\n').map_or("", |at| &text[at..]);
  let _ = stand_ticket(ticket, &format!("{words}{marks}"));
}

// A line added under a ticket's name.
fn mark_ticket(ticket: &Path, mark: &str) {
  let file = OpenOptions::new().append(true).open(ticket);
  let _ = file.and_then(|mut file| std::io::Write::write_all(&mut file, format!("\n{mark}").as_bytes()));
}

/// The first of `seats` free now, taken without waiting, its ticket standing in the first one's queue under
/// `words` and marked seated from the moment it stands; none where every one is held.
pub(crate) fn take_free_seat(seats: &[PathBuf], words: &str) -> Option<HeldSeats> {
  stand_seats(seats.iter().map(PathBuf::as_path));

  let queue = queue_dir_of(seats.first()?);
  let _ = std::fs::create_dir_all(&queue);
  let (seat, file, ordinal) = free_seat(seats)?;
  let ticket = queue.join(ticket_name(Rank::Ordinary, None));

  stand_ticket(&ticket, &format!("{words}\n{SEATED_MARK}")).ok()?;

  Some(HeldSeats {
    seat,
    ordinal,
    _file: file,
    ticket,
  })
}

/// One of a lane's seats, the first of them the lane's queue's lock, or none where none could be had within
/// the wait: for a taker given the lane's deployment's seat, that seat first. Only the first ticket neither seated
/// nor passed for want of memory takes a seat.
pub fn take_seats(seats: &[PathBuf], wait_seconds: f64, mut wait: SeatWait<'_>) -> Option<HeldSeats> {
  let first = seats.first()?;
  let mut own = seats.to_vec();
  let front_seat = wait.deployment_seat.filter(|_| wait.front);

  stand_seats(own.iter().map(PathBuf::as_path).chain(wait.deployment_seat));

  let queue = queue_dir_of(first);
  let _ = std::fs::create_dir_all(&queue);
  let mut ticket = OwnTicket::stand(&queue, &wait.lock);
  let poll = wait.lock.poll.unwrap_or(Duration::from_millis(LANES.numbers.poll_milliseconds));
  let mut deadline = now_ms() + (wait_seconds.max(0.0) * 1000.0) as i64;

  let mut blocked = false;

  // As for one lock, a seat is only ever tried without waiting on it, so the kernel never hands one to a
  // taker over a ticket stood ahead of it meanwhile.
  loop {
    // Asked by every waiter, so each holds what was last read when its turn comes to judge.
    if let Some(count) = wait.seats {
      let now = seat_paths(first, count().max(1));

      if now.len() != own.len() {
        stand_seats(now.iter().map(PathBuf::as_path));
        own = now;
      }
    }

    ticket.raise(&queue, wait.lock.raise.as_mut());

    let mut ahead = ticket_ahead(&queue, &ticket.name, true);

    let look = if ahead.is_some() {
      Some(Look::Behind)
    } else if let Some(_gate) = enter_gate(wait.gate) {
      match open_seat(front_seat, &own, wait.seats.is_some()) {
        None => Some(Look::Full),
        Some((seat, file, ordinal)) => {
          // Read again with the seat in hand: a ticket may have stood ahead since the first reading.
          ahead = ticket_ahead(&queue, &ticket.name, true);

          if ahead.is_some() {
            Some(Look::Behind)
          } else {
            match (wait.spare)() {
              Spare::Start => {
                mark_ticket(&ticket.path, SEATED_MARK);

                return Some(HeldSeats {
                  seat,
                  ordinal,
                  _file: file,
                  ticket: ticket.path,
                });
              }
              // Marked once, so the time it may be passed for runs from when it was first short.
              answer => {
                if answer == Spare::Short && !blocked {
                  mark_ticket(&ticket.path, &format!("{BLOCKED_MARK}{}", now_ms()));
                  blocked = true;
                }

                Some(Look::Refused)
              }
            }
          }
        }
      }
    } else {
      None
    };

    if let Some(words) = look.and_then(|look| wait.looked.and_then(|looked| looked(look))) {
      reword_ticket(&ticket.path, &words);
    }

    if now_ms() >= deadline {
      let named = ahead.as_deref().filter(|name| !name.is_empty());
      let later = wait.lock.wait_on.as_mut().and_then(|wait_on| wait_on(named));

      // As for one lock: a moment already passed still waits, only none gives up.
      match later {
        Some(later) => deadline = later.max(now_ms() + poll_ms(poll)),
        None => {
          let _ = std::fs::remove_file(&ticket.path);

          return None;
        }
      }
    }

    let left = Duration::from_millis((deadline - now_ms()).max(0) as u64);

    std::thread::sleep(poll.min(left).max(Duration::from_millis(1)));
  }
}
