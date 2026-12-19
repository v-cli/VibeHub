use crate::{
    browser::{current_route, focus_element},
    metadata::{MetadataController, message},
    route::HashRoute,
};
use leptos::{prelude::*, task::spawn_local};
use std::collections::HashSet;
use vibehub_protocol::{MetadataFailure, MetadataOutcome, MetadataRequest};

#[derive(Clone)]
enum Phase {
    Idle,
    Preparing,
    Review {
        project_id: String,
        name: String,
        hidden: bool,
        review_id: String,
    },
    Saving,
}

#[derive(Clone, Copy)]
pub(crate) struct VisibilityController {
    metadata: MetadataController,
    phase: RwSignal<Phase>,
    source: RwSignal<Option<HashRoute>>,
    epoch: RwSignal<u64>,
    notice: RwSignal<Option<Notice>>,
    blocked: RwSignal<HashSet<String>>,
}

#[derive(Clone, Copy)]
enum Notice {
    Error(MetadataFailure),
    Verified(bool),
    Unknown,
}

impl VisibilityController {
    pub fn new(metadata: MetadataController) -> Self {
        Self {
            metadata,
            phase: RwSignal::new(Phase::Idle),
            source: RwSignal::new(None),
            epoch: RwSignal::new(0),
            notice: RwSignal::new(None),
            blocked: RwSignal::new(HashSet::new()),
        }
    }

    pub fn busy(self) -> bool {
        !matches!(self.phase.get(), Phase::Idle)
    }
    pub fn blocked(self, id: &str) -> bool {
        self.blocked.with(|ids| ids.contains(id))
    }

    fn discard(self, project_id: String, review_id: String) {
        spawn_local(async move {
            let _ = self
                .metadata
                .request(MetadataRequest::Discard {
                    project_id,
                    review_id,
                })
                .await;
        });
    }

    pub fn leave(self) {
        self.source.set(None);
        self.epoch.update(|epoch| *epoch += 1);
        let phase = self.phase.get_untracked();
        if matches!(phase, Phase::Saving) {
            return;
        }
        if let Phase::Review {
            project_id,
            review_id,
            ..
        } = phase
        {
            self.discard(project_id, review_id);
        }
        self.phase.set(Phase::Idle);
        if self
            .notice
            .with_untracked(|notice| matches!(notice, Some(Notice::Error(_))))
        {
            self.notice.set(None);
        }
    }

    pub fn prepare(self, project_id: String, hidden: bool) {
        let source = current_route();
        if !matches!(self.phase.get_untracked(), Phase::Idle)
            || self.blocked.with_untracked(|ids| ids.contains(&project_id))
        {
            return;
        }
        if hidden {
            if source.path != "/project-center"
                || crate::browser::project_id(&source).as_ref() != Some(&project_id)
            {
                return;
            }
        } else if source.path != "/projects" {
            return;
        }
        self.source.set(Some(source.clone()));
        self.phase.set(Phase::Preparing);
        self.notice.set(None);
        let epoch = self.epoch.get_untracked();
        spawn_local(async move {
            let result = self
                .metadata
                .request(MetadataRequest::PrepareVisibility {
                    project_id: project_id.clone(),
                    hidden,
                })
                .await;
            let attached =
                self.epoch.try_get_untracked() == Some(epoch) && current_route() == source;
            if let Some(Ok(MetadataOutcome::VisibilityPrepared {
                project_id: actual,
                name,
                hidden: next,
                review_id,
            })) = result
            {
                if attached && actual == project_id && next == hidden && !review_id.is_empty() {
                    self.phase.set(Phase::Review {
                        project_id,
                        name,
                        hidden,
                        review_id,
                    });
                    request_animation_frame(|| focus_element("#visibility-review-title"));
                } else {
                    self.discard(project_id, review_id);
                    if attached {
                        self.failed(MetadataFailure::Unavailable);
                    }
                }
            } else if attached {
                self.failed(
                    result
                        .and_then(Result::err)
                        .unwrap_or(MetadataFailure::Unavailable),
                );
            }
        });
    }

    fn failed(self, error: MetadataFailure) {
        self.phase.set(Phase::Idle);
        self.notice.set(Some(Notice::Error(error)));
    }

    fn confirm(self, refresh: Callback<String>) {
        if !self
            .source
            .with_untracked(|source| source.as_ref() == Some(&current_route()))
        {
            return;
        }
        let Phase::Review {
            project_id,
            hidden,
            review_id,
            ..
        } = self.phase.get_untracked()
        else {
            return;
        };
        self.phase.set(Phase::Saving);
        spawn_local(async move {
            match self
                .metadata
                .request(MetadataRequest::Confirm {
                    project_id: project_id.clone(),
                    review_id,
                })
                .await
            {
                Some(Ok(MetadataOutcome::VisibilityUpdated {
                    project_id: actual,
                    hidden: next,
                })) if actual == project_id && next == hidden => {
                    self.notice.set(Some(Notice::Verified(hidden)));
                    refresh.run(project_id);
                }
                Some(Err(error)) => self.notice.set(Some(Notice::Error(error))),
                _ => {
                    self.blocked.update(|ids| {
                        ids.insert(project_id.clone());
                    });
                    self.notice.set(Some(Notice::Unknown));
                    refresh.run(project_id);
                }
            }
            self.phase.set(Phase::Idle);
        });
    }
}

#[component]
pub(crate) fn VisibilityReview(
    controller: VisibilityController,
    refresh: Callback<String>,
) -> impl IntoView {
    view! {
        <section id="visibility-panel" aria-label="Project visibility review">
            {move || controller.notice.get().map(|notice| match notice {
                Notice::Verified(hidden) => view! { <p id="visibility-verified" role="status">{if hidden { "Project hidden. Files and Pairs were not changed." } else { "Project restored. Open it explicitly to select it." }}</p> }.into_any(),
                Notice::Unknown => view! { <p role="alert">"Visibility could not be verified. It may already be saved. Check the project lists; do not retry from this session."</p> }.into_any(),
                Notice::Error(error) => view! { <p role="alert">{message(error)}</p> }.into_any(),
            })}
            {move || match controller.phase.get() {
                Phase::Preparing => view! { <p role="status">"Reading project visibility…"</p><button id="visibility-cancel" on:click=move |_| controller.leave()>"Cancel"</button> }.into_any(),
                Phase::Review { name, hidden, .. } => view! {
                    <h2 id="visibility-review-title" tabindex="-1">{if hidden { "Review hiding project" } else { "Review restoring project" }}</h2>
                    <p>{name}</p>
                    <p>{if hidden { "Remove this project from visible Atlas views and clear its selection. No files, Git data, snapshots or VR Pairs are changed." }
                        else { "Return this project to the visible catalog without selecting it. No files or VR Pairs are changed." }}</p>
                    <div class="catalog-nav">
                        <button id="visibility-confirm" on:click=move |_| controller.confirm(refresh)>{if hidden { "Confirm hide" } else { "Confirm restore" }}</button>
                        <button id="visibility-cancel" on:click=move |_| { controller.leave(); request_animation_frame(|| focus_element("#visibility-hide, [data-restore-project]")); }>"Cancel"</button>
                    </div>
                }.into_any(),
                Phase::Saving => view! { <p role="status">"Updating and verifying project visibility…"</p> }.into_any(),
                Phase::Idle => ().into_any(),
            }}
        </section>
    }
}
