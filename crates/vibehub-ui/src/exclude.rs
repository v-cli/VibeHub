use std::collections::HashMap;

use leptos::{prelude::*, task::spawn_local};
use vibehub_fixtures::SimHandoff;
use vibehub_protocol::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/src/desktop.js")]
extern "C" {
    #[wasm_bindgen(catch, js_name = excludeAtlas)]
    async fn exclude_atlas(request: JsValue) -> Result<JsValue, JsValue>;
}

#[derive(Clone, Copy)]
pub(crate) struct ExcludeController {
    desktop: bool,
    simulation: RwSignal<SimHandoff>,
    flows: RwSignal<HashMap<HandoffScope, Flow>>,
}

#[derive(Clone, Default)]
struct Flow {
    flight: Option<bool>, // Some(attached); detached reviews must never be displayed
    review: Option<ExcludeReview>,
    result: Option<ExcludeOutcome>,
    failed: bool,
}

fn valid_review(review: &ExcludeReview, rule: &str) -> bool {
    if review.confirmation_id.is_none() {
        return review.current == review.proposed
            && review
                .current
                .excludes
                .iter()
                .any(|existing| existing == rule);
    }
    let mut excludes = review.current.excludes.clone();
    if excludes.iter().any(|existing| existing == rule) {
        return false;
    }
    excludes.push(rule.into());
    review.current.name != review.proposed.name
        && review.current.includes == review.proposed.includes
        && review.current.preserves == review.proposed.preserves
        && excludes == review.proposed.excludes
        && review
            .confirmation_id
            .as_ref()
            .is_some_and(|id| !id.is_empty())
}

impl ExcludeController {
    pub(crate) fn new(desktop: bool, simulation: RwSignal<SimHandoff>) -> Self {
        Self {
            desktop,
            simulation,
            flows: RwSignal::new(HashMap::new()),
        }
    }

    pub(crate) fn blocks_handoff(self, scope: &HandoffScope) -> bool {
        self.flows.with(|flows| {
            flows.iter().any(|(target, flow)| {
                target.pair_id == scope.pair_id
                    && (flow.flight.is_some()
                        || matches!(flow.result, Some(ExcludeOutcome::Unknown)))
            })
        })
    }

    async fn request(self, scope: HandoffScope, action: ExcludeAction) -> Option<ExcludeOutcome> {
        let request = AtlasExcludeRequest {
            scope: scope.clone(),
            action,
        };
        let reply = if self.desktop {
            let wire = serde_wasm_bindgen::to_value(&request).ok()?;
            serde_wasm_bindgen::from_value::<AtlasExcludeResult>(exclude_atlas(wire).await.ok()?)
                .ok()?
        } else {
            let now = window().performance().map_or(0, |clock| clock.now() as u64);
            self.simulation
                .try_update(|fixture| fixture.exclude(request, now))?
        }
        .ok()?;
        (reply.scope == scope).then_some(reply.outcome)
    }

    fn discard(self, scope: HandoffScope, confirmation_id: String) {
        spawn_local(async move {
            let _ = self
                .request(scope, ExcludeAction::Discard { confirmation_id })
                .await;
        });
    }

    pub(crate) fn leave(self, scope: &HandoffScope) {
        let discarded = self
            .flows
            .try_update(|flows| {
                let flow = flows.get_mut(scope)?;
                if flow.flight.is_some() {
                    flow.flight = Some(false);
                }
                flow.failed = false;
                flow.review.take()?.confirmation_id
            })
            .flatten();
        if let Some(id) = discarded {
            self.discard(scope.clone(), id);
        }
    }

    fn unknown(self, scope: &HandoffScope) -> bool {
        self.flows.with(|flows| {
            flows.iter().any(|(target, flow)| {
                target.pair_id == scope.pair_id
                    && matches!(flow.result, Some(ExcludeOutcome::Unknown))
            })
        })
    }

    fn send(self, scope: HandoffScope, confirm: bool, directory: Option<String>) {
        if self.blocks_handoff(&scope) {
            return;
        }
        let advanced = directory.is_some();
        let (prepare, rule) = if let Some(directory) = directory {
            let Some(rule) = atlas_directory_rule(&directory) else {
                return;
            };
            (ExcludeAction::PrepareDirectory { directory }, rule)
        } else {
            (ExcludeAction::Prepare {}, ATLAS_EXCLUDE_RULE.into())
        };
        let Some((action, expected)) = self
            .flows
            .try_update(|flows| {
                let flow = flows.entry(scope.clone()).or_default();
                if flow.flight.is_some() || matches!(flow.result, Some(ExcludeOutcome::Unknown)) {
                    return None;
                }
                let (action, expected) = if confirm {
                    let review = flow.review.take()?;
                    (
                        ExcludeAction::Confirm {
                            confirmation_id: review.confirmation_id?,
                        },
                        Some(review.proposed),
                    )
                } else {
                    if flow.review.is_some() {
                        return None;
                    }
                    (prepare, None)
                };
                flow.flight = Some(true);
                flow.result = None;
                flow.failed = false;
                Some((action, expected))
            })
            .flatten()
        else {
            return;
        };
        spawn_local(async move {
            let reply = self.request(scope.clone(), action).await;
            let discarded = self
                .flows
                .try_update(|flows| {
                    let flow = flows.get_mut(&scope)?;
                    let attached = flow.flight.take()?;
                    match (expected, reply) {
                        (None, Some(ExcludeOutcome::Prepared(review))) => {
                            if attached && valid_review(&review, &rule) {
                                flow.review = Some(review);
                                if advanced {
                                    request_animation_frame(|| {
                                        if crate::browser::current_route().path == "/pairs" {
                                            crate::browser::focus_element("#exclude-title");
                                        }
                                    });
                                }
                            } else {
                                flow.failed = attached;
                                return review.confirmation_id;
                            }
                        }
                        (Some(expected), Some(ExcludeOutcome::Applied(actual)))
                            if actual == expected =>
                        {
                            flow.result = Some(ExcludeOutcome::Applied(actual));
                        }
                        (Some(_), Some(ExcludeOutcome::Rejected)) => {
                            flow.result = Some(ExcludeOutcome::Rejected)
                        }
                        (Some(_), _) => flow.result = Some(ExcludeOutcome::Unknown),
                        (None, _) => flow.failed = attached,
                    }
                    None
                })
                .flatten();
            if let Some(id) = discarded {
                self.discard(scope, id);
            }
        });
    }
}

#[component]
pub(crate) fn ExcludeDesk(
    controller: ExcludeController,
    scope: Signal<Option<HandoffScope>>,
    close: Callback<()>,
    #[prop(optional)] advanced: bool,
) -> impl IntoView {
    let directory = RwSignal::new(String::new());
    let cancel = move |target: &HandoffScope| {
        controller.leave(target);
        if advanced {
            request_animation_frame(|| crate::browser::focus_element("#exclude-directory"));
        }
    };
    view! {
        <section id="exclude-review" aria-labelledby="exclude-title">
            <h2 id="exclude-title" tabindex="-1">{if advanced { "Add a directory exclusion" } else { "Keep scratch/ private" }}</h2>
            <p class="hint">"Current Pair only · changes VR sync rules, not files, Git history or VibeVersion settings. Existing baselines are not reset."</p>
            {move || {
                let Some(target) = scope.get() else { return ().into_any(); };
                let flow = controller.flows.with(|flows| flows.get(&target).cloned().unwrap_or_default());
                let active = target.clone();
                let cancel_review = move |_| cancel(&active);
                let send = move |confirm| {
                    if scope.get_untracked().as_ref() == Some(&target) {
                        controller.send(target.clone(), confirm, (advanced && !confirm).then(|| directory.get_untracked()));
                    }
                };
                if flow.flight.is_some() {
                    view! { <p role="status">"Checking exclude evidence…"</p> }.into_any()
                } else if let Some(review) = flow.review {
                    let changed = review.confirmation_id.is_some();
                    let rules = |rows: Vec<String>| if rows.is_empty() { "None".into() } else { rows.join(", ") };
                    view! {
                        {advanced.then(|| view! { <p class="hint">"VR Pair ID: "<code>{scope.get_untracked().map(|target| target.pair_id)}</code></p> })}
                        <p role="status">{if changed { "Review exclude rule · one Pair only" } else { "Already excluded · no write needed" }}</p>
                        <dl>
                            <dt>"Current profile"</dt><dd>{review.current.name}</dd>
                            <dt>"Current exclusions"</dt><dd>{rules(review.current.excludes)}</dd>
                            <dt>"Proposed profile"</dt><dd>{review.proposed.name}</dd>
                            <dt>"Proposed exclusions"</dt><dd>{rules(review.proposed.excludes)}</dd>
                            <dt>"Unchanged includes"</dt><dd>{rules(review.proposed.includes)}</dd>
                            <dt>"Unchanged preserves"</dt><dd>{rules(review.proposed.preserves)}</dd>
                        </dl>
                        {changed.then(|| view! {
                            <p>"Only this Pair will use the new profile. Other Pairs keep their current profiles."</p>
                            <button id="confirm-exclude" on:click=move |_| {
                                if advanced { request_animation_frame(|| crate::browser::focus_element("#exclude-title")); }
                                send(true);
                            }>"Confirm Pair rule change"</button>
                        })}
                        {advanced.then(|| view! { <button id="cancel-pair-exclude" on:click=cancel_review>{if changed { "Cancel review" } else { "Back to directory entry" }}</button> })}
                    }.into_any()
                } else {
                    let unknown = scope.with(|scope| scope.as_ref().is_some_and(|target| controller.unknown(target)));
                    view! {
                        {match flow.result {
                            _ if unknown => view! { <p role="alert">"Rule result not verified. It may already be saved. Check the current VR profile independently; do not retry from this session."</p> }.into_any(),
                            Some(ExcludeOutcome::Applied(profile)) => view! { <p id="exclude-applied" role="status">{format!("Rule read back · {} bound to this Pair. Build a fresh handoff preview to inspect the new scope.", profile.name)}</p> }.into_any(),
                            Some(ExcludeOutcome::Rejected) => view! { <p role="alert">"Rule change rejected. No successful update was assumed. Build a fresh review only after checking the Pair."</p> }.into_any(),
                            _ if flow.failed => view! { <p role="alert">"Exclude review unavailable. Check the Pair, handoff state and offline VR capability."</p> }.into_any(),
                            _ => ().into_any(),
                        }}
                        {if advanced && !unknown { view! {
                            <label for="exclude-directory">"Relative directory"</label>
                            <input id="exclude-directory" type="text" maxlength="256" placeholder="e.g. docs/drafts" prop:value=move || directory.get() on:input=move |event| directory.set(event_target_value(&event)) />
                            <p class="hint">"Matches descendants of this directory from the project root. Use ASCII letters, numbers, dots, underscores, hyphens and spaces inside names. Use / between segments; no wildcards, leading or trailing slash, . or .. segments."</p>
                        }.into_any() } else { ().into_any() }}
                        <button id="prepare-exclude" hidden=unknown disabled=move || advanced && directory.with(|text| atlas_directory_rule(text).is_none()) on:click=move |_| send(false)>{if advanced { "Review directory exclusion" } else { "Review scratch/ exclusion" }}</button>
                    }.into_any()
                }
            }}
            {(!advanced).then(|| view! { <p><button id="close-exclude" on:click=move |_| close.run(())>"Return to Pair"</button></p> })}
        </section>
    }
}
