use super::{params, Result, Source, Store};
use std::fmt::Write;

// One entry per displayed candidate, kept only until the line is finished.
pub struct View {
    source: &'static str,
    micros: i64,
    action: &'static str,
    saved: i64,
    edited: bool,
    correction: i64,
    inserted: i64,
}

impl View {
    pub fn new(source: Source, micros: i64) -> Self {
        Self {
            source: source.id(),
            micros: micros.max(0),
            action: "shown",
            saved: 0,
            edited: false,
            correction: 0,
            inserted: 0,
        }
    }

    pub fn update(&mut self, event: &str, chars: usize) {
        let action = match event {
            "cycle" => { self.saved -= 2; return; }
            "edited" => { self.edited = true; self.correction = chars as i64; return; }
            "full" => "full",
            "partial" => "partial",
            "reject" => "reject",
            _ => return,
        };
        if self.action == "shown" {
            self.action = action;
            self.inserted = chars as i64;
            self.saved += self.inserted - 1;
        }
    }
}

impl Store {
    pub fn record_views(&self, views: &[View], abandoned: bool) -> Result<()> {
        if views.is_empty() {
            return Ok(());
        }
        let tx = self.0.unchecked_transaction()?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO usage VALUES(?1,?2,1,?3='full',?3='partial',?3='reject',?4,?5)
                 ON CONFLICT(source,micros) DO UPDATE SET
                 shown=shown+1, full=full+excluded.full, partial=partial+excluded.partial,
                 rejected=rejected+excluded.rejected, edited=edited+excluded.edited,
                 saved=saved+excluded.saved",
            )?;
            // Separate totals keep pre-upgrade displays out of the cost denominator.
            let mut cost = tx.prepare_cached(
                "INSERT INTO usage_cost VALUES(?1,1,?2,?3)
                 ON CONFLICT(source) DO UPDATE SET measured=measured+1,
                 correction=correction+excluded.correction,net_saved=net_saved+excluded.net_saved")?;
            for v in views {
                insert.execute(params![v.source, v.micros, v.action, v.edited, v.saved])?;
                let discarded = if abandoned { v.inserted } else { 0 };
                cost.execute(params![v.source, v.correction, v.saved - discarded - v.correction])?;
            }
        }
        tx.commit()
    }

    pub fn stats(&self) -> Result<String> {
        // Weighted ranks in the latency histogram; average the two middle samples.
        let mut query = self.0.prepare(
            "WITH ranked AS (
               SELECT *, sum(shown) OVER (PARTITION BY source ORDER BY micros) AS pos,
                         sum(shown) OVER (PARTITION BY source) AS n FROM usage
             ) SELECT source, sum(shown), sum(full), sum(partial), sum(rejected), sum(edited),
                      sum(saved), (min(micros) FILTER (WHERE pos >= (n+1)/2) +
                                   min(micros) FILTER (WHERE pos >= (n+2)/2)) / 2000.0,
                      min(micros) FILTER (WHERE pos >= (95*n+99)/100) / 1000.0,
                      coalesce(measured,0),coalesce(cast(correction as text),'NA'),coalesce(cast(net_saved as text),'NA')
               FROM ranked LEFT JOIN usage_cost USING(source) GROUP BY source ORDER BY source",
        )?;
        let mut rows = query.query([])?;
        let mut out = String::new();
        while let Some(row) = rows.next()? {
            if out.is_empty() {
                out.push_str("source\tshown\tfull\tpartial\trejected\tedited\tacceptance\tsaved\tmedian_ms\tp95_ms\tedit_rate\tmeasured\tcorrection\tnet_saved\n");
            }
            let source: String = row.get(0)?;
            let shown: i64 = row.get(1)?;
            let full: i64 = row.get(2)?;
            let partial: i64 = row.get(3)?;
            let rate = 100. * (full + partial) as f64 / shown as f64;
            let edit_rate = 100. * row.get::<_, i64>(5)? as f64 / (full + partial).max(1) as f64;
            writeln!(out, "{source}\t{shown}\t{full}\t{partial}\t{}\t{}\t{rate:.1}%\t{}\t{:.3}\t{:.3}\t{edit_rate:.1}%\t{}\t{}\t{}",
                row.get::<_, i64>(4)?, row.get::<_, i64>(5)?, row.get::<_, i64>(6)?,
                row.get::<_, f64>(7)?, row.get::<_, f64>(8)?, row.get::<_, i64>(9)?,
                row.get::<_, String>(10)?, row.get::<_, String>(11)?).unwrap();
        }
        if out.is_empty() {
            out.push_str("No displays recorded. Set LMSUGGEST_STATS=1 before initializing Zsh.\n");
        }
        Ok(out)
    }
}

#[test]
fn weighted_latency_and_net_keys() {
    let db = Store::open(std::path::Path::new(":memory:")).unwrap();
    db.0.execute("INSERT INTO usage VALUES('project',250,1,1,0,0,1,8)", []).unwrap();
    assert!(db.stats().unwrap().contains("100.0%\t0\tNA\tNA"));
    let mut views: Vec<_> = (1..=20).map(|n| View::new(Source::History, n * 1000)).collect();
    views[0].update("cycle", 0);
    views[0].update("full", 8);
    views[0].update("edited", 0);
    views[1].update("partial", 4);
    views[2].update("reject", 0);
    db.record_views(&views, false).unwrap();
    db.record_views(&[View::new(Source::Model, 300), View::new(Source::Model, 300)], false).unwrap();
    let report = db.stats().unwrap();
    assert!(report.contains("history\t20\t1\t1\t1\t1\t10.0%\t7\t10.500\t19.000"), "{report}");
    assert!(report.contains("model\t2\t0\t0\t0\t0\t0.0%\t0\t0.300\t0.300"));
}
