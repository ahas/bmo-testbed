//! The testbed's core: what every verb of the testbed stands on (docs/testbed.md). The ticket-queue lock
//! every lane is held through and the lanes' turns taken on it, the repository's close line, the
//! languages a command is run and read by, a Cargo lock's path packages brought to their manifests, the
//! head of a repository's main branch, its main copies, the lock a repository's worktree commands run under, one run and its
//! result, where a run is placed, the memory a run is given again for, what each command takes of that
//! memory, how long each command's turns waited and ran, each test
//! file's kept runs and what they say of a command never run, the place a job keeps for its next test, the mark that keeps a deployment's release build
//! from the prune, the set's version names, the watch that ends a held command fallen silent, what a stopped compile left in a
//! build directory, the line naming
//! a command that was not there, the witness a run tells its record through, the
//! scopes of the service manager and the fence a step runs in, the
//! verb over them, and the policy every number and word of theirs is read from.

pub mod account;
pub mod ahead;
pub mod answer;
pub mod artifact;
pub mod call_runs;
pub mod cargo_lock;
pub mod close_line;
pub mod close_order;
pub mod close_wait;
pub mod command_record;
pub mod declaration;
pub mod digest;
pub mod env_file;
pub mod events;
pub mod expected;
pub mod fence;
pub mod file_runs;
pub mod identity;
pub mod lane_settings;
pub mod languages;
pub mod left_state;
pub mod leftovers;
pub mod logs;
pub mod machine_hook;
pub mod main_branch;
pub mod main_copy;
pub mod memory;
pub mod memory_gate;
pub mod memory_held;
pub mod missing;
pub mod open_files;
pub mod over_line;
pub mod owed;
pub mod placement;
pub mod places;
pub mod policy;
pub mod process;
pub mod queue;
pub mod release_target;
pub mod run;
pub mod scratch;
pub mod short_run;
pub mod silence;
pub mod slow_library;
pub mod step_fence;
pub mod stop;
pub mod test_runs;
pub mod turn;
pub mod turn_runs;
pub mod verb;
pub mod version;
pub mod witness;
pub mod worktrees;
