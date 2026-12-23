pub mod admin_comms;
pub mod dev_devops;
pub mod finance_ops;
pub mod visual_recovery;
pub mod web_browser;
pub mod windows_native;

use crate::schema::{Domain, TaskSpec, Tier};

/// Returns all 60 registered tasks across the 6 workforce domains.
#[must_use]
pub fn all_tasks() -> Vec<TaskSpec> {
    let mut tasks = Vec::with_capacity(60);
    tasks.extend(finance_ops::tasks());
    tasks.extend(dev_devops::tasks());
    tasks.extend(web_browser::tasks());
    tasks.extend(windows_native::tasks());
    tasks.extend(admin_comms::tasks());
    tasks.extend(visual_recovery::tasks());
    tasks
}

/// Filters tasks by suite (`smoke`, `core`, `full`), domain, tier, offline flag, and/or exact id.
#[must_use]
pub fn filter_tasks(
    suite: &str,
    domain: Option<Domain>,
    tier: Option<Tier>,
    offline_only: bool,
    task_id: Option<&str>,
) -> Vec<TaskSpec> {
    let all = all_tasks();
    if let Some(id) = task_id {
        return all.into_iter().filter(|t| t.id == id).collect();
    }
    all.into_iter()
        .filter(|t| match suite {
            "smoke" => t.smoke,
            "core" => !t.live_web,
            _ => true,
        })
        .filter(|t| !offline_only || !t.live_web)
        .filter(|t| domain.is_none_or(|d| t.domain == d))
        .filter(|t| tier.is_none_or(|ti| t.tier == ti))
        .collect()
}

/// Looks up a single task by ID.
#[must_use]
pub fn find_task(id: &str) -> Option<TaskSpec> {
    all_tasks().into_iter().find(|t| t.id == id)
}
