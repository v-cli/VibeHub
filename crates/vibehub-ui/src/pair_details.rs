use crate::{
    browser::{failure_text, focus_element},
    hub_create::{HubCreate, HubCreatePanel},
    hub_unlink::{HubUnlink, HubUnlinkControls, HubUnlinkNotice},
    read_slot::ReadSlot,
};
use leptos::prelude::*;
use vibehub_protocol::{HandoffScope, HubPairSummary, HubUnlinkTarget, ReadFailure, Readout};

#[component]
pub(crate) fn VrPairDetails(
    pairs: RwSignal<ReadSlot>,
    scope: Signal<Option<HandoffScope>>,
) -> impl IntoView {
    view! {
        {move || {
            let selected = scope.get()?;
            let pair = pairs.with(|slot| match &slot.result {
                Some(Ok(Readout::Pairs(page))) if page.project_id == selected.project_id =>
                    page.items.iter().find(|pair| pair.id == selected.pair_id).cloned(),
                _ => None,
            })?;
            Some(view! {
                <section id="vr-pair-detail" class="pair-details" aria-labelledby="vr-pair-title">
                    <h2 id="vr-pair-title">"VR Pair details"</h2>
                    <p class="hint">"Source: last offline VibeRemote Pair list. The private root matched the selected project; the Git root and Profile ID are recorded references, not availability checks. Recheck after a rule change."</p>
                    <dl>
                        <dt>"Name"</dt><dd>{pair.name}</dd>
                        <dt>"VR Pair ID"</dt><dd>{pair.id}</dd>
                        <dt>"Private root"</dt><dd>{pair.private_root}</dd>
                        <dt>"Git root"</dt><dd>{pair.git_root}</dd>
                        <dt>"VR Profile ID"</dt><dd>{pair.profile_id}</dd>
                    </dl>
                </section>
            })
        }}
    }
}

fn hub_references(pair: HubPairSummary) -> impl IntoView {
    view! {
        <dl>
            <dt>"Hub record ID"</dt><dd>{pair.id}</dd>
            <dt>"Private project"</dt><dd>{pair.private_project.unwrap_or_else(|| "Not visible".into())}</dd>
            <dt>"Git project"</dt><dd>{pair.git_project.unwrap_or_else(|| "Not visible".into())}</dd>
            <dt>"Hub Sync Profile"</dt><dd>{pair.profile}</dd>
        </dl>
    }
}

#[component]
pub(crate) fn HubPairDetails(
    catalog: RwSignal<ReadSlot>,
    impact: RwSignal<ReadSlot>,
    preview: Callback<(String, String)>,
    reload: Callback<()>,
    unlink: HubUnlink,
    create: HubCreate,
    project: ReadSignal<Option<String>>,
) -> impl IntoView {
    let opener = RwSignal::new(None::<usize>);
    let create_available = Signal::derive(move || {
        unlink.idle() && catalog.with(|slot| matches!(slot.result, Some(Ok(Readout::HubPairs(_)))))
    });
    let clear_preview = Callback::new(move |_: ()| impact.update(ReadSlot::clear));
    let close = Callback::new(move |_: ()| {
        unlink.leave();
        impact.update(ReadSlot::clear);
        if let Some(index) = opener.get_untracked() {
            request_animation_frame(move || focus_element(&format!("#hub-preview-{index}")));
        }
    });
    Effect::new(move |_| {
        if impact.with(|slot| slot.result.is_some()) {
            request_animation_frame(|| focus_element("#hub-impact-title"));
        }
    });
    view! {
        <section id="hub-pair-detail" class="pair-details" aria-labelledby="hub-pair-title">
            <h2 id="hub-pair-title">"Hub Pair records"</h2>
            <p class="hint">"Source: this Hub catalog (SQLite). Records are linked by project ID, not by matching VR IDs, names or paths. Inspecting or unlinking a record does not change VR Pair selection."</p>
            <HubUnlinkNotice controller=unlink project />
            <HubCreatePanel controller=create project available=create_available clear_preview refresh=reload />
            {move || match catalog.get().result {
                Some(Ok(Readout::HubPairs(page))) if page.items.is_empty() => view! { <p role="status">"No Hub Pair records for this project."</p> }.into_any(),
                Some(Ok(Readout::HubPairs(page))) => {
                    let rows = page.items.into_iter().enumerate().map(|(index, pair)| {
                        let project = page.project_id.clone();
                        let id = pair.id.clone();
                        let target = HubUnlinkTarget { project_id: project.clone(), hub_pair_id: id.clone() };
                        let edit_id = format!("hub-edit-{index}");
                        let focus = format!("#{edit_id}");
                        let gate = id.clone();
                        let blocked = move || unlink.blocked(&gate) || create.edit_blocked(&gate);
                        let blocked_label = blocked.clone();
                        view! {
                            <li>
                                <h3>{pair.name.clone()}</h3>
                                {hub_references(pair)}
                                <button id=format!("hub-preview-{index}") disabled=move || !unlink.idle() || !create.idle() on:click=move |_| {
                                    opener.set(Some(index));
                                    preview.run((project.clone(), id.clone()));
                                }>"Preview unlink impact"</button>
                                <button id=edit_id disabled=move || !unlink.idle() || !create.idle() || blocked() on:click=move |_| {
                                    clear_preview.run(());
                                    create.open_edit(target.clone(), focus.clone());
                                }>"Edit Hub Pair"</button>
                                {move || blocked_label().then(|| view! { <p class="hint">"An earlier Hub write could not be verified. This record is read-only in this window."</p> })}
                            </li>
                        }
                    }).collect_view();
                    view! {
                        {page.truncated.then(|| view! { <p role="status">"Showing the first 100 Hub records; more exist."</p> })}
                        <ul class="catalog-list hub-pair-list">{rows}</ul>
                    }.into_any()
                }
                Some(Err(error)) => view! { <p role="alert">{failure_text(error)}</p><button on:click=move |_| reload.run(())>"Recheck Hub records"</button> }.into_any(),
                _ if catalog.with(ReadSlot::loading) => view! { <p role="status">"Reading Hub records…"</p> }.into_any(),
                _ => view! { <p>"Choose a registered project first."</p> }.into_any(),
            }}
            {move || match impact.get().result {
                Some(Ok(Readout::HubUnlinkPreview(data))) => view! {
                    <section id="hub-unlink-impact" aria-labelledby="hub-impact-title">
                        <h3 id="hub-impact-title" tabindex="-1">"Hub unlink impact"</h3>
                        <p><strong>{data.pair.name.clone()}</strong></p>
                        {hub_references(data.pair.clone())}
                        <p>"Unlink removes this Hub record and its local sync manifest, if present. Reviewing the impact does not remove either."</p>
                        <p id="hub-manifest-impact">{if data.manifest_present { format!("Local sync manifest: present · {} entries.", data.manifest_entries) } else { "No local sync manifest.".into() }}</p>
                        <p id="hub-profile-impact">{format!("The Hub Profile stays registered · {} other Hub Pair references.", data.other_profile_references)}</p>
                        <p>"Project registrations, files, Git, past tasks and audit history stay in place. VR Pairs, profiles and baselines are outside the scope of this Hub unlink."</p>
                        {move || if create.edit_blocked(&data.pair.id) {
                            view! { <p role="alert">"An earlier edit could not be verified; this Hub preview is read-only."</p>
                                <button id="hub-close-impact" on:click=move |_| close.run(())>"Close preview"</button>
                            }.into_any()
                        } else { view! { <HubUnlinkControls controller=unlink impact=data.clone() refresh=reload close /> }.into_any() }}
                    </section>
                }.into_any(),
                Some(Err(error)) => view! {
                    <h3 id="hub-impact-title" tabindex="-1">"Unlink impact unavailable"</h3>
                    <p role="alert">{if error == ReadFailure::NotFound { "That Hub record is no longer available for this project." } else { failure_text(error) }}</p>
                    <button id="hub-close-impact" on:click=move |_| close.run(())>"Close preview"</button>
                }.into_any(),
                _ if impact.with(ReadSlot::loading) => view! {
                    <p role="status">"Reading unlink impact…"</p><button id="hub-close-impact" on:click=move |_| close.run(())>"Cancel preview"</button>
                }.into_any(),
                _ => ().into_any(),
            }}
        </section>
    }
}
