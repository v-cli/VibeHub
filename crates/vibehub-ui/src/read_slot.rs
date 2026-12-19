use vibehub_protocol::{ReadFailure, ReadRequest, ReadResult};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ticket {
    generation: u64,
    pub request: ReadRequest,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ReadSlot {
    generation: u64,
    active: Option<Ticket>,
    pub result: Option<ReadResult>,
}

impl ReadSlot {
    pub fn begin(&mut self, request: ReadRequest) -> Ticket {
        self.generation += 1;
        let ticket = Ticket {
            generation: self.generation,
            request,
        };
        self.active = Some(ticket.clone());
        self.result = None;
        ticket
    }

    pub fn loading(&self) -> bool {
        self.active.is_some()
    }

    pub fn clear(&mut self) {
        self.active = None;
        self.result = None;
    }

    pub fn complete(&mut self, ticket: Ticket, result: ReadResult) {
        if self.active.as_ref() != Some(&ticket) {
            return;
        }
        self.active = None;
        self.result = Some(match result {
            Ok(ref data) if !ticket.request.accepts(data) => Err(ReadFailure::InvalidResponse),
            accepted => accepted,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vibehub_protocol::{PairPage, ProjectCatalog, ProjectPage, Readout};

    fn pairs(project: &str) -> ReadRequest {
        ReadRequest::Pairs {
            project_id: project.into(),
        }
    }
    fn response(project: &str) -> Readout {
        Readout::Pairs(PairPage {
            project_id: project.into(),
            items: Vec::new(),
            unavailable_roots: 0,
        })
    }

    #[test]
    fn late_results_cannot_overwrite_new_scope_or_a_return_to_the_same_scope() {
        let mut slot = ReadSlot::default();
        let first = slot.begin(pairs("a"));
        slot.clear();
        let second = slot.begin(pairs("b"));
        let current = slot.begin(pairs("a"));
        slot.complete(second, Ok(response("b")));
        assert!(slot.loading());
        slot.complete(current, Ok(response("a")));
        slot.complete(first, Err(ReadFailure::Unavailable));
        assert_eq!(slot.result, Some(Ok(response("a"))));
    }

    #[test]
    fn hub_impact_rejects_wrong_record_and_late_results_after_close() {
        use vibehub_protocol::{HubPairSummary, HubUnlinkImpact};
        let request = |id: &str| ReadRequest::HubUnlinkPreview {
            project_id: "p".into(),
            hub_pair_id: id.into(),
        };
        let response = |id: &str| {
            Ok(Readout::HubUnlinkPreview(HubUnlinkImpact {
                project_id: "p".into(),
                pair: HubPairSummary {
                    id: id.into(),
                    name: "Link".into(),
                    private_project: None,
                    git_project: None,
                    profile: "Profile".into(),
                },
                manifest_present: true,
                manifest_entries: 0,
                other_profile_references: 0,
            }))
        };
        let mut slot = ReadSlot::default();
        let closed = slot.begin(request("old"));
        slot.clear();
        let latest = slot.begin(request("new"));
        slot.complete(closed, response("old"));
        assert!(slot.loading());
        slot.complete(latest, response("old"));
        assert_eq!(slot.result, Some(Err(ReadFailure::InvalidResponse)));
    }

    #[test]
    fn hub_profile_impact_rejects_wrong_profile_or_page_and_late_results() {
        use vibehub_protocol::{HubProfileImpact, HubProfileSummary};
        let request = |id: &str, page| ReadRequest::HubProfileImpact {
            profile_id: id.into(),
            page,
        };
        let reply = |id: &str, page| {
            Ok(Readout::HubProfileImpact(HubProfileImpact {
                profile: HubProfileSummary {
                    id: id.into(),
                    name: "Shared".into(),
                    version: 1,
                    delete_policy: "never".into(),
                },
                page,
                references: Default::default(),
                items: vec![],
            }))
        };
        let mut slot = ReadSlot::default();
        let old = slot.begin(request("p", 1));
        slot.clear();
        let latest = slot.begin(request("p", 2));
        slot.complete(old, reply("p", 1));
        assert!(slot.loading());
        slot.complete(latest, reply("p", 1));
        assert_eq!(slot.result, Some(Err(ReadFailure::InvalidResponse)));
        let latest = slot.begin(request("other", 2));
        slot.complete(latest, reply("p", 2));
        assert_eq!(slot.result, Some(Err(ReadFailure::InvalidResponse)));
        let latest = slot.begin(request("other", 2));
        slot.complete(latest, reply("other", 2));
        assert_eq!(slot.result, Some(reply("other", 2)));
    }

    #[test]
    fn catalog_results_must_match_the_latest_filter_and_page() {
        let request = |search: &str| ReadRequest::ProjectCatalog {
            page: 1,
            search: search.into(),
            hidden: false,
        };
        let reply = |search: &str, page| {
            Ok(Readout::ProjectCatalog(ProjectCatalog {
                search: search.into(),
                hidden: false,
                projects: ProjectPage {
                    items: vec![],
                    total: 0,
                    page,
                },
            }))
        };
        let mut slot = ReadSlot::default();
        let old = slot.begin(request("first"));
        let current = slot.begin(request("second"));
        slot.complete(old, reply("first", 1));
        assert!(slot.loading());
        slot.complete(current, reply("second", 2));
        assert_eq!(slot.result, Some(Err(ReadFailure::InvalidResponse)));
        let current = slot.begin(request("second"));
        slot.complete(current, reply("first", 1));
        assert_eq!(slot.result, Some(Err(ReadFailure::InvalidResponse)));
        let current = slot.begin(request("second"));
        slot.complete(current, reply("second", 1));
        assert_eq!(slot.result, Some(reply("second", 1)));
    }

    #[test]
    fn mismatched_response_is_invalid_but_typed_failures_survive() {
        let mut slot = ReadSlot::default();
        let ticket = slot.begin(pairs("a"));
        slot.complete(ticket, Ok(response("b")));
        assert_eq!(slot.result, Some(Err(ReadFailure::InvalidResponse)));
        let ticket = slot.begin(pairs("a"));
        slot.complete(ticket, Err(ReadFailure::CapabilityUnavailable));
        assert_eq!(slot.result, Some(Err(ReadFailure::CapabilityUnavailable)));
    }
}
