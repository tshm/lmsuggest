use super::*;

pub(in crate::daemon) const BASE_ID: &str = "history-pair-v2";

// Categorical policy over the same two choices, with frozen reference logits
// [1, 0] in their original order. Learn global and contextual logit offsets.
#[derive(Default)]
pub(in crate::daemon) struct Dpo(HashMap<Key, f64>);

impl Dpo {
    fn features(context: &Key, suffix: &Key) -> [Key; 2] {
        [*suffix, Sha256::new().chain_update(context).chain_update(suffix).finalize().into()]
    }

    fn offset(&self, features: &[Key; 2]) -> f64 {
        features.iter().filter_map(|f| self.0.get(f)).sum()
    }

    pub(super) fn fit(&mut self, pair: &Pair) {
        let winner = Self::features(&pair.context, &pair.options[pair.winner]);
        let loser = Self::features(&pair.context, &pair.options[1-pair.winner]);
        // -log sigmoid(beta * (policy log odds - reference log odds)), beta=1.
        // Both normalizers and the frozen reference logits cancel in this gradient.
        let margin = self.offset(&winner) - self.offset(&loser);
        let step = 0.5 / (1. + margin.exp());
        for f in winner { *self.0.entry(f).or_default() += step; }
        for f in loser { *self.0.entry(f).or_default() -= step; }
    }

    pub(super) fn pick(&self, context: &Key, pair: &[Key; 2]) -> usize {
        let score = |y| self.offset(&Self::features(context, y));
        usize::from(score(&pair[1]) > 1. + score(&pair[0]))
    }

    pub(in crate::daemon) fn live(&self, root: &str, prefix: &str, choices: &[Candidate]) -> Option<usize> {
        let [a, b] = choices else { return None };
        let (context, options) = features(root, prefix, &a.line, &b.line);
        Some(self.pick(&context, &options))
    }

    pub(super) fn encode(&self) -> Result<String> {
        Ok(serde_json::to_string(&self.0.iter().collect::<Vec<_>>())?)
    }

    pub(in crate::daemon) fn load(blob: &str) -> Result<Self> {
        let entries: Vec<(Key, f64)> = serde_json::from_str(blob)?;
        if entries.is_empty() { return Err("empty DPO policy".into()); }
        Ok(Self(entries.into_iter().collect()))
    }
}
