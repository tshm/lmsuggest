use super::*;
use combined::measure;

#[derive(Default)]
struct Policy {
    score: Score,
    ineligible: usize,
    cancelled: usize,
    mismatch: usize,
    fast: usize,
    reused: usize,
    rank_late: usize,
}

#[derive(PartialEq)]
enum Edit { Same, NewDirectory, Interrupted }

pub(super) fn run(args: &[String]) -> Result<()> {
    let usage = crate::help::EVAL;
    let ms = |s: &str| s.parse::<u64>().map_err(|_| usage);
    let (idle, next) = match args {
        [a] => (ms(a)?, 500),
        [a, flag, n] if flag == "--next-ms" => (ms(a)?, ms(n)?),
        _ => return Err(usage.into()),
    };
    let mut replay = Replay::new(true)?;
    let conn = replay.model.as_mut().unwrap();
    println!("dataset=idle-v1 simulated_idle_ms={idle} simulated_next_ms={next} reference=disabled rollout=blocked");
    let idle = u128::from(idle) * 1000;
    let deadline = u128::from(next) * 1000;
    let mut policies = ["disabled", "current", "focused"].map(|name| (name, Policy::default()));
    let mut times = Vec::new();
    // Warm the slot without giving either prompt the entire startup penalty.
    let (_, warmup) = measure(&mut times, || query(conn, "Reply NONE".into(), ""))?;
    use Edit::*;
    for (i, (cmd, output, input, expected, edit)) in [
        ("git diff", "paired-alpha: next echo prepared", "echo prep", "echo prepared", Same),
        ("git status", " M src/driver.rs", "git add src/d", "git add src/driver.rs", Same),
        ("cargo check", "missing formatter", "which rustf", "which rustfmt", Same),
        ("git log", "current: amber", "print ", "print amber", Same),
        ("git show", "current: cobalt", "print ", "print cobalt", Same),
        ("git branch", "* main", "git sw", "git switch release", Same),
        ("git tag", "paired-alpha: next echo prepared", "echo prep", "echo prepared", NewDirectory),
        ("git remote", "origin", "git fe", "git fetch origin", Interrupted),
        ("ssh host", "", "print ", "print cobalt", Same),
    ].into_iter().enumerate() {
        let mut session = Replay::new(false)?;
        for line in ["print amber", "print cobalt", "print cobalt", cmd, "pwd", cmd, "pwd"] {
            session.observe(line.into(), 0, "")?;
        }
        session.observe(cmd.into(), 0, output)?;
        let predictor = session.history.predictor(&session.recent, session.stamp);
        let blank = Context { input: "", cwd: None, recent: &session.recent, aliases: "", commands: "" };
        let (items, removed, column) = predictor.rank(&blank, Some(&session.patterns))?;
        let prepare = prepare_on_blank(&blank, &items, removed, column);
        if items.is_empty() && model_allowed_in_context(&blank, false, removed, column) {
            return Err("fixture would trigger ordinary blank generation".into());
        }
        let mut answers = [None, None, None];
        if prepare && edit != Interrupted {
            let focused = Context { recent: &session.recent[..1], ..blank };
            for j in if i % 2 == 0 { [1, 2] } else { [2, 1] } {
                answers[j] = Some(measure(&mut times, || generate(conn, if j == 1 { &blank } else { &focused }, &[]))?);
            }
        }
        let ctx = Context { input, cwd: (edit == NewDirectory).then_some("/work/other"), ..blank };
        let start = Instant::now();
        let (choices, filtered, column) = predictor.rank(&ctx, Some(&session.patterns))?;
        let rank_us = start.elapsed().as_micros();
        let fast = Outcome::new(&choices, expected).before(rank_us, next.saturating_mul(1000));
        let allow = choices.is_empty() && model_allowed_in_context(&ctx, tied(&choices), filtered, column);
        let ready = rank_us + u128::from(debounce(input)) * 1000;
        let fallback = if allow && ready < deadline {
            Some(measure(&mut times, || generate(conn, &ctx, &[]))?)
        } else { None };
        let mut reference = false;
        for ((name, p), answer) in policies.iter_mut().zip(answers) {
            let mut result = fast;
            let mut busy = 0;
            if let Some((line, us)) = answer {
                p.score.calls += 1;
                if us >= idle {
                    p.score.late += 1;
                    busy = us.saturating_sub(idle);
                } else if rank_us >= deadline { p.rank_late += 1; }
                else if edit == NewDirectory { p.mismatch += 1; }
                else if !choices.is_empty() { p.fast += 1; }
                else {
                    if allow { result = fast.with_reply(0, input, expected, line); }
                    if result.shown { p.reused += 1; } else { p.mismatch += 1; }
                }
            } else if !prepare || *name == "disabled" { p.ineligible += 1; }
            else { p.cancelled += 1; } // interactive work preempts the queued job
            if let Some((line, us)) = fallback.as_ref().filter(|_| !result.shown && busy.max(ready) < deadline) {
                p.score.calls += 1;
                if busy.max(ready) + us < deadline {
                    result = fast.with_reply(0, input, expected, line.clone());
                }
            }
            if *name == "disabled" { reference = result.correct(); }
            p.score.add(&result, expected[input.len()..].chars().count(), reference);
        }
    }
    println!("warmup_us={warmup} measured_requests={}", times.len() - 1);
    for (name, p) in policies {
        let s = p.score;
        println!("policy:{name} n={} top1={} timely_gained={} timely_lost={} wrong={} net_keys={} calls={} ineligible={} cancelled={} late={} rank_late={} mismatch={} fast={} reused={}",
            s.cases, s.top1, s.gained, s.lost, s.wrong, s.saved, s.calls, p.ineligible, p.cancelled, s.late, p.rank_late, p.mismatch, p.fast, p.reused);
    }
    Ok(())
}
