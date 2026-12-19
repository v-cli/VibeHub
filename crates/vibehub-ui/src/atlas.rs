use leptos::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Finder,
    Check,
    Boundary(usize),
}

pub(crate) const BOUNDARIES: [(&str, &str, &str); 4] = [
    (
        "Private",
        "M5 10V6l7-3 7 3v4c0 5-3 8-7 11-4-3-7-6-7-11Z",
        "A preview reads the selected Pair's scope. It does not grant access or copy files.",
    ),
    (
        "Git tree",
        "M6 5v14m12-14v2a5 5 0 0 1-5 5H6m2-9H4v4h4zM4 17h4v4H4zm12-14h4v4h-4z",
        "The unsaved preview does not change the working tree, index or HEAD.",
    ),
    (
        "Snapshots",
        "M3 8h18v12H3zm-1-4h20v4H2zm8 8h4",
        "Snapshot availability is not checked in this candidate.",
    ),
    (
        "Remote",
        "M10 8l3-3a4 4 0 0 1 6 6l-3 3m-2 2-3 3a4 4 0 0 1-6-6l3-3m1 5 6-6",
        "Preview is local. Remote identity and access have not been checked.",
    ),
];

#[component]
pub(crate) fn Symbol(d: &'static str) -> impl IntoView {
    view! {
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d=d />
        </svg>
    }
}

#[component]
pub(crate) fn HandoffArt() -> impl IntoView {
    view! {
        <svg class="ticket-art" viewBox="0 0 192 114" fill="none" aria-hidden="true">
            <rect x="4" y="13" width="184" height="88" rx="17" fill="#ffffff0b" stroke="#ffffff30" />
            <path d="M73 56h46m-10-9 10 9-10 9" stroke="currentColor" stroke-width="2" stroke-dasharray="4 3" />
            <rect x="24" y="34" width="43" height="43" rx="9" fill="#c7b8ff24" stroke="currentColor" />
            <path d="M36 50v-5l9-4 9 4v5c0 7-4 11-9 14-5-3-9-7-9-14Z" stroke="currentColor" stroke-width="1.8" />
            <rect x="127" y="34" width="43" height="43" rx="9" fill="#c7b8ff24" stroke="currentColor" />
            <path d="M143 49v13m0-6h5a6 6 0 0 0 6-6v-1" stroke="currentColor" stroke-width="1.8" />
            <circle cx="143" cy="47" r="2" stroke="currentColor" /><circle cx="143" cy="64" r="2" stroke="currentColor" /><circle cx="154" cy="47" r="2" stroke="currentColor" />
        </svg>
    }
}
