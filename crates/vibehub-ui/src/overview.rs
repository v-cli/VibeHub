use crate::{
    read_slot::ReadSlot,
    route::{Destination, HashRoute},
};
use leptos::prelude::*;
use vibehub_protocol::{ProjectRoot, ReadRequest, Readout, SnapshotState};

type Link = (&'static str, &'static str);

#[component]
fn SnapshotStatus(
    route: RwSignal<HashRoute>,
    detail: RwSignal<ReadSlot>,
    desktop: bool,
    simulation: RwSignal<vibehub_fixtures::SimHandoff>,
) -> impl IntoView {
    let slot = RwSignal::new(ReadSlot::default());
    let available_project = move || {
        let id = route.with(crate::browser::project_id)?;
        detail.with(|slot| matches!(&slot.result, Some(Ok(Readout::ProjectDetail(d))) if d.project.id == id && d.root == ProjectRoot::Available)).then_some(id)
    };
    view! {
        <section class="settings-card">
            <h2>"Local snapshot status"</h2>
            <button id="snapshot-check" disabled=move || available_project().is_none() || slot.with(ReadSlot::loading) on:click=move |_| {
                if let Some(project_id) = available_project() {
                    crate::browser::start(slot, desktop, simulation, ReadRequest::SnapshotStatus { project_id });
                }
            }>"Check version index"</button>
            <p role="status" id="snapshot-status">{move || slot.with(|slot| match &slot.result {
                Some(Ok(Readout::SnapshotStatus(result))) if available_project().as_ref() == Some(&result.project_id) => match result.state {
                    SnapshotState::NotInitialized => "No VibeVersion project identity is registered here.".into(),
                    SnapshotState::ConfigurationError => "The archive configuration could not be used.".into(),
                    SnapshotState::StoreMissing => "The archive location was not found. Check its path or mount.".into(),
                    SnapshotState::StoreUnavailable => "The archive location is not accessible.".into(),
                    SnapshotState::IndexMissing => "No index found. Archive files may still exist.".into(),
                    SnapshotState::IndexUnavailable => "The archive index is not accessible.".into(),
                    SnapshotState::IndexInvalid => "The archive index could not be read as a valid catalog.".into(),
                    SnapshotState::Ready { present, missing, unavailable, invalid_reference } => format!("{present} present (not verified) · {missing} missing · {unavailable} unavailable · {invalid_reference} invalid references"),
                },
                Some(Err(error)) => crate::browser::failure_text(*error).into(),
                _ if slot.loading() => "Checking index…".into(),
                _ => "Not checked. Requires an available registered project; no Pair is needed.".into(),
            })}</p>
        </section>
    }
}

#[component]
pub(crate) fn AtlasOverview(
    destination: &'static Destination,
    route: RwSignal<HashRoute>,
    desk_path: RwSignal<&'static str>,
    detail: RwSignal<ReadSlot>,
    pair: RwSignal<Option<String>>,
    desktop: bool,
    simulation: RwSignal<vibehub_fixtures::SimHandoff>,
) -> impl IntoView {
    let (heading, summary, links): (_, _, &[Link]) = match destination.path {
        "/dashboard" => (
            "Project activity",
            "Open the project catalog or review the handoffs recorded in this window.",
            &[
                ("/projects", "Browse projects"),
                ("/journal", "Recent handoffs"),
                ("/tasks", "Local tasks"),
            ],
        ),
        "/getting-started" => (
            "Register a project",
            "Choose an enabled workspace, register an existing directory, and select the project on Desk. A matched Pair is needed for handoff, not for browsing the project.",
            &[
                ("/workspaces", "Check workspace roots"),
                ("/projects", "Browse or register projects"),
                ("/tools", "Check recorded tools"),
            ],
        ),
        "/sync" => (
            "Git tree boundary",
            "The Desk provides the reviewed Private → Git handoff. Advanced sync is separate and is never started here.",
            &[
                ("/pairs", "Inspect Pairs and profiles"),
                ("/sync-preview", "Plan review requirements"),
                ("/advanced-sync", "Advanced sync requirements"),
            ],
        ),
        "/sync-preview" => (
            "Plan review",
            "For an Atlas handoff, open Desk with an explicitly matched Pair to inspect an unsaved preview or resume an existing review. Saved advanced plans are not loaded by this page.",
            &[("/pairs", "Inspect Pairs"), ("/sync", "Sync overview")],
        ),
        "/advanced-sync" => (
            "Direction and scope",
            "Advanced sync needs explicit source and destination, direction, and Profile review. Availability and approval are not inferred from the Desk selection.",
            &[
                ("/pairs", "Inspect Pair configuration"),
                ("/sync-preview", "Review requirements"),
            ],
        ),
        "/snapshots" => (
            "Version boundary",
            "Snapshots are separate from Git handoff and do not require a Pair. Read the local index and archive presence without opening ZIP contents or restoring anything.",
            &[
                ("/project-center", "Inspect project registration"),
                ("/tools", "Check VibeVersion inventory"),
            ],
        ),
        "/git" => (
            "Git tree and Remote",
            "Project registration and a matched Pair do not establish the current branch, Remote identity or push permission. This view does not contact the Remote.",
            &[
                ("/pairs", "Inspect local Pair targets"),
                ("/accounts", "Browse offline identities"),
                ("/sync", "Open sync overview"),
            ],
        ),
        _ => unreachable!("only overview routes render this component"),
    };
    view! {
        <p class="over" data-atlas-section=destination.section>{destination.section}</p>
        <h1 tabindex="-1">{destination.title}</h1>
        <section class="settings-card overview-card">
            <h2>{heading}</h2><p>{summary}</p>
            <dl>
                <dt>"Project scope"</dt>
                <dd>{move || if route.with(crate::browser::project_id).is_none() { "No project selected. Choose a project on Desk.".into() } else { detail.with(|slot| match &slot.result {
                    Some(Ok(Readout::ProjectDetail(project))) => format!("{} · {}", project.project.name, match project.root { ProjectRoot::Available => "registered directory available", ProjectRoot::Unavailable => "registered directory unavailable" }),
                    Some(Err(error)) => crate::browser::failure_text(*error).into(),
                    _ => "Checking project registration…".into(),
                }) }}</dd>
                {matches!(destination.path, "/sync" | "/sync-preview" | "/advanced-sync" | "/git").then(|| view! {
                    <dt>"Desk Pair"</dt><dd>{move || pair.get().map_or_else(|| "None selected for this session".to_owned(), |id| format!("{id} · session selection only"))}</dd>
                })}
            </dl>
        </section>
        {(destination.path == "/snapshots").then(|| view! { <SnapshotStatus route=route detail=detail desktop=desktop simulation=simulation /> })}
        <nav class="page-links" aria-label="Related pages">
            {links.iter().map(|&(path, label)| view! { <a href=move || route.with(|r| r.href(path))>{label}</a> }).collect_view()}
            <a href=move || route.with(|r| r.href(desk_path.get()))>"Return to Desk"</a>
        </nav>
    }
}
