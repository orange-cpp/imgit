//! The pending interactive rebase of a repository tab.

use imgit_git::{Author, RebaseStep, Sha};

/// Git's on-disk rebase, independent of the interactive plan editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebaseProgress {
    pub branch: String,
    pub onto: String,
    pub step: Option<(usize, usize)>,
    pub message: String,
}

impl RebaseProgress {
    pub(super) fn read(repo: &imgit_git::Repository) -> Self {
        let git = repo.git_dir();
        let merge = git.join("rebase-merge");
        let (dir, current, total) = if merge.is_dir() {
            (merge, "msgnum", "end")
        } else {
            (git.join("rebase-apply"), "next", "last")
        };
        let read = |name: &str| {
            std::fs::read_to_string(dir.join(name))
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        };
        let number = |name| read(name)?.parse::<usize>().ok();
        let head = read("head-name").unwrap_or_default();
        let message = std::fs::read_to_string(git.join("MERGE_MSG"))
            .ok()
            .filter(|text| !text.trim().is_empty())
            .or_else(|| read("message"))
            .or_else(|| read("final-commit"))
            .unwrap_or_default();
        Self {
            branch: head
                .strip_prefix("refs/heads/")
                .unwrap_or("HEAD")
                .to_owned(),
            onto: read("onto").unwrap_or_default(),
            step: number(current).zip(number(total)),
            message: message.trim().replace("\r\n", "\n"),
        }
    }
}

/// One commit of a rebase plan: what to do with it, and what the list shows of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRow {
    pub step: RebaseStep,
    pub summary: String,
    pub author: Author,
}

/// A pending interactive rebase.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RebasePlan {
    pub active: bool,
    pub base: Sha,
    pub base_label: String,
    /// The branch being rebased.
    pub head_label: String,
    /// Oldest first.
    pub steps: Vec<PlanRow>,
    /// The step the keyboard acts on.
    pub selected: Option<usize>,
    /// The step whose message is being edited (reword).
    pub editing: Option<usize>,
    /// The plan as it started, for Reset.
    pub original_steps: Vec<PlanRow>,
}

impl RebasePlan {
    /// Swaps steps `a` and `b` (with their summaries and authors).
    ///
    /// # Panics
    ///
    /// When `a` or `b` is not a step.
    pub fn swap_steps(&mut self, a: usize, b: usize) {
        self.steps.swap(a, b);
    }

    /// Back to the plan as it started, nothing selected or being edited.
    pub fn reset(&mut self) {
        self.steps.clone_from(&self.original_steps);
        self.selected = None;
        self.editing = None;
    }
}
