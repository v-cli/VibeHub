use crate::{
    browser::{current_route, focus_element},
    route::HashRoute,
};
use leptos::{prelude::*, task::spawn_local};
use vibehub_protocol::{
    HubProfileCreateFailure as Failure, HubProfileCreateOutcome as Outcome,
    HubProfileCreateRequest as Request, HubProfileCreateResult, HubProfileDraft, HubProfileHook,
    HubProfileSummary,
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/desktop.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = profileCreateAtlas)]
    async fn profile_create_atlas(request: JsValue) -> Result<JsValue, JsValue>;
}

const RULES: [(&str, &str); 6] = [
    ("include", "Include rules"),
    ("exclude", "Exclude rules"),
    ("sensitive", "Sensitive rules"),
    ("required", "Required source rules"),
    ("preserved", "Preserved target rules"),
    ("forbidden", "Forbidden boundary rules"),
];

fn rules(draft: &HubProfileDraft) -> [&[String]; 6] {
    [
        &draft.include_rules,
        &draft.exclude_rules,
        &draft.sensitive_rules,
        &draft.required_rules,
        &draft.preserved_rules,
        &draft.forbidden_rules,
    ]
}

#[derive(Clone)]
enum Phase {
    Idle,
    Loading,
    Form,
    Preparing,
    Review(Box<HubProfileDraft>, String, HashRoute),
    Saving,
}
#[derive(Clone)]
enum Notice {
    Error(Failure),
    Verified(HubProfileSummary),
    Unknown,
}

#[derive(Clone, Copy)]
pub(crate) struct ProfileCreate {
    phase: RwSignal<Phase>,
    notice: RwSignal<Option<Notice>>,
    epoch: RwSignal<u64>,
    hooks: RwSignal<Vec<HubProfileHook>>,
    draft: RwSignal<HubProfileDraft>,
    text: RwSignal<[String; 6]>,
    desktop: bool,
    simulation: RwSignal<vibehub_fixtures::SimHandoff>,
}

impl ProfileCreate {
    pub fn new(desktop: bool, simulation: RwSignal<vibehub_fixtures::SimHandoff>) -> Self {
        Self {
            phase: RwSignal::new(Phase::Idle),
            notice: RwSignal::new(None),
            epoch: RwSignal::new(0),
            hooks: RwSignal::new(vec![]),
            draft: RwSignal::new(HubProfileDraft::default()),
            text: RwSignal::new(Default::default()),
            desktop,
            simulation,
        }
    }

    async fn call(self, request: Request) -> Option<HubProfileCreateResult> {
        if !self.desktop {
            let now = window().performance().map_or(0, |clock| clock.now() as u64);
            return self
                .simulation
                .try_update(|sim| sim.profile_create(request, now));
        }
        serde_wasm_bindgen::from_value(
            profile_create_atlas(serde_wasm_bindgen::to_value(&request).ok()?)
                .await
                .ok()?,
        )
        .ok()
    }

    pub fn leave(self) {
        self.epoch.update(|epoch| *epoch += 1);
        match self.phase.get_untracked() {
            Phase::Saving => return,
            Phase::Review(_, review_id, _) => self.discard(review_id),
            _ => {}
        }
        self.phase.set(Phase::Idle);
        if self
            .notice
            .with_untracked(|notice| matches!(notice, Some(Notice::Error(_))))
        {
            self.notice.set(None);
        }
    }

    fn discard(self, review_id: String) {
        spawn_local(async move {
            let _ = self.call(Request::Discard { review_id }).await;
        });
    }

    fn open(self) {
        if !matches!(self.phase.get_untracked(), Phase::Idle)
            || self
                .notice
                .with_untracked(|notice| matches!(notice, Some(Notice::Unknown)))
        {
            return;
        }
        let source = current_route();
        if source.path != "/pairs" {
            return;
        }
        let epoch = self.epoch.get_untracked();
        self.phase.set(Phase::Loading);
        self.notice.set(None);
        spawn_local(async move {
            let response = self.call(Request::Hooks).await;
            if self.epoch.get_untracked() != epoch || current_route() != source {
                return;
            }
            if let Some(Ok(Outcome::Hooks { items })) = response {
                let draft = HubProfileDraft::default();
                self.text.set(rules(&draft).map(|lines| lines.join("\n")));
                self.draft.set(draft);
                self.hooks.set(items);
                self.phase.set(Phase::Form);
                request_animation_frame(|| focus_element("#profile-new-title"));
            } else {
                self.phase.set(Phase::Idle);
                self.error(Failure::Unavailable);
            }
        });
    }

    fn error(self, error: Failure) {
        self.notice.set(Some(Notice::Error(error)));
        request_animation_frame(|| focus_element("#profile-new-notice"));
    }

    fn prepare(self) {
        if !matches!(self.phase.get_untracked(), Phase::Form) {
            return;
        }
        let source = current_route();
        if source.path != "/pairs" {
            return;
        }
        let epoch = self.epoch.get_untracked();
        let mut draft = self.draft.get_untracked();
        let text = self.text.get_untracked();
        [
            draft.include_rules,
            draft.exclude_rules,
            draft.sensitive_rules,
            draft.required_rules,
            draft.preserved_rules,
            draft.forbidden_rules,
        ] = text.map(|field| {
            field
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect()
        });
        let draft = match draft.normalize() {
            Ok(draft) => Box::new(draft),
            Err(error) => {
                self.error(error);
                return;
            }
        };
        self.notice.set(None);
        self.phase.set(Phase::Preparing);
        spawn_local(async move {
            let result = self
                .call(Request::Prepare {
                    draft: draft.clone(),
                })
                .await;
            let attached = self.epoch.get_untracked() == epoch && current_route() == source;
            let error = match result {
                Some(Ok(Outcome::Prepared {
                    draft: actual,
                    review_id,
                })) => {
                    if attached && actual == draft && !review_id.is_empty() {
                        self.phase.set(Phase::Review(actual, review_id, source));
                        request_animation_frame(|| focus_element("#profile-new-review"));
                        return;
                    }
                    self.discard(review_id);
                    Failure::Unavailable
                }
                Some(Err(error)) => error,
                _ => Failure::Unavailable,
            };
            if attached {
                self.phase.set(Phase::Form);
                self.error(error);
            }
        });
    }

    fn confirm(self, verified: Callback<String>) {
        let Phase::Review(draft, review_id, source) = self.phase.get_untracked() else {
            return;
        };
        if current_route() != source {
            return;
        }
        let epoch = self.epoch.get_untracked();
        self.phase.set(Phase::Saving);
        spawn_local(async move {
            let result = self.call(Request::Confirm { review_id }).await;
            let attached = self.epoch.get_untracked() == epoch && current_route() == source;
            match result {
                Some(Ok(Outcome::Verified { profile }))
                    if profile.version == 1
                        && profile.delete_policy == "never"
                        && profile.name == draft.name
                        && !profile.id.is_empty() =>
                {
                    if attached {
                        verified.run(profile.id.clone());
                    }
                    self.notice.set(Some(Notice::Verified(profile)));
                }
                Some(Err(error)) => {
                    if attached {
                        self.phase.set(Phase::Form);
                        self.error(error);
                        return;
                    }
                }
                _ => self.notice.set(Some(Notice::Unknown)),
            }
            self.phase.set(Phase::Idle);
            if attached {
                request_animation_frame(|| focus_element("#profile-new-notice"));
            }
        });
    }
}

fn message(error: Failure) -> &'static str {
    match error {
        Failure::InvalidName => "Enter a nonempty Profile name (up to 160 bytes).",
        Failure::InvalidRules => {
            "Use valid portable relative globs, one per line. Each group supports up to 100 rules."
        }
        Failure::InvalidHooks => "Select only distinct commands from the controlled Hook registry.",
        Failure::InvalidPolicy => "Select supported sync policies.",
        Failure::Duplicate => "A Hub Profile with that name already exists.",
        Failure::ReviewExpired => {
            "This review expired or was already used. Review the draft again."
        }
        Failure::Unavailable => "Hub Profile creation is unavailable.",
    }
}

#[component]
pub(crate) fn ProfileCreatePanel(
    controller: ProfileCreate,
    clear_preview: Callback<()>,
    verified: Callback<String>,
) -> impl IntoView {
    let draft = controller.draft;
    let text = controller.text;
    let cancel = move |_| {
        controller.leave();
        request_animation_frame(|| focus_element("#profile-new-open"));
    };
    view! {
        <section aria-label="Create Hub Sync Profile">
            {move || controller.notice.get().map(|notice| match notice {
                Notice::Error(error) => view! { <p id="profile-new-notice" role="alert" tabindex="-1">{message(error)}</p> }.into_any(),
                Notice::Verified(profile) => view! { <p id="profile-new-notice" role="status" tabindex="-1">{format!("Hub Profile created and verified: {} · v1 · {}. No Pair was rebound and no Hook was run.", profile.name, profile.id)}</p> }.into_any(),
                Notice::Unknown => view! { <p id="profile-new-notice" role="alert" tabindex="-1">"Creation could not be verified. The Profile may already exist. Search the Hub directory; do not retry from this window."</p> }.into_any(),
            })}
            {move || match controller.phase.get() {
                Phase::Idle => view! { <button id="profile-new-open" disabled=move || controller.notice.with(|notice| matches!(notice, Some(Notice::Unknown))) on:click=move |_| { clear_preview.run(()); controller.open(); }>"Create Hub Profile"</button> }.into_any(),
                Phase::Loading | Phase::Preparing => view! { <p role="status">"Checking Profile configuration…"</p><button id="profile-new-cancel" on:click=cancel>"Cancel"</button> }.into_any(),
                Phase::Saving => view! { <p role="status">"Saving and verifying Hub Profile…"</p> }.into_any(),
                Phase::Form => view! {
                    <h3 id="profile-new-title" tabindex="-1">"New shared Hub Sync Profile"</h3>
                    <p class="hint">"Version 1 · Delete: never · File permissions: preserve. Hooks are stored as references, not executed."</p>
                    <form class="hub-create-form" on:submit=move |ev| { ev.prevent_default(); controller.prepare(); }>
                        <label>"Name" <input id="profile-new-name" required maxlength="160" prop:value=move || draft.with(|d| d.name.clone()) on:input=move |ev| draft.update(|d| d.name = event_target_value(&ev)) /></label>
                        <p class="hint">"Enter one portable relative glob per line. Leave a group blank to store no rules in that group."</p>
                        {RULES.into_iter().enumerate().map(|(index, (id, label))| view! {
                            <label>{label}
                                <textarea id=format!("profile-new-{id}") rows="2" maxlength="51300" prop:value=move || text.with(|t| t[index].clone()) on:input=move |ev| text.update(|t| t[index] = event_target_value(&ev))></textarea>
                            </label>
                        }).collect_view()}
                        <label>"Symlinks" <select id="profile-new-symlinks" prop:value=move || draft.with(|d| d.symlink_policy.clone()) on:change=move |ev| draft.update(|d| d.symlink_policy = event_target_value(&ev))><option value="skip">"Skip"</option><option value="preserve">"Preserve"</option></select></label>
                        <label>"Line endings" <select id="profile-new-endings" prop:value=move || draft.with(|d| d.line_ending_policy.clone()) on:change=move |ev| draft.update(|d| d.line_ending_policy = event_target_value(&ev))><option value="preserve">"Preserve"</option><option value="lf">"LF"</option><option value="crlf">"CRLF"</option></select></label>
                        {[true, false].into_iter().map(|pre| view! {
                            <fieldset>
                                <legend>{if pre { "Controlled pre-sync Hooks" } else { "Controlled post-sync Hooks" }}</legend>
                                {controller.hooks.get().into_iter().enumerate().map(|(index, hook)| {
                                    let id = hook.id.clone();
                                    let check = hook.id.clone();
                                    let outputs = if hook.declared_outputs.is_empty() { "no file outputs".into() } else { hook.declared_outputs.join(", ") };
                                    view! { <label class="profile-hook-option">
                                        <input id=format!("profile-new-{}-{index}", if pre { "pre" } else { "post" }) type="checkbox"
                                            prop:checked=move || draft.with(|d| (if pre { &d.pre_hooks } else { &d.post_hooks }).contains(&check))
                                            on:change=move |ev| draft.update(|d| {
                                                let hooks = if pre { &mut d.pre_hooks } else { &mut d.post_hooks };
                                                hooks.retain(|value| value != &id);
                                                if event_target_checked(&ev) { hooks.push(id.clone()); }
                                            }) />
                                        {format!("{} · {} risk · {outputs}", hook.label, hook.risk_level)}
                                    </label> }
                                }).collect_view()}
                            </fieldset>
                        }).collect_view()}
                        <div class="catalog-nav"><button id="profile-new-prepare" type="submit">"Review Profile"</button><button id="profile-new-cancel" type="button" on:click=cancel>"Cancel"</button></div>
                    </form>
                }.into_any(),
                Phase::Review(review, _, _) => {
                    let details = RULES.into_iter().zip(rules(&review)).chain([(("pre", "Pre-sync Hooks"), review.pre_hooks.as_slice()), (("post", "Post-sync Hooks"), review.post_hooks.as_slice())]).map(|((_, label), lines)| view! {
                        <dt>{label}</dt><dd class="planned-path">{if lines.is_empty() { "None".into() } else { lines.join(" · ") }}</dd>
                    }).collect_view();
                    view! {
                        <h3 id="profile-new-review" class="planned-path" tabindex="-1">{format!("Review new Hub Profile: {}", review.name)}</h3>
                        <p>"Only a new v1 Profile and its creation audit will be saved. No Pair, VR Profile, manifest or snapshot changes. No Hooks run."</p>
                        <dl><dt>"Policies"</dt><dd>{format!("Delete: never · Symlinks: {} · Line endings: {} · Permissions: preserve", review.symlink_policy, review.line_ending_policy)}</dd>{details}</dl>
                        <div class="catalog-nav">
                            <button id="profile-new-confirm" on:click=move |_| controller.confirm(verified)>"Confirm Profile creation"</button>
                            <button id="profile-new-back" on:click=move |_| {
                                if let Phase::Review(_, id, _) = controller.phase.get_untracked() { controller.discard(id); controller.phase.set(Phase::Form); request_animation_frame(|| focus_element("#profile-new-title")); }
                            }>"Back to edit"</button>
                            <button id="profile-new-cancel" on:click=cancel>"Cancel"</button>
                        </div>
                    }.into_any()
                }
            }}
        </section>
    }
}
