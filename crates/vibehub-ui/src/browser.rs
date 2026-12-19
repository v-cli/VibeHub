use crate::{
    atlas::{BOUNDARIES, HandoffArt, Panel, Symbol},
    brief::{Brief, BriefSession},
    catalog::{
        CatalogNav, CatalogOrigin, CatalogQuery, MatchedPairs, ProjectDirectory, ProjectInventory,
    },
    directory::{AtlasDirectory, DirectoryState},
    exclude::{ExcludeController, ExcludeDesk},
    handoff::{HandoffController, HandoffDesk, RecentActivity, SessionJournal},
    hub_create::HubCreate,
    hub_profiles::HubProfileDirectory,
    hub_unlink::HubUnlink,
    metadata::{MetadataController, ProjectMetadata},
    overview::AtlasOverview,
    pair_details::{HubPairDetails, VrPairDetails},
    profile_create::ProfileCreate,
    read_slot::ReadSlot,
    registration::{ProjectRegistration, RegistrationController},
    relocation::{RelocationController, RelocationPanel},
    route::{DESTINATIONS, HashRoute},
    visibility::{VisibilityController, VisibilityReview},
};
use leptos::{ev, html, prelude::*, task::spawn_local};
use vibehub_protocol::{
    DirectoryKind, HandoffScope, PROJECT_PAGE_SIZE, PlanView, ReadFailure, ReadRequest, ReadResult,
    Readout,
};
use wasm_bindgen::prelude::*;
use web_sys::UrlSearchParams;

#[wasm_bindgen(module = "/src/desktop.js")]
extern "C" {
    #[wasm_bindgen(js_name = isDesktop)]
    fn is_desktop() -> bool;

    #[wasm_bindgen(catch, js_name = readHostVersion)]
    async fn read_host_version() -> Result<JsValue, JsValue>;

    #[wasm_bindgen(catch, js_name = readAtlas)]
    async fn read_atlas(request: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(catch, js_name = handoffAtlas)]
    pub(crate) async fn handoff_atlas(request: JsValue) -> Result<JsValue, JsValue>;
}

pub(crate) fn focus_element(selector: &str) {
    if let Some(element) = document()
        .query_selector(selector)
        .ok()
        .flatten()
        .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = element.focus();
    }
}

pub(crate) fn current_route() -> HashRoute {
    HashRoute::parse(&window().location().hash().unwrap_or_default())
}

pub(crate) fn project_id(route: &HashRoute) -> Option<String> {
    UrlSearchParams::new_with_str(route.query())
        .ok()?
        .get("projectId")
        .filter(|id| !id.is_empty())
}

pub(crate) fn project_href(route: &HashRoute, path: &str, project: &str) -> String {
    if project_id(route).as_deref() == Some(project) {
        return route.href(path);
    }
    let encoded = UrlSearchParams::new().expect("URLSearchParams is available");
    encoded.set("projectId", project);
    let id = encoded.to_string().as_string().unwrap_or_default();
    let mut query: Vec<_> = route
        .query()
        .split('&')
        .filter(|field| {
            !field.is_empty()
                && !UrlSearchParams::new_with_str(field).is_ok_and(|params| params.has("projectId"))
        })
        .collect();
    query.push(&id);
    format!("#{path}?{}", query.join("&"))
}

async fn load(
    desktop: bool,
    simulation: RwSignal<vibehub_fixtures::SimHandoff>,
    request: ReadRequest,
) -> ReadResult {
    if !desktop {
        return simulation.with_untracked(|fixture| fixture.read(request));
    }
    let request =
        serde_wasm_bindgen::to_value(&request).map_err(|_| ReadFailure::InvalidArgument)?;
    let result = read_atlas(request)
        .await
        .map_err(|_| ReadFailure::Unavailable)?;
    serde_wasm_bindgen::from_value::<ReadResult>(result)
        .map_err(|_| ReadFailure::InvalidResponse)?
}

pub(crate) fn start(
    slot: RwSignal<ReadSlot>,
    desktop: bool,
    simulation: RwSignal<vibehub_fixtures::SimHandoff>,
    request: ReadRequest,
) {
    let ticket = slot.write().begin(request);
    spawn_local(async move {
        let result = load(desktop, simulation, ticket.request.clone()).await;
        let _ = slot.try_update(move |slot| slot.complete(ticket, result));
    });
}

pub(crate) fn failure_text(error: ReadFailure) -> &'static str {
    match error {
        ReadFailure::InvalidArgument => "Invalid read request.",
        ReadFailure::NotFound => "Selected project or Pair not available in this scope.",
        ReadFailure::CapabilityUnavailable => "Required offline capability is unavailable.",
        ReadFailure::ScopeChanged => "Target changed during inspection. Select it again.",
        ReadFailure::BaselineReviewRequired => {
            "VR blocked this plan because the synchronization baseline needs review. No reset was attempted. Review the Pair, roots and profile in VibeRemote before continuing."
        }
        ReadFailure::Unavailable => "Read failed. No fallback data was used.",
        ReadFailure::InvalidResponse => "The read response did not match its contract.",
    }
}

pub(crate) fn preview_details(plan: &PlanView) -> impl IntoView + use<> {
    let plan_id = plan.plan_id.clone();
    let branch = plan
        .branch
        .clone()
        .unwrap_or_else(|| "Unknown branch".into());
    let operations = plan
        .operations
        .iter()
        .map(|row| {
            let path = row.path.clone();
            let detail = row.before.as_ref().map_or_else(
                || format!("New · {} B", row.after.size),
                |before| format!("Replace · {} → {} B", before.size, row.after.size),
            );
            view! { <li><span class="planned-path">{path}</span> <small class="hint">{detail}</small></li> }
        })
        .collect_view();
    let issues = plan
        .conflicts
        .iter()
        .map(|issue| ("Conflict", issue))
        .chain(plan.deferred.iter().map(|issue| ("Deferred", issue)))
        .map(|(kind, issue)| {
            let summary = format!("{kind} · {}: {}", issue.path, issue.reason);
            view! { <li>{summary}</li> }
        })
        .collect_view();
    view! { <p>{format!("Plan {plan_id} · {branch}")}</p><ul aria-label="Planned files">{operations}</ul><ul aria-label="Conflicts and deferred files">{issues}</ul> }
}

#[component]
pub(crate) fn App() -> impl IntoView {
    let desktop = is_desktop();
    let route = RwSignal::new(current_route());
    let settings_origin = RwSignal::new(None::<String>);
    let journal_search = RwSignal::new(String::new());
    let accounts_directory = DirectoryState::new();
    let tools_directory = DirectoryState::new();
    let extensions_directory = DirectoryState::new();
    let workspaces_directory = DirectoryState::new();
    let tasks_directory = DirectoryState::new();
    let automation_directory = DirectoryState::new();
    let desk_path = RwSignal::new(if route.with_untracked(|r| r.path == "/relay") {
        "/relay"
    } else {
        "/"
    });
    let project = RwSignal::new(None::<String>);
    let pair = RwSignal::new(None::<String>);
    let simulation = RwSignal::new(vibehub_fixtures::SimHandoff::default());
    let handoff = HandoffController::new(desktop, simulation);
    let exclude = ExcludeController::new(desktop, simulation);
    let registration = RegistrationController::new(desktop, simulation);
    let metadata = MetadataController::new(desktop, simulation);
    let visibility = VisibilityController::new(metadata);
    let relocation = RelocationController::new(metadata);
    let exclude_open = RwSignal::new(false);
    let begin_read = move |slot, request| start(slot, desktop, simulation, request);
    let scope = Signal::derive(move || {
        Some(HandoffScope {
            project_id: project.get()?,
            pair_id: pair.get()?,
        })
    });
    let projects = RwSignal::new(ReadSlot::default());
    let catalog = RwSignal::new(ReadSlot::default());
    let criteria = RwSignal::new(CatalogQuery::default());
    let catalog_origin = RwSignal::new(None::<CatalogOrigin>);
    let detail = RwSignal::new(ReadSlot::default());
    let pairs = RwSignal::new(ReadSlot::default());
    let hub_pairs = RwSignal::new(ReadSlot::default());
    let hub_impact = RwSignal::new(ReadSlot::default());
    let hub_catalog_revision = RwSignal::new(0_u64);
    let hub_unlink = HubUnlink::new(desktop, simulation);
    let hub_create = HubCreate::new(desktop, simulation);
    let profile_create = ProfileCreate::new(desktop, simulation);
    let verified_scope = Signal::derive(move || {
        scope.get().filter(|scope| {
        !relocation.saving(&scope.project_id) && pairs.with(|slot| matches!(&slot.result, Some(Ok(Readout::Pairs(data)))
            if data.project_id == scope.project_id && data.items.iter().any(|item| item.id == scope.pair_id)))
    })
    });
    let preview = RwSignal::new(ReadSlot::default());
    let review_open = RwSignal::new(false);
    let picker_open = RwSignal::new(false);
    let assistant_folded = RwSignal::new(false);
    let theme = RwSignal::new("system".to_owned());
    let note = RwSignal::new(String::new());
    let saved_note = RwSignal::new(String::new());
    let brief = RwSignal::new(BriefSession::default());
    let brief_feedback = RwSignal::new(false);
    let panel = RwSignal::new(Panel::Finder);
    let finder_query = RwSignal::new(String::new());
    let modal = NodeRef::<html::Dialog>::new();
    let inspect_button = NodeRef::<html::Button>::new();
    let picker_button = NodeRef::<html::Button>::new();
    let review_title = NodeRef::<html::H2>::new();
    let open_panel = move |next| {
        if let Some(dialog) = modal.get_untracked()
            && !dialog.open()
        {
            panel.set(next);
            finder_query.set(String::new());
            if dialog.show_modal().is_ok() && next == Panel::Finder {
                request_animation_frame(move || {
                    if dialog.open()
                        && let Some(input) = document()
                            .get_element_by_id("finder-query")
                            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
                    {
                        let _ = input.focus();
                    }
                });
            }
        }
    };
    let click_panel = move |event: ev::MouseEvent, next| {
        // Some WebViews do not focus a button on pointer click. Set the opener
        // explicitly so native dialog dismissal restores the right focus.
        if let Some(button) = event
            .current_target()
            .and_then(|node| node.dyn_into::<web_sys::HtmlElement>().ok())
        {
            let _ = button.focus();
        }
        open_panel(next);
    };
    let finder_matches = move |text: &str| {
        finder_query.with(|query| text.to_lowercase().contains(&query.trim().to_lowercase()))
    };
    let destination_matches = move |entry: &crate::route::Destination| {
        finder_matches(&format!(
            "{} {} {} {}",
            entry.title, entry.path, entry.section, entry.detail
        ))
    };
    begin_read(projects, ReadRequest::Projects { page: 1 });
    let load_catalog = Callback::new(move |query: CatalogQuery| {
        catalog_origin.set(None);
        begin_read(
            catalog,
            ReadRequest::ProjectCatalog {
                page: query.page,
                search: query.search.clone(),
                hidden: query.hidden,
            },
        );
        criteria.set(query);
    });
    let refresh_registered = Callback::new(move |_: ()| {
        begin_read(projects, ReadRequest::Projects { page: 1 });
        if current_route().path == "/projects" {
            load_catalog.run(criteria.get_untracked());
        } else {
            catalog.update(ReadSlot::clear);
            catalog_origin.set(None);
        }
    });
    let refresh_metadata = Callback::new(move |id: String| {
        refresh_registered.run(());
        if project.get_untracked().as_ref() == Some(&id)
            && project_id(&current_route()).as_ref() == Some(&id)
        {
            begin_read(detail, ReadRequest::ProjectDetail { project_id: id });
        }
    });
    let metadata_available = Signal::derive(move || {
        let current = project.get();
        detail.with(|slot| matches!(&slot.result, Some(Ok(Readout::ProjectDetail(data))) if current.as_ref() == Some(&data.project.id)))
    });
    let read_inventory = move |project_id: String| {
        begin_read(
            detail,
            ReadRequest::ProjectDetail {
                project_id: project_id.clone(),
            },
        );
        begin_read(pairs, ReadRequest::Pairs { project_id });
    };
    let reload_hub = Callback::new(move |_: ()| {
        let current = current_route();
        if current.path == "/pairs" {
            hub_catalog_revision.update(|revision| *revision += 1);
        }
        if current.path == "/pairs"
            && let Some(project_id) = project_id(&current)
        {
            hub_impact.update(ReadSlot::clear);
            begin_read(hub_pairs, ReadRequest::HubPairs { project_id });
        }
    });
    let preview_hub = Callback::new(move |(owner, hub_pair_id): (String, String)| {
        let current = current_route();
        if current.path == "/pairs"
            && project_id(&current).as_ref() == Some(&owner)
            && hub_pairs.with_untracked(|slot| {
                matches!(&slot.result, Some(Ok(Readout::HubPairs(page)))
                if page.project_id == owner && page.items.iter().any(|row| row.id == hub_pair_id))
            })
        {
            begin_read(
                hub_impact,
                ReadRequest::HubUnlinkPreview {
                    project_id: owner,
                    hub_pair_id,
                },
            );
        }
    });
    let refresh_inventory = Callback::new(move |_: ()| {
        if current_route().is_inventory()
            && let Some(project_id) = project.get_untracked()
        {
            hub_unlink.leave();
            hub_create.leave();
            read_inventory(project_id);
            reload_hub.run(());
        }
    });
    let detach_scope = move || {
        // Clear presentation/approvals, never erase copy or rule-change evidence.
        if let Some(scope) = scope.get_untracked() {
            handoff.leave(&scope);
            exclude.leave(&scope);
        }
        exclude_open.set(false);
        review_open.set(false);
        picker_open.set(false);
        note.set(String::new());
        saved_note.set(String::new());
        brief.update(BriefSession::clear);
        brief_feedback.set(false);
        preview.update(ReadSlot::clear);
    };
    let refresh_relocation = Callback::new(move |id: String| {
        begin_read(projects, ReadRequest::Projects { page: 1 });
        if current_route().path == "/projects"
            || catalog.with_untracked(|slot| slot.loading() || slot.result.is_some())
        {
            let query = criteria.get_untracked();
            begin_read(
                catalog,
                ReadRequest::ProjectCatalog {
                    page: query.page,
                    search: query.search,
                    hidden: query.hidden,
                },
            );
        }
        if project.get_untracked().as_ref() == Some(&id) {
            detach_scope();
            pair.set(None);
            read_inventory(id);
        }
    });
    let refresh_visibility = Callback::new(move |id: String| {
        let current = current_route();
        if project.get_untracked().as_ref() == Some(&id) {
            detach_scope();
            detail.update(ReadSlot::clear);
            pairs.update(ReadSlot::clear);
            pair.set(None);
            project.set(None);
        }
        if project_id(&current).as_ref() == Some(&id) {
            let query = current
                .query()
                .split('&')
                .filter(|field| {
                    !field.is_empty()
                        && !UrlSearchParams::new_with_str(field)
                            .is_ok_and(|p| p.has("projectId") || p.has("pairId"))
                })
                .collect::<Vec<_>>()
                .join("&");
            let path = if current.path == "/project-center" {
                "/projects"
            } else {
                &current.path
            };
            let href = if query.is_empty() {
                format!("#{path}")
            } else {
                format!("#{path}?{query}")
            };
            let _ = window().location().replace(&href);
        }
        begin_read(projects, ReadRequest::Projects { page: 1 });
        if current.path == "/projects" {
            load_catalog.run(CatalogQuery {
                page: 1,
                ..criteria.get_untracked()
            });
        } else {
            catalog.update(ReadSlot::clear);
            catalog_origin.set(None);
        }
    });
    let choose_pair = Callback::new(move |(project_key, pair_id): (String, String)| {
        let current = current_route();
        if (current.is_workbench() || current.path == "/pairs")
            && project.get_untracked().as_ref() == Some(&project_key)
            && project_id(&current).as_ref() == Some(&project_key)
            && !relocation.saving(&project_key)
            && pair.get_untracked().as_ref() != Some(&pair_id)
            && pairs.with_untracked(|slot| matches!(&slot.result, Some(Ok(Readout::Pairs(data)))
                if data.project_id == project_key && data.items.iter().any(|item| item.id == pair_id)))
        {
            detach_scope();
            pair.set(Some(pair_id));
        }
    });
    Effect::new(move |_| {
        if let Some(selected) = scope.get() {
            if relocation.saving(&selected.project_id) {
                return;
            }
            let verified = verified_scope.get().is_some();
            if !verified && pairs.with(|slot| slot.result.is_some()) {
                // A failed or mismatched recheck never silently reselects a Pair.
                detach_scope();
                pair.set(None);
            } else if verified && route.with(HashRoute::is_workbench) {
                handoff.ensure_checked(selected);
            }
        }
    });

    let sync_route = move |next: HashRoute| {
        let previous = route.get_untracked();
        if matches!(previous.path.as_str(), "/projects" | "/project-center") && next != previous {
            visibility.leave();
        }
        if previous.path == "/projects" && next != previous {
            registration.leave();
        }
        if previous.path == "/project-center" && next != previous {
            metadata.leave();
            relocation.leave();
        }
        let next_project = project_id(&next);
        let project_changed = next_project != project.get_untracked();
        if project_changed
            || (previous.is_workbench() && !next.is_workbench())
            || (previous.path == "/pairs" && next != previous)
        {
            detach_scope();
        }
        if project_changed {
            detail.update(ReadSlot::clear);
            pairs.update(ReadSlot::clear);
            pair.set(None);
            project.set(next_project.clone());
        }
        if next.path == "/projects"
            && catalog.with_untracked(|slot| !slot.loading() && slot.result.is_none())
        {
            load_catalog.run(criteria.get_untracked());
        }
        if next != previous || project_changed {
            if previous.path == "/pairs" {
                hub_unlink.leave();
                hub_create.leave();
                profile_create.leave();
            }
            hub_pairs.update(ReadSlot::clear);
            hub_impact.update(ReadSlot::clear);
            if next.path == "/pairs"
                && let Some(id) = next_project.clone()
            {
                begin_read(hub_pairs, ReadRequest::HubPairs { project_id: id });
            }
        }
        if let Some(project_id) = next_project {
            if next.is_inventory() && (project_changed || !previous.is_inventory()) {
                read_inventory(project_id);
            } else if next.is_overview()
                && detail.with_untracked(|slot| !slot.loading() && slot.result.is_none())
            {
                begin_read(detail, ReadRequest::ProjectDetail { project_id });
            } else if next.is_workbench()
                && pairs.with_untracked(|slot| !slot.loading() && slot.result.is_none())
            {
                begin_read(pairs, ReadRequest::Pairs { project_id });
            }
        }
        if next != previous {
            if let Some(dialog) = modal.get_untracked()
                && dialog.open()
            {
                dialog.close();
            }
            settings_origin.set(next.settings_return(&previous));
            let path_changed = next.path != previous.path;
            let directory_return = next.path == "/projects" && previous.is_inventory();
            let receipt_return = !project_changed
                && next.is_workbench()
                && previous.journal_receipt().is_some()
                && scope.get_untracked().is_some();
            if next.is_workbench() {
                desk_path.set(if next.path == "/relay" { "/relay" } else { "/" });
            }
            route.set(next);
            if path_changed {
                request_animation_frame(move || {
                    if directory_return
                        && let Some(origin) = catalog_origin.get_untracked()
                        && let Some(link) = document()
                            .get_element_by_id(&origin.link_id)
                            .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
                    {
                        let _ = link.focus();
                        if let Some(main) = document().query_selector("main").ok().flatten() {
                            main.set_scroll_top(origin.scroll_top);
                        }
                        return;
                    }
                    if !receipt_return
                        && let Some(main) = document().query_selector("main").ok().flatten()
                    {
                        main.set_scroll_top(0);
                    }
                    focus_element(if receipt_return {
                        "#handoff-title"
                    } else {
                        "main h1"
                    })
                });
            }
        }
    };
    sync_route(current_route());
    let listener = window_event_listener(ev::hashchange, move |_| sync_route(current_route()));
    on_cleanup(move || listener.remove());
    let shortcut = window_event_listener(ev::keydown, move |event| {
        if (event.ctrl_key() || event.meta_key())
            && !event.is_composing()
            && event.key().eq_ignore_ascii_case("k")
        {
            event.prevent_default();
            open_panel(Panel::Finder);
        }
    });
    on_cleanup(move || shortcut.remove());
    Effect::new(move |_| {
        if let Some(root) = document().document_element() {
            let _ = root.set_attribute("data-theme", &theme.get());
        }
    });
    let project_name = move || {
        let id = project.get();
        let name = detail.with(|slot| match (&slot.result, &id) {
            (Some(Ok(Readout::ProjectDetail(data))), Some(id)) if &data.project.id == id => {
                Some(data.project.name.clone())
            }
            _ => None,
        });
        name.or_else(|| {
            projects.with(|slot| match (&slot.result, &id) {
                (Some(Ok(Readout::Projects(data))), Some(id)) => data
                    .items
                    .iter()
                    .find(|item| &item.id == id)
                    .map(|item| item.name.clone()),
                _ => None,
            })
        })
        .or(id)
        .unwrap_or_else(|| "No project selected".into())
    };
    let handoff_needs_review = move || {
        verified_scope.with(|scope| {
            scope
                .as_ref()
                .is_some_and(|scope| handoff.needs_review(scope))
        })
    };
    let inspect_disabled = move || {
        !route.with(HashRoute::is_workbench)
            || verified_scope.with(Option::is_none)
            || exclude_open.get()
            || preview.with(ReadSlot::loading)
    };
    let inspect = move || {
        if inspect_disabled() {
            return;
        }
        if let Some(HandoffScope {
            project_id,
            pair_id,
        }) = verified_scope.get_untracked()
        {
            review_open.set(true);
            begin_read(
                preview,
                ReadRequest::HandoffPreview {
                    project_id,
                    pair_id,
                },
            );
            request_animation_frame(move || {
                if review_open.try_get_untracked() == Some(true)
                    && let Some(title) = review_title.get_untracked()
                {
                    let _ = title.focus();
                }
            });
        }
    };
    let suggest_handoff = move |suggestion| {
        if !route.with_untracked(HashRoute::is_workbench) {
            return;
        }
        if let Some(scope) = verified_scope.get_untracked() {
            brief.update(|state| {
                if state.draft(&scope).is_none() {
                    state.suggest(scope, suggestion);
                }
            });
            brief_feedback.set(false);
        } else {
            brief_feedback.set(true);
        }
    };
    let submit_assistant = move || {
        let text = note.get_untracked();
        if !text.trim().is_empty()
            && route.with_untracked(HashRoute::is_workbench)
            && project.get_untracked().is_some()
        {
            if let Some(suggestion) = Brief::from_prompt(&text) {
                suggest_handoff(suggestion);
            } else {
                saved_note.set(text.trim().to_owned());
            }
            note.set(String::new());
        }
    };
    let suggested = move || {
        scope.with(|scope| {
            scope
                .as_ref()
                .and_then(|target| brief.with(|s| s.suggestion(target)))
        })
    };
    let draft = move || {
        scope.with(|scope| {
            scope
                .as_ref()
                .and_then(|target| brief.with(|s| s.draft(target)))
        })
    };
    let can_open_exclude = move || {
        route.with(HashRoute::is_workbench)
            && verified_scope.with(|scope| {
                scope
                    .as_ref()
                    .is_some_and(|target| !handoff.profile_edit_blocked(target))
            })
    };
    let close_exclude = Callback::new(move |_: ()| {
        if let Some(target) = scope.get_untracked() {
            exclude.leave(&target);
        }
        exclude_open.set(false);
        request_animation_frame(|| focus_element("#inspect"));
    });
    let handoff_scope = Signal::derive(move || {
        verified_scope
            .get()
            .filter(|target| !exclude_open.get() && !exclude.blocks_handoff(target))
    });
    let review_unavailable = move || {
        scope.with(|scope| {
            scope
                .as_ref()
                .is_some_and(|target| exclude.blocks_handoff(target))
        })
    };

    let status = RwSignal::new(if desktop {
        "Reading desktop version…".to_owned()
    } else {
        "Browser mode · no desktop IPC".to_owned()
    });
    if desktop {
        spawn_local(async move {
            let version = read_host_version().await.ok().and_then(|v| v.as_string());
            let _ = status.try_set(match version {
                Some(version) if !version.is_empty() => format!("Desktop version: {version}"),
                _ => "Desktop version unavailable · no browser fallback".to_owned(),
            });
        });
    }

    view! {
        <div class="shell" class:folded=move || assistant_folded.get()>
        <header class="top">
            <div class="brand"><span class="mark"><Symbol d="M4 7h14m-4-4 4 4-4 4M20 17H6m4-4-4 4 4 4" /></span><b>"VibeHub "<em>"Atlas"</em></b></div>
            <nav aria-label="Atlas navigation">
                <a id="home" href=move || route.with(|r| r.href("/")) aria-current=move || route.with(|r| r.section() == Some("Desk")).then_some("page")>"Desk"</a>
                {[("/journal", "Journal"), ("/tools", "Agents & Tools"), ("/accounts", "Accounts")].into_iter().map(|(path, title)| view! {
                    <a href=move || route.with(|r| r.href(path)) aria-current=move || route.with(|r| r.section() == Some(title)).then_some("page")>{title}</a>
                }).collect_view()}
            </nav>
            <div class="top-actions">
                <button aria-label="Find an action" aria-keyshortcuts="Control+K Meta+K" on:click=move |event| click_panel(event, Panel::Finder)><span class="finder-label">"Find an action "</span><kbd>"K"</kbd></button>
                <a class="icon-button" aria-label="Environment" title="Environment settings" href=move || route.with(|r| r.href("/settings")) aria-current=move || route.with(|r| r.path == "/settings").then_some("page")><Symbol d="M4 6h7m4 0h5M4 12h3m4 0h9M4 18h10m4 0h2M13 3v6m-4 0v6m7 0v6" /></a>
            </div>
        </header>
        <main><div class="sheet">
            <span class="sr-only" id="route">{move || route.with(|r| r.path.clone())}</span>
            <span class="sr-only" id="project">{move || route.with(project_id).unwrap_or_else(|| "Not supplied".to_owned())}</span>
            <p class="sr-only" id="host-status" role="status">{move || status.get()}</p>
            <Show when=move || route.with(HashRoute::is_workbench) fallback=move || view! {
                {move || match route.with(|r| {
                    if r.journal_receipt().is_some() { Some("/journal") } else { r.destination().map(|entry| entry.path) }
                }) {
                    Some("/projects") => view! {
                        <ProjectDirectory route=route catalog=catalog criteria=criteria origin=catalog_origin load=load_catalog project=project visibility=visibility>
                            <Show when=move || !criteria.with(|query| query.hidden)>
                                <ProjectRegistration controller=registration route=route refresh=refresh_registered />
                            </Show>
                            <VisibilityReview controller=visibility refresh=refresh_visibility />
                        </ProjectDirectory>
                        <CatalogNav route=route desk_path=desk_path />
                    }.into_any(),
                    Some(path @ ("/project-center" | "/pairs")) => view! {
                        <ProjectInventory project=project detail=detail pairs=pairs selected=pair refresh=refresh_inventory choose=choose_pair pair_view={path == "/pairs"}>
                            <ProjectMetadata controller=metadata project=project available=metadata_available refresh=refresh_metadata />
                            <RelocationPanel controller=relocation project=project available=metadata_available refresh=refresh_relocation />
                            <button id="visibility-hide" disabled=move || !metadata_available.get() || visibility.busy() || project.with(|id| id.as_ref().is_some_and(|id| visibility.blocked(id))) on:click=move |_| {
                                if let Some(id) = project.get_untracked() { visibility.prepare(id, true); }
                            }>"Review hide project"</button>
                            <VisibilityReview controller=visibility refresh=refresh_visibility />
                        </ProjectInventory>
                        {(path == "/pairs").then(|| view! { <VrPairDetails pairs=pairs scope=verified_scope /> })}
                        {move || (path == "/pairs").then(|| verified_scope.get()).flatten().map(|_| view! {
                            <ExcludeDesk controller=exclude scope=verified_scope close=Callback::new(|_: ()| {}) advanced=true />
                        })}
                        {(path == "/pairs").then(|| view! {
                            <HubProfileDirectory desktop simulation route=route.read_only() revision=hub_catalog_revision.read_only() create=profile_create />
                            <HubPairDetails catalog=hub_pairs impact=hub_impact preview=preview_hub reload=reload_hub unlink=hub_unlink create=hub_create project=project.read_only() />
                        })}
                        <CatalogNav route=route desk_path=desk_path />
                    }.into_any(),
                    Some("/settings") => view! {
                        <p class="over">"ENVIRONMENT"</p>
                        <h1 tabindex="-1">"Settings"</h1>
                        <p>{move || status.get()}</p>
                        <section class="settings-card" aria-labelledby="appearance-title">
                            <h2 id="appearance-title">"Appearance"</h2>
                            <label for="theme">"Theme"</label>
                            <select id="theme" prop:value=move || theme.get() on:change=move |event| theme.set(event_target_value(&event))>
                                <option value="system">"System"</option><option value="light">"Light"</option><option value="dark">"Dark"</option>
                            </select>
                            <p class="hint">"Applies across Atlas for this session. Does not change stable app settings."</p>
                        </section>
                        <p class="hint">"Language, data paths and tool policy settings are not available in this candidate."</p>
                        <a id="settings-return" href=move || settings_origin.get().unwrap_or_else(|| route.with(|r| r.href("/")))>
                            {move || if settings_origin.with(Option::is_some) { "Return to previous view" } else { "Return to Desk" }}
                        </a>
                    }.into_any(),
                    Some("/journal") => view! {
                        <SessionJournal controller=handoff route=route project=Signal::derive(move || route.with(project_id)) selected=scope desk_path=desk_path search=journal_search />
                        <nav class="page-links" aria-label="Related pages">
                            <a href=move || route.with(|r| r.href("/tasks"))>"Local tasks & audit"</a>
                            <a href=move || route.with(|r| r.href(desk_path.get()))>"Return to Desk"</a>
                        </nav>
                    }.into_any(),
                    Some(path @ ("/accounts" | "/tools" | "/workspaces" | "/tasks" | "/automation" | "/extensions")) => {
                        let (kind, state) = match path {
                            "/accounts" => (DirectoryKind::Accounts, accounts_directory),
                            "/tools" => (DirectoryKind::Tools, tools_directory),
                            "/workspaces" => (DirectoryKind::Workspaces, workspaces_directory),
                            "/tasks" => (DirectoryKind::Tasks, tasks_directory),
                            "/automation" => (DirectoryKind::Automation, automation_directory),
                            _ => (DirectoryKind::Tools, extensions_directory),
                        };
                        view! { <AtlasDirectory kind=kind state=state desktop=desktop simulation=simulation route=route extensions={path == "/extensions"} /> }.into_any()
                    },
                    Some(_) => view! {
                        <AtlasOverview destination=route.with_untracked(HashRoute::destination).expect("known overview path") route=route desk_path=desk_path detail=detail pair=pair desktop=desktop simulation=simulation />
                    }.into_any(),
                    None => view! {
                        <h1 tabindex="-1">"Page not found"</h1><p>"This address is not an Atlas destination."</p>
                        <a href=move || route.with(|r| r.href(desk_path.get()))>"Return to Desk"</a>
                    }.into_any(),
                }}
            }>
                <p class="over">{move || format!("{} / {}", if desktop { "ISOLATED DESKTOP" } else { "SIMULATION" }, project_name())}</p>
                <div class="spread desk-title"><h1 tabindex="-1">"Handoff desk"</h1><button on:click=move |event| click_panel(event, Panel::Check)>"Project check"</button></div>
                <p class="hint">"Decide what stays private, what moves, and what needs your approval."</p>
                <div class="context">
                <button class="picker" node_ref=picker_button aria-expanded=move || picker_open.get() aria-controls="projects" on:click=move |_| picker_open.update(|value| *value = !*value)>
                    <span class="sr-only">"Choose project: "</span>{project_name} " ▾"
                </button>
                <section id="projects" aria-label="Projects" hidden=move || !picker_open.get()>
                    <p class="over">"PROJECTS"</p>
                    {move || match projects.get().result {
                        Some(Ok(Readout::Projects(data))) => {
                            let page = data.page;
                            let more = u64::from(page) * PROJECT_PAGE_SIZE < data.total;
                            let rows = data.items.into_iter().map(|entry| {
                                view! { <li><a href=move || route.with(|r| project_href(r, &r.path, &entry.id)) on:click=move |_| {
                                    picker_open.set(false);
                                    if let Some(button) = picker_button.get_untracked() { let _ = button.focus(); }
                                }>{entry.name}</a> " · " {entry.status}</li> }
                            }).collect_view();
                            view! {
                                <p>{format!("{} projects · page {}", data.total, page)}</p>
                                <ul>{rows}</ul>
                                <button disabled=page <= 1 on:click=move |_| begin_read(projects, ReadRequest::Projects { page: page.saturating_sub(1) })>"Previous projects"</button>
                                <button disabled=!more on:click=move |_| begin_read(projects, ReadRequest::Projects { page: page.saturating_add(1) })>"Next projects"</button>
                            }.into_any()
                        },
                        Some(Err(error)) => view! { <p role="status">{failure_text(error)}</p> }.into_any(),
                        _ => view! { <p role="status">"Reading projects…"</p> }.into_any(),
                    }}
                </section>
                <MatchedPairs pairs=pairs selected=pair choose=choose_pair />
                </div>
                <nav class="catalog-nav" aria-label="Project navigation">
                    <a id="open-projects" href=move || route.with(|r| r.href("/projects"))>"Browse projects"</a>
                    <a id="open-project-center" href=move || route.with(|r| r.href("/project-center"))>"Project center"</a>
                    <a id="open-pairs" href=move || route.with(|r| r.href("/pairs"))>"View Pairs"</a>
                </nav>
                <section class="ticket" aria-label="Relay Pass">
                    <div class="spread ticket-top serial"><span>"RELAY PASS / PROJECT SCENARIO"</span><span>{if desktop { "VR · DESKTOP" } else { "VR · SIMULATION" }}</span></div>
                    <div class="ticket-body"><div>
                        <p class="over">{move || if handoff_needs_review() { "REVIEW IN PROGRESS" } else if verified_scope.with(Option::is_some) { "PAIR SELECTED" } else { "SCOPE REQUIRED" }}</p>
                        <h2>{move || if handoff_needs_review() { "Continue this handoff" } else { "Prepare a handoff" }}</h2>
                        <p>{move || if handoff_needs_review() { "Inspect the pending outcome or finish the current review before building a new plan." } else if verified_scope.with(Option::is_some) { "Inspect the local Private → Git plan without copying files." } else { "Choose a project and a matched Pair before opening a handoff preview." }}</p>
                    </div><HandoffArt /></div>
                    <div class="spread ticket-foot"><span class="hint">"● · ○ · ○  Scope · Inspect · Result"</span><div>
                        <button class="text-button" on:click=move |event| click_panel(event, Panel::Finder)>"Other actions"</button>
                        <button node_ref=inspect_button id="inspect" class="primary" disabled=move || !handoff_needs_review() && inspect_disabled() on:click=move |_| {
                            if handoff_needs_review() {
                                if let Some(title) = document().get_element_by_id("handoff-title").and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok()) {
                                    let _ = title.focus();
                                    title.scroll_into_view();
                                }
                            } else { inspect(); }
                        }>{move || if handoff_needs_review() { "Continue review →" } else { "Inspect preview →" }}</button>
                    </div></div>
                </section>
                <section id="preview" aria-labelledby="review-title" hidden=move || !review_open.get()>
                    <div class="spread"><h2 id="review-title" tabindex="-1" node_ref=review_title>"Handoff preview"</h2>
                    <button on:click=move |_| {
                        review_open.set(false);
                        preview.update(ReadSlot::clear);
                        request_animation_frame(move || {
                            if review_open.try_get_untracked() == Some(false)
                                && let Some(button) = inspect_button.get_untracked()
                            {
                                let _ = button.focus();
                            }
                        });
                    }>"Close preview"</button></div>
                    {move || preview.with(|slot| {
                        let summary = match &slot.result {
                            Some(Ok(Readout::HandoffPreview(data))) => format!("Unsaved preview · {} planned · {} conflicts · {} deferred. No copy performed.", data.preview.operations.len(), data.preview.conflicts.len(), data.preview.deferred.len()),
                            Some(Err(error)) => failure_text(*error).to_owned(),
                            _ if slot.loading() => "Inspecting handoff…".into(),
                            _ => "Not inspected. No approval requested.".into(),
                        };
                        let details = match &slot.result {
                            Some(Ok(Readout::HandoffPreview(data))) => Some(preview_details(&data.preview)),
                            _ => None,
                        };
                        view! { <p role="status">{summary}</p>{details} }
                    })}
                </section>
                <Show when=move || exclude_open.get()>
                    <ExcludeDesk controller=exclude scope=scope close=close_exclude />
                </Show>
                <Show when=move || !exclude_open.get() && review_unavailable()>
                    <p role="status">"Copy review is unavailable while a rule change is running or its result is unverified. Open the exclude review to check its status."</p>
                </Show>
                <div class="spread section-head"><h2>"Project boundaries"</h2><span class="hint">"Four separate security states"</span></div>
                <div class="zones">{BOUNDARIES.iter().enumerate().map(|(index, &(title, icon, _))| view! {
                    <button class="zone" on:click=move |event| click_panel(event, Panel::Boundary(index))>
                        <span class="spread"><Symbol d=icon /><span class="serial">{format!("0{}", index + 1)}</span></span>
                        <strong>{title}</strong><span class="hint">{match index { 0 => "Local source", 1 => "Preview only", _ => "Not checked" }}</span>
                    </button>
                }).collect_view()}</div>
                <RecentActivity controller=handoff scope=scope route=route />
                <div class="section-head" id="handoff"><HandoffDesk controller=handoff scope=handoff_scope /></div>
                <nav class="page-links" aria-label="Desk resources">
                    <a href=move || route.with(|r| r.href("/dashboard"))>"Project overview"</a>
                    <a href=move || route.with(|r| r.href("/getting-started"))>"Getting started"</a>
                    <a href=move || route.with(|r| r.href("/workspaces"))>"Workspaces"</a>
                </nav>
            </Show>
        </div></main>
        <aside class="assistant" aria-label="Atlas assistant">
            <div class="spread assistant-head"><div class="assistant-caption"><h2>"Atlas assistant"</h2><span class="hint">{move || if route.with(HashRoute::is_workbench) { project_name() } else { route.with(HashRoute::section).unwrap_or("Atlas").into() }}</span></div>
                <button aria-expanded=move || !assistant_folded.get() aria-controls="assistant-body assistant-input" aria-label=move || if assistant_folded.get() { "Expand assistant" } else { "Collapse assistant" } on:click=move |_| assistant_folded.update(|value| *value = !*value)>
                    {move || if assistant_folded.get() { "↔" } else { "−" }}
                </button>
            </div>
            <div class="assistant-body" id="assistant-body" hidden=move || assistant_folded.get()>
                <p>{move || if route.with(HashRoute::is_workbench) {
                    "Offline suggestions and notes stay in this session. Nothing you type is sent to VR or a model."
                } else {
                    "Suggestions and notes are available on Desk. No account or tool operation runs from this panel."
                }}</p>
                <Show when=move || route.with(HashRoute::is_workbench) && suggested().is_none() && draft().is_none()>
                    <button id="suggest-handoff" disabled=move || verified_scope.with(Option::is_none) on:click=move |_| suggest_handoff(Brief::Handoff)>"Suggest a handoff brief"</button>
                    <button id="suggest-exclude" disabled=move || verified_scope.with(Option::is_none) on:click=move |_| suggest_handoff(Brief::ExcludeScratch)>"Suggest keeping scratch/ private"</button>
                </Show>
                <Show when=move || brief_feedback.get()><p role="status">"Select a project and a matched Pair before asking for a brief."</p></Show>
                <Show when=move || suggested().is_some()>
                    <section class="assistant-brief" id="handoff-suggestion" aria-label="Offline suggestion">
                        <p class="over" role="status">"SUGGESTED BRIEF · OFFLINE"</p>
                        <p>{move || if suggested() == Some(Brief::ExcludeScratch) {
                            "Keep scratch/ private by excluding it from sync for the selected Pair. Existing files and snapshot settings are not changed."
                        } else { "Prepare a local Private → Git handoff for the selected Pair. Review the copy plan and Final diff separately." }}</p>
                        <button id="adopt-handoff" on:click=move |_| {
                            if route.with_untracked(HashRoute::is_workbench) && let Some(scope) = verified_scope.get_untracked() {
                                brief.update(|state| state.adopt(&scope));
                                request_animation_frame(|| focus_element("#open-handoff-draft"));
                            }
                        }>"Use this brief"</button>
                    </section>
                </Show>
                <Show when=move || draft().is_some()>
                    <section class="assistant-brief" id="handoff-draft" aria-label="Local draft">
                        <p class="over" role="status">"DRAFT · NO APPROVAL"</p>
                        <p>{move || if draft() == Some(Brief::ExcludeScratch) {
                            "Adopting the brief did not change sync rules. Review the current and proposed profile, then decide separately."
                        } else { "The brief has not saved a plan or copied anything. Open the review to inspect evidence and choose the next step." }}</p>
                        <button id="open-handoff-draft" disabled=move || if draft() == Some(Brief::ExcludeScratch) { !can_open_exclude() } else { exclude_open.get() || review_unavailable() } on:click=move |_| {
                            if draft() == Some(Brief::ExcludeScratch) {
                                if !can_open_exclude() { return; }
                                review_open.set(false);
                                preview.update(ReadSlot::clear);
                                exclude_open.set(true);
                                request_animation_frame(|| focus_element("#exclude-title"));
                            } else {
                                focus_element("#handoff-title");
                            }
                        }>{move || if draft() == Some(Brief::ExcludeScratch) { "Open exclude review" } else { "Open handoff review" }}</button>
                        <Show when=move || draft() == Some(Brief::ExcludeScratch) && !can_open_exclude()>
                            <p class="hint">"Close or finish the active handoff review first."</p>
                        </Show>
                        <button id="discard-brief" on:click=move |_| {
                            brief.update(BriefSession::clear);
                            request_animation_frame(|| focus_element("#suggest-handoff"));
                        }>"Dismiss brief"</button>
                    </section>
                </Show>
                <Show when=move || !saved_note.with(String::is_empty)><p><strong>"Session note: "</strong>{move || saved_note.get()}</p></Show>
            </div>
            <form id="assistant-input" hidden=move || assistant_folded.get() on:submit=move |event| { event.prevent_default(); submit_assistant(); }>
                <label class="sr-only" for="scope-note">"Ask for an offline brief or add a note"</label>
                <textarea id="scope-note" rows="2" maxlength="360" placeholder=move || if route.with(HashRoute::is_workbench) { "Try ‘exclude scratch/’ or add a note…" } else { "Open Desk to use local suggestions" } disabled=move || !route.with(HashRoute::is_workbench) || project.with(Option::is_none) prop:value=move || note.get() on:input=move |event| note.set(event_target_value(&event)) on:keydown=move |event| {
                    if event.key() == "Enter" && !event.shift_key() && !event.is_composing() {
                        event.prevent_default(); submit_assistant();
                    }
                }></textarea>
                <button type="submit" disabled=move || !route.with(HashRoute::is_workbench) || project.with(Option::is_none) || note.with(|text| text.trim().is_empty())>"Send locally"</button>
            </form>
        </aside>
        <dialog node_ref=modal class="atlas-dialog" aria-labelledby="panel-title">
            <div class="spread"><h2 id="panel-title">{move || match panel.get() {
                Panel::Finder => "Find an action", Panel::Check => "Project check", Panel::Boundary(index) => BOUNDARIES[index].0,
            }}</h2><form method="dialog"><button autofocus>"Close"</button></form></div>
            <div class="dialog-body">{move || match panel.get() {
                Panel::Finder => view! {
                    <label for="finder-query" class="sr-only">"Search candidate actions"</label>
                    <input id="finder-query" type="search" placeholder="Search candidate actions…" prop:value=move || finder_query.get() on:input=move |event| finder_query.set(event_target_value(&event)) />
                    <button hidden=move || !finder_matches("inspect unsaved handoff preview") disabled=inspect_disabled on:click=move |_| {
                        if let Some(dialog) = modal.get_untracked() { dialog.close(); }
                        inspect();
                    }>"Inspect unsaved handoff preview"</button>
                    <ul class="finder-results" aria-label="Atlas destinations">
                        {DESTINATIONS.iter().map(|entry| view! {
                            <li hidden=move || !destination_matches(entry)>
                                <a href=move || route.with(|r| r.href(entry.path)) on:click=move |_| {
                                    if let Some(dialog) = modal.get_untracked() { dialog.close(); }
                                }>{entry.title}</a> <small class="hint">{entry.section}</small>
                            </li>
                        }).collect_view()}
                    </ul>
                    <p class="hint" role="status" hidden=move || finder_matches("inspect unsaved handoff preview") || DESTINATIONS.iter().any(destination_matches)>"No matching candidate actions."</p>
                }.into_any(),
                Panel::Check => view! {
                    <p><strong>{project_name}</strong></p>
                    <p>{move || if pair.with(Option::is_some) { "A Pair is selected. Its handoff capability is checked when you inspect." } else { "No Pair selected. Select a project and a Pair on Desk." }}</p>
                    <p class="hint">"ACF, snapshots, and remote identity have not been checked here."</p>
                    <a href=move || route.with(|r| r.href("/project-center")) on:click=move |_| {
                        if let Some(dialog) = modal.get_untracked() { dialog.close(); }
                    }>"Open Project center"</a>
                }.into_any(),
                Panel::Boundary(index) => view! {
                    <p>{BOUNDARIES[index].2}</p>
                    <p><a href=move || route.with(|r| r.href(["/project-center", "/sync", "/snapshots", "/git"][index]))>{["Project details", "Git tree and sync", "Version status", "Git and Remote status"][index]}</a></p>
                }.into_any(),
            }}</div>
        </dialog>
        </div>
    }
}
