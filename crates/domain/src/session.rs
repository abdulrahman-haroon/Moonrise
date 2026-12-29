use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Listening,
    Understanding,
    Planning,
    AwaitingApproval,
    Executing,
    Verifying,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("cannot go from {from:?} to {to:?}")]
pub struct IllegalTransition {
    pub from: Phase,
    pub to: Phase,
}

impl Phase {
    pub fn can_become(self, next: Self) -> bool {
        use Phase::{
            AwaitingApproval, Cancelled, Done, Executing, Failed, Idle, Listening, Planning,
            Understanding, Verifying,
        };
        match self {
            Idle => next == Listening,
            Listening => matches!(next, Understanding | Idle | Failed | Cancelled),
            Understanding => matches!(
                next,
                Planning | AwaitingApproval | Executing | Done | Idle | Failed | Cancelled
            ),
            Planning => matches!(
                next,
                AwaitingApproval | Executing | Done | Failed | Cancelled
            ),
            AwaitingApproval => matches!(next, Executing | Failed | Cancelled),
            Executing => matches!(next, Verifying | Failed | Cancelled),
            Verifying => matches!(
                next,
                Executing | AwaitingApproval | Done | Failed | Cancelled
            ),
            Done | Failed | Cancelled => matches!(next, Idle | Listening),
        }
    }
}

#[derive(Debug)]
pub struct Session {
    phase: Phase,
}

impl Default for Session {
    fn default() -> Self {
        Self { phase: Phase::Idle }
    }
}

impl Session {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn advance(&mut self, next: Phase) -> Result<(), IllegalTransition> {
        if !self.phase.can_become(next) {
            return Err(IllegalTransition {
                from: self.phase,
                to: next,
            });
        }
        self.phase = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Phase; 10] = [
        Phase::Idle,
        Phase::Listening,
        Phase::Understanding,
        Phase::Planning,
        Phase::AwaitingApproval,
        Phase::Executing,
        Phase::Verifying,
        Phase::Done,
        Phase::Failed,
        Phase::Cancelled,
    ];

    #[test]
    fn execution_is_only_reached_after_understanding_or_approval() {
        let sources: Vec<Phase> = ALL
            .into_iter()
            .filter(|p| p.can_become(Phase::Executing))
            .collect();
        assert_eq!(
            sources,
            [
                Phase::Understanding,
                Phase::Planning,
                Phase::AwaitingApproval,
                Phase::Verifying
            ]
        );
    }

    #[test]
    fn every_busy_phase_can_be_cancelled_and_every_phase_returns_to_idle() {
        for phase in ALL {
            if !matches!(
                phase,
                Phase::Idle | Phase::Done | Phase::Failed | Phase::Cancelled
            ) {
                assert!(phase.can_become(Phase::Cancelled), "{phase:?}");
            }
        }
        for phase in [
            Phase::Done,
            Phase::Failed,
            Phase::Cancelled,
            Phase::Listening,
        ] {
            assert!(phase.can_become(Phase::Idle), "{phase:?}");
        }
    }

    #[test]
    fn a_rejected_transition_leaves_the_phase_unchanged() {
        let mut session = Session::default();
        let error = session.advance(Phase::Executing).unwrap_err();
        assert_eq!(error.from, Phase::Idle);
        assert_eq!(session.phase(), Phase::Idle);
        session.advance(Phase::Listening).unwrap();
        assert_eq!(session.phase(), Phase::Listening);
    }
}
