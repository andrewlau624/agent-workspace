//! What each model costs and how fast it writes, measured from the turns every harness reports
//! (`UsageEvent::models`), with the list prices a provider publishes for models never used.
use super::store;
use super::types::{ListPrice, Measured, ModelFacts, ModelRef, ModelTurn};
use anyhow::Result;
use cockpit_core::types::Harness;
use cockpit_core::Db;
use std::collections::HashMap;

pub struct ModelFactsService<'a> {
    db: &'a Db,
}

impl<'a> ModelFactsService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Records one model's share of a finished turn. A share with no tokens at all, counted or timed
    /// (the model was not used this turn), is not a turn of that model.
    pub fn record(&self, session_id: &str, harness: Harness, turn: &ModelTurn) -> Result<()> {
        if turn.input_tokens + turn.output_tokens + turn.cache_read_tokens + turn.cache_write_tokens + turn.timed_output_tokens == 0 || turn.model.is_empty() {
            return Ok(());
        }
        store::insert_turn(self.db, session_id, harness, turn)
    }

    /// Keeps a harness's published list prices (replacing the ones it published before).
    pub fn set_list_prices(&self, harness: Harness, prices: &[(String, ListPrice)]) -> Result<()> {
        store::set_prices(self.db, harness, prices)
    }

    /// OpenCode's models (`providerID/modelID`), keeping the list prices its metadata publishes.
    pub async fn opencode_models(&self) -> Result<Vec<String>> {
        let models = crate::opencode::client::list_models().await?;
        let prices: Vec<(String, ListPrice)> = models.iter().filter_map(|m| Some((m.reference.clone(), m.price?))).collect();
        self.set_list_prices(Harness::Opencode, &prices)?;
        Ok(models.into_iter().map(|m| m.reference).collect())
    }

    /// Keeps the model ids a harness resolves its names to (Claude Code's `ModelInfo::resolved_model`),
    /// so a profile pinned to `sonnet` finds the facts measured under the id it runs as.
    pub fn record_aliases(&self, harness: Harness, aliases: &[(String, String)]) -> Result<()> {
        store::set_aliases(self.db, harness, aliases)
    }

    /// The names Claude Code accepts as a model (`sonnet`, ...), as last listed by `AgentService::models`; empty until it has been listed.
    pub fn claude_models(&self) -> Result<Vec<String>> {
        let mut names: Vec<String> = store::aliases(self.db)?.into_iter().filter(|(h, _, _)| *h == Harness::ClaudeCode).map(|(_, alias, _)| alias).collect();
        names.sort();
        Ok(names)
    }

    /// Every model that was used or has a list price, cheapest measured first, then cheapest listed,
    /// then the rest by name.
    pub fn all(&self) -> Result<Vec<ModelFacts>> {
        let mut by: HashMap<(Harness, String), ModelFacts> = HashMap::new();
        for t in store::turn_totals(self.db)? {
            let key = (t.harness, t.model.clone());
            let measured = Measured {
                turns: t.turns,
                output_tokens: t.output_tokens,
                usd_per_m_output: t.cost_usd.filter(|_| t.costed_output_tokens > 0).map(|c| c / t.costed_output_tokens as f64 * 1_000_000.0),
                tokens_per_second: (t.generation_ms > 0).then(|| t.timed_output_tokens as f64 * 1000.0 / t.generation_ms as f64),
                last_used: t.last_used,
            };
            by.insert(key, ModelFacts { harness: t.harness, model: t.model, measured: Some(measured), list_price: None });
        }
        for (harness, model, price) in store::prices(self.db)? {
            by.entry((harness, model.clone())).or_insert_with(|| ModelFacts::unknown(&ModelRef { harness, model })).list_price = Some(price);
        }
        let mut all: Vec<ModelFacts> = by.into_values().collect();
        all.sort_by(cheapest_first);
        Ok(all)
    }

    /// What is known about one model; a name the harness resolves (an alias) reads as the model it resolves to.
    pub fn facts(&self, model: &ModelRef) -> Result<ModelFacts> {
        Ok(self.lookup()?.get(model))
    }

    /// Every model's facts at once, for a caller that asks about many models.
    pub fn lookup(&self) -> Result<FactsLookup> {
        let aliases = store::aliases(self.db)?.into_iter().map(|(h, alias, model)| ((h, alias), model)).collect();
        let facts = self.all()?.into_iter().map(|f| ((f.harness, f.model.clone()), f)).collect();
        Ok(FactsLookup { facts, aliases })
    }
}

/// `ModelFactsService::all` and the harnesses' aliases, read once.
pub struct FactsLookup {
    facts: HashMap<(Harness, String), ModelFacts>,
    aliases: HashMap<(Harness, String), String>,
}

impl FactsLookup {
    pub fn get(&self, model: &ModelRef) -> ModelFacts {
        let key = (model.harness, model.model.clone());
        let resolved = self.aliases.get(&key).map(|m| (model.harness, m.clone()));
        match self.facts.get(&key).or_else(|| resolved.as_ref().and_then(|r| self.facts.get(r))) {
            Some(found) => ModelFacts { model: model.model.clone(), ..found.clone() },
            None => ModelFacts::unknown(model),
        }
    }
}

/// Measured cost first (cheapest first), then list output price, then unknown; ties by harness and name.
pub fn cheapest_first(a: &ModelFacts, b: &ModelFacts) -> std::cmp::Ordering {
    let rank = |f: &ModelFacts| match (f.measured.as_ref().and_then(|m| m.usd_per_m_output), f.list_price) {
        (Some(paid), _) => (0, paid),
        (None, Some(list)) => (1, list.output_per_m),
        (None, None) => (2, 0.0),
    };
    let (ra, rb) = (rank(a), rank(b));
    ra.0.cmp(&rb.0).then(ra.1.total_cmp(&rb.1)).then_with(|| (a.harness.to_string(), &a.model).cmp(&(b.harness.to_string(), &b.model)))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        db.migrate(crate::NAMESPACE, crate::MIGRATIONS).unwrap();
        (dir, db)
    }

    #[test]
    fn listing_the_same_aliases_and_prices_again_writes_nothing() {
        let (_dir, db) = db();
        let svc = ModelFactsService::new(&db);
        let prices = [("opencode-go/kimi-k3".to_string(), ListPrice { input_per_m: 0.5, output_per_m: 2.0 })];
        let aliases = [("sonnet".to_string(), "claude-sonnet-5".to_string())];
        svc.set_list_prices(Harness::Opencode, &prices).unwrap();
        svc.record_aliases(Harness::ClaudeCode, &aliases).unwrap();
        let before = cockpit_core::changes::versions(&db.conn().unwrap()).unwrap();
        svc.set_list_prices(Harness::Opencode, &prices).unwrap();
        svc.record_aliases(Harness::ClaudeCode, &aliases).unwrap();
        assert_eq!(cockpit_core::changes::changed(&before, &cockpit_core::changes::versions(&db.conn().unwrap()).unwrap()), Vec::<String>::new());
        svc.record_aliases(Harness::ClaudeCode, &[("sonnet".into(), "claude-sonnet-6".into())]).unwrap();
        assert_eq!(svc.claude_models().unwrap(), ["sonnet"]);
        assert_eq!(store::aliases(&db).unwrap()[0].2, "claude-sonnet-6", "a changed resolution is still stored");
    }

    fn turn(model: &str, output: u64, cost: Option<f64>, timed: u64, ms: Option<u64>) -> ModelTurn {
        ModelTurn { model: model.into(), input_tokens: 1000, output_tokens: output, cost_usd: cost, timed_output_tokens: timed, generation_ms: ms, ..Default::default() }
    }

    #[test]
    fn facts_add_up_the_recorded_turns_and_unknown_stays_unknown() {
        let (_dir, db) = db();
        let svc = ModelFactsService::new(&db);
        let opus = || ModelRef { harness: Harness::ClaudeCode, model: "claude-opus-5".into() };
        let deepseek = || ModelRef { harness: Harness::Opencode, model: "opencode-go/deepseek-v4.1".into() };
        assert_eq!(svc.facts(&opus()).unwrap(), ModelFacts::unknown(&opus()));
        assert_eq!(svc.facts(&opus()).unwrap().summary(), "not measured yet");

        // Two Opus turns: $0.30 for 10k output tokens written in 100 s, $0.10 for 10k output tokens of which 5k were timed over 100 s.
        svc.record("s1", Harness::ClaudeCode, &turn("claude-opus-5", 10_000, Some(0.30), 10_000, Some(100_000))).unwrap();
        svc.record("s1", Harness::ClaudeCode, &turn("claude-opus-5", 10_000, Some(0.10), 5_000, Some(100_000))).unwrap();
        // A model that wrote nothing this turn is not a turn of it.
        svc.record("s1", Harness::ClaudeCode, &ModelTurn { model: "claude-haiku-5".into(), ..Default::default() }).unwrap();
        // OpenCode: cost reported, generation not timed.
        svc.record("s2", Harness::Opencode, &turn("opencode-go/deepseek-v4.1", 4_000, Some(0.004), 0, None)).unwrap();

        let m = svc.facts(&opus()).unwrap().measured.unwrap();
        assert_eq!((m.turns, m.output_tokens), (2, 20_000));
        assert!((m.usd_per_m_output.unwrap() - 20.0).abs() < 1e-9, "$0.40 / 20k output tokens = $20 per M");
        assert!((m.tokens_per_second.unwrap() - 75.0).abs() < 1e-9, "15k timed tokens over 200 s");
        let ds = svc.facts(&deepseek()).unwrap();
        assert_eq!((ds.speed(), ds.cost_per_m_output().map(|c| c.round())), (None, Some(1.0)));
        assert_eq!(ds.summary(), "$1.00 per M output tokens all-in (measured over 1 turn)");

        // A list price fills in for a model never used; a measured cost ranks before any list price.
        svc.set_list_prices(Harness::Opencode, &[("opencode-go/kimi-k3".into(), ListPrice { input_per_m: 0.5, output_per_m: 2.0 }), ("opencode-go/deepseek-v4.1".into(), ListPrice { input_per_m: 0.3, output_per_m: 1.2 })]).unwrap();
        let order: Vec<String> = svc.all().unwrap().into_iter().map(|f| f.model).collect();
        assert_eq!(order, ["opencode-go/deepseek-v4.1", "claude-opus-5", "opencode-go/kimi-k3"]);
        let kimi = svc.facts(&ModelRef { harness: Harness::Opencode, model: "opencode-go/kimi-k3".into() }).unwrap();
        assert_eq!(kimi.summary(), "list price $0.50 in / $2.00 out per M tokens; speed not measured yet");

        // A name the harness resolves reads as the model it resolves to.
        svc.record_aliases(Harness::ClaudeCode, &[("opus".into(), "claude-opus-5".into())]).unwrap();
        let by_alias = svc.facts(&ModelRef { harness: Harness::ClaudeCode, model: "opus".into() }).unwrap();
        assert_eq!((by_alias.model.as_str(), by_alias.measured.map(|m| m.turns)), ("opus", Some(2)));
    }
}
