//! Site permissions in the browser (ADR 0015): the stored answers, and the prompts waiting for
//! the user. Pure; the dispatcher answers the engine and saves answers.

use std::collections::BTreeMap;

use crate::{
    engine::PermissionRequest,
    models::{PermissionKind, PermissionState, TabId},
    services::permissions::SitePermission,
};

/// A site's requests waiting for the user. Requests a site makes together (camera and
/// microphone for a call) share one prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub tab: TabId,
    pub origin: String,
    /// What the site asks for, in the order it asked.
    pub kinds: Vec<PermissionKind>,
    requests: Vec<(PermissionRequest, PermissionKind)>,
}

impl Prompt {
    /// The engine's requests this prompt answers.
    pub fn requests(&self) -> impl Iterator<Item = PermissionRequest> + '_ {
        self.requests.iter().map(|&(r, _)| r)
    }
}

/// Stored answers by origin, then kind.
pub type Sites = BTreeMap<String, BTreeMap<PermissionKind, PermissionState>>;

#[derive(Debug, Default)]
pub struct Permissions {
    stored: Sites,
    /// Oldest first; a tab shows its oldest.
    prompts: Vec<Prompt>,
}

impl Permissions {
    /// The answers stored in `drift.db` arrived (startup). Answers given before that stay.
    pub fn load(&mut self, rows: Vec<SitePermission>) {
        for row in rows {
            self.stored
                .entry(row.origin)
                .or_default()
                .entry(row.kind)
                .or_insert(row.state);
        }
    }

    pub fn sites(&self) -> &Sites {
        &self.stored
    }

    pub fn site(&self, origin: &str) -> Option<&BTreeMap<PermissionKind, PermissionState>> {
        self.stored.get(origin)
    }

    pub fn stored(&self, origin: &str, kind: PermissionKind) -> Option<PermissionState> {
        self.stored.get(origin)?.get(&kind).copied()
    }

    /// Stores an answer (`None` forgets it); `false` if nothing changed.
    pub fn set(
        &mut self,
        origin: &str,
        kind: PermissionKind,
        state: Option<PermissionState>,
    ) -> bool {
        match state {
            Some(state) => {
                self.stored
                    .entry(origin.to_owned())
                    .or_default()
                    .insert(kind, state)
                    != Some(state)
            }
            None => {
                let Some(site) = self.stored.get_mut(origin) else {
                    return false;
                };
                let removed = site.remove(&kind).is_some();
                if site.is_empty() {
                    self.stored.remove(origin);
                }
                removed
            }
        }
    }

    /// A site asks: its stored answer, or `None` after adding the request to a prompt.
    pub fn ask(
        &mut self,
        tab: TabId,
        origin: String,
        kind: PermissionKind,
        request: PermissionRequest,
    ) -> Option<PermissionState> {
        if let Some(state) = self.stored(&origin, kind) {
            return Some(state);
        }
        match self
            .prompts
            .iter_mut()
            .find(|p| p.tab == tab && p.origin == origin)
        {
            Some(prompt) => {
                if !prompt.kinds.contains(&kind) {
                    prompt.kinds.push(kind);
                }
                prompt.requests.push((request, kind));
            }
            None => self.prompts.push(Prompt {
                tab,
                origin,
                kinds: vec![kind],
                requests: vec![(request, kind)],
            }),
        }
        None
    }

    /// The prompt `tab` shows.
    pub fn prompt(&self, tab: TabId) -> Option<&Prompt> {
        self.prompts.iter().find(|p| p.tab == tab)
    }

    /// Removes the prompt `tab` shows, to answer it.
    pub fn take_prompt(&mut self, tab: TabId) -> Option<Prompt> {
        let i = self.prompts.iter().position(|p| p.tab == tab)?;
        Some(self.prompts.remove(i))
    }

    /// Removes every prompt of `tab` (its page went away); their requests are to be dismissed.
    pub fn take_tab(&mut self, tab: TabId) -> Vec<PermissionRequest> {
        let mut requests = Vec::new();
        self.prompts.retain(|p| {
            if p.tab == tab {
                requests.extend(p.requests());
                false
            } else {
                true
            }
        });
        requests
    }

    /// Forgets all prompts (the engine and its requests are gone).
    pub fn clear_prompts(&mut self) {
        self.prompts.clear();
    }

    /// Requests in prompts that now have a stored answer (the user answered the same site in
    /// another tab, or on the settings page): taken out of their prompts, with the answer.
    /// Prompts left empty go.
    pub fn take_answered(&mut self) -> Vec<(PermissionRequest, PermissionState)> {
        let mut answered = Vec::new();
        let stored = &self.stored;
        for prompt in &mut self.prompts {
            let Some(site) = stored.get(&prompt.origin) else {
                continue;
            };
            prompt
                .requests
                .retain(|&(request, kind)| match site.get(&kind) {
                    Some(&state) => {
                        answered.push((request, state));
                        false
                    }
                    None => true,
                });
            prompt.kinds.retain(|k| !site.contains_key(k));
        }
        self.prompts.retain(|p| !p.requests.is_empty());
        answered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PermissionKind::{Camera, Location, Microphone};
    use PermissionState::{Allow, Block};

    const A: &str = "https://a.test";
    const B: &str = "https://b.test";

    fn ask(p: &mut Permissions, tab: u64, origin: &str, kind: PermissionKind, id: u64) -> bool {
        p.ask(TabId(tab), origin.to_owned(), kind, PermissionRequest(id))
            .is_none()
    }

    #[test]
    fn stored_answers_skip_the_prompt() {
        let mut p = Permissions::default();
        p.load(vec![SitePermission {
            origin: A.into(),
            kind: Camera,
            state: Block,
        }]);
        assert_eq!(
            p.ask(TabId(1), A.into(), Camera, PermissionRequest(1)),
            Some(Block)
        );
        assert_eq!(p.prompt(TabId(1)), None);
    }

    #[test]
    fn requests_of_a_site_share_a_prompt_and_tabs_queue_their_own() {
        let mut p = Permissions::default();
        assert!(ask(&mut p, 1, A, Camera, 1));
        assert!(ask(&mut p, 1, A, Microphone, 2));
        assert!(ask(&mut p, 1, A, Camera, 3));
        assert!(ask(&mut p, 1, B, Location, 4));
        assert!(ask(&mut p, 2, A, Location, 5));
        let first = p.prompt(TabId(1)).unwrap();
        assert_eq!(first.origin, A);
        assert_eq!(first.kinds, vec![Camera, Microphone]);
        assert_eq!(
            first.requests().collect::<Vec<_>>(),
            [1, 2, 3].map(PermissionRequest)
        );
        p.take_prompt(TabId(1));
        assert_eq!(p.prompt(TabId(1)).unwrap().origin, B);
        assert_eq!(p.take_tab(TabId(1)), vec![PermissionRequest(4)]);
        assert_eq!(p.prompt(TabId(1)), None);
        assert_eq!(p.prompt(TabId(2)).unwrap().kinds, vec![Location]);
    }

    #[test]
    fn an_answer_settles_the_same_request_in_other_tabs() {
        let mut p = Permissions::default();
        ask(&mut p, 1, A, Camera, 1);
        ask(&mut p, 2, A, Camera, 2);
        ask(&mut p, 2, A, Microphone, 3);
        ask(&mut p, 3, A, Camera, 4);
        let answered = p.take_prompt(TabId(1)).unwrap();
        assert!(p.set(&answered.origin, Camera, Some(Allow)));
        assert_eq!(
            p.take_answered(),
            vec![(PermissionRequest(2), Allow), (PermissionRequest(4), Allow)]
        );
        assert_eq!(p.prompt(TabId(2)).unwrap().kinds, vec![Microphone]);
        assert_eq!(p.prompt(TabId(3)), None);
    }

    #[test]
    fn set_reports_changes_and_forgets_empty_sites() {
        let mut p = Permissions::default();
        assert!(p.set(A, Camera, Some(Allow)));
        assert!(!p.set(A, Camera, Some(Allow)));
        assert!(p.set(A, Camera, Some(Block)));
        assert!(p.set(A, Camera, None));
        assert!(!p.set(A, Camera, None));
        assert!(p.sites().is_empty());
    }
}
