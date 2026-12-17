use super::*;
use rusqlite::OptionalExtension;

impl Store {
    pub fn consent(&self, kind: &str, enabled: bool) -> Result<()> {
        if enabled {
            self.0.execute("INSERT OR IGNORE INTO consent VALUES(?,randomblob(16))", [kind])?;
        } else {
            let tx = self.0.unchecked_transaction()?;
            tx.execute("DELETE FROM consent WHERE kind=?", [kind])?;
            tx.execute("DELETE FROM lessons WHERE kind=?", [kind])?;
            if kind == "preferences" { tx.execute("DELETE FROM preference_history", [])?; }
            tx.execute("UPDATE activation SET current=0 WHERE current IN (SELECT version FROM adapters WHERE kind=?)", [kind])?;
            tx.execute("UPDATE activation SET previous=0 WHERE previous IN (SELECT version FROM adapters WHERE kind=?)", [kind])?;
            tx.execute("DELETE FROM adapters WHERE kind=?", [kind])?;
            tx.commit()?;
            self.0.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        }
        Ok(())
    }

    pub fn allowed(&self, kind: &str) -> Result<bool> {
        self.0.prepare_cached("SELECT EXISTS(SELECT 1 FROM consent WHERE kind=?)")?
            .query_row([kind], |r| r.get(0))
    }

    pub fn lesson(&self, kind: &str, data: &str) -> Result<()> {
        self.0.prepare_cached("INSERT INTO lessons(kind,data) SELECT kind,? FROM consent WHERE kind=?")?
            .execute(params![data, kind])?;
        Ok(())
    }

    // Called directly after recording an eligible typed success. Only keep
    // references, not a second copy of the command or any candidate text.
    pub fn mark_preference_history(&self) -> Result<()> {
        self.0.prepare_cached("INSERT INTO preference_history SELECT last_insert_rowid()
            FROM consent WHERE kind='preferences'")?.execute([])?;
        Ok(())
    }

    pub fn preference_event(&self) -> i64 { self.0.last_insert_rowid() }

    pub fn preference_winner(&self, event: i64) -> Result<Option<(String, String)>> {
        self.0.query_row("SELECT project,line FROM history WHERE rowid=?", [event],
            |r| Ok((r.get(0)?, r.get(1)?))).optional()
    }

    pub fn preference_choices(&self, event: i64, root: &str, prefix: &str) -> Result<Vec<String>> {
        let mut query = self.0.prepare("SELECT DISTINCT line FROM history h JOIN preference_history p
            ON h.rowid=p.event WHERE p.event<? AND project=? AND line>? AND line<?")?;
        let alternatives = query.query_map(params![event, root, prefix, format!("{prefix}\u{10ffff}")],
            |r| r.get(0))?.collect::<Result<Vec<_>>>()?;
        Ok(alternatives)
    }

    pub fn slots(&self) -> Result<(i64, i64)> {
        self.0.query_row("SELECT current,previous FROM activation", [], |r| Ok((r.get(0)?, r.get(1)?)))
    }

    pub fn activate(&self, version: i64) -> Result<()> {
        self.0.execute("UPDATE activation SET previous=current,current=?", [version])?;
        Ok(())
    }

    pub fn adapter(&self, version: i64) -> Result<Option<(String, String, String)>> {
        self.0.query_row("SELECT kind,base,weights FROM adapters JOIN consent USING(kind)
            WHERE version=? AND passed=1", [version], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()
    }

    pub fn available(&self, version: i64) -> Result<bool> {
        self.0.query_row("SELECT EXISTS(SELECT 1 FROM adapters JOIN consent USING(kind)
            WHERE version=? AND passed=1)", [version], |r| r.get(0))
    }

    pub fn versions(&self, base: &str, preference_base: &str) -> Result<String> {
        let mut q = self.0.prepare("SELECT version,kind,base,base=CASE WHEN kind='preferences' THEN ? ELSE ? END,
            passed,report FROM adapters ORDER BY version DESC")?;
        let mut rows = q.query([preference_base, base])?;
        let mut out = String::new();
        while let Some(r) = rows.next()? {
            out.push_str(&format!("v{} {} base={} compatible={} eligible={} {}\n",
                r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
                r.get::<_,bool>(3)?,r.get::<_,bool>(4)?,r.get::<_,String>(5)?));
        }
        Ok(out)
    }

    pub fn lessons(&self, kind: &str) -> Result<Option<(Vec<u8>, Vec<String>)>> {
        // Release the read snapshot before fitting so clearing never waits on training.
        let tx = self.0.unchecked_transaction()?;
        let epoch = tx.query_row("SELECT epoch FROM consent WHERE kind=?", [kind], |r| r.get(0)).optional()?;
        let Some(epoch) = epoch else { return Ok(None) };
        let mut query = tx.prepare("SELECT data FROM lessons WHERE kind=? ORDER BY rowid")?;
        let rows = query.query_map([kind], |r| r.get(0))?.collect::<Result<_>>()?;
        Ok(Some((epoch, rows)))
    }

    pub fn publish(&self, kind: &str, epoch: &[u8], base: &str, weights: &str, report: &str, passed: bool) -> Result<Option<i64>> {
        // A single guarded insert prevents a revoked or cleared job from publishing,
        // even when consent has been granted again in the meantime.
        self.0.query_row("INSERT INTO adapters(kind,base,weights,report,passed)
            SELECT kind,?,?,?,? FROM consent WHERE kind=? AND epoch=? RETURNING version",
            params![base, weights, report, passed, kind, epoch], |r| r.get(0)).optional()
    }
}

#[test]
fn interrupted_jobs_cannot_publish_after_revocation_or_clear() {
    let mut db = Store::open(Path::new(":memory:")).unwrap();
    db.consent("lora", true).unwrap();
    for clear in [false, true] {
        db.lesson("lora", "sample").unwrap();
        let (epoch, _) = db.lessons("lora").unwrap().unwrap();
        if clear { db.clear().unwrap(); } else { db.consent("lora", false).unwrap(); }
        db.consent("lora", true).unwrap();
        assert!(db.lessons("lora").unwrap().unwrap().1.is_empty());
        assert!(db.publish("lora", &epoch, "base", "weights", "report", true).unwrap().is_none());
    }
}
