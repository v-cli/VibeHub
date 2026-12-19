use crate::{
    browser::{failure_text, focus_element, start},
    read_slot::ReadSlot,
    route::HashRoute,
};
use leptos::prelude::*;
use vibehub_protocol::{DirectoryKind, DirectoryRow, ReadRequest, Readout};

#[derive(Clone, Copy)]
pub(crate) struct DirectoryState {
    search: RwSignal<String>,
    selected: RwSignal<Option<String>>,
    detail: RwSignal<bool>,
}

impl DirectoryState {
    pub fn new() -> Self {
        Self {
            search: RwSignal::new(String::new()),
            selected: RwSignal::new(None),
            detail: RwSignal::new(false),
        }
    }
}

fn matches(row: &DirectoryRow, query: &str) -> bool {
    [&row.label, &row.group, &row.summary, &row.id]
        .iter()
        .any(|text| text.to_lowercase().contains(query))
        || row
            .facts
            .iter()
            .any(|(_, value)| value.to_lowercase().contains(query))
}

#[component]
pub(crate) fn AtlasDirectory(
    kind: DirectoryKind,
    state: DirectoryState,
    desktop: bool,
    simulation: RwSignal<vibehub_fixtures::SimHandoff>,
    route: RwSignal<HashRoute>,
    #[prop(optional)] extensions: bool,
) -> impl IntoView {
    let slot = RwSignal::new(ReadSlot::default());
    let refresh = move || {
        start(
            slot,
            desktop,
            simulation,
            ReadRequest::Directory { directory: kind },
        )
    };
    refresh();
    let (title, section, description) = match kind {
        DirectoryKind::Accounts => (
            "Accounts",
            "Accounts",
            "Inspect service accounts and local Git authors.",
        ),
        DirectoryKind::Tools if extensions => (
            "Extensions",
            "Agents & Tools",
            "Check the recorded VibeCommand capability before using extension management. Discovery, assessment and installation are not available here.",
        ),
        DirectoryKind::Tools => (
            "Agents & Tools",
            "Agents & Tools",
            "Browse the recorded tools and their capabilities.",
        ),
        DirectoryKind::Workspaces => (
            "Workspaces",
            "Desk",
            "Review registered workspace roots. Enabling a root or scanning it is a separate operation.",
        ),
        DirectoryKind::Tasks => (
            "Tasks & Audit",
            "Journal",
            "Browse local task summaries. Recovery and audit detail are not available in this candidate.",
        ),
        DirectoryKind::Automation => (
            "Automation",
            "Agents & Tools",
            "Review registered definitions. This candidate does not schedule or start them.",
        ),
    };
    view! {
        <p class="over" data-atlas-section=section>{section}</p>
        <div class="spread"><h1 tabindex="-1">{title}</h1><button on:click=move |_| refresh() disabled=move || slot.with(ReadSlot::loading)>"Refresh records"</button></div>
        <p class="hint">{description}</p>
        <label class="directory-search">"Search records" <input id="directory-search" type="search" prop:value=move || state.search.get() on:input=move |event| {
            state.search.set(event_target_value(&event));
            state.detail.set(false);
        } /></label>
        {move || slot.with(|slot| match &slot.result {
            Some(Ok(Readout::Directory(data))) => {
                let query = state.search.with(|s| s.trim().to_lowercase());
                let rows: Vec<_> = data.rows.iter().filter(|row| !extensions || row.id == "vc").collect();
                let hits: Vec<_> = rows.iter().copied().filter(|row| matches(row, &query)).collect();
                let selected = state.selected.with(|id| hits.iter().copied().find(|row| Some(&row.id) == id.as_ref()));
                let active = selected.is_some() && state.detail.get();
                let count = format!("{} of {} records", hits.len(), rows.len());
                let notices = data.notices.iter().map(|notice| view! { <p class="hint">{notice.clone()}</p> }).collect_view();
                let mut groups: Vec<&str> = Vec::new();
                for row in &hits { if !groups.contains(&row.group.as_str()) { groups.push(&row.group); } }
                let grouped = groups.into_iter().map(|group| {
                    let items = hits.iter().filter(|row| row.group == group).map(|row| {
                        let id = row.id.clone();
                        let active = selected.is_some_and(|selected| selected.id == row.id);
                        view! { <li><button class="directory-row" data-selected=active.then_some("true") aria-pressed=active on:click=move |_| {
                            state.selected.set(Some(id.clone()));
                            state.detail.set(true);
                            request_animation_frame(|| focus_element("#directory-detail-title"));
                        }><strong>{row.label.clone()}</strong><span class="hint">{row.summary.clone()}</span></button></li> }
                    }).collect_view();
                    view! { <section><h3>{group.to_owned()}</h3><ul>{items}</ul></section> }
                }).collect_view();
                let detail = selected.map(|row| view! {
                    <p class="over">{row.group.clone()}</p>
                    <h2 id="directory-detail-title" tabindex="-1">{row.label.clone()}</h2>
                    <p>{row.summary.clone()}</p>
                    <dl>{row.facts.iter().map(|(label, value)| view! { <dt>{label.clone()}</dt><dd>{value.clone()}</dd> }).collect_view()}</dl>
                });
                view! {
                    {notices}
                    <div class="directory-layout" class:show-detail=active>
                        <div class="directory-list">
                            <p class="hint" role="status">{count}</p>
                            {if rows.is_empty() { Some(view! { <p>"No records available."</p> }) } else if hits.is_empty() { Some(view! { <p>"No matching records."</p> }) } else { None }}
                            {grouped}
                        </div>
                        <section class="directory-detail" aria-label="Record details">
                            {active.then(|| view! { <button class="directory-back" on:click=move |_| {
                                state.detail.set(false);
                                request_animation_frame(|| focus_element(".directory-row[data-selected='true']"));
                            }>"Back to records"</button> })}
                            {if let Some(detail) = detail { detail.into_any() } else { view! { <p class="hint">"Select a record to view details."</p> }.into_any() }}
                        </section>
                    </div>
                }.into_any()
            }
            Some(Err(error)) => view! { <p role="alert">{failure_text(*error)}</p> }.into_any(),
            _ => view! { <p role="status">"Reading records…"</p> }.into_any(),
        })}
        <nav class="page-links" aria-label="Related pages">
            {match kind {
                DirectoryKind::Workspaces => view! { <a href=move || route.with(|r| r.href("/projects"))>"Browse or register projects"</a> }.into_any(),
                DirectoryKind::Tasks => view! { <a href=move || route.with(|r| r.href("/journal"))>"Open session Journal"</a> }.into_any(),
                DirectoryKind::Tools if !extensions => view! {
                    <a href=move || route.with(|r| r.href("/extensions"))>"Extensions"</a>
                    <a href=move || route.with(|r| r.href("/automation"))>"Automation"</a>
                }.into_any(),
                DirectoryKind::Automation | DirectoryKind::Tools => view! { <a href=move || route.with(|r| r.href("/tools"))>"Back to Agents & Tools"</a> }.into_any(),
                DirectoryKind::Accounts => view! { <a href=move || route.with(|r| r.href("/git"))>"Open Git details"</a> }.into_any(),
            }}
        </nav>
    }
}
