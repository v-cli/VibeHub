use crate::{
    browser::{current_route, focus_element, project_id},
    route::HashRoute,
};
use leptos::{prelude::*, task::spawn_local};
use vibehub_protocol::{
    HubCreateDraft, HubCreateFailure as Failure, HubCreateOptions, HubCreateOutcome as Outcome,
    HubCreateRequest as Request, HubCreateResult, HubCreateReview, HubEditCurrent, HubEditOutcome,
    HubEditRequest, HubEditResult, HubPairSummary, HubUnlinkTarget,
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/desktop.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = hubCreateAtlas)]
    async fn hub_create_atlas(request: JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = hubEditAtlas)]
    async fn hub_edit_atlas(request: JsValue) -> Result<JsValue, JsValue>;
}

#[derive(Clone)]
enum Stage {
    Idle,
    Loading,
    Form,
    Preparing,
    Review(Box<HubCreateReview>, String, HashRoute),
    Saving,
}

#[derive(Clone)]
enum Notice {
    Error(Failure),
    Verified(HubPairSummary, bool),
    Unknown(bool),
}

#[derive(Clone, Copy)]
pub(crate) struct HubCreate {
    desktop: bool,
    simulation: RwSignal<vibehub_fixtures::SimHandoff>,
    stage: RwSignal<Stage>,
    epoch: RwSignal<u64>,
    blocked: RwSignal<bool>,
    blocked_edits: RwSignal<std::collections::HashSet<String>>,
    target: RwSignal<Option<HubUnlinkTarget>>,
    before: RwSignal<Option<Box<HubEditCurrent>>>,
    opener: RwSignal<String>,
    options: RwSignal<Option<HubCreateOptions>>,
    draft: RwSignal<HubCreateDraft>,
    search: RwSignal<String>,
    notice: RwSignal<Option<(String, Notice)>>,
}

impl HubCreate {
    pub fn new(desktop: bool, simulation: RwSignal<vibehub_fixtures::SimHandoff>) -> Self {
        Self {
            desktop,
            simulation,
            stage: RwSignal::new(Stage::Idle),
            epoch: RwSignal::new(0),
            blocked: RwSignal::new(false),
            blocked_edits: RwSignal::new(Default::default()),
            target: RwSignal::new(None),
            before: RwSignal::new(None),
            opener: RwSignal::new("#hub-create-open".into()),
            options: RwSignal::new(None),
            draft: RwSignal::new(Self::empty_draft(String::new())),
            search: RwSignal::new(String::new()),
            notice: RwSignal::new(None),
        }
    }

    fn empty_draft(project_id: String) -> HubCreateDraft {
        HubCreateDraft {
            project_id,
            peer_id: String::new(),
            name: String::new(),
            source_subpath: String::new(),
            profile_id: String::new(),
            identity_id: None,
            auto_snapshot: true,
        }
    }

    pub fn idle(self) -> bool {
        self.stage.with(|stage| matches!(stage, Stage::Idle))
    }

    async fn request(self, request: Request) -> Option<HubCreateResult> {
        if !self.desktop {
            let now = window().performance().map_or(0, |clock| clock.now() as u64);
            return self
                .simulation
                .try_update(|fixture| fixture.hub_create(request, now));
        }
        let input = serde_wasm_bindgen::to_value(&request).ok()?;
        serde_wasm_bindgen::from_value(hub_create_atlas(input).await.ok()?).ok()
    }

    async fn request_edit(self, request: HubEditRequest) -> Option<HubEditResult> {
        if !self.desktop {
            let now = window().performance().map_or(0, |clock| clock.now() as u64);
            return self
                .simulation
                .try_update(|fixture| fixture.hub_edit(request, now));
        }
        let input = serde_wasm_bindgen::to_value(&request).ok()?;
        serde_wasm_bindgen::from_value(hub_edit_atlas(input).await.ok()?).ok()
    }

    fn discard(self, project_id: String, target: Option<HubUnlinkTarget>, review_id: String) {
        spawn_local(async move {
            if let Some(target) = target {
                let _ = self
                    .request_edit(HubEditRequest::Discard { target, review_id })
                    .await;
            } else {
                let _ = self
                    .request(Request::Discard {
                        project_id,
                        review_id,
                    })
                    .await;
            }
        });
    }

    pub fn edit_blocked(self, id: &str) -> bool {
        self.blocked_edits.with(|ids| ids.contains(id))
    }

    pub fn open_edit(self, target: HubUnlinkTarget, opener: String) {
        let route = current_route();
        if route.path != "/pairs"
            || project_id(&route).as_ref() != Some(&target.project_id)
            || !matches!(self.stage.get_untracked(), Stage::Idle)
            || self.edit_blocked(&target.hub_pair_id)
        {
            return;
        }
        self.notice.set(None);
        self.search.set(String::new());
        self.before.set(None);
        self.draft.set(Self::empty_draft(target.project_id.clone()));
        self.target.set(Some(target));
        self.opener.set(opener);
        self.load();
    }

    fn clear_form(self) {
        self.options.set(None);
        self.before.set(None);
        self.target.set(None);
        self.stage.set(Stage::Idle);
    }

    pub fn leave(self) {
        self.epoch.update(|epoch| *epoch += 1);
        match self.stage.get_untracked() {
            Stage::Saving => return,
            Stage::Review(review, id, _) => {
                self.discard(review.draft.project_id, self.target.get_untracked(), id)
            }
            _ => {}
        }
        self.clear_form();
        if self
            .notice
            .with_untracked(|notice| matches!(notice, Some((_, Notice::Error(_)))))
        {
            self.notice.set(None);
        }
    }

    fn open(self) {
        if !matches!(self.stage.get_untracked(), Stage::Idle) || self.blocked.get_untracked() {
            return;
        }
        let route = current_route();
        if route.path != "/pairs" {
            return;
        }
        let Some(id) = project_id(&route) else { return };
        self.notice.set(None);
        self.search.set(String::new());
        self.before.set(None);
        self.target.set(None);
        self.opener.set("#hub-create-open".into());
        self.draft.set(Self::empty_draft(id));
        self.load();
    }

    fn load(self) {
        let source = current_route();
        let id = self.draft.with_untracked(|draft| draft.project_id.clone());
        let target = self.target.get_untracked();
        if source.path != "/pairs" || project_id(&source).as_ref() != Some(&id) {
            return;
        }
        let epoch = self.epoch.get_untracked();
        let search = self.search.get_untracked();
        self.notice.set(None);
        self.stage.set(Stage::Loading);
        spawn_local(async move {
            let result = if let Some(target) = target {
                match self
                    .request_edit(HubEditRequest::Load {
                        target: target.clone(),
                        search,
                    })
                    .await
                {
                    Some(Ok(HubEditOutcome::Loaded { current, options }))
                        if current.target == target =>
                    {
                        Ok((Some(current), options))
                    }
                    Some(Err(error)) => Err(error),
                    _ => Err(Failure::Unavailable),
                }
            } else {
                match self
                    .request(Request::Options {
                        project_id: id.clone(),
                        search,
                    })
                    .await
                {
                    Some(Ok(Outcome::Options { options })) => Ok((None, options)),
                    Some(Err(error)) => Err(error),
                    _ => Err(Failure::Unavailable),
                }
            };
            if self.epoch.try_get_untracked() != Some(epoch) || current_route() != source {
                return;
            }
            match result {
                Ok((current, options)) if options.anchor.id == id => {
                    if let Some(current) = current {
                        if let Some(previous) = self.before.get_untracked() {
                            if previous != current {
                                self.clear_form();
                                self.error(id, Failure::ScopeChanged);
                                return;
                            }
                        } else {
                            self.draft.set(current.before.draft.clone());
                            self.before.set(Some(current));
                        }
                    }
                    self.draft.update(|draft| {
                        if !options.peers.iter().any(|peer| peer.id == draft.peer_id) {
                            draft.peer_id.clear();
                        }
                        if !options
                            .profiles
                            .iter()
                            .any(|profile| profile.id == draft.profile_id)
                        {
                            draft.profile_id.clear();
                        }
                        if draft.identity_id.as_ref().is_some_and(|id| {
                            !options.identities.iter().any(|identity| &identity.id == id)
                        }) {
                            draft.identity_id = None;
                        }
                    });
                    self.options.set(Some(options));
                    self.stage.set(Stage::Form);
                    request_animation_frame(|| focus_element("#hub-create-title"));
                }
                other => {
                    if self.options.get_untracked().is_some() {
                        self.stage.set(Stage::Form);
                    } else {
                        self.clear_form();
                    }
                    self.error(id, other.err().unwrap_or(Failure::Unavailable));
                }
            }
        });
    }

    fn error(self, project: String, error: Failure) {
        self.notice.set(Some((project, Notice::Error(error))));
        request_animation_frame(|| focus_element("#hub-create-notice"));
    }

    fn prepare(self) {
        if !matches!(self.stage.get_untracked(), Stage::Form) {
            return;
        }
        let source = current_route();
        let draft = self.draft.get_untracked();
        let id = draft.project_id.clone();
        let target = self.target.get_untracked();
        let before = self.before.get_untracked();
        if source.path != "/pairs"
            || project_id(&source).as_ref() != Some(&id)
            || target.is_some() != before.is_some()
            || target.as_ref().map_or_else(
                || self.blocked.get_untracked(),
                |target| self.edit_blocked(&target.hub_pair_id),
            )
        {
            return;
        }
        let Ok(draft) = draft.normalize() else {
            self.error(id, Failure::InvalidInput);
            return;
        };
        let epoch = self.epoch.get_untracked();
        self.notice.set(None);
        self.stage.set(Stage::Preparing);
        spawn_local(async move {
            let result = if let Some(before) = &before {
                match self
                    .request_edit(HubEditRequest::Prepare {
                        current: before.clone(),
                        draft: draft.clone(),
                    })
                    .await
                {
                    Some(Ok(HubEditOutcome::Prepared {
                        current,
                        proposed,
                        review_id,
                    })) => Ok((Some(current), proposed, review_id)),
                    Some(Err(error)) => Err(error),
                    _ => Err(Failure::Unavailable),
                }
            } else {
                match self
                    .request(Request::Prepare {
                        draft: draft.clone(),
                    })
                    .await
                {
                    Some(Ok(Outcome::Prepared { review, review_id })) => {
                        Ok((None, review, review_id))
                    }
                    Some(Err(error)) => Err(error),
                    _ => Err(Failure::Unavailable),
                }
            };
            let attached =
                self.epoch.try_get_untracked() == Some(epoch) && current_route() == source;
            match result {
                Ok((current, review, review_id)) => {
                    if attached
                        && current == before
                        && review.draft == draft
                        && !review_id.is_empty()
                    {
                        self.stage.set(Stage::Review(review, review_id, source));
                        request_animation_frame(|| focus_element("#hub-create-review"));
                        return;
                    }
                    self.discard(id.clone(), target, review_id);
                }
                Err(error) if attached => {
                    if error == Failure::ScopeChanged && before.is_some() {
                        self.clear_form();
                    } else {
                        self.stage.set(Stage::Form);
                    }
                    self.error(id, error);
                    return;
                }
                _ => {}
            }
            if attached {
                self.stage.set(Stage::Form);
                self.error(id, Failure::Unavailable);
            }
        });
    }

    fn edit(self) {
        if let Stage::Review(review, review_id, _) = self.stage.get_untracked() {
            self.discard(
                review.draft.project_id,
                self.target.get_untracked(),
                review_id,
            );
            self.stage.set(Stage::Form);
            request_animation_frame(|| focus_element("#hub-create-title"));
        }
    }

    fn confirm(self, refresh: Callback<()>) {
        let Stage::Review(review, review_id, source) = self.stage.get_untracked() else {
            return;
        };
        let id = review.draft.project_id.clone();
        let target = self.target.get_untracked();
        if current_route() != source
            || target.as_ref().map_or_else(
                || self.blocked.get_untracked(),
                |target| self.edit_blocked(&target.hub_pair_id),
            )
        {
            return;
        }
        let epoch = self.epoch.get_untracked();
        self.stage.set(Stage::Saving);
        spawn_local(async move {
            let result = if let Some(target) = &target {
                match self
                    .request_edit(HubEditRequest::Confirm {
                        target: target.clone(),
                        review_id,
                    })
                    .await
                {
                    Some(Ok(HubEditOutcome::Verified {
                        target: actual,
                        record,
                    })) if &actual == target && record.id == target.hub_pair_id => Ok(Some(record)),
                    Some(Err(error)) => Err(error),
                    _ => Ok(None),
                }
            } else {
                match self
                    .request(Request::Confirm {
                        project_id: id.clone(),
                        review_id,
                    })
                    .await
                {
                    Some(Ok(Outcome::Verified { project_id, record })) if project_id == id => {
                        Ok(Some(record))
                    }
                    Some(Err(error)) => Err(error),
                    _ => Ok(None),
                }
            };
            let attached =
                self.epoch.try_get_untracked() == Some(epoch) && current_route() == source;
            let editing = target.is_some();
            match result {
                Ok(Some(record))
                    if !record.id.is_empty()
                        && record.name == review.draft.name
                        && record.private_project.as_ref() == Some(&review.private.name)
                        && record.git_project.as_ref() == Some(&review.git.name)
                        && record.profile == review.profile.name =>
                {
                    self.notice
                        .set(Some((id, Notice::Verified(record, editing))));
                    refresh.run(());
                }
                Err(error) => {
                    if attached {
                        if editing && error == Failure::ScopeChanged {
                            self.clear_form();
                        } else {
                            self.stage.set(Stage::Form);
                        }
                        self.error(id, error);
                        return;
                    }
                }
                _ => {
                    // An unverified insert might be visible via either endpoint. Do not offer another create from this window.
                    if let Some(target) = target {
                        self.blocked_edits.update(|ids| {
                            ids.insert(target.hub_pair_id);
                        });
                    } else {
                        self.blocked.set(true);
                    }
                    self.notice.set(Some((id, Notice::Unknown(editing))));
                    refresh.run(());
                }
            }
            self.clear_form();
            if attached {
                request_animation_frame(|| focus_element("#hub-create-notice"));
            }
        });
    }
}

fn failure_text(error: Failure) -> &'static str {
    match error {
        Failure::InvalidInput => {
            "Enter a name, a peer and a Profile. Use a literal relative source path without . or .. segments."
        }
        Failure::Ineligible => {
            "These records are not eligible. Choose a visible project in an enabled Private or Git workspace; the Git side must be indexed as Git. Roots must be distinct and non-nested."
        }
        Failure::Duplicate => "A Hub Pair already uses this name or these two projects.",
        Failure::ScopeChanged => {
            "The Hub record, manifest or a dependency changed. Reopen the record and review again."
        }
        Failure::ReviewExpired => {
            "This review expired or was already used. Review the draft again."
        }
        Failure::UnsupportedDirection => {
            "This Hub Pair is bidirectional. Use the separate advanced workflow; Atlas does not change its direction here."
        }
        Failure::ManifestProtected => {
            "A local sync manifest protects this binding. Only the name and future snapshot preference can change here."
        }
        Failure::Unchanged => "Nothing changed. Edit a field before reviewing.",
        Failure::Unavailable => "Hub Pair management is unavailable.",
    }
}

#[component]
fn HubPairFacts(review: Box<HubCreateReview>) -> impl IntoView {
    view! {
        <dl>
            <dt>"Name"</dt><dd>{review.draft.name}</dd>
            <dt>"Private project"</dt><dd>{format!("{} · {}", review.private.name, review.private.path)}</dd>
            <dt>"Source scope"</dt><dd>{if review.draft.source_subpath.is_empty() { "Whole Private project".into() } else { review.draft.source_subpath }}</dd>
            <dt>"Git project"</dt><dd>{format!("{} · {}", review.git.name, review.git.path)}</dd>
            <dt>"Direction"</dt><dd>"Private → Git"</dd>
            <dt>"Hub Sync Profile"</dt><dd>{format!("{} · v{}", review.profile.name, review.profile.version)}</dd>
            <dt>"Default Git identity"</dt><dd>{review.identity.map_or_else(|| "None".into(), |identity| format!("{} · {}", identity.name, identity.host))}</dd>
            <dt>"Snapshot before future sync"</dt><dd>{if review.draft.auto_snapshot { "Requested" } else { "Off" }}</dd>
        </dl>
    }
}

#[component]
pub(crate) fn HubCreatePanel(
    controller: HubCreate,
    project: ReadSignal<Option<String>>,
    available: Signal<bool>,
    clear_preview: Callback<()>,
    refresh: Callback<()>,
) -> impl IntoView {
    let cancel = move |_| {
        let opener = controller.opener.get_untracked();
        controller.leave();
        request_animation_frame(move || focus_element(&opener));
    };
    let draft = controller.draft;
    view! {
        <section aria-label="Hub Pair editor">
            {move || {
                let current = project.get();
                controller.notice.get().and_then(|(project, notice)| (current.as_ref() == Some(&project)).then_some(notice)).map(|notice| match notice {
                    Notice::Verified(record, editing) => view! { <p id="hub-create-notice" role="status" tabindex="-1">{format!("Hub Pair {} and verified: {} ({}). No VR Pair was changed and no sync was started.", if editing { "updated" } else { "created" }, record.name, record.id)}</p> }.into_any(),
                    Notice::Error(error) => view! { <p id="hub-create-notice" role="alert" tabindex="-1">{failure_text(error)}</p> }.into_any(),
                    Notice::Unknown(editing) => view! {
                        <p id="hub-create-notice" role="alert" tabindex="-1">{if editing { "The Hub edit could not be verified. The change may already be applied. Recheck the record; do not retry in this window." } else { "Creation could not be verified. The record may already exist. Recheck the Hub records; do not retry in this window." }}</p>
                        {editing.then(|| view! { <button on:click=move |_| refresh.run(())>"Recheck Hub records"</button> })}
                    }.into_any(),
                })
            }}
            {move || match controller.stage.get() {
                Stage::Idle if controller.blocked.get() => view! {
                    <p>"Hub Pair creation is blocked in this window after an unverified result."</p>
                    <button on:click=move |_| refresh.run(()) disabled=move || !available.get()>"Recheck Hub records"</button>
                }.into_any(),
                Stage::Idle => view! { <button id="hub-create-open" disabled=move || !available.get() on:click=move |_| {
                    if available.get_untracked() { clear_preview.run(()); controller.open(); }
                }>"Create Hub Pair"</button> }.into_any(),
                Stage::Loading | Stage::Preparing => view! { <p role="status">"Checking Hub catalog…"</p><button id="hub-create-cancel" on:click=cancel>"Cancel"</button> }.into_any(),
                Stage::Form => {
                    let Some(options) = controller.options.get() else { return ().into_any() };
                    let before = controller.before.get();
                    let editing = before.is_some();
                    let locked = before.as_ref().and_then(|before| before.manifest_entries).is_some();
                    let peers = options.peers.iter().map(|peer| {
                        let id = peer.id.clone();
                        let selected = id.clone();
                        view! { <option value=id selected=move || draft.with(|d| d.peer_id == selected)>{format!("{} · {}", peer.name, peer.path)}</option> }
                    }).collect_view();
                    let profiles = options.profiles.iter().map(|profile| {
                        let id = profile.id.clone();
                        let selected = id.clone();
                        view! { <option value=id selected=move || draft.with(|d| d.profile_id == selected)>{format!("{} · v{}", profile.name, profile.version)}</option> }
                    }).collect_view();
                    let identities = options.identities.into_iter().map(|identity| {
                        let id = identity.id.clone();
                        let selected = id.clone();
                        view! { <option value=id selected=move || draft.with(|d| d.identity_id.as_ref() == Some(&selected))>{format!("{} · {}", identity.name, identity.host)}</option> }
                    }).collect_view();
                    view! {
                        <h3 id="hub-create-title" class="planned-path" tabindex="-1">{before.as_ref().map_or_else(|| "New Hub Pair · Private → Git".into(), |before| format!("Edit Hub Pair: {}", before.before.draft.name))}</h3>
                        <p class="planned-path">{format!("{} side: {} · {}", if options.anchor_is_private { "Private" } else { "Git" }, options.anchor.name, options.anchor.path)}</p>
                        <p class="hint">{if editing { "This project and the one-way direction stay fixed." } else { "This records a one-way Hub Pair only. Bidirectional sync needs a separate advanced authorization and is not available here." }}</p>
                        {locked.then(|| view! { <p id="hub-edit-manifest-lock">"A local sync manifest is present. You can change the name or future snapshot preference; the project binding, source, Profile and identity stay unchanged."</p> })}
                        {options.truncated.then(|| view! { <p role="status">"Up to 100 options per list are shown. Search for a peer to narrow the results."</p> })}
                        <form class="catalog-nav" on:submit=move |ev| { ev.prevent_default(); controller.load(); }>
                            <label>"Search peer projects" <input id="hub-create-search" maxlength="256" disabled=locked prop:value=move || controller.search.get() on:input=move |ev| controller.search.set(event_target_value(&ev)) /></label>
                            <button id="hub-create-find" type="submit" disabled=locked>"Search"</button>
                        </form>
                        {options.peers.is_empty().then(|| view! { <p role="status">"No eligible peers match. Try a different search or register a project in the other workspace type."</p> })}
                        {options.profiles.is_empty().then(|| view! { <p role="status">"No Hub Sync Profiles are available. Create a shared Profile before linking."</p> })}
                        <form class="hub-create-form" on:submit=move |ev| { ev.prevent_default(); controller.prepare(); }>
                            <label>"Pair name" <input id="hub-create-name" required maxlength="160" prop:value=move || draft.with(|d| d.name.clone()) on:input=move |ev| draft.update(|d| d.name = event_target_value(&ev)) /></label>
                            <label>{if options.anchor_is_private { "Git project" } else { "Private project" }}
                                <select id="hub-create-peer" required disabled=locked on:change=move |ev| draft.update(|d| d.peer_id = event_target_value(&ev))><option value="" selected=move || draft.with(|d| d.peer_id.is_empty())>"Choose a project"</option>{peers}</select>
                            </label>
                            <label>"Source subdirectory (optional)" <input id="hub-create-source" maxlength="512" disabled=locked prop:value=move || draft.with(|d| d.source_subpath.clone()) on:input=move |ev| draft.update(|d| d.source_subpath = event_target_value(&ev)) /></label>
                            <label>"Hub Sync Profile" <select id="hub-create-profile" required disabled=locked on:change=move |ev| draft.update(|d| d.profile_id = event_target_value(&ev))><option value="" selected=move || draft.with(|d| d.profile_id.is_empty())>"Choose a Profile"</option>{profiles}</select></label>
                            <label>"Default Git identity (optional)" <select id="hub-create-identity" disabled=locked on:change=move |ev| { let id = event_target_value(&ev); draft.update(|d| d.identity_id = (!id.is_empty()).then_some(id)); }><option value="" selected=move || draft.with(|d| d.identity_id.is_none())>"No default identity"</option>{identities}</select></label>
                            <label><input id="hub-create-snapshot" type="checkbox" prop:checked=move || draft.with(|d| d.auto_snapshot) on:change=move |ev| draft.update(|d| d.auto_snapshot = event_target_checked(&ev)) />"Request automatic snapshot before future sync"</label>
                            <div class="catalog-nav">
                                <button id="hub-create-prepare" type="submit">{if editing { "Review changes" } else { "Review Hub Pair" }}</button>
                                <button id="hub-create-cancel" type="button" on:click=cancel>"Cancel"</button>
                            </div>
                        </form>
                    }.into_any()
                }
                Stage::Review(review, ..) => {
                    let before = controller.before.get();
                    let editing = before.is_some();
                    let title = if editing { "Review Hub Pair changes" } else { "Review new Hub Pair" };
                    view! {
                        <h3 id="hub-create-review" class="planned-path" tabindex="-1">{format!("{title}: {}", review.draft.name)}</h3>
                        {if let Some(before) = before {
                            let manifest = before.manifest_entries.map_or_else(|| "No local sync manifest exists. None will be created.".into(), |n| format!("The local sync manifest ({n} entries) stays unchanged."));
                            view! {
                                <p class="planned-path">{format!("Hub record ID: {}", before.target.hub_pair_id)}</p>
                                <div class="metadata-comparison"><div><h4>"Current"</h4><HubPairFacts review=Box::new(before.before) /></div><div><h4>"Proposed"</h4><HubPairFacts review /></div></div>
                                <p>{manifest} " Only this Hub record and its update audit are written. No VR change, sync or snapshot is started."</p>
                            }.into_any()
                        } else {
                            view! { <HubPairFacts review /><p>"Only the Hub registration and its creation audit are saved. This does not validate live Git access, create a VR Pair, start a sync or take a snapshot."</p> }.into_any()
                        }}
                        <div class="catalog-nav">
                            <button id="hub-create-confirm" on:click=move |_| controller.confirm(refresh)>{if editing { "Confirm Hub Pair changes" } else { "Confirm Hub Pair creation" }}</button>
                            <button id="hub-create-edit" on:click=move |_| controller.edit()>"Back to edit"</button>
                            <button id="hub-create-cancel" on:click=cancel>"Cancel"</button>
                        </div>
                    }.into_any()
                }
                Stage::Saving => view! { <p role="status">"Verifying the Hub record…"</p> }.into_any(),
            }}
        </section>
    }
}
