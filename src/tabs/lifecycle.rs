//! The tab lifecycle state machine (ARCHITECTURE.md §8.2, ADR 0004). Pure: given a state and a
//! trigger it returns the next state and the engine actions to perform, or an error for a
//! transition that must never happen (e.g. suspending the tab the user is looking at).

/// Where a tab is in its life. A tab record exists in every state; only some have a live view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifecycle {
    /// No view yet: a tab opened in the background or restored from the session.
    NotCreated,
    /// `create_view` was called; waiting for the engine.
    Creating,
    /// The tab the user is looking at; its view is visible.
    Active,
    /// Hidden and running. `reduced`: the engine was asked to use less memory (tier 1).
    Background { reduced: bool },
    /// Hidden and suspended (tier 2): timers and scripts paused, page state kept; resumes in ms.
    Sleeping,
    /// The view was closed to free memory (tier 3); the tab reloads its URL when activated.
    Discarded,
}

impl Lifecycle {
    /// Whether the engine holds a view for the tab.
    pub fn has_view(self) -> bool {
        matches!(
            self,
            Self::Active | Self::Background { .. } | Self::Sleeping
        )
    }

    /// Whether the tab is asleep or discarded (shown dimmed, counted in "N sleeping").
    pub fn is_resting(self) -> bool {
        matches!(self, Self::Sleeping | Self::Discarded)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// The user switched to the tab.
    Activate,
    /// The user switched away from it.
    Deactivate,
    /// The engine created the tab's view; `active`: the tab is the active one by now.
    ViewReady {
        active: bool,
    },
    ViewFailed,
    /// Policy tier 1: use less memory while hidden.
    ReduceMemory,
    /// Policy tier 2 (or the user's "Put tab to sleep").
    Suspend,
    /// The engine reported that suspending did not happen.
    SuspendFailed,
    /// Policy tier 3: close the view.
    Discard,
    /// The engine's processes died; every view is gone.
    EngineLost,
}

/// What the engine has to do for a transition, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineAction {
    CreateView,
    /// Resize to the page area and make visible.
    Show,
    Hide,
    /// Memory target: `true` = low (tier 1), `false` = normal.
    SetLowMemory(bool),
    TrySuspend,
    Resume,
    CloseView,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid tab transition: {trigger:?} in {from:?}")]
pub struct InvalidTransition {
    pub from: Lifecycle,
    pub trigger: Trigger,
}

pub type Transition = (Lifecycle, Vec<EngineAction>);

pub fn transition(from: Lifecycle, trigger: Trigger) -> Result<Transition, InvalidTransition> {
    use EngineAction as A;
    use Lifecycle as L;
    use Trigger as T;
    let next = match (from, trigger) {
        // Getting a view.
        (L::NotCreated | L::Discarded, T::Activate) => (L::Creating, vec![A::CreateView]),
        (L::Creating, T::Activate | T::Deactivate) => (L::Creating, vec![]),
        (L::Creating, T::ViewReady { active: true }) => (L::Active, vec![A::Show]),
        // Views are created hidden.
        (L::Creating, T::ViewReady { active: false }) => (L::Background { reduced: false }, vec![]),
        (L::Creating, T::ViewFailed) => (L::NotCreated, vec![]),

        // Switching tabs.
        (L::Active, T::Activate) => (L::Active, vec![]),
        (L::Active, T::Deactivate) => (L::Background { reduced: false }, vec![A::Hide]),
        (L::Background { reduced: false }, T::Activate) => (L::Active, vec![A::Show]),
        (L::Background { reduced: true }, T::Activate) => {
            (L::Active, vec![A::SetLowMemory(false), A::Show])
        }
        (L::Sleeping, T::Activate) => (L::Active, vec![A::Resume, A::SetLowMemory(false), A::Show]),

        // Policy tiers. Repeating a tier is a no-op: the policy re-proposes it every tick.
        (L::Background { reduced: false }, T::ReduceMemory) => {
            (L::Background { reduced: true }, vec![A::SetLowMemory(true)])
        }
        (L::Background { .. }, T::Suspend) => (L::Sleeping, vec![A::TrySuspend]),
        (L::Sleeping, T::SuspendFailed) => (L::Background { reduced: false }, vec![]),
        (L::Background { .. } | L::Sleeping, T::Discard) => (L::Discarded, vec![A::CloseView]),

        // Already there, or nothing to act on.
        (L::Background { reduced: true }, T::ReduceMemory)
        | (L::Sleeping, T::ReduceMemory | T::Suspend)
        | (L::Background { .. } | L::Sleeping | L::NotCreated | L::Discarded, T::Deactivate)
        | (L::Background { .. }, T::SuspendFailed)
        | (L::NotCreated | L::Discarded | L::Creating, T::ReduceMemory | T::Suspend | T::Discard)
        | (L::Discarded, T::SuspendFailed) => (from, vec![]),

        // The engine died: no view anywhere. A discarded tab stays discarded.
        (L::Discarded, T::EngineLost) => (L::Discarded, vec![]),
        (_, T::EngineLost) => (L::NotCreated, vec![]),

        // Never: suspending or discarding the visible tab, events for views that don't exist.
        (L::Active, T::ReduceMemory | T::Suspend | T::Discard | T::SuspendFailed)
        | (L::Active | L::Background { .. } | L::Sleeping, T::ViewReady { .. } | T::ViewFailed)
        | (L::NotCreated | L::Discarded, T::ViewReady { .. } | T::ViewFailed)
        | (L::NotCreated | L::Creating, T::SuspendFailed) => {
            return Err(InvalidTransition { from, trigger });
        }
    };
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::{EngineAction as A, Lifecycle as L, Trigger as T, *};

    const STATES: [Lifecycle; 7] = [
        L::NotCreated,
        L::Creating,
        L::Active,
        L::Background { reduced: false },
        L::Background { reduced: true },
        L::Sleeping,
        L::Discarded,
    ];
    const TRIGGERS: [Trigger; 10] = [
        T::Activate,
        T::Deactivate,
        T::ViewReady { active: true },
        T::ViewReady { active: false },
        T::ViewFailed,
        T::ReduceMemory,
        T::Suspend,
        T::SuspendFailed,
        T::Discard,
        T::EngineLost,
    ];

    fn ok(from: Lifecycle, trigger: Trigger) -> Transition {
        transition(from, trigger).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn opening_a_tab() {
        assert_eq!(
            ok(L::NotCreated, T::Activate),
            (L::Creating, vec![A::CreateView])
        );
        assert_eq!(
            ok(L::Creating, T::ViewReady { active: true }),
            (L::Active, vec![A::Show])
        );
        assert_eq!(
            ok(L::Creating, T::ViewReady { active: false }),
            (L::Background { reduced: false }, vec![])
        );
        assert_eq!(ok(L::Creating, T::ViewFailed), (L::NotCreated, vec![]));
    }

    #[test]
    fn switching_away_and_back() {
        assert_eq!(
            ok(L::Active, T::Deactivate),
            (L::Background { reduced: false }, vec![A::Hide])
        );
        assert_eq!(
            ok(L::Background { reduced: false }, T::Activate),
            (L::Active, vec![A::Show])
        );
        assert_eq!(
            ok(L::Background { reduced: true }, T::Activate),
            (L::Active, vec![A::SetLowMemory(false), A::Show])
        );
    }

    #[test]
    fn policy_tiers_in_order() {
        let (reduced, actions) = ok(L::Background { reduced: false }, T::ReduceMemory);
        assert_eq!(
            (reduced, actions),
            (L::Background { reduced: true }, vec![A::SetLowMemory(true)])
        );
        assert_eq!(ok(reduced, T::Suspend), (L::Sleeping, vec![A::TrySuspend]));
        assert_eq!(
            ok(L::Sleeping, T::Discard),
            (L::Discarded, vec![A::CloseView])
        );
        // A background tab can be discarded without sleeping first.
        assert_eq!(
            ok(L::Background { reduced: false }, T::Discard),
            (L::Discarded, vec![A::CloseView])
        );
    }

    #[test]
    fn waking_up() {
        assert_eq!(
            ok(L::Sleeping, T::Activate),
            (L::Active, vec![A::Resume, A::SetLowMemory(false), A::Show])
        );
        // A discarded tab gets a new view and reloads.
        assert_eq!(
            ok(L::Discarded, T::Activate),
            (L::Creating, vec![A::CreateView])
        );
        assert_eq!(
            ok(L::Sleeping, T::SuspendFailed),
            (L::Background { reduced: false }, vec![])
        );
    }

    #[test]
    fn the_active_tab_is_never_reduced_suspended_or_discarded() {
        for trigger in [T::ReduceMemory, T::Suspend, T::Discard, T::SuspendFailed] {
            assert_eq!(
                transition(L::Active, trigger),
                Err(InvalidTransition {
                    from: L::Active,
                    trigger
                })
            );
        }
    }

    #[test]
    fn repeated_policy_decisions_are_no_ops() {
        for (state, trigger) in [
            (L::Background { reduced: true }, T::ReduceMemory),
            (L::Sleeping, T::Suspend),
            (L::Sleeping, T::ReduceMemory),
            (L::Discarded, T::Discard),
            (L::NotCreated, T::Suspend),
            (L::Creating, T::Discard),
        ] {
            assert_eq!(ok(state, trigger), (state, vec![]), "{state:?} {trigger:?}");
        }
    }

    #[test]
    fn engine_loss_drops_every_view() {
        for state in STATES {
            let (next, actions) = ok(state, T::EngineLost);
            assert!(actions.is_empty());
            let expected = if state == L::Discarded {
                L::Discarded
            } else {
                L::NotCreated
            };
            assert_eq!(next, expected, "{state:?}");
        }
    }

    #[test]
    fn view_events_without_a_pending_view_are_invalid() {
        for state in STATES.into_iter().filter(|s| *s != L::Creating) {
            for trigger in [T::ViewReady { active: true }, T::ViewFailed] {
                assert!(transition(state, trigger).is_err(), "{state:?} {trigger:?}");
            }
        }
    }

    /// Every (state, trigger) pair is decided, and the result is consistent: actions only for
    /// states that can perform them.
    #[test]
    fn every_pair_is_covered_and_consistent() {
        let mut valid = 0;
        for state in STATES {
            for trigger in TRIGGERS {
                let Ok((next, actions)) = transition(state, trigger) else {
                    continue;
                };
                valid += 1;
                for action in &actions {
                    match action {
                        A::CreateView => assert!(!state.has_view()),
                        A::Show => assert_eq!(next, L::Active),
                        A::Hide | A::TrySuspend | A::CloseView => assert!(state.has_view()),
                        A::SetLowMemory(_) | A::Resume => assert!(state.has_view()),
                    }
                }
                if next == L::Active {
                    assert!(matches!(
                        trigger,
                        T::Activate | T::ViewReady { active: true }
                    ));
                }
            }
        }
        // 7 states × 10 triggers. Invalid: Active × 7 (4 policy + 3 view events); each other
        // state with a view or none × 3 view events (×4, +1 SuspendFailed for NotCreated);
        // Creating × SuspendFailed.
        assert_eq!(valid, 70 - 24);
    }

    #[test]
    fn view_and_resting_predicates() {
        assert!(L::Active.has_view() && L::Sleeping.has_view());
        assert!(!L::Creating.has_view() && !L::Discarded.has_view());
        assert!(L::Sleeping.is_resting() && L::Discarded.is_resting());
        assert!(!L::Background { reduced: true }.is_resting());
    }
}
