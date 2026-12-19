use crate::{
    browser::{failure_text, project_href},
    read_slot::ReadSlot,
    route::HashRoute,
};
use leptos::prelude::*;
use vibehub_protocol::{PROJECT_PAGE_SIZE, ProjectRoot, Readout};

#[derive(Clone, Debug)]
pub(crate) struct CatalogOrigin {
    pub link_id: String,
    pub scroll_top: i32,
}

#[derive(Clone, Debug)]
pub(crate) struct CatalogQuery {
    pub page: u32,
    pub search: String,
    pub hidden: bool,
}

impl Default for CatalogQuery {
    fn default() -> Self {
        Self {
            page: 1,
            search: String::new(),
            hidden: false,
        }
    }
}

#[component]
pub(crate) fn CatalogNav(
    route: RwSignal<HashRoute>,
    desk_path: RwSignal<&'static str>,
) -> impl IntoView {
    view! {
        <nav class="catalog-nav" aria-label="Project navigation">
            {[("/projects", "Projects"), ("/project-center", "Project center"), ("/pairs", "Pairs")]
                .into_iter().map(|(path, title)| {
                    view! { <a href=move || route.with(|r| r.href(path)) aria-current=move || route.with(|r| r.path == path).then_some("page")>{title}</a> }
                }).collect_view()}
            <a id="catalog-return" href=move || route.with(|r| r.href(desk_path.get()))>"Return to Desk"</a>
        </nav>
    }
}

#[component]
pub(crate) fn ProjectDirectory(
    route: RwSignal<HashRoute>,
    catalog: RwSignal<ReadSlot>,
    criteria: RwSignal<CatalogQuery>,
    origin: RwSignal<Option<CatalogOrigin>>,
    load: Callback<CatalogQuery>,
    project: RwSignal<Option<String>>,
    visibility: crate::visibility::VisibilityController,
    children: Children,
) -> impl IntoView {
    let input = RwSignal::new(criteria.get_untracked().search);
    view! {
        <section id="project-directory" aria-labelledby="directory-title">
            <h1 id="directory-title" tabindex="-1">"Projects"</h1>
            <p class="hint">"Edit, relocate or hide a project in Project center. To restore it, open the hidden catalog."</p>
            <div class="catalog-nav" aria-label="Project visibility filter">
                {[ (false, "Visible"), (true, "Hidden") ].into_iter().map(|(hidden, title)| view! {
                    <button data-catalog-hidden=if hidden { "true" } else { "false" } aria-pressed=move || if criteria.with(|q| q.hidden == hidden) { "true" } else { "false" }
                        on:click=move |_| { visibility.leave(); load.run(CatalogQuery { page: 1, search: input.get_untracked().trim().into(), hidden }); }>{title}</button>
                }).collect_view()}
            </div>
            {children()}
            <form class="catalog-search" on:submit=move |event| {
                event.prevent_default();
                visibility.leave();
                load.run(CatalogQuery { page: 1, search: input.get_untracked().trim().to_owned(), hidden: criteria.get_untracked().hidden });
            }>
                <label for="catalog-search">"Search projects"</label>
                <div>
                    <input id="catalog-search" type="search" maxlength="64" prop:value=move || input.get() on:input=move |event| input.set(event_target_value(&event)) />
                    <button type="submit">"Search"</button>
                    <button id="catalog-reset" type="button" on:click=move |_| { input.set(String::new()); visibility.leave(); load.run(CatalogQuery { hidden: criteria.get_untracked().hidden, ..CatalogQuery::default() }); }>"Clear search"</button>
                </div>
            </form>
            {move || match catalog.get().result {
                Some(Ok(Readout::ProjectCatalog(data))) => {
                    let hidden = data.hidden;
                    let page = data.projects.page;
                    let total = data.projects.total;
                    let more = u64::from(page) * PROJECT_PAGE_SIZE < total;
                    let previous_search = data.search.clone();
                    let has_results = !data.projects.items.is_empty();
                    let rows = data.projects.items.into_iter().map(|entry| {
                        let selected = entry.id.clone();
                        let link_id = format!("catalog-row-{}", entry.id);
                        let focus_id = link_id.clone();
                        let restore = entry.id.clone();
                        let restore_status = entry.id.clone();
                        view! {
                            <li>
                                {if hidden { view! {
                                    <span>{entry.name}</span>
                                    <button data-restore-project="true" disabled=move || visibility.busy() || visibility.blocked(&restore_status) on:click=move |_| visibility.prepare(restore.clone(), false)>"Review restore"</button>
                                }.into_any() } else { view! {
                                <a id=link_id href=move || route.with(|r| project_href(r, "/project-center", &entry.id)) on:click=move |_| {
                                    let scroll_top = document().query_selector("main").ok().flatten().map_or(0, |main| main.scroll_top());
                                    origin.set(Some(CatalogOrigin { link_id: focus_id.clone(), scroll_top }));
                                }>{entry.name}</a>
                                }.into_any() }}
                                <span class="hint">{entry.status}{entry.favorite.then_some(" · Favorite")}</span>
                                {(!entry.labels.is_empty()).then(|| view! { <span class="hint">{entry.labels.join(" · ")}</span> })}
                                <span class="hint" hidden=move || project.with(|id| id.as_ref() != Some(&selected))>"Current project"</span>
                            </li>
                        }
                    }).collect_view();
                    view! {
                        <p role="status">{if !has_results && total == 0 { if hidden { "No matching hidden projects.".into() } else { "No matching registered projects.".into() } } else { format!("{total} projects · page {page}") }}</p>
                        <ul class="catalog-list" aria-label="Registered projects">{rows}</ul>
                        <button id="catalog-prev" disabled=page <= 1 on:click=move |_| load.run(CatalogQuery { page: page.saturating_sub(1), search: previous_search.clone(), hidden })>"Previous page"</button>
                        <button id="catalog-next" disabled=!more on:click=move |_| load.run(CatalogQuery { page: page.saturating_add(1), search: data.search.clone(), hidden })>"Next page"</button>
                    }.into_any()
                },
                Some(Err(error)) => view! {
                    <p role="alert">{failure_text(error)}</p>
                    <button on:click=move |_| load.run(criteria.get_untracked())>"Retry directory"</button>
                }.into_any(),
                _ => view! { <p role="status">"Reading registered projects…"</p> }.into_any(),
            }}
        </section>
    }
}

#[component]
pub(crate) fn MatchedPairs(
    pairs: RwSignal<ReadSlot>,
    selected: RwSignal<Option<String>>,
    choose: Callback<(String, String)>,
    #[prop(optional)] full: bool,
) -> impl IntoView {
    view! {
        <section id="pairs" aria-label="Matched Pairs">
            {if full { view! { <h2>"Matched Pairs"</h2> }.into_any() } else { view! { <p class="over">"PAIR"</p> }.into_any() }}
            {move || match pairs.get().result {
                Some(Ok(Readout::Pairs(data))) => {
                    let empty = data.items.is_empty();
                    let multiple = data.items.len() > 1;
                    let root_count = data.unavailable_roots;
                    let project = data.project_id;
                    let rows = data.items.into_iter().map(|entry| {
                        let selected_id = entry.id.clone();
                        let project = project.clone();
                        view! { <li><button aria-pressed=move || if selected.with(|pair| pair.as_ref() == Some(&selected_id)) { "true" } else { "false" }
                            on:click=move |_| choose.run((project.clone(), entry.id.clone()))>{entry.name}</button></li> }
                    }).collect_view();
                    view! {
                        <ul>{rows}</ul>
                        {empty.then(|| view! { <p class="hint">"No matched Pair."</p> })}
                        {(full && multiple).then(|| view! { <p class="hint">"Several Pairs match. Choose the intended target explicitly before returning to Desk."</p> })}
                        {(root_count > 0).then(|| view! { <p class="hint">{format!("Unavailable roots: {root_count}.")}</p> })}
                    }.into_any()
                },
                Some(Err(error)) => view! { <p role="status">{failure_text(error)}</p> }.into_any(),
                _ if pairs.with(ReadSlot::loading) => view! { <p role="status">"Reading Pairs…"</p> }.into_any(),
                _ => view! { <p>"Select a project first."</p> }.into_any(),
            }}
        </section>
    }
}

#[component]
pub(crate) fn ProjectInventory(
    project: RwSignal<Option<String>>,
    detail: RwSignal<ReadSlot>,
    pairs: RwSignal<ReadSlot>,
    selected: RwSignal<Option<String>>,
    refresh: Callback<()>,
    choose: Callback<(String, String)>,
    #[prop(optional)] pair_view: bool,
    children: Children,
) -> impl IntoView {
    view! {
        <section id="project-inventory" aria-labelledby="inventory-title">
            <h1 id="inventory-title" tabindex="-1">{if pair_view { "Pairs" } else { "Project center" }}</h1>
            <p class="hint">{if pair_view { "Select a matched VR Pair to review a directory exclusion. Pair creation, unlinking and shared profile management are not available here." }
                else { "Registration and Pair diagnostics. Does not check the Git worktree, remote access, ACF, snapshots or the VR baseline." }}</p>
            <div id="project-diagnostics">
                {move || match detail.get().result {
                    Some(Ok(Readout::ProjectDetail(data))) => view! {
                        <h2>{data.project.name}</h2>
                        <p>"Recorded folder: "<span id="project-recorded-folder">{data.registered_path}</span></p>
                        <p>{format!("Index status: {}", data.project.status)}{data.project.favorite.then_some(" · Favorite")}</p>
                        {(!data.project.labels.is_empty()).then(|| view! { <p class="hint">{data.project.labels.join(" · ")}</p> })}
                        <p role="status">{match data.root { ProjectRoot::Available => "Registered directory is available.", ProjectRoot::Unavailable => "Registered directory is unavailable or no longer matches the index." }}</p>
                    }.into_any(),
                    Some(Err(error)) => view! { <p role="alert">{failure_text(error)}</p> }.into_any(),
                    _ if detail.with(ReadSlot::loading) => view! { <p role="status">"Reading registration…"</p> }.into_any(),
                    _ => view! { <p>"No project selected. Choose a registered project in Projects."</p> }.into_any(),
                }}
            </div>
            {(!pair_view).then(children)}
            <Show when=move || project.with(Option::is_some)>
                <button id="refresh-project" disabled=move || detail.with(ReadSlot::loading) || pairs.with(ReadSlot::loading) on:click=move |_| refresh.run(())>"Recheck project and Pairs"</button>
                {if pair_view {
                    view! { <MatchedPairs pairs=pairs selected=selected choose=choose full=true /> }.into_any()
                } else {
                    view! {
                        <div id="pair-diagnostics">
                            <h2>"Pair matching"</h2>
                            <p role="status">{move || pairs.with(|slot| match &slot.result {
                                Some(Ok(Readout::Pairs(data))) => format!("{} matched Pairs · {} unavailable roots. Choose a Pair on the Pairs page.", data.items.len(), data.unavailable_roots),
                                Some(Err(error)) => failure_text(*error).into(),
                                _ => "Reading Pairs…".into(),
                            })}</p>
                        </div>
                    }.into_any()
                }}
            </Show>
        </section>
    }
}
