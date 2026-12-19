#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HashRoute {
    pub path: String,
    query: Option<String>,
}

impl HashRoute {
    pub fn parse(hash: &str) -> Self {
        let hash = hash.strip_prefix('#').unwrap_or(hash);
        let (path, query) = hash
            .split_once('?')
            .map_or((hash, None), |(path, query)| (path, Some(query)));
        Self {
            path: if path.is_empty() { "/" } else { path }.to_owned(),
            query: query.map(str::to_owned),
        }
    }

    pub fn query(&self) -> &str {
        self.query.as_deref().unwrap_or_default()
    }

    pub fn href(&self, path: &str) -> String {
        match &self.query {
            Some(query) => format!("#{path}?{query}"),
            None => format!("#{path}"),
        }
    }

    pub fn journal_receipt(&self) -> Option<(&str, u64)> {
        let (session, id) = self
            .path
            .strip_prefix("/journal/receipt/")?
            .split_once('-')?;
        let value: u64 = id.parse().ok()?;
        (session.len() == 32
            && session.bytes().all(|b| b.is_ascii_hexdigit())
            && value > 0
            && value.to_string() == id)
            .then_some((session, value))
    }

    pub fn is_inventory(&self) -> bool {
        matches!(self.path.as_str(), "/project-center" | "/pairs")
    }

    pub fn is_overview(&self) -> bool {
        matches!(
            self.path.as_str(),
            "/dashboard"
                | "/getting-started"
                | "/sync"
                | "/sync-preview"
                | "/advanced-sync"
                | "/snapshots"
                | "/git"
        )
    }

    pub fn section(&self) -> Option<&'static str> {
        if self.journal_receipt().is_some() {
            Some("Journal")
        } else {
            self.destination().map(|entry| entry.section)
        }
    }

    pub fn is_workbench(&self) -> bool {
        matches!(self.path.as_str(), "/" | "/relay")
    }
}

pub(crate) struct Destination {
    pub path: &'static str,
    pub title: &'static str,
    pub section: &'static str,
    pub detail: &'static str,
}

macro_rules! destinations {
    ($(($path:literal, $title:literal, $section:literal, $detail:literal)),+ $(,)?) => {
        pub(crate) const DESTINATIONS: &[Destination] = &[
            $(Destination { path: $path, title: $title, section: $section, detail: $detail }),+
        ];
    };
}

destinations![
    (
        "/",
        "Desk",
        "Desk",
        "Project and Pair selection, boundaries and handoff"
    ),
    (
        "/relay",
        "Relay · Desk",
        "Desk",
        "Legacy deep link to the handoff desk"
    ),
    (
        "/dashboard",
        "Dashboard",
        "Desk",
        "Overview and recent project activity"
    ),
    (
        "/getting-started",
        "Getting started",
        "Desk",
        "First-time project registration"
    ),
    (
        "/workspaces",
        "Workspaces",
        "Desk",
        "Workspace registration and scanning"
    ),
    (
        "/projects",
        "Projects",
        "Desk",
        "Project catalog and management"
    ),
    (
        "/project-center",
        "Project center",
        "Desk",
        "Project details and diagnostics"
    ),
    ("/pairs", "Pairs", "Desk", "VR Pair and profile management"),
    ("/sync", "Sync", "Desk", "Local sync and recovery"),
    (
        "/sync-preview",
        "Sync preview",
        "Desk",
        "Saved sync plan review"
    ),
    (
        "/advanced-sync",
        "Advanced sync",
        "Desk",
        "Advanced sync directions and plans"
    ),
    (
        "/snapshots",
        "Snapshots",
        "Desk",
        "Version catalog and restore review"
    ),
    ("/git", "Git", "Desk", "Git status and reviewed operations"),
    (
        "/tools",
        "Agents & Tools",
        "Agents & Tools",
        "Tool discovery and capabilities"
    ),
    (
        "/extensions",
        "Extensions",
        "Agents & Tools",
        "Extension lookup and risk assessment"
    ),
    (
        "/automation",
        "Automation",
        "Agents & Tools",
        "Controlled automation definitions"
    ),
    (
        "/tasks",
        "Tasks & Audit",
        "Journal",
        "Task history and recovery"
    ),
    (
        "/settings",
        "Settings",
        "Environment",
        "Theme and candidate host"
    ),
    (
        "/accounts",
        "Accounts",
        "Accounts",
        "Identity and account directory"
    ),
    (
        "/journal",
        "Journal",
        "Journal",
        "Window-session handoff receipts"
    ),
];

impl HashRoute {
    pub fn destination(&self) -> Option<&'static Destination> {
        DESTINATIONS.iter().find(|entry| entry.path == self.path)
    }

    pub fn settings_return(&self, previous: &Self) -> Option<String> {
        (self.path == "/settings"
            && previous.path != self.path
            && (previous.destination().is_some() || previous.journal_receipt().is_some())
            && previous.query == self.query)
            .then(|| self.href(&previous.path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secondary_pages_highlight_their_parent_section() {
        for (path, section) in [
            ("/sync-preview", "Desk"),
            ("/automation", "Agents & Tools"),
            ("/tasks", "Journal"),
        ] {
            assert_eq!(HashRoute::parse(path).section(), Some(section));
        }
        assert!(HashRoute::parse("/snapshots").is_overview());
        assert!(!HashRoute::parse("/workspaces").is_overview());
    }

    #[test]
    fn empty_fragment_and_legacy_alias_open_the_workbench() {
        for hash in ["", "#", "#/", "#/relay"] {
            assert!(HashRoute::parse(hash).is_workbench());
        }
    }

    #[test]
    fn journal_receipt_uses_a_canonical_window_local_id() {
        let session = "11001100110011001100110011001100";
        let route = HashRoute::parse(&format!("#/journal/receipt/{session}-10?projectId=p%2F1"));
        assert_eq!(route.journal_receipt(), Some((session, 10)));
        assert_eq!(route.href("/journal"), "#/journal?projectId=p%2F1");
        for suffix in ["01", "0", "1/extra"] {
            assert_eq!(
                HashRoute::parse(&format!("#/journal/receipt/{session}-{suffix}"))
                    .journal_receipt(),
                None
            );
        }
    }

    #[test]
    fn only_scoped_inventory_routes_request_diagnostics() {
        for path in ["/project-center", "/pairs"] {
            assert!(HashRoute::parse(path).is_inventory());
        }
        for path in ["/projects", "/", "/relay", "/settings"] {
            assert!(!HashRoute::parse(path).is_inventory());
        }
    }

    #[test]
    fn destination_catalog_has_unique_paths_and_visible_metadata() {
        let mut paths = std::collections::HashSet::new();
        for destination in DESTINATIONS {
            assert!(paths.insert(destination.path));
            assert!(!destination.title.is_empty());
            assert!(matches!(
                destination.section,
                "Desk" | "Journal" | "Agents & Tools" | "Accounts" | "Environment"
            ));
            assert!(!destination.detail.is_empty());
        }
    }

    #[test]
    fn settings_returns_to_the_known_origin_only_with_identical_context() {
        let relay = HashRoute::parse("#/relay?projectId=p%2F1&filter=a+b&filter=%3F");
        let settings = HashRoute::parse(&relay.href("/settings"));
        assert_eq!(settings.settings_return(&relay), Some(relay.href("/relay")));
        for previous in ["#/relay?projectId=other", "#/settings", "#//unknown"] {
            assert_eq!(settings.settings_return(&HashRoute::parse(previous)), None);
        }
        assert!(HashRoute::parse("#/no-such-route").destination().is_none());
    }

    #[test]
    fn navigation_preserves_raw_query_and_does_not_claim_other_routes() {
        let route = HashRoute::parse("#/projects?projectId=p%2F1&filter=a+b&filter=%3F");
        assert_eq!(route.path, "/projects");
        assert!(!route.is_workbench());
        assert_eq!(route.query(), "projectId=p%2F1&filter=a+b&filter=%3F");
        assert_eq!(
            route.href("/relay"),
            "#/relay?projectId=p%2F1&filter=a+b&filter=%3F"
        );
    }
}
