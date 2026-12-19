use crate::{
    browser::{current_route, focus_element, project_href},
    route::HashRoute,
};
use leptos::{prelude::*, task::spawn_local};
use vibehub_fixtures::SimHandoff;
use vibehub_protocol::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/desktop.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = registerAtlas)]
    async fn register_atlas(request: JsValue) -> Result<JsValue, JsValue>;
}

#[derive(Clone)]
enum Phase {
    Closed,
    Loading,
    Form,
    Preparing,
    Review {
        review_id: String,
        target: RegistrationTarget,
    },
    Saving,
    Saved(ProjectSummary),
    Unknown,
}

#[derive(Clone, Copy)]
pub(crate) struct RegistrationController {
    desktop: bool,
    simulation: RwSignal<SimHandoff>,
    phase: RwSignal<Phase>,
    source: RwSignal<Option<HashRoute>>,
    generation: RwSignal<u64>,
    workspaces: RwSignal<Vec<RegistrationWorkspace>>,
    error: RwSignal<Option<RegistrationFailure>>,
}

impl RegistrationController {
    pub(crate) fn new(desktop: bool, simulation: RwSignal<SimHandoff>) -> Self {
        Self {
            desktop,
            simulation,
            phase: RwSignal::new(Phase::Closed),
            source: RwSignal::new(None),
            generation: RwSignal::new(0),
            workspaces: RwSignal::new(vec![]),
            error: RwSignal::new(None),
        }
    }

    async fn request(self, request: RegistrationRequest) -> Option<RegistrationResult> {
        if self.desktop {
            let wire = serde_wasm_bindgen::to_value(&request).ok()?;
            serde_wasm_bindgen::from_value(register_atlas(wire).await.ok()?).ok()
        } else {
            let now = window().performance().map_or(0, |clock| clock.now() as u64);
            self.simulation
                .try_update(|fixture| fixture.register(request, now))
        }
    }

    fn discard(self, review_id: String) {
        spawn_local(async move {
            let _ = self
                .request(RegistrationRequest::Discard { review_id })
                .await;
        });
    }

    pub(crate) fn leave(self) {
        self.source.set(None);
        let Some(state) = self.phase.try_get_untracked() else {
            return;
        };
        if matches!(state, Phase::Saving | Phase::Saved(_) | Phase::Unknown) {
            return;
        }
        self.generation.update(|value| *value += 1);
        self.phase.set(Phase::Closed);
        self.error.set(None);
        if let Phase::Review { review_id, .. } = state {
            self.discard(review_id);
        }
    }

    fn attached(self) -> bool {
        let route = current_route();
        self.source
            .with_untracked(|source| route.path == "/projects" && source.as_ref() == Some(&route))
    }

    fn open(self) {
        let route = current_route();
        if route.path != "/projects"
            || !matches!(
                self.phase.get_untracked(),
                Phase::Closed | Phase::Form | Phase::Saved(_)
            )
        {
            return;
        }
        self.source.set(Some(route));
        self.error.set(None);
        self.workspaces.set(vec![]);
        self.phase.set(Phase::Loading);
        let generation = self.generation.get_untracked();
        spawn_local(async move {
            let result = self.request(RegistrationRequest::Workspaces {}).await;
            if self.generation.try_get_untracked() != Some(generation) || !self.attached() {
                return;
            }
            match result {
                Some(Ok(RegistrationOutcome::Workspaces(workspaces))) => {
                    self.workspaces.set(workspaces)
                }
                Some(Err(error)) => self.error.set(Some(error)),
                _ => self.error.set(Some(RegistrationFailure::Unavailable)),
            }
            self.phase.set(Phase::Form);
            request_animation_frame(|| focus_element("#registration-workspace"));
        });
    }

    fn prepare(self, draft: RegistrationDraft) {
        if !self.attached() || !matches!(self.phase.get_untracked(), Phase::Form) {
            return;
        }
        if let Err(error) = draft.validate() {
            self.error.set(Some(error));
            return;
        }
        let workspace = self.workspaces.with_untracked(|roots| {
            roots
                .iter()
                .find(|root| root.id == draft.workspace_id)
                .cloned()
        });
        let Some(workspace) = workspace else {
            self.error
                .set(Some(RegistrationFailure::WorkspaceUnavailable));
            return;
        };
        self.phase.set(Phase::Preparing);
        self.error.set(None);
        let generation = self.generation.get_untracked();
        spawn_local(async move {
            let result = self
                .request(RegistrationRequest::Prepare {
                    draft: draft.clone(),
                })
                .await;
            let attached =
                self.generation.try_get_untracked() == Some(generation) && self.attached();
            match result {
                Some(Ok(RegistrationOutcome::Prepared { review_id, target })) => {
                    if attached
                        && target.draft == draft
                        && target.workspace == workspace
                        && !target.canonical_folder.is_empty()
                        && !review_id.is_empty()
                    {
                        self.phase.set(Phase::Review { review_id, target });
                        request_animation_frame(|| focus_element("#registration-review-title"));
                    } else {
                        self.discard(review_id);
                        if attached {
                            self.form_error(RegistrationFailure::ScopeChanged);
                        }
                    }
                }
                Some(Err(error)) if attached => self.form_error(error),
                _ if attached => self.form_error(RegistrationFailure::Unavailable),
                _ => {}
            }
        });
    }

    fn form_error(self, error: RegistrationFailure) {
        self.error.set(Some(error));
        self.phase.set(Phase::Form);
    }

    fn edit(self) {
        if self.attached()
            && let Phase::Review { review_id, .. } = self.phase.get_untracked()
        {
            self.phase.set(Phase::Form);
            self.discard(review_id);
            request_animation_frame(|| focus_element("#registration-name"));
        }
    }

    fn confirm(self, refresh: Callback<()>) {
        if !self.attached() {
            return;
        }
        let Phase::Review { review_id, target } = self.phase.get_untracked() else {
            return;
        };
        self.phase.set(Phase::Saving);
        spawn_local(async move {
            match self
                .request(RegistrationRequest::Confirm { review_id })
                .await
            {
                Some(Ok(RegistrationOutcome::Registered {
                    target: actual,
                    project,
                })) if actual == target
                    && project.name == target.draft.name
                    && !project.id.is_empty() =>
                {
                    let attached = self.attached();
                    self.phase.set(Phase::Saved(project.clone()));
                    refresh.run(());
                    if attached {
                        let route = current_route();
                        let _ = window().location().set_hash(&project_href(
                            &route,
                            "/project-center",
                            &project.id,
                        ));
                    }
                }
                Some(Err(error)) => {
                    if self.attached() {
                        self.form_error(error);
                    } else {
                        self.phase.set(Phase::Closed);
                    }
                }
                _ => self.phase.set(Phase::Unknown),
            }
        });
    }
}

fn message(error: RegistrationFailure) -> &'static str {
    match error {
        RegistrationFailure::InvalidInput => "Enter a project name and choose a workspace.",
        RegistrationFailure::InvalidFolder => {
            "Enter a relative child folder, without a leading slash, dot segments or a trailing slash."
        }
        RegistrationFailure::WorkspaceUnavailable => {
            "The registered workspace is no longer enabled or available. Reload workspaces."
        }
        RegistrationFailure::FolderUnavailable => "The folder does not exist or cannot be opened.",
        RegistrationFailure::OutsideWorkspace => {
            "The folder resolves outside the selected workspace."
        }
        RegistrationFailure::Duplicate => {
            "This folder is already registered. No project was changed."
        }
        RegistrationFailure::ReviewExpired => {
            "The review was cancelled, expired or already used. Review again before confirming."
        }
        RegistrationFailure::ScopeChanged => {
            "The workspace or folder changed after review. Nothing was registered by this confirmation."
        }
        RegistrationFailure::Unavailable => "Registration is unavailable. No success was assumed.",
    }
}

#[component]
pub(crate) fn ProjectRegistration(
    controller: RegistrationController,
    route: RwSignal<HashRoute>,
    refresh: Callback<()>,
) -> impl IntoView {
    let workspace = RwSignal::new(String::new());
    let name = RwSignal::new(String::new());
    let folder = RwSignal::new(String::new());
    let open = move || {
        workspace.set(String::new());
        name.set(String::new());
        folder.set(String::new());
        controller.open();
    };
    let cancel = move |_| {
        controller.leave();
        request_animation_frame(|| focus_element("#register-project"));
    };
    view! {
        <section id="project-registration" aria-label="Register an existing project">
            {move || match controller.phase.get() {
                Phase::Closed => view! { <button id="register-project" on:click=move |_| open()>"Register an existing folder"</button> }.into_any(),
                Phase::Loading => view! { <p role="status">"Reading available workspaces…"</p><button id="registration-cancel" on:click=cancel>"Cancel"</button> }.into_any(),
                Phase::Form => view! {
                    <h2>"Register an existing project"</h2>
                    <p class="hint">"Choose an enabled, registered workspace and enter an existing folder relative to it. This does not scan or initialize the folder."</p>
                    {(!controller.desktop).then(|| view! { <p class="hint">"Simulation: try import-ready. No filesystem or desktop access."</p> })}
                    {move || controller.error.get().map(|error| view! { <p id="registration-error" role="alert">{message(error)}</p> })}
                    <Show when=move || controller.workspaces.with(Vec::is_empty)>
                        <p role="status">"No available registered workspace was returned."</p>
                    </Show>
                    <form id="registration-form" on:submit=move |event| {
                        event.prevent_default();
                        controller.prepare(RegistrationDraft { workspace_id: workspace.get_untracked(), name: name.get_untracked().trim().into(), relative_folder: folder.get_untracked().trim().into() });
                    }>
                        <label for="registration-workspace">"Workspace"</label>
                        <select id="registration-workspace" required prop:value=move || workspace.get() on:change=move |event| workspace.set(event_target_value(&event))>
                            <option value="">"Select a workspace"</option>
                            {move || controller.workspaces.get().into_iter().map(|root| view! {
                                <option value=root.id>{format!("{} · {}", root.name, root.path)}</option>
                            }).collect_view()}
                        </select>
                        <label for="registration-name">"Project name"</label>
                        <input id="registration-name" required maxlength="80" prop:value=move || name.get() on:input=move |event| name.set(event_target_value(&event)) />
                        <label for="registration-folder">"Relative folder"</label>
                        <input id="registration-folder" required maxlength="512" placeholder="projects/my-project" prop:value=move || folder.get() on:input=move |event| folder.set(event_target_value(&event)) />
                        <div class="catalog-nav">
                            <button id="registration-prepare" type="submit" disabled=move || controller.workspaces.with(Vec::is_empty)>"Review registration"</button>
                            <button type="button" on:click=move |_| { workspace.set(String::new()); controller.open(); }>"Reload workspaces"</button>
                            <button id="registration-cancel" type="button" on:click=cancel>"Cancel"</button>
                        </div>
                    </form>
                }.into_any(),
                Phase::Preparing => view! { <p role="status">"Checking the folder and index…"</p><button id="registration-cancel" on:click=cancel>"Cancel"</button> }.into_any(),
                Phase::Review { target, .. } => view! {
                    <h2 id="registration-review-title" tabindex="-1">"Review project registration"</h2>
                    <dl>
                        <dt>"Project"</dt><dd>{target.draft.name}</dd>
                        <dt>"Workspace"</dt><dd>{format!("{} · {}", target.workspace.name, target.workspace.path)}</dd>
                        <dt>"Existing folder"</dt><dd id="registration-reviewed-folder">{target.canonical_folder}</dd>
                    </dl>
                    <p class="hint">"Confirm adds one index record. It does not change files, Pair configuration, Git, or snapshots."</p>
                    <div class="catalog-nav">
                        <button id="registration-confirm" type="button" on:click=move |_| controller.confirm(refresh)>"Confirm registration"</button>
                        <button id="registration-edit" type="button" on:click=move |_| controller.edit()>"Back to edit"</button>
                        <button id="registration-cancel" type="button" on:click=cancel>"Cancel"</button>
                    </div>
                }.into_any(),
                Phase::Saving => view! { <p role="status">"Registering and reading back the index record…"</p> }.into_any(),
                Phase::Saved(project) => view! {
                    <p role="status">"Registration verified. "<a href=move || route.with(|r| project_href(r, "/project-center", &project.id))>{project.name}</a></p>
                    <button id="register-project" on:click=move |_| open()>"Register another folder"</button>
                }.into_any(),
                Phase::Unknown => view! { <p id="registration-unknown" role="alert">"Registration could not be verified. It may already be saved. Search the directory to check it; do not retry from this session."</p> }.into_any(),
            }}
        </section>
    }
}
