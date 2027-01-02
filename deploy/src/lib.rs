//! A repository's releases on the machine it runs on (docs/deploy.md): the commands a deployment runs, the
//! guarded removal, the machine's deployment line and a deployment asked again or cancelled, the deploy history's lines, the deploy tree's record and its unit links, the releases and the link flip, a deploy
//! tree still a directory adopted, the build tree, the transient unit a deploy run stands in, the machine's
//! restart turn, the wait for the service to come up and the rollback where it does not, the probe of a console
//! face, the run's progress record, the live releases, the holds a deployment waits on, whether another service was restarting, the backups with their upload, and a repository's deployment taken off the machine again.

pub mod adopt;
pub mod again;
pub mod artifact_deploy;
pub mod backup;
pub mod boot;
pub mod console;
pub mod deployment;
pub mod expansion;
pub mod going_back;
pub mod history;
pub mod hold;
pub mod line;
pub mod live;
pub mod others;
pub mod pack;
pub mod progress;
pub mod release;
pub mod removal;
pub mod remove;
pub mod restart_turn;
pub mod rollback;
pub mod run;
pub mod settings;
pub mod sources;
pub mod tree;
pub mod unit;
pub mod upload;
