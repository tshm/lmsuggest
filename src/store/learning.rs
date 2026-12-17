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
            tx.execute("DELETE FROM adapters WHERE kind=?", [kind])?;
            tx.commit()?;
            self.0.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        }
        Ok(())
    }

    pub fn lesson(&self, kind: &str, data: &str) -> Result<()> {
        self.0.prepare_cached("INSERT INTO lessons(kind,data) SELECT kind,? FROM consent WHERE kind=?")?
            .execute(params![data, kind])?;
        Ok(())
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
