use super::{tied, Candidate, CHOICE_LIMIT};

// A hidden suggestion may still be reachable by cycling. A missing rank is not.
#[derive(Clone, Copy)]
pub(super) struct Outcome {
    pub(super) shown: bool,
    pub(super) rank: Option<usize>,
}

impl Outcome {
    pub(super) fn new(items: &[Candidate], expected: &str) -> Self {
        Self {
            shown: !items.is_empty() && !tied(items),
            rank: items.iter().take(CHOICE_LIMIT).position(|c| c.line == expected),
        }
    }

    pub(super) fn at(rank: usize) -> Self {
        Self { shown: true, rank: Some(rank) }
    }

    pub(super) fn correct(self) -> bool {
        self.shown && self.rank == Some(0)
    }

    // Moving one candidate to the front preserves the order of the others.
    pub(super) fn promote(mut self, index: usize) -> Self {
        self.rank = self.rank.map(|rank| match rank.cmp(&index) {
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Less => rank + 1,
            std::cmp::Ordering::Greater => rank,
        });
        self
    }

    pub(super) fn saved_keys(self, remaining: usize) -> usize {
        let Some(rank) = self.rank else { return 0 };
        let cycles = rank + usize::from(!self.shown);
        remaining.saturating_sub(1 + 2 * cycles)
    }
}

#[test]
fn savings_charge_reveal_and_cycles_only_for_reachable_choices() {
    let hidden = Outcome { shown: false, rank: Some(0) };
    assert!(!hidden.correct());
    assert_eq!(hidden.saved_keys(7), 4);
    assert_eq!(Outcome::at(1).promote(1).saved_keys(7), 6);
    assert_eq!(Outcome::at(0).promote(1).saved_keys(7), 4);
    assert_eq!(Outcome::at(2).promote(1).saved_keys(7), 2);
    assert_eq!(Outcome::at(1).saved_keys(2), 0);
    assert_eq!(Outcome::new(&[], "missing").saved_keys(7), 0);
}
