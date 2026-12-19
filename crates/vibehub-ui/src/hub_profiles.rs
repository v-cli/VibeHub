use crate::{
    browser::{failure_text, focus_element, start},
    profile_create::{ProfileCreate, ProfileCreatePanel},
    read_slot::ReadSlot,
    route::HashRoute,
};
use leptos::prelude::*;
use vibehub_protocol::{
    HUB_PROFILE_PAGE_SIZE, HubProfileImpact, ReadFailure, ReadRequest, Readout,
};

#[derive(Clone)]
struct Selection {
    id: String,
    name: String,
    opener: usize,
    page: u32,
}

#[component]
fn PageControls(
    label: &'static str,
    prefix: &'static str,
    page: u32,
    total: u64,
    go: Callback<u32>,
) -> impl IntoView {
    let pages = total.div_ceil(u64::from(HUB_PROFILE_PAGE_SIZE)).max(1);
    let previous_disabled = page <= 1;
    let next_disabled = u64::from(page) >= pages || page == u32::MAX;
    view! {
        <nav class="catalog-nav" aria-label=label>
            <button id=format!("{prefix}-previous") disabled=previous_disabled on:click=move |_| go.run(page.saturating_sub(1))>"Previous"</button>
            <span>{format!("Page {page} · {pages} available")}</span>
            <button id=format!("{prefix}-next") disabled=next_disabled on:click=move |_| go.run(page.saturating_add(1))>"Next"</button>
        </nav>
    }
}

#[component]
fn ImpactFacts(impact: HubProfileImpact, paginate: Callback<u32>) -> impl IntoView {
    let counts = impact.references;
    let visible = counts.visible();
    let restricted = counts.restricted_with_manifest + counts.restricted_without_manifest;
    let total = visible + restricted;
    view! {
        <p class="planned-path">{format!("Hub Profile ID: {} · v{} · Delete policy: {}", impact.profile.id, impact.profile.version, impact.profile.delete_policy)}</p>
        <dl class="hub-profile-counts">
            <dt>"Total Hub Pair references"</dt><dd id="hub-profile-ref-total">{total}</dd>
            <dt>"With a local sync manifest"</dt><dd id="hub-profile-ref-with">{counts.visible_with_manifest + counts.restricted_with_manifest}</dd>
            <dt>"Without a local sync manifest"</dt><dd id="hub-profile-ref-without">{counts.visible_without_manifest + counts.restricted_without_manifest}</dd>
        </dl>
        {(restricted > 0).then(|| view! {
            <p id="hub-profile-ref-restricted" class="hint">{format!("Restricted references: {restricted} ({} with a manifest, {} without). They are counted but not listed because both projects must be visible.", counts.restricted_with_manifest, counts.restricted_without_manifest)}</p>
        })}
        <p>{if total == 0 {
            "There are no Hub Pair references in this snapshot. This is not authorization to change or remove the Profile."
        } else {
            "The Hub will not remove a referenced Profile. Changes to shared rules or policies can affect all these Pair records. This preview does not validate or reset manifests or establish sync readiness."
        }}</p>
        {(visible > 0).then(|| view! {
            <h4>"Visible references"</h4>
            <PageControls label="Hub Profile reference pages" prefix="hub-profile-references" page=impact.page total=visible go=paginate />
            <ul id="hub-profile-reference-list" class="catalog-list">
                {impact.items.into_iter().map(|pair| view! {
                    <li>
                        <strong>{pair.name}</strong>
                        <span class="hint">{format!("Hub Pair ID: {}", pair.hub_pair_id)}</span>
                        <span>{format!("Private: {} · Git: {}", pair.private_project, pair.git_project)}</span>
                        <span>{if pair.bidirectional { "Bidirectional (advanced)" } else { "Private → Git" }}</span>
                        <span class="profile-manifest">{match pair.manifest_entries {
                            Some(0) => "Local sync manifest: present, empty.".into(),
                            Some(entries) => format!("Local sync manifest: present · {entries} entries."),
                            None => "No local sync manifest.".into(),
                        }}</span>
                    </li>
                }).collect_view()}
            </ul>
        })}
    }
}

#[component]
pub(crate) fn HubProfileDirectory(
    desktop: bool,
    simulation: RwSignal<vibehub_fixtures::SimHandoff>,
    route: ReadSignal<HashRoute>,
    revision: ReadSignal<u64>,
    create: ProfileCreate,
) -> impl IntoView {
    let expanded = RwSignal::new(false);
    let input = RwSignal::new(String::new());
    let criteria = RwSignal::new((1, String::new()));
    let catalog = RwSignal::new(ReadSlot::default());
    let impact = RwSignal::new(ReadSlot::default());
    let selection = RwSignal::new(None::<Selection>);
    let reset = move || {
        create.leave();
        expanded.set(false);
        input.set(String::new());
        criteria.set((1, String::new()));
        selection.set(None);
        catalog.update(ReadSlot::clear);
        impact.update(ReadSlot::clear);
    };
    // This directory is global, but an open preview does not survive navigation
    // or a local Hub write/recheck. Pending responses cannot reopen either slot.
    Effect::new(move |_| {
        route.track();
        revision.track();
        reset();
    });
    let load_catalog = move |page, search: String| {
        selection.set(None);
        impact.update(ReadSlot::clear);
        criteria.set((page, search.clone()));
        start(
            catalog,
            desktop,
            simulation,
            ReadRequest::HubProfiles { page, search },
        );
    };
    let clear_preview = Callback::new(move |_: ()| {
        selection.set(None);
        impact.update(ReadSlot::clear);
    });
    let verified = Callback::new(move |id: String| {
        if expanded.try_get_untracked() == Some(true) {
            input.set(id.clone());
            load_catalog(1, id);
        }
    });
    let read_impact = move |selected: Selection| {
        start(
            impact,
            desktop,
            simulation,
            ReadRequest::HubProfileImpact {
                profile_id: selected.id.clone(),
                page: selected.page,
            },
        );
        selection.set(Some(selected));
    };
    let paginate_impact = Callback::new(move |page: u32| {
        if let Some(mut selected) = selection.get_untracked() {
            selected.page = page;
            read_impact(selected);
        }
    });
    let focus_if_open = move |selector: &'static str| {
        request_animation_frame(move || {
            if expanded.try_get_untracked() == Some(true) {
                focus_element(selector);
            }
        });
    };
    Effect::new(move |_| {
        if impact.with(|slot| slot.result.is_some()) {
            focus_if_open("#hub-profile-impact-title");
        }
    });
    let close_impact = move |_| {
        let opened = selection.get_untracked();
        selection.set(None);
        impact.update(ReadSlot::clear);
        if let Some(opened) = opened {
            request_animation_frame(move || {
                if expanded.try_get_untracked() == Some(true) {
                    focus_element(&format!("#hub-profile-preview-{}", opened.opener));
                }
            });
        }
    };
    view! {
        <section id="hub-profiles" class="pair-details" aria-labelledby="hub-profiles-title">
            <h2 id="hub-profiles-title" tabindex="-1">"Shared Hub Sync Profiles"</h2>
            <p class="hint">"Directory for the whole local Hub catalog, not just the selected project. VibeRemote Profiles are separate."</p>
            <button id="hub-profiles-toggle" aria-controls="hub-profiles-directory" aria-expanded=move || expanded.get().to_string() on:click=move |_| {
                if expanded.get_untracked() { reset(); focus_element("#hub-profiles-toggle"); }
                else { expanded.set(true); load_catalog(1, String::new()); focus_if_open("#hub-profile-search"); }
            }>{move || if expanded.get() { "Close Profile directory" } else { "Browse Hub Profiles" }}</button>
            <div id="hub-profiles-directory" hidden=move || !expanded.get()>
                <ProfileCreatePanel controller=create clear_preview verified />
                <form class="catalog-search" on:submit=move |ev| {
                    ev.prevent_default();
                    if expanded.get_untracked() { load_catalog(1, input.get_untracked()); }
                }>
                    <label for="hub-profile-search">"Search Profile name or ID"</label>
                    <div>
                        <input id="hub-profile-search" maxlength="256" prop:value=move || input.get() on:input=move |ev| input.set(event_target_value(&ev)) />
                        <button id="hub-profile-find" type="submit">"Search Profiles"</button>
                    </div>
                </form>
                {move || match catalog.get().result {
                    Some(Ok(Readout::HubProfiles(result))) => {
                        let go = Callback::new(move |page| load_catalog(page, criteria.get_untracked().1));
                        view! {
                            <p id="hub-profile-total" role="status">{if result.total == 0 { "No matching Hub Profiles.".into() } else { format!("{} matching Hub Profiles.", result.total) }}</p>
                            <PageControls label="Hub Profile directory pages" prefix="hub-profile-directory" page=result.page total=result.total go />
                            <ul id="hub-profile-list" class="catalog-list">
                                {result.items.into_iter().enumerate().map(|(index, row)| {
                                    let id = row.id.clone();
                                    let selected = Selection { id: row.id.clone(), name: row.name.clone(), opener: index, page: 1 };
                                    view! {
                                        <li>
                                            <strong>{row.name}</strong>
                                            <span class="hint">{format!("{} · v{} · Delete policy: {}", row.id, row.version, row.delete_policy)}</span>
                                            <button id=format!("hub-profile-preview-{index}") aria-pressed=move || selection.with(|current| current.as_ref().is_some_and(|p| p.id == id)).to_string() on:click=move |_| read_impact(selected.clone())>"Preview reference impact"</button>
                                        </li>
                                    }
                                }).collect_view()}
                            </ul>
                        }.into_any()
                    }
                    Some(Err(error)) => view! { <p role="alert">{failure_text(error)}</p><button on:click=move |_| { let (page, search) = criteria.get_untracked(); load_catalog(page, search); }>"Recheck Profiles"</button> }.into_any(),
                    _ if catalog.with(ReadSlot::loading) => view! { <p role="status">"Reading shared Hub Profiles…"</p> }.into_any(),
                    _ => ().into_any(),
                }}
                {move || selection.get().map(|selected| {
                    let data = impact.get();
                    let name = match &data.result {
                        Some(Ok(Readout::HubProfileImpact(result))) => &result.profile.name,
                        _ => &selected.name,
                    };
                    let title = format!("Reference impact: {name}");
                    view! {
                        <section id="hub-profile-impact" aria-labelledby="hub-profile-impact-title">
                            <h3 id="hub-profile-impact-title" tabindex="-1">{title}</h3>
                            <p class="hint">"Read-only Hub snapshot. No rules, bindings or manifests are changed; VibeRemote is not called."</p>
                            <div class="catalog-nav">
                                <button id="hub-profile-impact-refresh" on:click=move |_| read_impact(selected.clone())>"Recheck references"</button>
                                <button id="hub-profile-impact-close" on:click=close_impact>"Close impact preview"</button>
                            </div>
                            {match data.result {
                                Some(Ok(Readout::HubProfileImpact(result))) => view! { <ImpactFacts impact=result paginate=paginate_impact /> }.into_any(),
                                Some(Err(error)) => view! { <p role="alert">{if error == ReadFailure::NotFound { "This Hub Profile is no longer registered. Search the directory again." } else { failure_text(error) }}</p> }.into_any(),
                                _ if data.loading() => view! { <p role="status">"Reading Profile references…"</p> }.into_any(),
                                _ => ().into_any(),
                            }}
                        </section>
                    }
                })}
            </div>
        </section>
    }
}
