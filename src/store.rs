pub mod stats;
mod learning;

use crate::{sensitive, Candidate, Event};
use rusqlite::{params, Connection, OptionalExtension, Result};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader};
use std::path::Path;

pub struct Store(Connection);

pub enum Preference {
    Typed,
    Comparison {
        context: [u8; 32],
        options: [[u8; 32]; 2],
        winner: usize,
        remaining: usize,
        edited: bool,
        preprocess_us: u64,
        scores: [f64; 2],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Context, History, Project, Transition, Model, Transfer, Column, Personal, Lookahead, Selected,
}

impl Source {
    pub fn id(self) -> &'static str {
        match self {
            Self::Context => "context",
            Self::History => "history",
            Self::Project => "project",
            Self::Transition => "transition",
            Self::Model => "model",
            Self::Lookahead => "lookahead",
            Self::Selected => "selected",
            Self::Transfer => "transfer",
            Self::Column => "column",
            Self::Personal => "personal",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        [Self::Context, Self::History, Self::Project, Self::Transition, Self::Model,
         Self::Transfer, Self::Column, Self::Personal, Self::Lookahead, Self::Selected].into_iter().find(|s| s.id() == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retrieval { Unused, Structure, Embedding, Both, Fallback }

impl Retrieval {
    pub fn id(self) -> &'static str {
        match self {
            Self::Unused => "unused",
            Self::Structure => "structure",
            Self::Embedding => "embedding",
            Self::Both => "both",
            Self::Fallback => "fallback",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        [Self::Unused, Self::Structure, Self::Embedding, Self::Both, Self::Fallback]
            .into_iter().find(|method| method.id() == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection { Picked, Abstained }

// Keep rank evidence separate from command text so it can outlive the request.
#[derive(Clone, Debug)]
pub struct Rank {
    pub source: Source,
    pub selection: Option<Selection>,
    pub adapter: Option<i64>,
    pub retrieval: Retrieval,
    pub reason: String,
    pub score: f64,
    history: Option<History>,
    feedback: Feedback,
}

const MONTH: u64 = 30 * 86400;

#[derive(Clone, Debug, Default)]
struct Feedback {
    weight: i32,
    months: u64,
}

impl Feedback {
    fn effective(&self) -> i32 {
        self.weight / (1 << self.months.min(3))
    }
    fn points(&self) -> i32 { self.effective() * 6 }
}

#[derive(Clone, Debug, Default)]
struct History {
    frequency: f64,
    transitions: usize,
    transition_points: i32,
    transition_months: u64,
    local: bool,
    succeeded: bool,
}

impl History {
    fn points(&self) -> [f64; 4] {
        [
            (self.frequency.ln_1p() * 8.).min(18.),
            if self.local { 12. } else { 0. },
            self.transition_points.into(),
            if self.succeeded { 0. } else { -20. },
        ]
    }
}

impl Rank {
    pub fn selection_label(&self) -> &'static str {
        match self.selection {
            Some(Selection::Picked) => " · model selection",
            Some(Selection::Abstained) => " · model abstained",
            None => "",
        }
    }

    pub fn new(reason: String, score: f64) -> Self {
        Self {
            source: Source::Context,
            selection: None,
            adapter: None,
            retrieval: Retrieval::Unused,
            reason,
            score,
            history: None,
            feedback: Feedback::default(),
        }
    }

    fn history(history: History) -> Self {
        let (source, reason) = if history.transition_points > 0 {
            (Source::Transition, "project transition")
        } else if history.local {
            (Source::Project, "project history")
        } else {
            (Source::History, "history")
        };
        let score = history
            .points()
            .into_iter()
            .fold(30., |sum, points| sum + points);
        Self {
            source,
            reason: reason.into(),
            score,
            selection: None,
            adapter: None,
            retrieval: Retrieval::Unused,
            history: Some(history),
            feedback: Feedback::default(),
        }
    }
}

impl std::fmt::Display for Rank {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let source = if self.reason.contains(" · same project · ") {
            "same project context"
        } else {
            &self.reason
        };
        write!(f, "{source}{}: score={:.3}", self.selection_label(), self.score)?;
        if let Some(h) = &self.history {
            let [frequency, project, previous, failure] = h.points();
            write!(
                f,
                " base=30 frequency={frequency:+.3} (weighted={:.3}) project={project:+} previous={previous:+} (matches={}) failure={failure:+}",
                h.frequency, h.transitions
            )?;
        } else {
            write!(f, " base={:.3}", self.score - f64::from(self.feedback.points()))?;
        }
        write!(f, " feedback={:+}", self.feedback.points())?;
        if let Some(h) = self.history.as_ref().filter(|h| h.transitions >= 2) {
            write!(f, " previous_age={}x30d (+20 → +{})", h.transition_months, h.transition_points)?;
        }
        if self.feedback.weight != 0 {
            write!(f, " feedback_age={}x30d (weight={:+} → {:+})",
                self.feedback.months, self.feedback.weight, self.feedback.effective())?;
        }
        Ok(())
    }
}

pub(crate) enum HistoryLine {
    Text(String),
    Invalid,
    Continuation,
}

// Zsh history can encode a byte as Meta followed by that byte XOR 32.
// Prefer plain UTF-8 when reading exported history.
pub(crate) fn history_lines(reader: impl BufRead) -> impl Iterator<Item = std::io::Result<HistoryLine>> {
    let mut continued = false;
    reader.split(b'\n').map(move |row| {
        let mut bytes = row?;
        if bytes.last() == Some(&b'\r') { bytes.pop(); }
        // A corrupt Meta escape can consume or manufacture a trailing backslash.
        let skip = continued;
        continued = bytes.ends_with(b"\\");
        if bytes.contains(&0x83) && std::str::from_utf8(&bytes).is_err() {
            let mut kept = 0;
            let mut meta = false;
            for i in 0..bytes.len() {
                if !meta && bytes[i] == 0x83 {
                    meta = true;
                    continue;
                }
                bytes[kept] = if meta { bytes[i] ^ 32 } else { bytes[i] };
                meta = false;
                kept += 1;
            }
            if meta { return Ok(HistoryLine::Invalid); }
            bytes.truncate(kept);
        }
        Ok(match String::from_utf8(bytes) {
            Ok(_) if skip || continued => HistoryLine::Continuation,
            Ok(text) => HistoryLine::Text(text),
            Err(_) => HistoryLine::Invalid,
        })
    })
}

pub fn history_entry(row: &str) -> Option<(i64, &str)> {
    let (stamp, line) = row
        .strip_prefix(": ")
        .and_then(|v| v.split_once(';'))
        .and_then(|(meta, line)| Some((meta.split_once(':')?.0.parse().ok()?, line)))
        .unwrap_or((0, row));
    (!sensitive(line)).then_some((stamp, line))
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=FULL;
             PRAGMA secure_delete=ON;
             CREATE TABLE IF NOT EXISTS history(
                 line TEXT NOT NULL, project TEXT, cwd TEXT, status INTEGER,
                 stamp INTEGER, previous TEXT
             );
             CREATE INDEX IF NOT EXISTS prefix ON history(line);
             CREATE INDEX IF NOT EXISTS transitions ON history(previous);
             CREATE TABLE IF NOT EXISTS feedback(key BLOB PRIMARY KEY, weight INTEGER);
             CREATE TABLE IF NOT EXISTS output_examples(
                 project TEXT NOT NULL, producer TEXT NOT NULL, prefix TEXT NOT NULL,
                 selector BLOB NOT NULL, sample BLOB NOT NULL, bulk INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS output_slot ON output_examples(project,producer,prefix);
             CREATE TABLE IF NOT EXISTS usage(
                 source TEXT, micros INTEGER, shown INTEGER, full INTEGER, partial INTEGER,
                 rejected INTEGER, edited INTEGER, saved INTEGER, PRIMARY KEY(source,micros)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS usage_day(
                 day TEXT, policy TEXT, micros INTEGER, shown INTEGER, full INTEGER, partial INTEGER,
                 rejected INTEGER, edited INTEGER, correction INTEGER, net_saved INTEGER,
                 PRIMARY KEY(day,policy,micros)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS usage_config(
                 model TEXT, adapter TEXT, work TEXT, policy TEXT, micros INTEGER,
                 shown INTEGER, accepted INTEGER, correction INTEGER, net_saved INTEGER,
                 PRIMARY KEY(model,adapter,work,policy,micros)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS usage_config_day(
                 day TEXT, model TEXT, adapter TEXT, work TEXT, policy TEXT, micros INTEGER,
                 shown INTEGER, accepted INTEGER, correction INTEGER, net_saved INTEGER,
                 PRIMARY KEY(day,model,adapter,work,policy,micros)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS usage_coverage(
                 day TEXT, model TEXT, adapter INTEGER, work TEXT, policy TEXT,
                 opportunities INTEGER, displayed INTEGER, net_saved INTEGER,
                 PRIMARY KEY(day,model,adapter,work,policy)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS usage_cost(
                 source TEXT PRIMARY KEY, measured INTEGER, correction INTEGER, net_saved INTEGER
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS consent(kind TEXT PRIMARY KEY,epoch BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS templates(
                 project TEXT, trigger BLOB, kind TEXT NOT NULL, target TEXT NOT NULL,
                 PRIMARY KEY(project,trigger)
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS lessons(kind TEXT NOT NULL,data TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS preference_history(event INTEGER PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS activation(id INTEGER PRIMARY KEY,current INTEGER,previous INTEGER);
             INSERT OR IGNORE INTO activation VALUES(1,0,0);
             CREATE TABLE IF NOT EXISTS adapters(
                 version INTEGER PRIMARY KEY AUTOINCREMENT,kind TEXT NOT NULL,base TEXT NOT NULL,
                 weights TEXT NOT NULL,report TEXT NOT NULL,passed INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS settings(name TEXT PRIMARY KEY);",
        )?;
        // Imported and pre-opt-in history has unknown provenance, not typed input.
        let needs_origin: bool = db.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM pragma_table_info('history') WHERE name='origin')",
            [],
            |row| row.get(0),
        )?;
        if needs_origin {
            db.execute_batch("ALTER TABLE history ADD COLUMN origin TEXT")?;
        }
        if !db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('feedback') WHERE name='stamp')",
                         [], |row| row.get::<_, bool>(0))? {
            db.execute_batch("ALTER TABLE feedback ADD COLUMN stamp INTEGER")?;
        }
        Ok(Self(db))
    }

    // Never rescan HISTFILE after the first session: even a paused shell can
    // append to it. The tombstone survives `clear` and an absent first file.
    pub fn seed(&mut self, path: &str) -> Result<()> {
        let tx = self.0.transaction()?;
        if tx.execute("INSERT OR IGNORE INTO settings VALUES ('seeded')", [])? == 1 {
            let mut invalid = false;
            let mut failed = false;
            match std::fs::File::open(path) {
                Ok(file) if file.metadata().is_ok_and(|m| m.is_file()) => {
                    let mut insert = tx.prepare("INSERT INTO history(line,stamp) VALUES(?,?)")?;
                    for row in history_lines(BufReader::new(file)) {
                        match row {
                            Ok(HistoryLine::Text(text)) => {
                                if let Some((stamp, line)) = history_entry(&text) {
                                    insert.execute(params![line, stamp])?;
                                }
                            }
                            Ok(HistoryLine::Invalid) => invalid = true,
                            Ok(HistoryLine::Continuation) => continue,
                            Err(_) => { failed = true; break; }
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => failed = true,
            }
            if invalid { tx.execute("INSERT INTO settings VALUES ('import-invalid')", [])?; }
            if failed { tx.execute("INSERT INTO settings VALUES ('import-failed')", [])?; }
        }
        tx.commit()?;
        // The one-time import marker is durable before we relax WAL sync for
        // noncritical ranking events. Avoid an fsync before every prediction.
        self.0.pragma_update(None, "synchronous", "NORMAL")
    }

    pub fn import_warnings(&self) -> Result<(bool, bool)> {
        self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE name='import-invalid'),
                    EXISTS(SELECT 1 FROM settings WHERE name='import-failed')",
            [], |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    pub fn record(
        &self,
        event: &Event,
        project: &str,
        previous: Option<&str>,
        stamp: u64,
        origin: Option<&str>,
        preference: Option<Preference>,
    ) -> Result<()> {
        let preference = match preference {
            Some(evidence) if self.allowed("preferences")? => Some(evidence),
            _ => None,
        };
        let tx = preference.as_ref().map(|_| self.0.unchecked_transaction()).transpose()?;
        let id = self.0.prepare_cached(
            "INSERT INTO history(line,project,cwd,status,stamp,previous,origin)
             VALUES(?,?,?,?,?,?,?) RETURNING rowid",
        )?.query_row(params![event.command, project, event.cwd, event.status, stamp, previous, origin],
            |row| row.get::<_, i64>(0))?;
        if let Some(evidence) = preference {
            self.record_preference(id, evidence)?;
        }
        if let Some(tx) = tx { tx.commit()?; }
        Ok(())
    }

    // Only command text and fingerprints, never a header, row label or output value.
    pub fn record_output(&self, project: &str, producer: &str, prefix: &str,
                         selector: &[u8; 32], sample: &str, bulk: usize) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute("INSERT INTO output_examples VALUES(?,?,?,?,?,?)",
            params![project, producer, prefix, selector, &Sha256::digest(sample.as_bytes())[..], bulk])?;
        tx.execute("DELETE FROM output_examples WHERE rowid IN (
            SELECT rowid FROM output_examples WHERE project=? AND producer=? AND prefix=?
            ORDER BY rowid DESC LIMIT -1 OFFSET 8)", params![project, producer, prefix])?;
        tx.commit()
    }

    pub fn output_votes(&self, project: &str, producer: &str, prefix: &str, width: usize)
        -> Result<Vec<([u8; 32], usize)>>
    {
        let mut q = self.0.prepare_cached(
            "SELECT selector,count(DISTINCT sample) FROM output_examples
             WHERE project=? AND producer=? AND prefix=? AND bulk IN (0,?)
             GROUP BY selector ORDER BY 2 DESC")?;
        let rows = q.query_map(params![project, producer, prefix, width], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    }

    pub fn output_patterns(&self, project: &str) -> Result<Vec<(String, String, usize)>> {
        let mut q = self.0.prepare(
            "SELECT producer,prefix,max(n) FROM (
                SELECT producer,prefix,count(DISTINCT sample) n FROM output_examples
                WHERE project=? GROUP BY producer,prefix,selector,bulk
             ) GROUP BY producer,prefix")?;
        let rows = q.query_map([project], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect()
    }

    pub fn forget_patterns(&self, project: &str) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute("DELETE FROM output_examples WHERE project=?", [project])?;
        tx.execute("DELETE FROM templates WHERE project=?", [project])?;
        tx.commit()
    }

    fn feedback_at(&self, key: &[u8], now: u64) -> Result<Feedback> {
        let mut q = self.0.prepare_cached("SELECT weight,stamp FROM feedback WHERE key=? AND stamp>0")?;
        Ok(q.query_row([key], |r| Ok(Feedback {
            weight: r.get(0)?, months: now.saturating_sub(r.get(1)?) / MONTH,
        })).optional()?.unwrap_or_default())
    }

    pub fn feedback(&self, line: &str, accepted: bool, now: u64) -> Result<()> {
        // A dismissed or partially edited suggestion need never be executed.
        let key = Sha256::digest(line.as_bytes());
        let tx = self.0.unchecked_transaction()?;
        let weight = self.feedback_at(&key, now)?.effective() + if accepted { 1 } else { -1 };
        tx.execute("INSERT OR REPLACE INTO feedback(key,weight,stamp) VALUES(?,?,?)",
                   params![&key[..], weight.clamp(-5, 5), now])?;
        tx.commit()
    }

    pub fn successors(&self, input: &str, previous: &str) -> Result<Vec<Candidate>> {
        let mut q = self.0.prepare_cached(
            "SELECT line, count(*) FROM history WHERE previous=?1 AND status=0 AND origin IS NOT 'accepted' AND origin IS NOT 'edited'
             AND line>?2 AND line<?3 GROUP BY line ORDER BY line",
        )?;
        let rows = q.query_map(params![previous, input, format!("{input}\u{10ffff}")], |r| {
            Ok(Candidate::new(r.get(0)?, "previous command".into(), r.get(1)?))
        })?;
        rows.collect()
    }

    pub fn rank(
        &self,
        out: &mut Vec<Candidate>,
        input: &str,
        project: &str,
        previous: Option<&str>,
        now: u64,
    ) -> Result<()> {
        if !input.is_empty() || previous.is_some() {
            let mut q = self.0.prepare_cached(if input.is_empty() {
                "SELECT line,project,status,stamp,previous,origin FROM history WHERE previous=?1 AND project=?2 AND origin IS NOT 'accepted' ORDER BY rowid DESC LIMIT 256"
            } else {
                "SELECT line,project,status,stamp,previous,origin FROM history WHERE line>?1 AND line<?2 AND origin IS NOT 'accepted' ORDER BY rowid DESC LIMIT 512"
            })?;
            let mut rows = if input.is_empty() {
                q.query(params![previous, project])?
            } else {
                q.query(params![input, format!("{input}\u{10ffff}")])?
            };
            let mut stats = std::collections::BTreeMap::<String, History>::new();
            while let Some(r) = rows.next()? {
                let line: String = r.get(0)?;
                let local = r.get::<_, Option<String>>(1)?.as_deref() == Some(project);
                let ok = r.get::<_, Option<i32>>(2)?.is_none_or(|s| s == 0);
                let stamp = r.get::<_, Option<i64>>(3)?.unwrap_or_default();
                let transition = local
                    && previous.is_some()
                    && r.get::<_, Option<String>>(4)?.as_deref() == previous;
                let age = now.saturating_sub(stamp.max(0) as u64);
                let weight = if stamp == 0 {
                    0.25
                } else {
                    1.0 / (1.0 + age as f64 / MONTH as f64)
                };
                let s = stats.entry(line).or_default();
                let edited = r.get_ref(5)?.as_str().ok() == Some("edited");
                s.frequency += weight * if ok && !edited { 1. } else { 0.1 };
                if transition && ok && !edited && stamp > 0 {
                    s.transitions += 1;
                    // Newest first: a single fresh example cannot revive an old habit.
                    if s.transitions == 2 {
                        s.transition_months = age / MONTH;
                        s.transition_points = 20 >> s.transition_months.min(5);
                    }
                }
                s.local |= local;
                s.succeeded |= ok;
            }
            for (line, history) in stats {
                if input.is_empty() && history.transition_points == 0 {
                    continue;
                }
                out.push(Candidate {
                    line,
                    rank: Rank::history(history),
                });
            }
        }
        for c in out { self.apply_feedback(c, now)?; }
        Ok(())
    }

    pub fn apply_feedback(&self, c: &mut Candidate, now: u64) -> Result<()> {
        let key = Sha256::digest(c.line.as_bytes());
        c.rank.feedback = self.feedback_at(&key, now)?;
        c.rank.score += f64::from(c.rank.feedback.points());
        Ok(())
    }

    pub fn clear(&mut self) -> Result<()> {
        self.0.execute_batch(
            "PRAGMA synchronous=FULL;
            BEGIN; DELETE FROM history; DELETE FROM feedback; DELETE FROM usage; DELETE FROM usage_cost;
            DELETE FROM usage_day; DELETE FROM usage_config; DELETE FROM usage_config_day;
            DELETE FROM usage_coverage;
            DELETE FROM output_examples; DELETE FROM templates;
            DELETE FROM consent; DELETE FROM lessons; DELETE FROM adapters; DELETE FROM preference_history;
            UPDATE activation SET current=0,previous=0;
            DELETE FROM settings WHERE name IN ('import-invalid','import-failed');
            INSERT OR IGNORE INTO settings VALUES ('seeded'); COMMIT;
            PRAGMA wal_checkpoint(TRUNCATE);
            PRAGMA synchronous=NORMAL;",
        )
    }
}

#[test]
fn habits_age_without_reviving_undated_or_assisted_evidence() {
    let mut db = Store::open(Path::new(":memory:")).unwrap();
    let month = 2_592_000;
    let now = 1 + 6 * month;
    let record = |line: &str, stamp, origin| {
        db.0.execute("INSERT INTO history(line,project,status,stamp,previous,origin)
                      VALUES(?,'p',0,?,'build',?)", params![line, stamp, origin]).unwrap();
    };
    let rank = |prefix, time| {
        let mut items = vec![];
        db.rank(&mut items, prefix, "p", Some("build"), time).unwrap();
        items.sort_by(|a, b| b.rank.score.total_cmp(&a.rank.score));
        items
    };
    for _ in 0..2 {
        record("make legacy", 1u64, "typed");
        db.feedback("make legacy", true, 1).unwrap();
    }
    assert_eq!(rank("", 1)[0].line, "make legacy");
    assert_eq!(rank("", 1)[0].rank.feedback.points(), 12);
    assert_eq!(rank("", 1 + month)[0].rank.feedback.points(), 6);
    assert!(rank("", now).is_empty());
    for origin in ["accepted", "edited", "typed"] {
        record("make current", now, origin);
    }
    assert!(rank("", now).is_empty());
    record("make current", now, "typed");
    let items = rank("make ", now);
    assert_eq!(items[0].line, "make current");
    assert!(items[1].rank.to_string().contains("feedback_age=6x30d (weight=+2 → +0)"));
    assert!(items[1].rank.to_string().contains("previous=+0 (matches=2)"));
    // Before decay both transitions earned 20, and the old two accepts earned 12.
    assert!(items[1].rank.score + 20. + 12. > items[0].rank.score);
    db.feedback("make legacy", false, now).unwrap();
    assert_eq!(rank("make l", now)[0].rank.feedback.points(), -6);
    db.0.execute_batch("UPDATE feedback SET stamp=NULL; UPDATE history SET stamp=NULL").unwrap();
    assert_eq!(rank("make l", now)[0].rank.feedback.points(), 0);
    assert!(rank("", now).is_empty());
    db.clear().unwrap();
    assert_eq!(db.0.query_row("SELECT count(*) FROM feedback", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}
