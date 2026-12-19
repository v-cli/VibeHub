use crate::{
    browser::{handoff_atlas, preview_details},
    handoff_flow::{Barrier, Flows, Notice, Review},
    route::HashRoute,
};
use leptos::{html, prelude::*, task::spawn_local};
use vibehub_fixtures::SimHandoff;
use vibehub_protocol::*;

#[derive(Clone, Copy)]
pub(crate) struct HandoffController {
    desktop: bool,
    flows: RwSignal<Flows>,
    simulation: RwSignal<SimHandoff>,
    session_tag: StoredValue<Option<String>>,
}

impl HandoffController {
    pub(crate) fn new(desktop: bool, simulation: RwSignal<SimHandoff>) -> Self {
        let mut bytes = [0u8; 16];
        let tag = window().crypto().ok().and_then(|crypto| {
            crypto.get_random_values_with_u8_array(&mut bytes).ok()?;
            Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
        });
        Self {
            desktop,
            flows: RwSignal::new(Flows::default()),
            simulation,
            session_tag: StoredValue::new(tag),
        }
    }

    fn receipt_path(self, id: u64) -> Option<String> {
        self.session_tag
            .with_value(|tag| Some(format!("/journal/receipt/{}-{id}", tag.as_ref()?)))
    }

    fn local_receipt_id(self, (tag, id): (&str, u64)) -> Option<u64> {
        self.session_tag
            .with_value(|current| (current.as_deref() == Some(tag)).then_some(id))
    }

    async fn request(self, request: AtlasHandoffRequest) -> Option<AtlasHandoffResult> {
        if self.desktop {
            let wire = serde_wasm_bindgen::to_value(&request).ok()?;
            serde_wasm_bindgen::from_value(handoff_atlas(wire).await.ok()?).ok()
        } else {
            let now = window().performance().map_or(0, |clock| clock.now() as u64);
            self.simulation
                .try_update(|fixture| fixture.dispatch(request, now))
        }
    }

    pub(crate) fn send(self, scope: HandoffScope, action: HandoffAction) {
        let Some(ticket) = self
            .flows
            .try_update(|flows| flows.begin(scope, action))
            .flatten()
        else {
            return;
        };
        spawn_local(async move {
            let response = self.request(ticket.request.clone()).await;
            if let Some(discard) = self
                .flows
                .try_update(|flows| flows.finish(ticket, response))
                .flatten()
            {
                let _ = self.request(discard).await;
            }
        });
    }

    pub(crate) fn ensure_checked(self, scope: HandoffScope) {
        let check = self.flows.with_untracked(|flows| {
            flows
                .flow(&scope)
                .is_none_or(|flow| !flow.checked && !flow.busy())
        });
        if check {
            self.send(scope, HandoffAction::State);
        }
    }

    pub(crate) fn needs_review(self, scope: &HandoffScope) -> bool {
        self.flows.with(|flows| {
            flows
                .flow(scope)
                .is_some_and(|flow| flow.barrier.is_some() || flow.review.is_some())
        })
    }

    pub(crate) fn profile_edit_blocked(self, scope: &HandoffScope) -> bool {
        self.flows.with(|flows| {
            flows
                .flow(scope)
                .is_some_and(|flow| flow.busy() || flow.barrier.is_some() || flow.review.is_some())
        })
    }

    pub(crate) fn leave(self, scope: &HandoffScope) {
        if let Some(discard) = self.flows.try_update(|flows| flows.leave(scope)).flatten() {
            spawn_local(async move {
                let _ = self.request(discard).await;
            });
        }
    }
}

fn notice_text(notice: Notice) -> &'static str {
    match notice {
        Notice::Rejected => {
            "Approval was rejected: it expired, was discarded, or the reviewed target changed. No new copy was authorized. Build a fresh plan."
        }
        Notice::Transport => {
            "The request response could not be verified. Do not repeat a copy or record action. Check the pending state first."
        }
        Notice::Host(ReadFailure::BaselineReviewRequired) => {
            "VR blocked this plan because the synchronization baseline needs review. No reset was attempted."
        }
        Notice::Host(ReadFailure::ScopeChanged) => {
            "State changed, the review expired, the evidence is incomplete, or another request is running. Inspect the current state before proceeding."
        }
        Notice::Host(ReadFailure::CapabilityUnavailable) => {
            "Required offline VR capability or tool approval is unavailable."
        }
        Notice::Host(ReadFailure::InvalidArgument | ReadFailure::NotFound) => {
            "This project or Pair is not available for handoff."
        }
        Notice::Host(_) => {
            "The host could not complete this step. No successful outcome was assumed."
        }
    }
}

#[component]
pub(crate) fn HandoffDesk(
    controller: HandoffController,
    #[prop(into)] scope: Signal<Option<HandoffScope>>,
) -> impl IntoView {
    let untracked_reviewed = RwSignal::new(false);
    let heading = NodeRef::<html::H2>::new();
    let focus_heading = move || {
        if let Some(title) = heading.get_untracked() {
            let _ = title.focus();
            title.scroll_into_view();
        }
    };
    let active_scope = scope;
    view! {
        <section class="handoff-review" aria-labelledby="handoff-title" hidden=move || scope.with(Option::is_none)>
            <h2 id="handoff-title" tabindex="-1" node_ref=heading>"Handoff review"</h2>
            <p class="hint">{if controller.desktop { "Local Private → Git · no staging, commit, or push" } else { "Simulation · no file or desktop access" }}</p>
            {move || {
                let Some(scope) = scope.get() else { return ().into_any(); };
                controller.flows.with(|flows| {
                    let flow = flows.flow(&scope);
                    let busy = flow.is_some_and(|flow| flow.busy());
                    let checked = flow.is_some_and(|flow| flow.checked);
                    let review = flow.and_then(|f| f.review.clone());
                    let barrier = flow.and_then(|f| f.barrier.clone());
                    let notice = flow.and_then(|f| f.notice);
                    let captured = scope.clone();
                    let send = move |action| {
                        if active_scope.get_untracked().as_ref() == Some(&captured) {
                            focus_heading();
                            controller.send(captured.clone(), action);
                        }
                    };
                    let dismiss = move |_| {
                        if active_scope.get_untracked().as_ref() == Some(&scope) {
                            focus_heading();
                            controller.leave(&scope);
                        }
                        untracked_reviewed.set(false);
                    };
                    let contents = if busy {
                        view! { <p role="status">"Checking handoff evidence…"</p> }.into_any()
                    } else if let Some(review) = review {
                        match review {
                            Review::Plan(plan) => {
                                let confirm = plan.confirmation_id;
                                let heading = match (&confirm, &plan.pending) {
                                    (Some(_), _) => "Review copy plan", (_, Some(_)) => "No files to copy", _ => "Plan blocked",
                                };
                                let detail = preview_details(&plan.preview);
                                view! {
                                    <h3 role="status">{heading}</h3>
                                    {(confirm.is_none() && plan.pending.is_none()).then(|| view! {
                                        <p>"Nothing can be copied from this plan, including paths without conflicts."</p>
                                    })}
                                    <p class="hint">{format!("Private: {} → Git: {}", plan.preview.private_root, plan.preview.git_root)}</p>
                                    {detail}
                                    <div class="spread review-actions">
                                        <button id="cancel-plan" on:click=dismiss>{if confirm.is_some() { "Cancel copy review" } else { "Close plan" }}</button>
                                        {confirm.map(|confirmation_id| view! {
                                            <button type="button" class="review-primary" id="confirm-copy" on:click=move |_| send(HandoffAction::Confirm { confirmation_id: confirmation_id.clone() })>"Confirm local copy"</button>
                                        })}
                                    </div>
                                }.into_any()
                            }
                            Review::Final(diff) => {
                                let untracked = !diff.untracked.is_empty();
                                let paths = |paths: Vec<String>| paths.into_iter().map(|path| view! { <li>{path}</li> }).collect_view();
                                view! {
                                    <h3 role="status">"Final diff · separate review"</h3>
                                    <p>{format!("Plan {} · {} · {} copied and read back · {} staged-only · {} protected", diff.plan_id, diff.branch.unwrap_or_else(|| "Unknown branch".into()), diff.copied, diff.staged_only, diff.hidden_changes)}</p>
                                    {diff.unavailable.map(|message| view! { <p role="alert">{message} " Recording is unavailable."</p> })}
                                    <h4>"Unstaged paths"</h4><ul aria-label="Unstaged paths">{paths(diff.unstaged)}</ul>
                                    {diff.patch.map(|patch| view! { <pre aria-label="Unstaged patch" tabindex="0">{patch}</pre> })}
                                    <h4>"Untracked paths · not part of patch"</h4><ul aria-label="Untracked paths">{paths(diff.untracked)}</ul>
                                    {untracked.then(|| view! {
                                        <label><input id="ack-untracked" type="checkbox" prop:checked=move || untracked_reviewed.get() on:change=move |event| untracked_reviewed.set(event_target_checked(&event)) />" I reviewed the untracked paths separately."</label>
                                    })}
                                    <div class="spread review-actions">
                                        <button id="close-final" on:click=dismiss>"Close Final diff"</button>
                                        {diff.review_id.map(|review_id| view! {
                                            <button type="button" class="review-primary" id="record-final" disabled=move || untracked && !untracked_reviewed.get() on:click=move |_| send(HandoffAction::RecordFinal { review_id: review_id.clone(), untracked_reviewed: untracked_reviewed.get_untracked() })>"Record Final diff review"</button>
                                        })}
                                    </div>
                                }.into_any()
                            }
                        }
                    } else if let Some(barrier) = barrier {
                        match barrier {
                            Barrier::Pending(pending) => view! {
                                <p role="status">{match pending.phase {
                                    HandoffPhase::Unknown => "Copy result unknown. New copies are blocked. Check existing copy evidence; do not retry.",
                                    HandoffPhase::ReadBack => "Local copy read back. Review the working tree separately before recording.",
                                    HandoffPhase::NoCopy => "No files copied. A separate Final diff review is still required.",
                                }}</p>
                                <button id="read-final" on:click=move |_| { untracked_reviewed.set(false); send(HandoffAction::ReadFinal); }>
                                    {if pending.phase == HandoffPhase::Unknown { "Check existing copy evidence" } else { "Read Final diff" }}
                                </button>
                            }.into_any(),
                            Barrier::Unknown => view! {
                                <p role="alert">"Outcome not verified. New copies are blocked for this scope. If no pending evidence is found, inspect VR independently; do not retry from this session."</p>
                                <button id="check-handoff" on:click=move |_| send(HandoffAction::State)>"Check pending evidence"</button>
                            }.into_any(),
                        }
                    } else if checked {
                        view! {
                            <button id="prepare-copy" on:click=move |_| send(HandoffAction::Prepare)>"Build copy review"</button>
                            <p class="hint">"Saves a review plan only. Copy requires a separate confirmation."</p>
                        }.into_any()
                    } else {
                        view! { <button id="check-handoff" on:click=move |_| send(HandoffAction::State)>"Check for a pending handoff"</button> }.into_any()
                    };
                    view! { {notice.map(|notice| view! { <p role="alert">{notice_text(notice)}</p> })}{contents} }.into_any()
                })
            }}
        </section>
    }
}

#[component]
pub(crate) fn RecentActivity(
    controller: HandoffController,
    #[prop(into)] scope: Signal<Option<HandoffScope>>,
    route: RwSignal<HashRoute>,
) -> impl IntoView {
    view! {
        <section class="recent-activity section-head" aria-labelledby="recent-title">
            <div class="spread"><h2 id="recent-title">"Recent activity"</h2><a href=move || route.with(|r| r.href("/journal"))>"Open Journal"</a></div>
            {move || {
                let receipt = scope.get().and_then(|scope| controller.flows.with(|f| f.flow(&scope).and_then(|flow| flow.receipts.last().cloned())));
                if let Some(receipt) = receipt {
                    view! { <p id="handoff-receipt" role="status">{receipt_text(&receipt.evidence)} " · "
                        <a href=move || route.with(|r| r.href(controller.receipt_path(receipt.id).as_deref().unwrap_or("/journal")))>"View Journal receipt"</a>
                    </p> }.into_any()
                } else {
                    view! { <p class="hint">"No recorded handoffs for the current selection in this window."</p> }.into_any()
                }
            }}
        </section>
    }
}

fn receipt_text(receipt: &HandoffReceipt) -> String {
    format!(
        "Review recorded · {} · {} copied · {} unstaged · {} untracked",
        receipt.plan_id, receipt.copied, receipt.unstaged, receipt.untracked
    )
}

#[component]
pub(crate) fn SessionJournal(
    controller: HandoffController,
    route: RwSignal<HashRoute>,
    #[prop(into)] project: Signal<Option<String>>,
    #[prop(into)] selected: Signal<Option<HandoffScope>>,
    desk_path: RwSignal<&'static str>,
    search: RwSignal<String>,
) -> impl IntoView {
    view! {
        <p class="over" data-atlas-section="Journal">"Journal"</p>
        <h1 tabindex="-1">{move || if route.with(|r| r.journal_receipt().is_some()) { "Journal receipt" } else { "Journal" }}</h1>
        <p class="hint">{if controller.desktop { "Current window only · local handoff reviews · not a persistent audit log" } else { "Simulation session only · no real copy or audit records" }}</p>
        <label class="directory-search">"Search handoff receipts" <input id="journal-search" type="search" prop:value=move || search.get() on:input=move |event| search.set(event_target_value(&event)) /></label>
        {move || {
            let current = route.get();
            let filter = project.get();
            controller.flows.with(|flows| {
                let mut entries: Vec<_> = flows.receipts().filter(|(scope, _)| filter.as_ref().is_none_or(|project| project == &scope.project_id)).collect();
                let path = current.journal_receipt();
                let receipt_id = path.and_then(|key| controller.local_receipt_id(key));
                let detail = path.map(|_| {
                    let entry = entries.iter().copied().find(|(_, receipt)| Some(receipt.id) == receipt_id);
                    let detail = entry.map(|(scope, receipt)| {
                        let can_return = selected.with(|selected| selected.as_ref() == Some(scope));
                        view! {
                            <section id="journal-receipt-detail" aria-label="Recorded handoff">
                                <p>{receipt_text(&receipt.evidence)}</p>
                                <dl>
                                    <dt>"Project ID"</dt><dd>{scope.project_id.clone()}</dd>
                                    <dt>"Pair ID"</dt><dd>{scope.pair_id.clone()}</dd>
                                </dl>
                                <p class="hint">"This receipt records a local review, not staging, a commit or a push."</p>
                            </section>
                            {can_return.then(|| view! {
                                <p><a id="receipt-return" href=current.href(desk_path.get())>"Return to handoff"</a></p>
                            })}
                        }
                    });
                    view! {
                        {if let Some(detail) = detail { detail.into_any() } else { view! { <p>"Receipt not available in this window or project scope."</p> }.into_any() }}
                        <p><a id="journal-list-return" href=current.href("/journal")>"Back to Journal"</a></p>
                    }
                });
                entries.sort_by_key(|(_, receipt)| std::cmp::Reverse(receipt.id));
                let empty = entries.is_empty();
                let query = search.with(|text| text.trim().to_lowercase());
                entries.retain(|(scope, receipt)| [&scope.project_id, &scope.pair_id, &receipt.evidence.plan_id].iter().any(|field| field.to_lowercase().contains(&query)));
                let count = entries.len();
                let entries = entries.into_iter().map(|(scope, receipt)| {
                    let selected = Some(receipt.id) == receipt_id;
                    let label = receipt_text(&receipt.evidence);
                    let href = controller.receipt_path(receipt.id).map(|path| current.href(&path));
                    view! {
                        <li class="directory-row" data-selected=selected.then_some("true")>{match href { Some(href) => view! { <a href=href aria-current=selected.then_some("page")>{label}</a> }.into_any(), None => label.into_any() }}
                            <span class="hint">{format!("Project {} · Pair {}", scope.project_id, scope.pair_id)}</span>
                        </li>
                    }
                }).collect_view();
                view! {
                    <div class="directory-layout" class:show-detail=path.is_some()>
                        <div class="directory-list">
                            <p class="hint" role="status">{if empty { "No recorded handoffs in this session scope.".into() } else if count == 0 { "No matching handoff receipts.".into() } else if count == 1 { "1 receipt".into() } else { format!("{count} receipts") }}</p>
                            <ul id="session-journal">{entries}</ul>
                        </div>
                        <div class="directory-detail">{if let Some(detail) = detail { detail.into_any() } else { view! { <p class="hint">"Select a receipt to view details."</p> }.into_any() }}</div>
                    </div>
                }.into_any()
            })
        }}
    }
}
