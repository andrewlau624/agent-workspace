-- /learn tables. `body` is the full serde JSON of the typed struct (types.rs) and is the source of
-- truth; the other columns are copies written by the same upsert, kept for filtering and for other
-- crates that read these tables with SQL (e.g. insight: corrections per session / skill).
CREATE TABLE learn_candidates (     -- the correction queue
  id TEXT PRIMARY KEY,
  state TEXT NOT NULL,              -- CandidateState
  source TEXT NOT NULL,             -- CandidateSource
  session_id TEXT,
  skill TEXT,                       -- skill active when the correction was made
  rule_id TEXT,                     -- existing rule this correction repeats (recurrence despite a rule)
  source_ref TEXT,                  -- external identity (PR comment URL), unique
  created_at TEXT NOT NULL,
  body TEXT NOT NULL
);
CREATE UNIQUE INDEX learn_candidates_ref ON learn_candidates(source_ref) WHERE source_ref IS NOT NULL;
CREATE INDEX learn_candidates_state ON learn_candidates(state, created_at);

CREATE TABLE learn_rules (          -- registry of rules written through approved proposals
  id TEXT PRIMARY KEY,
  state TEXT NOT NULL,              -- RuleState
  target_kind TEXT NOT NULL,        -- TargetKind
  target_path TEXT NOT NULL,
  created_at TEXT NOT NULL,
  body TEXT NOT NULL
);

CREATE TABLE learn_proposals (      -- delta and structural proposals awaiting / after approval
  id TEXT PRIMARY KEY,
  state TEXT NOT NULL,              -- ProposalState
  tier TEXT NOT NULL,               -- Tier
  target_kind TEXT NOT NULL,
  target_path TEXT NOT NULL,
  inbox_item_id TEXT,
  created_at TEXT NOT NULL,
  body TEXT NOT NULL
);
CREATE INDEX learn_proposals_state ON learn_proposals(state, created_at);
