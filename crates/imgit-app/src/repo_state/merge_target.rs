//! The checked-out branch's merge preview against this repository's chosen base branch.

use imgit_git::{History, MergePreview, Ref, RefType, Repository, Sha};

use super::RepoState;
use crate::job::Job;

const CONFIG: &str = "imgit.mergeTarget";

#[derive(Default)]
pub struct MergeTarget {
    /// Full ref names distinguish a local branch from a remote-tracking branch of the same name.
    pub configured: Option<String>,
    pub reference: Option<String>,
    pub result: Option<Result<MergePreview, String>>,
    tips: Option<(Sha, Sha)>,
    job: Job<Result<MergePreview, String>>,
}

fn automatic(repo: &Repository, history: &History) -> Option<String> {
    let head = history.refs.iter().find(|r| r.is_head)?;
    let upstream = head.upstream.as_ref().and_then(|name| {
        history
            .refs
            .iter()
            .find(|r| r.ref_type == RefType::RemoteBranch && r.name == *name)
    });
    let remote = upstream.map(|r| r.remote.as_str()).or_else(|| {
        history
            .remotes
            .iter()
            .find(|r| r.name == "origin")
            .or_else(|| history.remotes.first())
            .map(|r| r.name.as_str())
    });
    let exists = |name: &String| history.refs.iter().any(|r| &r.full_name == name);
    if let Some(remote) = remote {
        let target = repo.remote_default_ref(remote).filter(exists).or_else(|| {
            ["main", "master"]
                .iter()
                .map(|name| format!("refs/remotes/{remote}/{name}"))
                .find(exists)
        });
        if target.is_some() {
            return target;
        }
    }
    repo.default_branch(remote.unwrap_or("origin"))
        .map(|name| format!("refs/heads/{name}"))
        .filter(|name| name != &head.full_name)
        .or_else(|| upstream.map(|r| r.full_name.clone()))
}

impl MergeTarget {
    pub(super) fn refresh(&mut self, repo: &Repository, history: &History) {
        self.configured = repo.config_string(CONFIG);
        self.reference = self.configured.clone().or_else(|| automatic(repo, history));
        let target = self.reference.as_ref().and_then(|name| {
            history
                .refs
                .iter()
                .find(|r| &r.full_name == name && is_branch(r))
        });
        let tips = history
            .head_branch
            .as_ref()
            .and(history.head_sha.as_ref())
            .zip(target)
            .map(|(head, target)| (head.clone(), target.target.clone()));
        if self.tips.is_some() && self.tips == tips {
            return;
        }
        self.job.cancel();
        self.tips = tips.clone();
        self.result = None;
        if let Some((head, target)) = tips {
            if head == target {
                self.result = Some(Ok(MergePreview::UpToDate));
            } else {
                let path = repo.workdir().to_owned();
                self.job = Job::spawn(move || {
                    Repository::open(path)
                        .and_then(|repo| repo.preview_merge(&head, &target))
                        .map_err(|e| e.to_string())
                });
            }
        } else if self.reference.is_some() {
            self.result = Some(Err(
                "The branch or its merge target is unavailable.".to_owned()
            ));
        }
    }

    /// Collects the preview if ready. Returns true while another redraw is needed.
    pub fn poll(&mut self) -> bool {
        if !self.job.is_running() {
            return false;
        }
        if let Some(result) = self.job.poll() {
            self.result = Some(result);
        } else if !self.job.is_running() {
            self.result = Some(Err("The merge preview did not finish.".to_owned()));
        }
        self.job.is_running()
    }
}

fn is_branch(r: &Ref) -> bool {
    matches!(r.ref_type, RefType::LocalBranch | RefType::RemoteBranch)
}

impl RepoState {
    pub fn set_merge_target(&mut self, reference: Option<&str>) -> imgit_git::Result<()> {
        if let Some(name) = reference
            && !self.find_ref(name).is_some_and(is_branch)
        {
            return Err(imgit_git::Error::Message(format!(
                "Branch {name} is unavailable."
            )));
        }
        self.repo.set_local_config(CONFIG, reference)?;
        self.merge_target.refresh(&self.repo, &self.history);
        Ok(())
    }
}
