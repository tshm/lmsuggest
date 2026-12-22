use super::{params, Result, Source, Store};
use std::fmt::Write;

// Discard the whole line if it turns out to be private. No buffers or request IDs.
#[derive(Default)]
pub struct Tracking {
    pub day: u64,
    pub policy: &'static str,
    pub model: &'static str,
    pub adapter: i64,
    pub work: String,
    pub opportunities: usize,
    pub displayed: usize,
    // ZLE can still cycle delivered choices after the daemon cancels its job.
    pub pending_display: bool,
    pub views: Vec<View>,
}

// One entry per displayed candidate, kept only until the line is finished.
pub struct View {
    pub policy: &'static str,
    pub model: String,
    pub adapter: String,
    pub work: String,
    day: u64,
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
            policy: "control",
            model: "unknown".into(),
            adapter: "unknown".into(),
            work: "unknown".into(),
            day: crate::now() / 86400,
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
    pub fn record_views(&self, track: &Tracking, abandoned: bool) -> Result<()> {
        if track.opportunities == 0 { return Ok(()); }
        let tx = self.0.unchecked_transaction()?;
        let mut net_saved = 0;
        if !track.views.is_empty() {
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
            let mut daily = tx.prepare_cached(
                "INSERT INTO usage_day VALUES(date(?1*86400,'unixepoch'),?2,?3,1,?4='full',?4='partial',?4='reject',?5,?6,?7)
                 ON CONFLICT(day,policy,micros) DO UPDATE SET shown=shown+1,
                 full=full+excluded.full, partial=partial+excluded.partial,
                 rejected=rejected+excluded.rejected, edited=edited+excluded.edited,
                 correction=correction+excluded.correction, net_saved=net_saved+excluded.net_saved")?;
            let mut config = tx.prepare_cached(
                "INSERT INTO usage_config_day VALUES(date(?9*86400,'unixepoch'),?1,?2,?3,?4,?5,1,?6 IN ('full','partial'),?7,?8)
                 ON CONFLICT(day,model,adapter,work,policy,micros) DO UPDATE SET shown=shown+1,
                 accepted=accepted+excluded.accepted, correction=correction+excluded.correction,
                 net_saved=net_saved+excluded.net_saved")?;
            for v in &track.views {
                insert.execute(params![v.source, v.micros, v.action, v.edited, v.saved])?;
                let discarded = if abandoned { v.inserted } else { 0 };
                let net = v.saved - discarded - v.correction;
                net_saved += net;
                cost.execute(params![v.source, v.correction, net])?;
                daily.execute(params![v.day, v.policy, v.micros, v.action, v.edited, v.correction, net])?;
                config.execute(params![v.model, v.adapter, v.work, v.policy, v.micros, v.action, v.correction, net, v.day])?;
            }
        }
        tx.execute(
            "INSERT INTO usage_coverage VALUES(date(?1*86400,'unixepoch'),?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(day,model,adapter,work,policy) DO UPDATE SET
             opportunities=opportunities+excluded.opportunities,
             displayed=displayed+excluded.displayed,net_saved=net_saved+excluded.net_saved",
            params![track.day, track.model, track.adapter, track.work, track.policy,
                    track.opportunities, track.displayed, net_saved])?;
        tx.commit()
    }

    pub fn coverage(&self, daily: bool, config: bool) -> Result<String> {
        let mut query = self.0.prepare(
            "SELECT CASE WHEN ?1 THEN day END, CASE WHEN ?2 THEN model END,
                    CASE WHEN ?2 THEN adapter END, CASE WHEN ?2 THEN work END, policy,
                    sum(opportunities), sum(displayed), sum(net_saved)
             FROM usage_coverage GROUP BY 1,2,3,4,5 ORDER BY 1,2,3,4,5")?;
        let mut rows = query.query([daily, config])?;
        let mut out = String::new();
        if daily { out.push_str("utc_day\t"); }
        if config { out.push_str("model_family\tadapter_version\twork\t"); }
        out.push_str("policy\topportunities\tdisplayed\tcoverage\tnet_saved\tnet_per_opportunity\n");
        while let Some(row) = rows.next()? {
            if daily { write!(out, "{}\t", row.get::<_, String>(0)?).unwrap(); }
            if config {
                write!(out, "{}\t{}\t{}\t", row.get::<_, String>(1)?,
                       row.get::<_, i64>(2)?, row.get::<_, String>(3)?).unwrap();
            }
            let policy: String = row.get(4)?;
            let n: i64 = row.get(5)?;
            let displayed: i64 = row.get(6)?;
            let net: i64 = row.get(7)?;
            writeln!(out, "{policy}\t{n}\t{displayed}\t{:.1}%\t{net}\t{:.3}",
                     100. * displayed as f64 / n as f64, net as f64 / n as f64).unwrap();
        }
        out.push_str("# Legacy and missing periods are unmeasured, not zero. Excludes pre-coverage displays.\n");
        Ok(out)
    }

    pub fn configs(&self, daily: bool) -> Result<String> {
        // Pre-upgrade histograms have no day. Include them only in all-time
        // totals; matching on latency cannot reconstruct the original dates.
        let snapshot = self.0.unchecked_transaction()?;
        let mut query = snapshot.prepare(
            "WITH samples AS (
               SELECT CASE WHEN ?1 THEN day ELSE '' END AS bucket,model,adapter,work,policy,micros,
                      shown,accepted,correction,net_saved FROM usage_config_day
               UNION ALL
               SELECT '',model,adapter,
                      CASE WHEN work IN ('embedding','embedding:structure') THEN 'embedding:unknown'
                           WHEN work IN ('both','both:structure') THEN 'both:unknown'
                           WHEN work='sequence' THEN 'sequence:unknown' ELSE work END,
                      policy,micros,shown,accepted,correction,net_saved FROM usage_config WHERE NOT ?1
             ), ranked AS (
               SELECT *,sum(shown) OVER (groupset ORDER BY micros) AS pos,
                        sum(shown) OVER groupset AS n FROM samples
               WINDOW groupset AS (PARTITION BY bucket,model,adapter,work,policy)
             ) SELECT model,adapter,work,policy,n,100.0*sum(accepted)/n,sum(correction),sum(net_saved),
                      min(micros) FILTER (WHERE pos >= (95*n+99)/100) / 1000.0,bucket
               FROM ranked GROUP BY bucket,model,adapter,work,policy ORDER BY bucket,model,adapter,work,policy")?;
        let mut rows = query.query([daily])?;
        let mut out = String::new();
        if daily { out.push_str("utc_day\t"); }
        out.push_str("model\tadapter\twork\tpolicy\tshown\tacceptance\tcorrection\tnet_saved\tp95_ms\tsample\n");
        let mut measured = 0;
        while let Some(r) = rows.next()? {
            let n: i64 = r.get(4)?;
            measured += n;
            if daily { write!(out, "{}\t", r.get::<_, String>(9)?).unwrap(); }
            let sample = if n < 20 { "insufficient (<20)" } else { "descriptive" };
            writeln!(out, "{}\t{}\t{}\t{}\t{n}\t{:.1}%\t{}\t{}\t{:.3}\t{sample}",
                r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
                r.get::<_, String>(3)?, r.get::<_, f64>(5)?, r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?, r.get::<_, f64>(8)?).unwrap();
        }
        let total: i64 = snapshot.query_row("SELECT coalesce(sum(shown),0) FROM usage", [], |r| r.get(0))?;
        let kind = if daily { "dated configuration" } else { "configuration" };
        writeln!(out, "# legacy displays without {kind}: {}. Missing groups are unmeasured, not zero.", total - measured).unwrap();
        Ok(out)
    }

    pub fn periods(&self) -> Result<String> {
        let mut query = self.0.prepare(
            "WITH ranked AS (
               SELECT *,sum(shown) OVER (PARTITION BY day,policy ORDER BY micros) AS pos,
                        sum(shown) OVER (PARTITION BY day,policy) AS n FROM usage_day
             ) SELECT day,policy,n,sum(full),sum(partial),sum(rejected),sum(edited),
                      sum(correction),sum(net_saved),
                      (min(micros) FILTER (WHERE pos >= (n+1)/2) +
                       min(micros) FILTER (WHERE pos >= (n+2)/2)) / 2000.0,
                      min(micros) FILTER (WHERE pos >= (95*n+99)/100) / 1000.0
               FROM ranked GROUP BY day,policy ORDER BY day,policy")?;
        let mut rows = query.query([])?;
        let mut out = String::from("utc_day\tpolicy\tshown\tfull\tpartial\trejected\tedited\tcorrection\tnet_saved\tmedian_ms\tp95_ms\tsample\n");
        while let Some(r) = rows.next()? {
            let n: i64 = r.get(2)?;
            let sample = if n < 20 { "insufficient (<20)" } else { "descriptive" };
            writeln!(out, "{}\t{}\t{n}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{sample}",
                r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?, r.get::<_, i64>(5)?, r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?, r.get::<_, i64>(8)?, r.get::<_, f64>(9)?, r.get::<_, f64>(10)?).unwrap();
        }
        out.push_str("# Missing days or policies are unmeasured, not zero. Workload differences can bias comparisons.\n");
        Ok(out)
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
    assert!(db.coverage(false, false).unwrap().lines().nth(1).unwrap().starts_with("# Legacy"));
    let record = |views: Vec<View>, abandoned| {
        db.record_views(&Tracking {
            opportunities: views.len(), displayed: views.len(), policy: views[0].policy,
            day: views[0].day, views, ..Default::default()
        }, abandoned).unwrap();
    };
    let mut views: Vec<_> = (1..=20).map(|n| View::new(Source::History, n * 1000)).collect();
    views[0].update("cycle", 0);
    views[0].update("full", 8);
    views[0].update("edited", 0);
    views[1].update("partial", 4);
    views[2].update("reject", 0);
    for v in &mut views { v.day = 1; v.model = "disabled".into(); }
    record(views, false);
    record(vec![View::new(Source::Model, 300), View::new(Source::Model, 300)], false);
    let mut v = View::new(Source::Context, 300);
    v.day = 1;
    v.policy = "both";
    v.update("full", 8);
    v.update("edited", 2);
    record(vec![v], true);
    assert!(db.coverage(true, false).unwrap().contains("1970-01-02\tboth\t1\t1\t100.0%\t-3\t-3.000"));
    let configs = db.configs(false).unwrap();
    assert!(configs.contains("disabled\tunknown\tunknown\tcontrol\t20\t10.0%\t0\t7\t19.000\tdescriptive"), "{configs}");
    assert!(configs.contains("unknown\tunknown\tunknown\tboth\t1\t100.0%\t2\t-3\t0.300\tinsufficient"));
    assert!(configs.contains("legacy displays without configuration: 1"));
    let periods = db.periods().unwrap();
    assert!(periods.contains("1970-01-02\tcontrol\t20\t1\t1\t1\t1\t0\t7\t10.500\t19.000"));
    assert!(periods.contains("1970-01-02\tboth\t1\t1\t0\t0\t1\t2\t-3\t0.300\t0.300"));
    let report = db.stats().unwrap();
    assert!(report.contains("history\t20\t1\t1\t1\t1\t10.0%\t7\t10.500\t19.000"), "{report}");
    assert!(report.contains("model\t2\t0\t0\t0\t0\t0.0%\t0\t0.300\t0.300"));
    db.0.execute("INSERT INTO usage_config VALUES('disabled','unknown','unknown','control',9000,1,1,0,5)", []).unwrap();
    let mut changed = View::new(Source::History, 2000);
    changed.model = "disabled".into();
    changed.day = 2;
    record(vec![changed], false);
    let daily = db.configs(true).unwrap();
    assert!(daily.contains("1970-01-02\tdisabled\tunknown\tunknown\tcontrol\t20\t10.0%\t0\t7\t19.000\tdescriptive"), "{daily}");
    assert!(daily.contains("1970-01-03\tdisabled\tunknown\tunknown\tcontrol\t1\t0.0%\t0\t0\t2.000\tinsufficient"), "{daily}");
    assert!(daily.contains("without dated configuration: 1"));
    assert!(db.configs(false).unwrap().contains("disabled\tunknown\tunknown\tcontrol\t22\t13.6%"));
    db.0.execute("UPDATE usage_config SET work='both:structure'", []).unwrap();
    let mut current = View::new(Source::Personal, 700);
    current.work = "both:structure".into();
    current.model = "disabled".into();
    record(vec![current], false);
    let totals = db.configs(false).unwrap();
    assert!(totals.contains("both:unknown\tcontrol\t1\t100.0%"), "{totals}");
    assert!(totals.contains("both:structure\tcontrol\t1\t0.0%"), "{totals}");
    assert!(!db.configs(true).unwrap().contains("both:unknown"));
}
