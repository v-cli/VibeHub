use crate::browser::{current_route, focus_element, project_id};
use crate::route::HashRoute;
use leptos::{prelude::*, task::spawn_local};
use std::collections::HashSet;
use vibehub_fixtures::SimHandoff;
use vibehub_protocol::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/desktop.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = metadataAtlas)]
    async fn metadata_atlas(request: JsValue) -> Result<JsValue, JsValue>;
}

#[derive(Clone)]
enum Phase {
    Closed,
    Loading,
    Form(MetadataSnapshot),
    Preparing,
    Review {
        review_id: String,
        expected: MetadataSnapshot,
        proposed: MetadataValues,
    },
    Saving,
    Reload,
}

#[derive(Clone, Copy)]
pub(crate) struct MetadataController {
    desktop: bool,
    simulation: RwSignal<SimHandoff>,
    phase: RwSignal<Phase>,
    source: RwSignal<Option<HashRoute>>,
    generation: RwSignal<u64>,
    name: RwSignal<String>,
    labels: RwSignal<String>,
    favorite: RwSignal<bool>,
    error: RwSignal<Option<MetadataFailure>>,
    saved: RwSignal<Option<String>>,
    blocked: RwSignal<HashSet<String>>,
}

impl MetadataController {
    pub(crate) fn new(desktop: bool, simulation: RwSignal<SimHandoff>) -> Self {
        Self {
            desktop,
            simulation,
            phase: RwSignal::new(Phase::Closed),
            source: RwSignal::new(None),
            generation: RwSignal::new(0),
            name: RwSignal::new(String::new()),
            labels: RwSignal::new(String::new()),
            favorite: RwSignal::new(false),
            error: RwSignal::new(None),
            saved: RwSignal::new(None),
            blocked: RwSignal::new(HashSet::new()),
        }
    }

    pub(crate) async fn request(self, request: MetadataRequest) -> Option<MetadataResult> {
        if self.desktop {
            let wire = serde_wasm_bindgen::to_value(&request).ok()?;
            serde_wasm_bindgen::from_value(metadata_atlas(wire).await.ok()?).ok()
        } else {
            let now = window().performance().map_or(0, |clock| clock.now() as u64);
            self.simulation
                .try_update(|fixture| fixture.metadata(request, now))
        }
    }

    fn discard(self, project_id: String, review_id: String) {
        spawn_local(async move {
            let _ = self
                .request(MetadataRequest::Discard {
                    project_id,
                    review_id,
                })
                .await;
        });
    }

    pub(crate) fn leave(self) {
        self.source.set(None);
        let state = self.phase.get_untracked();
        // A submitted confirmation cannot be cancelled. Its outcome remains
        // associated only with the original project and never opens another view.
        if matches!(state, Phase::Saving) {
            return;
        }
        self.generation.update(|value| *value += 1);
        self.phase.set(Phase::Closed);
        self.error.set(None);
        if let Phase::Review {
            review_id,
            expected,
            ..
        } = state
        {
            self.discard(expected.project_id, review_id);
        }
    }

    fn attached(self) -> bool {
        let route = current_route();
        self.source.with_untracked(|source| {
            route.path == "/project-center" && source.as_ref() == Some(&route)
        })
    }

    fn open(self, id: String) {
        let route = current_route();
        if route.path != "/project-center"
            || project_id(&route).as_deref() != Some(&id)
            || self.blocked.with_untracked(|ids| ids.contains(&id))
            || !matches!(self.phase.get_untracked(), Phase::Closed | Phase::Reload)
        {
            return;
        }
        self.source.set(Some(route));
        self.saved.set(None);
        self.error.set(None);
        self.phase.set(Phase::Loading);
        let generation = self.generation.get_untracked();
        spawn_local(async move {
            let result = self
                .request(MetadataRequest::Load {
                    project_id: id.clone(),
                })
                .await;
            if self.generation.try_get_untracked() != Some(generation) || !self.attached() {
                return;
            }
            match result {
                Some(Ok(MetadataOutcome::Loaded(snapshot))) if snapshot.project_id == id => {
                    self.name.set(snapshot.values.name.clone());
                    self.labels.set(snapshot.values.labels.join("\n"));
                    self.favorite.set(snapshot.values.favorite);
                    self.phase.set(Phase::Form(snapshot));
                    request_animation_frame(|| focus_element("#metadata-name"));
                }
                Some(Err(error)) => self.reload(error),
                _ => self.reload(MetadataFailure::Unavailable),
            }
        });
    }

    fn prepare(self) {
        if !self.attached() {
            return;
        }
        let Phase::Form(expected) = self.phase.get_untracked() else {
            return;
        };
        let proposed = MetadataValues {
            name: self.name.get_untracked().trim().to_owned(),
            labels: self.labels.with_untracked(|value| {
                value
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(str::to_owned)
                    .collect()
            }),
            favorite: self.favorite.get_untracked(),
        };
        if let Err(error) = proposed.validate() {
            self.error.set(Some(error));
            return;
        }
        self.error.set(None);
        self.phase.set(Phase::Preparing);
        let generation = self.generation.get_untracked();
        spawn_local(async move {
            let result = self
                .request(MetadataRequest::Prepare {
                    expected: expected.clone(),
                    proposed: proposed.clone(),
                })
                .await;
            let attached =
                self.generation.try_get_untracked() == Some(generation) && self.attached();
            match result {
                Some(Ok(MetadataOutcome::Prepared {
                    review_id,
                    expected: previous,
                    proposed: next,
                })) => {
                    if attached && previous == expected && next == proposed && !review_id.is_empty()
                    {
                        self.phase.set(Phase::Review {
                            review_id,
                            expected,
                            proposed,
                        });
                        request_animation_frame(|| focus_element("#metadata-review-title"));
                    } else {
                        self.discard(expected.project_id, review_id);
                        if attached {
                            self.reload(MetadataFailure::Conflict);
                        }
                    }
                }
                Some(Err(MetadataFailure::Conflict | MetadataFailure::NotFound)) if attached => {
                    self.reload(MetadataFailure::Conflict)
                }
                Some(Err(error)) if attached => {
                    self.error.set(Some(error));
                    self.phase.set(Phase::Form(expected));
                }
                _ if attached => self.reload(MetadataFailure::Unavailable),
                _ => {}
            }
        });
    }

    fn reload(self, error: MetadataFailure) {
        self.error.set(Some(error));
        self.phase.set(Phase::Reload);
        request_animation_frame(|| focus_element("#metadata-reload"));
    }

    fn edit(self) {
        if self.attached()
            && let Phase::Review {
                review_id,
                expected,
                ..
            } = self.phase.get_untracked()
        {
            self.discard(expected.project_id.clone(), review_id);
            self.phase.set(Phase::Form(expected));
            request_animation_frame(|| focus_element("#metadata-name"));
        }
    }

    fn confirm(self, refresh: Callback<String>) {
        if !self.attached() {
            return;
        }
        let Phase::Review {
            review_id,
            expected,
            proposed,
        } = self.phase.get_untracked()
        else {
            return;
        };
        let id = expected.project_id;
        self.phase.set(Phase::Saving);
        spawn_local(async move {
            match self
                .request(MetadataRequest::Confirm {
                    project_id: id.clone(),
                    review_id,
                })
                .await
            {
                Some(Ok(MetadataOutcome::Updated(actual)))
                    if actual.project_id == id && actual.values == proposed =>
                {
                    self.saved.set(Some(id.clone()));
                    self.phase.set(Phase::Closed);
                    refresh.run(id);
                }
                Some(Err(error)) if self.attached() => self.reload(error),
                Some(Err(_)) => self.phase.set(Phase::Closed),
                _ => {
                    self.blocked.update(|ids| {
                        ids.insert(id.clone());
                    });
                    self.phase.set(Phase::Closed);
                    refresh.run(id);
                }
            }
        });
    }
}

pub(crate) fn message(error: MetadataFailure) -> &'static str {
    match error {
        MetadataFailure::NotFound => "The registered project is no longer available.",
        MetadataFailure::InvalidName => {
            "Enter a name of 1–160 UTF-8 bytes with no control characters."
        }
        MetadataFailure::InvalidLabels => {
            "Enter up to 16 distinct labels, one per line, each up to 64 UTF-8 bytes."
        }
        MetadataFailure::Unchanged => "The proposed value is unchanged.",
        MetadataFailure::WorkspaceUnavailable => {
            "The selected workspace is unavailable or disabled."
        }
        MetadataFailure::FolderUnavailable => {
            "No readable same-name folder exists in the chosen workspace."
        }
        MetadataFailure::OutsideWorkspace => {
            "The resolved folder must be inside the selected workspace."
        }
        MetadataFailure::Duplicate => "The destination folder is already registered.",
        MetadataFailure::PendingHandoff => {
            "Resolve the pending handoff before relocating this project."
        }
        MetadataFailure::Conflict => {
            "The reviewed scope changed or is busy. Nothing was overwritten. Reopen and review again."
        }
        MetadataFailure::ReviewExpired => {
            "The review expired or was already used. Reopen and review again."
        }
        MetadataFailure::Unavailable => {
            "Metadata could not be read or reviewed. No success was assumed."
        }
    }
}

fn fields(values: MetadataValues) -> impl IntoView {
    view! {
        <dl>
            <dt>"Name"</dt><dd>{values.name}</dd>
            <dt>"Labels"</dt><dd>{if values.labels.is_empty() { "None".into() } else { values.labels.join(" · ") }}</dd>
            <dt>"Favorite"</dt><dd>{if values.favorite { "Yes" } else { "No" }}</dd>
        </dl>
    }
}

#[component]
pub(crate) fn ProjectMetadata(
    controller: MetadataController,
    project: RwSignal<Option<String>>,
    available: Signal<bool>,
    refresh: Callback<String>,
) -> impl IntoView {
    let open = move |_| {
        if let Some(id) = project.get_untracked() {
            controller.open(id);
        }
    };
    let cancel = move |_| {
        controller.leave();
        request_animation_frame(|| focus_element("#metadata-open"));
    };
    let blocked = move || {
        project.with(|id| {
            id.as_ref()
                .is_some_and(|id| controller.blocked.with(|ids| ids.contains(id)))
        })
    };
    view! {
        <section id="project-metadata" aria-label="Project metadata">
            {move || controller.error.get().map(|error| view! { <p id="metadata-error" role="alert">{message(error)}</p> })}
            {move || match controller.phase.get() {
                Phase::Closed if blocked() => view! { <p id="metadata-unknown" role="alert">"The metadata write could not be verified. It may already be saved. Check the project; do not retry from this session."</p> }.into_any(),
                Phase::Closed => view! {
                    <Show when=move || project.with(|id| id.is_some() && *id == controller.saved.get())>
                        <p id="metadata-saved" role="status">"Project metadata verified."</p>
                    </Show>
                    <button id="metadata-open" disabled=move || !available.get() on:click=open>"Edit name, labels and favorite"</button>
                }.into_any(),
                Phase::Loading | Phase::Preparing => view! { <p role="status">"Checking project metadata…"</p><button id="metadata-cancel" on:click=cancel>"Cancel"</button> }.into_any(),
                Phase::Form(_) => view! {
                    <h2>"Edit project metadata"</h2>
                    <form id="metadata-form" on:submit=move |event| { event.prevent_default(); controller.prepare(); }>
                        <label for="metadata-name">"Name"</label>
                        <input id="metadata-name" required maxlength="160" prop:value=move || controller.name.get() on:input=move |event| controller.name.set(event_target_value(&event)) />
                        <label for="metadata-labels">"Labels · one per line"</label>
                        <textarea id="metadata-labels" rows="3" maxlength="1100" prop:value=move || controller.labels.get() on:input=move |event| controller.labels.set(event_target_value(&event))></textarea>
                        <label><input id="metadata-favorite" type="checkbox" prop:checked=move || controller.favorite.get() on:change=move |event| controller.favorite.set(event_target_checked(&event)) />" Favorite"</label>
                        <div class="catalog-nav"><button id="metadata-prepare" type="submit">"Review metadata changes"</button><button id="metadata-cancel" type="button" on:click=cancel>"Cancel"</button></div>
                    </form>
                }.into_any(),
                Phase::Review { expected, proposed, .. } => view! {
                    <h2 id="metadata-review-title" tabindex="-1">"Review project metadata"</h2>
                    <div class="metadata-comparison"><div><h3>"Current"</h3>{fields(expected.values)}</div><div><h3>"Proposed"</h3>{fields(proposed)}</div></div>
                    <p class="hint">"Only the project index changes. The registered path, workspace, files and Pair stay the same."</p>
                    <div class="catalog-nav">
                        <button id="metadata-confirm" on:click=move |_| controller.confirm(refresh)>"Confirm metadata changes"</button>
                        <button id="metadata-edit" on:click=move |_| controller.edit()>"Back to edit"</button>
                        <button id="metadata-cancel" on:click=cancel>"Cancel"</button>
                    </div>
                }.into_any(),
                Phase::Saving => view! { <p role="status">"Saving and verifying project metadata…"</p> }.into_any(),
                Phase::Reload => view! { <button id="metadata-reload" on:click=open>"Reload metadata"</button> <button id="metadata-cancel" on:click=cancel>"Cancel"</button> }.into_any(),
            }}
        </section>
    }
}
