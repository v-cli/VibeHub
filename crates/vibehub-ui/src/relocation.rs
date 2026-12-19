use crate::{
    browser::{current_route, focus_element, project_id},
    metadata::{MetadataController, message},
    route::HashRoute,
};
use leptos::{prelude::*, task::spawn_local};
use std::collections::HashMap;
use vibehub_protocol::*;

#[derive(Clone)]
enum Phase {
    Closed,
    Loading,
    Form(Vec<RegistrationWorkspace>),
    Preparing,
    Review(String, ProjectRelocation),
    Saving(String),
}

#[derive(Clone, Copy)]
enum Notice {
    Verified,
    Unknown,
    Error(MetadataFailure),
}

#[derive(Clone, Copy)]
pub(crate) struct RelocationController {
    metadata: MetadataController,
    phase: RwSignal<Phase>,
    source: RwSignal<Option<HashRoute>>,
    epoch: RwSignal<u64>,
    notices: RwSignal<HashMap<String, Notice>>,
    destination: RwSignal<String>,
}

impl RelocationController {
    pub fn new(metadata: MetadataController) -> Self {
        Self {
            metadata,
            phase: RwSignal::new(Phase::Closed),
            source: RwSignal::new(None),
            epoch: RwSignal::new(0),
            notices: RwSignal::new(HashMap::new()),
            destination: RwSignal::new(String::new()),
        }
    }

    pub fn saving(self, id: &str) -> bool {
        self.phase
            .with(|phase| matches!(phase, Phase::Saving(owner) if owner == id))
    }

    fn attached(self, epoch: u64) -> bool {
        self.epoch.try_get_untracked() == Some(epoch)
            && self
                .source
                .with_untracked(|route| route.as_ref() == Some(&current_route()))
    }

    fn discard(self, id: String, review_id: String) {
        spawn_local(async move {
            let _ = self
                .metadata
                .request(MetadataRequest::Discard {
                    project_id: id,
                    review_id,
                })
                .await;
        });
    }

    pub fn leave(self) {
        self.source.set(None);
        self.epoch.update(|value| *value += 1);
        match self.phase.get_untracked() {
            Phase::Saving(_) => return,
            Phase::Review(review_id, data) => self.discard(data.project_id, review_id),
            _ => {}
        }
        self.phase.set(Phase::Closed);
    }

    fn open(self, id: String) {
        let route = current_route();
        if route.path != "/project-center"
            || project_id(&route).as_ref() != Some(&id)
            || !matches!(self.phase.get_untracked(), Phase::Closed)
            || self
                .notices
                .with_untracked(|notices| matches!(notices.get(&id), Some(Notice::Unknown)))
        {
            return;
        }
        self.notices.update(|notices| {
            notices.remove(&id);
        });
        self.source.set(Some(route));
        self.destination.set(String::new());
        self.phase.set(Phase::Loading);
        let epoch = self.epoch.get_untracked();
        spawn_local(async move {
            let result = self
                .metadata
                .request(MetadataRequest::RelocationOptions {
                    project_id: id.clone(),
                })
                .await;
            if !self.attached(epoch) {
                return;
            }
            match result {
                Some(Ok(MetadataOutcome::RelocationOptions {
                    project_id,
                    workspaces,
                    ..
                })) if project_id == id => {
                    self.phase.set(Phase::Form(workspaces));
                    request_animation_frame(|| {
                        focus_element("#relocation-workspace, #relocation-cancel")
                    });
                }
                Some(Err(error)) => self.finish(id, Notice::Error(error)),
                _ => self.finish(id, Notice::Error(MetadataFailure::Unavailable)),
            }
        });
    }

    fn prepare(self) {
        let epoch = self.epoch.get_untracked();
        let workspace_id = self.destination.get_untracked();
        let Phase::Form(workspaces) = self.phase.get_untracked() else {
            return;
        };
        let Some(id) = project_id(&current_route()).filter(|_| self.attached(epoch)) else {
            return;
        };
        let Some(workspace) = workspaces
            .iter()
            .find(|root| root.id == workspace_id)
            .cloned()
        else {
            return;
        };
        self.notices.update(|notices| {
            notices.remove(&id);
        });
        self.phase.set(Phase::Preparing);
        spawn_local(async move {
            let result = self
                .metadata
                .request(MetadataRequest::PrepareRelocation {
                    project_id: id.clone(),
                    workspace_id,
                })
                .await;
            let attached = self.attached(epoch);
            match result {
                Some(Ok(MetadataOutcome::RelocationPrepared {
                    review_id,
                    relocation,
                })) => {
                    if attached
                        && relocation.project_id == id
                        && relocation.destination.workspace == workspace
                        && !review_id.is_empty()
                    {
                        self.phase.set(Phase::Review(review_id, relocation));
                        request_animation_frame(|| focus_element("#relocation-review-title"));
                    } else {
                        self.discard(id.clone(), review_id);
                        if attached {
                            self.finish(id, Notice::Error(MetadataFailure::Conflict));
                        }
                    }
                }
                Some(Err(error)) if attached => {
                    self.notices.update(|notices| {
                        notices.insert(id, Notice::Error(error));
                    });
                    self.phase.set(Phase::Form(workspaces));
                    request_animation_frame(|| focus_element("#relocation-workspace"));
                }
                _ if attached => self.finish(id, Notice::Error(MetadataFailure::Unavailable)),
                _ => {}
            }
        });
    }

    fn finish(self, id: String, notice: Notice) {
        self.notices.update(|notices| {
            notices.insert(id, notice);
        });
        self.phase.set(Phase::Closed);
    }

    fn confirm(self, refresh: Callback<String>) {
        let Phase::Review(review_id, expected) = self.phase.get_untracked() else {
            return;
        };
        let epoch = self.epoch.get_untracked();
        if !self.attached(epoch) {
            return;
        }
        let id = expected.project_id.clone();
        self.phase.set(Phase::Saving(id.clone()));
        spawn_local(async move {
            let result = self
                .metadata
                .request(MetadataRequest::Confirm {
                    project_id: id.clone(),
                    review_id,
                })
                .await;
            let notice = match result {
                Some(Ok(MetadataOutcome::Relocated(actual))) if actual == expected => {
                    Notice::Verified
                }
                Some(Err(error)) => Notice::Error(error),
                _ => Notice::Unknown,
            };
            if !matches!(notice, Notice::Error(_)) {
                refresh.run(id.clone());
            }
            self.finish(id, notice);
            if self.attached(epoch) {
                request_animation_frame(|| focus_element("#relocation-result"));
            }
        });
    }
}

#[component]
pub(crate) fn RelocationPanel(
    controller: RelocationController,
    project: RwSignal<Option<String>>,
    available: Signal<bool>,
    refresh: Callback<String>,
) -> impl IntoView {
    let notice = move || {
        project.with(|id| {
            controller
                .notices
                .with(|notices| notices.get(id.as_ref()?).copied())
        })
    };
    let cancel = move |_| {
        controller.leave();
        if let Some(id) = project.get_untracked() {
            controller.notices.update(|notices| {
                notices.remove(&id);
            });
        }
        request_animation_frame(|| focus_element("#relocation-open"));
    };
    view! {
        <section id="relocation-panel" aria-label="Project relocation">
            {move || notice().map(|notice| match notice {
                Notice::Verified => view! { <p id="relocation-result" tabindex="-1" role="status">"Project location verified. Pair matches are checked again; select a matching Pair explicitly."</p> }.into_any(),
                Notice::Unknown => view! { <p id="relocation-result" tabindex="-1" role="alert">"The new location could not be verified. The index may already have changed. Check project diagnostics and Pair matches; do not retry from this session."</p> }.into_any(),
                Notice::Error(error) => view! { <p id="relocation-result" tabindex="-1" role="alert">{message(error)}</p> }.into_any(),
            })}
            {move || match controller.phase.get() {
                Phase::Closed => view! {
                    <button id="relocation-open" disabled=move || !available.get() || matches!(notice(), Some(Notice::Unknown)) on:click=move |_| {
                        if let Some(id) = project.get_untracked() { controller.open(id); }
                    }>"Relocate project"</button>
                }.into_any(),
                Phase::Loading | Phase::Preparing => view! {
                    <p role="status">"Checking registered workspaces and folders…"</p>
                    <button id="relocation-cancel" on:click=cancel>"Cancel"</button>
                }.into_any(),
                Phase::Form(workspaces) => view! {
                    <p>"Select another registered workspace. Atlas looks for an existing folder with the same name; it does not move or create folders."</p>
                    {if workspaces.is_empty() { view! { <p role="status">"No other usable workspace is registered."</p> }.into_any() } else { view! {
                        <label for="relocation-workspace">"Destination workspace"</label>
                        <select id="relocation-workspace" prop:value=move || controller.destination.get() on:change=move |event| controller.destination.set(event_target_value(&event))>
                            <option value="">"Choose a workspace"</option>
                            {workspaces.into_iter().map(|root| view! { <option value=root.id>{format!("{} · {}", root.name, root.path)}</option> }).collect_view()}
                        </select>
                        <button id="relocation-prepare" disabled=move || controller.destination.with(String::is_empty) on:click=move |_| controller.prepare()>"Review location"</button>
                    }.into_any() }}
                    <button id="relocation-cancel" on:click=cancel>"Cancel"</button>
                }.into_any(),
                Phase::Review(_, data) => view! {
                    <h2 id="relocation-review-title" tabindex="-1">"Review project relocation"</h2>
                    <dl>
                        <dt>"Current workspace"</dt><dd>{data.previous.workspace.name}" · "{data.previous.workspace.path}</dd>
                        <dt>"Current recorded folder"</dt><dd id="relocation-before">{data.previous.folder}</dd>
                        <dt>"Destination workspace"</dt><dd>{data.destination.workspace.name}" · "{data.destination.workspace.path}</dd>
                        <dt>"Resolved destination folder"</dt><dd id="relocation-after">{data.destination.folder}</dd>
                    </dl>
                    <p>"Changes only this project’s catalog location and clears observations of the previous folder. Files, Git, snapshots, VR Pairs and baselines are not changed."</p>
                    <div class="catalog-nav">
                        <button id="relocation-confirm" on:click=move |_| controller.confirm(refresh)>"Confirm relocation"</button>
                        <button id="relocation-cancel" on:click=cancel>"Cancel"</button>
                    </div>
                }.into_any(),
                Phase::Saving(_) => view! { <p role="status">"Updating and verifying the project location…"</p> }.into_any(),
            }}
        </section>
    }
}
