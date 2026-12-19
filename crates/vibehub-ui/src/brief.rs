//! Local-only suggestions. Neither proposing nor adopting can issue a host request.
use vibehub_protocol::HandoffScope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Brief {
    Handoff,
    ExcludeScratch,
}

impl Brief {
    pub fn from_prompt(text: &str) -> Option<Self> {
        let prompt = text.split_whitespace().collect::<Vec<_>>().join(" ");
        match prompt.to_ascii_lowercase().as_str() {
            "prepare a handoff" | "prepare handoff" | "handoff" => Some(Self::Handoff),
            "exclude scratch/" | "keep scratch/ private" => Some(Self::ExcludeScratch),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct BriefSession {
    suggestion: Option<(HandoffScope, Brief)>,
    draft: Option<(HandoffScope, Brief)>,
}

impl BriefSession {
    pub fn suggest(&mut self, scope: HandoffScope, brief: Brief) {
        self.suggestion = Some((scope, brief));
    }

    pub fn suggestion(&self, scope: &HandoffScope) -> Option<Brief> {
        self.suggestion
            .as_ref()
            .filter(|(target, _)| target == scope)
            .map(|(_, brief)| *brief)
    }

    pub fn draft(&self, scope: &HandoffScope) -> Option<Brief> {
        self.draft
            .as_ref()
            .filter(|(target, _)| target == scope)
            .map(|(_, brief)| *brief)
    }

    pub fn adopt(&mut self, scope: &HandoffScope) {
        if self.suggestion(scope).is_some() && self.draft.is_none() {
            self.draft = self.suggestion.take();
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_explicit_matching_prompt_offers_a_brief() {
        assert_eq!(
            Brief::from_prompt(" Prepare   a HANDOFF "),
            Some(Brief::Handoff)
        );
        assert_eq!(Brief::from_prompt("don't prepare a handoff"), None);
        assert_eq!(Brief::from_prompt("handoff && run git push"), None);
    }

    #[test]
    fn a_suggestion_is_not_a_draft_and_both_are_scope_bound() {
        let scope = HandoffScope {
            project_id: "project".into(),
            pair_id: "pair".into(),
        };
        let other = HandoffScope {
            pair_id: "other".into(),
            ..scope.clone()
        };
        let mut state = BriefSession::default();
        state.suggest(scope.clone(), Brief::Handoff);
        assert_eq!(state.draft(&scope), None);
        state.adopt(&other);
        assert_eq!(state.draft(&other), None);
        state.adopt(&scope);
        assert_eq!(state.draft(&scope), Some(Brief::Handoff));
        assert_eq!(state.suggestion(&scope), None);
        state.clear();
        assert_eq!(state.draft(&scope), None);
    }
}
