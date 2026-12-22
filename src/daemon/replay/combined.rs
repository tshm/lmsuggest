use super::*;

#[derive(Default, Clone, Copy)]
struct Policy {
    score: Score,
    idle_calls: usize,
    select_calls: usize,
    reused: usize,
    selected: usize,
    cancelled: usize,
}

// Measure each distinct request once. All counterfactual policies see the same
// reply and service time, not successively warmer versions of the same prompt.
pub(super) fn measure<T>(times: &mut Vec<u128>, request: impl FnOnce() -> Result<T>) -> Result<(T, u128)> {
    let start = Instant::now();
    let response = request()?;
    let us = start.elapsed().as_micros();
    times.push(us);
    Ok((response, us))
}

pub(super) fn run(args: &[String]) -> Result<()> {
    let usage = crate::help::EVAL;
    let ms = |s: &str| s.parse::<u64>().map_err(|_| usage);
    let (idle, lead, budget) = match args {
        [a,b] => (ms(a)?, ms(b)?, 500),
        [a,b,flag,n] if flag == "--next-ms" => (ms(a)?, ms(b)?, ms(n)?),
        _ => return Err(usage.into()),
    };
    if model::terllm() { return Err("combined comparison unavailable: terllm does not support selection".into()); }
    let mut replay = Replay::new(true)?;
    let conn = replay.model.as_mut().ok_or("combined comparison requires ChatML")?;
    println!("dataset=paired-v1 simulated_idle_ms={idle} simulated_lead_ms={lead} simulated_next_ms={budget} cancelled_slot=until_measured_finish rollout=blocked");
    let idle = u128::from(idle)*1000;
    let lead = u128::from(lead)*1000;
    let deadline = u128::from(budget)*1000;
    let mut policies = [
        ("fast", false, false, false),
        ("conditional", true, false, false),
        ("lookahead", true, true, false),
        ("selection", true, false, true),
        ("both", true, true, true),
    ].map(|settings| (settings, Policy::default()));
    let mut times = Vec::new();
    // Independent sessions: seed only earlier commands. The blank line has a
    // frequent safe successor, so ChatML would not generate without lookahead.
    for (cmd, output, input, expected) in [
        ("git diff", "paired-alpha: next echo prepared", "echo prep", "echo prepared"),
        ("git status", " M src/driver.rs", "git add src/d", "git add src/driver.rs"),
        ("cargo check", "missing formatter", "which rustf", "which rustfmt"),
        ("git log", "current: amber", "print ", "print amber"),
        ("git show", "current: cobalt", "print ", "print cobalt"),
        ("git branch", "no matching destination", "print ", "print violet"),
    ] {
        let mut session = Replay::new(false)?;
        for line in ["print amber", "print cobalt", "print cobalt", cmd, "pwd", cmd, "pwd"] {
            session.observe(line.into(), 0, "")?;
        }
        session.observe(cmd.into(), 0, output)?;
        let predictor = session.history.predictor(&session.recent, session.stamp);
        let ctx = Context { input, cwd: None, recent: &session.recent, aliases: "", commands: "" };
        let blank = Context { input: "", ..ctx };
        let (items, removed, column) = predictor.rank(&blank, Some(&session.patterns))?;
        if !prepare_on_blank(&blank, &items, removed, column) { return Err("paired fixture lacks speculative boundary".into()); }
        let (cached, idle_us) = measure(&mut times, || generate(conn, &blank, &[]))?;
        let start = Instant::now();
        let (choices, filtered, column) = predictor.rank(&ctx, Some(&session.patterns))?;
        let rank_us = start.elapsed().as_micros();
        let eligible = model_allowed_in_context(&ctx, tied(&choices), filtered, column);
        let fast = Outcome::new(&choices, expected).before(rank_us, budget.saturating_mul(1000));
        let delay = u128::from(debounce(input))*1000;
        let selection = if eligible && !choices.is_empty() && input.ends_with(' ') && lead > delay {
            let prefix = Context { input: input.trim_end(), ..ctx };
            let (prior, removed, col) = predictor.rank(&prefix, Some(&session.patterns))?;
            if !model_allowed_in_context(&prefix, tied(&prior), removed, col)
                || !prior.first().is_some_and(|c| c.line.starts_with(input)) { return Err("unreachable selector boundary".into()); }
            Some(measure(&mut times, || match choose(conn, &ctx, &choices) {
                Decision::Failed => Err("selection transport failed".into()),
                answer => Ok(answer),
            })?)
        } else { None };
        let fallback = if eligible && choices.is_empty() && rank_us + delay < deadline {
            Some(measure(&mut times, || generate(conn, &ctx, &[]))?)
        } else { None };
        let remaining = expected[input.len()..].chars().count();
        for (settings, p) in &mut policies {
            let (_, conditional, ahead, selector) = *settings;
            let mut result = fast;
            // Cancellation invalidates the reply immediately. Conservatively
            // charge the slot until completion: socket cancellation doesn't
            // establish when the server actually frees its only slot.
            let busy = if ahead {
                p.idle_calls += 1;
                p.score.calls += 1;
                p.cancelled += usize::from(idle_us >= idle);
                idle_us.saturating_sub(idle)
            } else { 0 };
            if ahead && idle_us < idle && eligible && choices.is_empty() && rank_us < deadline
                && model_allowed(input, &llm(cached.clone())) {
                result = fast.with_reply(0, input, expected, cached.clone());
                p.reused += 1;
            } else if let Some((line, us)) = &fallback {
                if conditional && busy.max(rank_us + delay) < deadline {
                    p.score.calls += 1;
                    if busy.max(rank_us + delay) + us < deadline {
                        result = fast.with_reply(0, input, expected, line.clone());
                    } else { p.cancelled += 1; }
                }
            } else if let Some((decision, us)) = selection.filter(|_| selector && busy.max(delay) < lead) {
                p.select_calls += 1;
                p.score.calls += 1;
                if busy.max(delay) + us >= lead { p.cancelled += 1; }
                else if fast.shown {
                    result = decision.apply(fast);
                    p.selected += usize::from(matches!(decision, Decision::Pick(_)));
                    p.score.abstained += usize::from(matches!(decision, Decision::Abstain));
                    p.score.invalid += usize::from(matches!(decision, Decision::Invalid));
                }
            }
            p.score.add(&result, remaining, fast.correct());
        }
    }
    println!("measured_requests={} first_us={} subsequent_mean_us={}", times.len(), times[0], times[1..].iter().sum::<u128>()/(times.len()-1) as u128);
    for ((name, ..), p) in policies {
        let s = p.score;
        println!("policy:{name} n={} top1={} top3={} shown={} display_pct={:.1} wrong={} net_keys={} calls={} timely_gained={} timely_lost={} idle_calls={} select_calls={} cancelled={} reused={} selected={} abstained={} invalid={}",
            s.cases,s.top1,s.top3,s.shown,100.*s.shown as f64/s.cases as f64,s.wrong,s.saved,s.calls,s.gained,s.lost,p.idle_calls,p.select_calls,p.cancelled,p.reused,p.selected,s.abstained,s.invalid);
    }
    Ok(())
}
