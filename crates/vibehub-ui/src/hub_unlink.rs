use crate::{
    browser::{current_route, focus_element, project_id},
    route::HashRoute,
};
use leptos::{prelude::*, task::spawn_local};
use std::collections::{HashMap, HashSet};
use vibehub_protocol::{
    HubUnlinkFailure as Failure, HubUnlinkImpact, HubUnlinkOutcome as Outcome, HubUnlinkRequest,
    HubUnlinkResult, HubUnlinkTarget,
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/desktop.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = hubUnlinkAtlas)]
    async fn hub_unlink_atlas(request: JsValue) -> Result<JsValue, JsValue>;
}

#[derive(Clone)]
enum Phase {
    Idle,
    Preparing,
    Review(HubUnlinkTarget, String, HashRoute),
    Saving,
}

#[derive(Clone, Copy)]
enum Notice {
    Error(Failure),
    Verified,
    Unknown,
}

#[derive(Clone, Copy)]
pub(crate) struct HubUnlink {
    desktop: bool,
    simulation: RwSignal<vibehub_fixtures::SimHandoff>,
    phase: RwSignal<Phase>,
    epoch: RwSignal<u64>,
    blocked: RwSignal<HashSet<String>>,
    notices: RwSignal<HashMap<String, Notice>>,
}

impl HubUnlink {
    pub fn new(desktop: bool, simulation: RwSignal<vibehub_fixtures::SimHandoff>) -> Self {
        Self {
            desktop,
            simulation,
            phase: RwSignal::new(Phase::Idle),
            epoch: RwSignal::new(0),
            blocked: RwSignal::new(HashSet::new()),
            notices: RwSignal::new(HashMap::new()),
        }
    }

    async fn request(self, request: HubUnlinkRequest) -> Option<HubUnlinkResult> {
        if !self.desktop {
            let now = window().performance().map_or(0, |clock| clock.now() as u64);
            return self
                .simulation
                .try_update(|fixture| fixture.hub_unlink(request, now));
        }
        let request = serde_wasm_bindgen::to_value(&request).ok()?;
        let result = hub_unlink_atlas(request).await.ok()?;
        serde_wasm_bindgen::from_value(result).ok()
    }

    pub fn idle(self) -> bool {
        self.phase.with(|phase| matches!(phase, Phase::Idle))
    }

    pub fn blocked(self, id: &str) -> bool {
        self.blocked.with(|ids| ids.contains(id))
    }

    fn discard(self, target: HubUnlinkTarget, review_id: String) {
        spawn_local(async move {
            let _ = self
                .request(HubUnlinkRequest::Discard { target, review_id })
                .await;
        });
    }

    pub fn leave(self) {
        self.epoch.update(|epoch| *epoch += 1);
        match self.phase.get_untracked() {
            Phase::Saving => return,
            Phase::Review(target, review_id, _) => self.discard(target, review_id),
            _ => {}
        }
        self.phase.set(Phase::Idle);
    }

    fn note(self, id: String, notice: Notice) {
        self.notices.update(|notices| {
            notices.insert(id, notice);
        });
    }

    pub fn prepare(self, expected: HubUnlinkImpact) {
        let source = current_route();
        let target = expected.target();
        if source.path != "/pairs"
            || project_id(&source).as_ref() != Some(&target.project_id)
            || !matches!(self.phase.get_untracked(), Phase::Idle)
            || self
                .blocked
                .with_untracked(|ids| ids.contains(&target.hub_pair_id))
        {
            return;
        }
        self.notices.update(|notices| {
            notices.remove(&target.project_id);
        });
        self.phase.set(Phase::Preparing);
        let epoch = self.epoch.get_untracked();
        spawn_local(async move {
            let result = self
                .request(HubUnlinkRequest::Prepare {
                    expected: expected.clone(),
                })
                .await;
            let attached =
                self.epoch.try_get_untracked() == Some(epoch) && current_route() == source;
            let failure = match result {
                Some(Ok(Outcome::Prepared { impact, review_id })) => {
                    if attached && impact == expected && !review_id.is_empty() {
                        self.phase.set(Phase::Review(target, review_id, source));
                        request_animation_frame(|| focus_element("#hub-confirm-title"));
                        return;
                    }
                    self.discard(target.clone(), review_id);
                    Failure::Unavailable
                }
                Some(Err(error)) => error,
                _ => Failure::Unavailable,
            };
            if attached {
                self.phase.set(Phase::Idle);
                self.note(target.project_id, Notice::Error(failure));
                request_animation_frame(|| focus_element("#hub-unlink-notice"));
            }
        });
    }

    fn confirm(self, target: HubUnlinkTarget, refresh: Callback<()>) {
        let source = current_route();
        if source.path != "/pairs" || project_id(&source).as_ref() != Some(&target.project_id) {
            return;
        }
        let Phase::Review(reviewed, review_id, origin) = self.phase.get_untracked() else {
            return;
        };
        if reviewed != target || origin != source {
            return;
        }
        let epoch = self.epoch.get_untracked();
        self.phase.set(Phase::Saving);
        spawn_local(async move {
            let notice = match self
                .request(HubUnlinkRequest::Confirm {
                    target: target.clone(),
                    review_id,
                })
                .await
            {
                Some(Ok(Outcome::Verified { target: actual })) if actual == target => {
                    Notice::Verified
                }
                Some(Err(error)) => Notice::Error(error),
                _ => {
                    self.blocked.update(|ids| {
                        ids.insert(target.hub_pair_id);
                    });
                    Notice::Unknown
                }
            };
            self.note(target.project_id, notice);
            // Only reload the Hub catalog. Never reselect or query the VR Pair here.
            refresh.run(());
            self.phase.set(Phase::Idle);
            if current_route() == source && self.epoch.try_get_untracked() == Some(epoch) {
                request_animation_frame(|| focus_element("#hub-unlink-notice"));
            }
        });
    }
}

#[component]
pub(crate) fn HubUnlinkControls(
    controller: HubUnlink,
    impact: HubUnlinkImpact,
    refresh: Callback<()>,
    close: Callback<()>,
) -> impl IntoView {
    view! {
        {move || {
            let target = impact.target();
            match controller.phase.get() {
                Phase::Idle if controller.blocked(&target.hub_pair_id) => view! {
                    <p role="alert">"An earlier unlink could not be verified. Do not retry from this session."</p>
                    <button id="hub-close-impact" on:click=move |_| close.run(())>"Close preview"</button>
                }.into_any(),
                Phase::Idle => {
                    let expected = impact.clone();
                    view! {
                        <button id="hub-review-unlink" on:click=move |_| controller.prepare(expected.clone())>"Review Hub unlink"</button>
                        <button id="hub-close-impact" on:click=move |_| close.run(())>"Close preview"</button>
                    }.into_any()
                }
                Phase::Preparing => view! {
                    <p role="status">"Checking the Hub record and its manifest…"</p>
                    <button id="hub-cancel-unlink" on:click=move |_| close.run(())>"Cancel"</button>
                }.into_any(),
                Phase::Review(reviewed, ..) if reviewed == target => view! {
                    <h4 id="hub-confirm-title" class="planned-path" tabindex="-1">{format!("Confirm Hub unlink: {}", impact.pair.name)}</h4>
                    <p>"This removes only the Hub record and its local sync manifest (if present). It does not unlink the VR Pair."</p>
                    <div class="catalog-nav">
                        <button id="hub-confirm-unlink" on:click=move |_| controller.confirm(target.clone(), refresh)>"Confirm Hub unlink"</button>
                        <button id="hub-cancel-unlink" on:click=move |_| close.run(())>"Cancel"</button>
                    </div>
                }.into_any(),
                _ => ().into_any(),
            }
        }}
    }
}

#[component]
pub(crate) fn HubUnlinkNotice(
    controller: HubUnlink,
    project: ReadSignal<Option<String>>,
) -> impl IntoView {
    view! {
        {move || {
            if controller.phase.with(|phase| matches!(phase, Phase::Saving)) {
                return view! { <p role="status">"Verifying a Hub unlink…"</p> }.into_any();
            }
            let notice = project.get().and_then(|id| controller.notices.with(|notices| notices.get(&id).copied()));
            let (role, text) = match notice {
                Some(Notice::Verified) => ("status", "Hub unlink verified. The record and its local sync manifest are absent. VR was not called."),
                Some(Notice::Unknown) => ("alert", "Hub unlink could not be verified. It may already have been applied. Recheck the Hub records; do not retry from this session."),
                Some(Notice::Error(Failure::Conflict)) => ("alert", "The Hub record or its dependencies changed. Open a new impact preview."),
                Some(Notice::Error(Failure::ReviewExpired)) => ("alert", "The unlink review is no longer valid. Open a new impact preview."),
                Some(Notice::Error(_)) => ("alert", "Hub unlink review unavailable."),
                None => return ().into_any(),
            };
            view! { <p id="hub-unlink-notice" tabindex="-1" role=role>{text}</p> }.into_any()
        }}
    }
}
