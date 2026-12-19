//! Session-only state. Approval IDs are consumed on submit or discarded on leave.
//! Only a scoped host outcome can clear the copy/record barrier.
use std::collections::HashMap;
use vibehub_protocol::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Review {
    Plan(PreparedHandoff),
    Final(FinalHandoff),
}

impl Review {
    fn id(&self) -> Option<String> {
        match self {
            Self::Plan(plan) => plan.confirmation_id.clone(),
            Self::Final(diff) => diff.review_id.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Barrier {
    Pending(PendingHandoff),
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    Rejected,
    Host(ReadFailure),
    Transport,
}

#[derive(Clone, Debug)]
pub(crate) struct SessionReceipt {
    pub id: u64,
    pub evidence: HandoffReceipt,
}

#[derive(Default)]
pub(crate) struct Flow {
    flight: Option<Flight>,
    pub checked: bool,
    pub review: Option<Review>,
    pub barrier: Option<Barrier>,
    pub notice: Option<Notice>,
    pub receipts: Vec<SessionReceipt>,
}

struct Flight {
    serial: u64,
    attached: bool,
}

pub(crate) struct Ticket {
    serial: u64,
    pub request: AtlasHandoffRequest,
}

#[derive(Default)]
pub(crate) struct Flows {
    scopes: HashMap<HandoffScope, Flow>,
    serial: u64,
}

impl Flow {
    pub fn busy(&self) -> bool {
        self.flight.is_some()
    }
}

impl Flows {
    pub fn flow(&self, scope: &HandoffScope) -> Option<&Flow> {
        self.scopes.get(scope)
    }

    pub fn leave(&mut self, scope: &HandoffScope) -> Option<AtlasHandoffRequest> {
        let flow = self.scopes.get_mut(scope)?;
        if let Some(flight) = &mut flow.flight {
            flight.attached = false;
        }
        flow.review
            .take()
            .and_then(|review| review.id())
            .map(|review_id| discard(scope, review_id))
    }

    pub fn begin(&mut self, scope: HandoffScope, action: HandoffAction) -> Option<Ticket> {
        let flow = self.scopes.entry(scope.clone()).or_default();
        if flow.busy()
            || !match &action {
                HandoffAction::State => flow.review.is_none(),
                HandoffAction::Prepare => {
                    flow.checked && flow.barrier.is_none() && flow.review.is_none()
                }
                HandoffAction::Confirm { confirmation_id } => {
                    flow.barrier.is_none()
                        && matches!(
                &flow.review, Some(Review::Plan(plan)) if plan.confirmation_id.as_ref() == Some(confirmation_id))
                }
                HandoffAction::ReadFinal => {
                    matches!(flow.barrier, Some(Barrier::Pending(_))) && flow.review.is_none()
                }
                HandoffAction::RecordFinal {
                    review_id,
                    untracked_reviewed,
                } => matches!(
                &flow.review, Some(Review::Final(diff)) if diff.review_id.as_ref() == Some(review_id) && (diff.untracked.is_empty() || *untracked_reviewed)),
                HandoffAction::Discard { .. } => false,
            }
        {
            return None;
        }
        flow.review = None;
        flow.notice = None;
        self.serial += 1;
        flow.flight = Some(Flight {
            serial: self.serial,
            attached: true,
        });
        Some(Ticket {
            serial: self.serial,
            request: AtlasHandoffRequest { scope, action },
        })
    }

    /// `None` is a transport/contract failure, not a host rejection.
    pub fn finish(
        &mut self,
        ticket: Ticket,
        response: Option<AtlasHandoffResult>,
    ) -> Option<AtlasHandoffRequest> {
        let AtlasHandoffRequest { scope, action } = ticket.request;
        let flow = self.scopes.get_mut(&scope)?;
        if flow.flight.as_ref()?.serial != ticket.serial {
            return None;
        }
        let attached = flow.flight.take()?.attached;
        let outcome = match response {
            Some(Ok(response)) if response.scope == scope && action.accepts(&response.outcome) => {
                response.outcome
            }
            Some(Err(error)) => {
                flow.notice = Some(Notice::Host(error));
                return None;
            }
            _ => {
                if matches!(
                    action,
                    HandoffAction::Confirm { .. }
                        | HandoffAction::RecordFinal { .. }
                        | HandoffAction::Prepare
                ) {
                    flow.barrier = Some(Barrier::Unknown);
                }
                flow.notice = Some(Notice::Transport);
                return None;
            }
        };
        flow.checked = true;
        let review = match outcome {
            HandoffOutcome::State(pending) => {
                // An empty response alone cannot prove an interrupted copy/record did not happen.
                if let Some(pending) = pending {
                    flow.barrier = Some(Barrier::Pending(pending));
                }
                None
            }
            HandoffOutcome::Prepared(plan) => {
                if let Some(pending) = &plan.pending {
                    flow.barrier = Some(Barrier::Pending(pending.clone()));
                }
                Some(Review::Plan(plan))
            }
            HandoffOutcome::Pending(pending) => {
                flow.barrier = Some(Barrier::Pending(pending));
                None
            }
            HandoffOutcome::Rejected => {
                flow.notice = Some(Notice::Rejected);
                None
            }
            HandoffOutcome::Final(diff) => {
                flow.barrier = Some(Barrier::Pending(PendingHandoff {
                    plan_id: diff.plan_id.clone(),
                    phase: if diff.copied == 0 {
                        HandoffPhase::NoCopy
                    } else {
                        HandoffPhase::ReadBack
                    },
                    copied: diff.copied,
                }));
                Some(Review::Final(diff))
            }
            HandoffOutcome::Recorded(receipt) => {
                flow.barrier = None;
                if flow.receipts.len() == 32 {
                    flow.receipts.remove(0);
                }
                flow.receipts.push(SessionReceipt {
                    id: ticket.serial,
                    evidence: receipt,
                });
                None
            }
            HandoffOutcome::Discarded => None,
        };
        if attached {
            flow.review = review;
            None
        } else {
            review
                .and_then(|review| review.id())
                .map(|review_id| discard(&scope, review_id))
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn receipts(&self) -> impl Iterator<Item = (&HandoffScope, &SessionReceipt)> {
        self.scopes
            .iter()
            .flat_map(|(scope, flow)| flow.receipts.iter().map(move |receipt| (scope, receipt)))
    }
}

fn discard(scope: &HandoffScope, review_id: String) -> AtlasHandoffRequest {
    AtlasHandoffRequest {
        scope: scope.clone(),
        action: HandoffAction::Discard { review_id },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> HandoffScope {
        HandoffScope {
            project_id: "a".into(),
            pair_id: "v".into(),
        }
    }
    fn reply(scope: HandoffScope, outcome: HandoffOutcome) -> Option<AtlasHandoffResult> {
        Some(Ok(AtlasHandoffResponse { scope, outcome }))
    }
    fn prepared() -> HandoffOutcome {
        HandoffOutcome::Prepared(PreparedHandoff {
            confirmation_id: Some("approval".into()),
            pending: None,
            preview: PlanView {
                plan_id: "plan".into(),
                private_root: "Private".into(),
                git_root: "Git".into(),
                branch: None,
                operations: vec![],
                conflicts: vec![],
                deferred: vec![],
            },
        })
    }
    fn ready(flow: &mut Flows) {
        let check = flow.begin(scope(), HandoffAction::State).unwrap();
        flow.finish(check, reply(scope(), HandoffOutcome::State(None)));
    }

    #[test]
    fn leaving_cancels_late_approval_and_never_surfaces_it_on_return() {
        let mut flows = Flows::default();
        ready(&mut flows);
        let ticket = flows.begin(scope(), HandoffAction::Prepare).unwrap();
        assert!(flows.leave(&scope()).is_none());
        let cleanup = flows.finish(ticket, reply(scope(), prepared())).unwrap();
        assert_eq!(
            cleanup.action,
            HandoffAction::Discard {
                review_id: "approval".into()
            }
        );
        assert!(flows.flow(&scope()).unwrap().review.is_none());
    }

    #[test]
    fn completed_copy_and_receipt_survive_navigation_in_the_original_scope() {
        let mut flows = Flows::default();
        ready(&mut flows);
        let ticket = flows.begin(scope(), HandoffAction::Prepare).unwrap();
        flows.finish(ticket, reply(scope(), prepared()));
        let ticket = flows
            .begin(
                scope(),
                HandoffAction::Confirm {
                    confirmation_id: "approval".into(),
                },
            )
            .unwrap();
        flows.leave(&scope());
        let pending = PendingHandoff {
            plan_id: "plan".into(),
            phase: HandoffPhase::ReadBack,
            copied: 2,
        };
        flows.finish(
            ticket,
            reply(scope(), HandoffOutcome::Pending(pending.clone())),
        );
        assert_eq!(
            flows.flow(&scope()).unwrap().barrier,
            Some(Barrier::Pending(pending))
        );
        let ticket = flows.begin(scope(), HandoffAction::ReadFinal).unwrap();
        flows.finish(
            ticket,
            reply(
                scope(),
                HandoffOutcome::Final(FinalHandoff {
                    review_id: Some("final".into()),
                    plan_id: "plan".into(),
                    branch: None,
                    copied: 2,
                    unstaged: vec![],
                    untracked: vec!["u.txt".into()],
                    staged_only: 0,
                    hidden_changes: 0,
                    patch: None,
                    unavailable: None,
                }),
            ),
        );
        let record = |untracked_reviewed| HandoffAction::RecordFinal {
            review_id: "final".into(),
            untracked_reviewed,
        };
        assert!(flows.begin(scope(), record(false)).is_none());
        let ticket = flows.begin(scope(), record(true)).unwrap();
        let id = ticket.serial;
        flows.leave(&scope());
        let receipt = HandoffReceipt {
            plan_id: "plan".into(),
            copied: 2,
            unstaged: 0,
            untracked: 1,
        };
        flows.finish(
            ticket,
            reply(scope(), HandoffOutcome::Recorded(receipt.clone())),
        );
        let flow = flows.flow(&scope()).unwrap();
        assert_eq!(flow.receipts.len(), 1);
        assert_eq!(flow.receipts[0].id, id);
        assert_eq!(flow.receipts[0].evidence, receipt);
        assert!(flow.barrier.is_none());
    }

    #[test]
    fn mismatched_copy_response_blocks_source_only_and_empty_state_cannot_unlock() {
        let mut flows = Flows::default();
        ready(&mut flows);
        let ticket = flows.begin(scope(), HandoffAction::Prepare).unwrap();
        flows.finish(ticket, reply(scope(), prepared()));
        let confirm = HandoffAction::Confirm {
            confirmation_id: "approval".into(),
        };
        let ticket = flows.begin(scope(), confirm.clone()).unwrap();
        assert!(flows.begin(scope(), confirm).is_none());
        flows.leave(&scope());
        let other = HandoffScope {
            project_id: "other".into(),
            ..scope()
        };
        flows.finish(ticket, reply(other.clone(), HandoffOutcome::Rejected));
        assert!(flows.flow(&other).is_none());
        let state = flows.begin(scope(), HandoffAction::State).unwrap();
        flows.finish(state, reply(scope(), HandoffOutcome::State(None)));
        assert_eq!(
            flows.flow(&scope()).unwrap().barrier,
            Some(Barrier::Unknown)
        );
        assert!(flows.begin(scope(), HandoffAction::Prepare).is_none());
    }
}
