use super::{identifier, Candidate, Event};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;

struct Table<'a> {
    header: Vec<&'a str>,
    cells: Vec<&'a str>,
}

impl<'a> Table<'a> {
    fn parse(output: &'a str) -> Option<Self> {
        let mut lines = output.lines();
        let header: Vec<_> = lines.next()?.split_whitespace().collect();
        if header.is_empty()
            || header.iter().enumerate().any(|(i, name)| {
                !name.starts_with(char::is_alphabetic) || !identifier(name) || header[..i].contains(name)
            })
        {
            return None;
        }
        let mut cells = Vec::new();
        for line in lines {
            let start = cells.len();
            cells.extend(line.split_whitespace());
            if cells.len() - start != header.len() {
                return None;
            }
        }
        Some(Self { header, cells })
    }
}

struct Evidence {
    project: String,
    producer: String,
    // The exact words before the argument identify the consumer and slot.
    prefix: Vec<String>,
    column: String,
    fingerprint: [u8; 32],
}

#[derive(Default)]
pub struct Columns(VecDeque<Evidence>);

impl Columns {
    pub fn observe(&mut self, project: &str, source: &Event, consumer: &Event) {
        if source.status != 0
            || consumer.status != 0
            || source.output.is_empty()
            || source.incomplete
            || source.command.contains(crate::SHELL_OPERATORS)
            || consumer.command.contains(crate::SHELL_OPERATORS)
        {
            return;
        }
        let Some(table) = Table::parse(&source.output) else {
            return;
        };
        let Some(mut words) = shlex::split(&consumer.command) else {
            return;
        };
        let mut matched = None;
        for (slot, arg) in words.iter().enumerate().skip(1) {
            if !identifier(arg) {
                continue;
            }
            for (i, &value) in table.cells.iter().enumerate() {
                if arg == value {
                    // Multiple matching rows, columns or argument positions are ambiguous.
                    if matched.is_some() {
                        return;
                    }
                    matched = Some((slot, table.header[i % table.header.len()]));
                }
            }
        }
        let Some((slot, column)) = matched else {
            return;
        };
        let fingerprint = Sha256::digest(words[slot].as_bytes()).into();
        words.truncate(slot);
        self.0.truncate(255);
        self.0.push_front(Evidence {
            project: project.into(),
            producer: source.command.clone(),
            prefix: words,
            column: column.into(),
            fingerprint,
        });
    }

    // None means no rule. An empty list means a known slot with no current value:
    // don't substitute a different column, an old history match or a model guess.
    pub fn candidates(&self, project: &str, source: &Event, input: &str) -> Option<Vec<Candidate>> {
        if self.0.len() < 2 {
            return None;
        }
        let (head, partial) = input.rsplit_once(' ')?;
        let prefix = shlex::split(head)?;
        let mut evidence = self.0.iter().filter(|e| {
            e.project == project && e.producer == source.command && e.prefix == prefix
        });
        let first = evidence.next()?;
        let mut distinct = false;
        for e in evidence {
            if e.column != first.column {
                return None;
            }
            distinct |= e.fingerprint != first.fingerprint;
        }
        if !distinct {
            return None;
        }
        let mut out = Vec::new();
        if source.status != 0 || source.incomplete {
            return Some(out);
        }
        let Some(table) = Table::parse(&source.output) else {
            return Some(out);
        };
        let Some(index) = table.header.iter().position(|&name| name == first.column) else {
            return Some(out);
        };
        for row in table.cells.chunks_exact(table.header.len()) {
            let value = row[index];
            if value.len() > partial.len() && value.starts_with(partial) && identifier(value) {
                out.push(Candidate::new(
                    format!("{head} {value}"),
                    "learned column · this session · 1 command ago".into(),
                    125.,
                ).sourced(crate::store::Source::Column));
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(command: &str, output: &str) -> Event {
        Event {
            command: command.into(),
            output: output.into(),
            status: 0,
            cwd: String::new(),
            age: 0,
            same_session: true,
            incomplete: false,
        }
    }

    #[test]
    fn only_distinct_unique_successes_teach_the_same_slot() {
        let mut columns = Columns::default();
        let one = event("tool list", "CODE NAME\n841 api");
        let two = event("tool list", "NAME CODE\nqueue 852");
        let target = event("tool logs --job 852", "");
        let current = event("tool list", "CODE NAME\n927 worker");
        let input = "tool logs --job ";
        for _ in 0..2 {
            columns.observe("p", &one, &event("tool logs --job 841", ""));
        }
        columns.observe("other", &two, &target);
        columns.observe("p", &Event { status: 1, ..two.clone() }, &target);
        columns.observe("p", &two, &Event { status: 1, ..target.clone() });
        for output in [
            "CODE NAME\n852 852",
            "CODE NAME\n852 api\n852 db",
            "CODE CODE\n852 db",
            "CODE NAME\n852",
        ] {
            columns.observe("p", &event("tool list", output), &target);
        }
        assert!(columns.candidates("p", &current, input).is_none());
        columns.observe("p", &two, &target);
        assert!(columns.candidates("other", &current, input).is_none());
        assert!(columns.candidates("p", &current, "tool logs ").is_none());
        assert!(columns.candidates("p", &current, "tool show --job ").is_none());
        assert!(columns.candidates("p", &event("tool next", &current.output), input).is_none());
        assert_eq!(columns.candidates("p", &current, input).unwrap()[0].line, "tool logs --job 927");
        let reordered = event("tool list", "NAME CODE\nother 634");
        assert_eq!(columns.candidates("p", &reordered, input).unwrap()[0].line, "tool logs --job 634");
        columns.observe("p", &current, &event("tool logs --job worker", ""));
        assert!(columns.candidates("p", &current, input).is_none());
    }
}
