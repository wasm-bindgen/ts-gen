//! The ledger of the real corpora's known failures: what the stages are
//! expected to find wrong today, each under the issue it's a case of.
//!
//! A line is `<issues> <corpus> <stage> <configs> <count> <signature>`:
//! the failure of that signature is found `count` times, in that stage of
//! that corpus, under each of the configurations. The check holds the
//! ledger to what it finds exactly, so a fix takes its lines out in the
//! same change, and a new failure has no line until someone names its
//! issue.
//!
//! An issue is `#274`, or `?word` for a defect that has none yet: the
//! table beside the ledger says what it is, and the check says each time
//! that it's there to file.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// The ledger, and beside it the issues no gap of `gaps.rs` is for.
pub(crate) const LEDGER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/corpus/ledger.txt");
pub(crate) const ISSUES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/corpus/issues.txt");

/// One failure: where it's found, and what tells it from another.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Key {
    pub(crate) corpus: String,
    pub(crate) stage: String,
    pub(crate) config: String,
    pub(crate) signature: String,
}

/// What the ledger says of a failure: its issues as they're written,
/// none where nobody has named one, and how many times it's found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Known {
    pub(crate) issues: Vec<String>,
    pub(crate) count: usize,
}

/// The number of an issue that is filed.
pub(crate) fn filed(issue: &str) -> Option<u32> {
    issue.strip_prefix('#')?.parse().ok()
}

/// A defect with no issue yet, by the word the table gives it.
pub(crate) fn unfiled(issue: &str) -> bool {
    let word = |c: char| c.is_ascii_lowercase() || c == '-';
    issue
        .strip_prefix('?')
        .is_some_and(|w| !w.is_empty() && w.chars().all(word))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ledger {
    /// The comment above the first line, which a re-blessing keeps.
    header: String,
    pub(crate) entries: BTreeMap<Key, Known>,
}

/// How the ledger and what a run found differ.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Difference {
    /// Found, with no line.
    pub(crate) unexpected: Vec<(Key, usize)>,
    /// A line, and nothing found.
    pub(crate) gone: Vec<(Key, Known)>,
    /// A line, found another number of times.
    pub(crate) counted: Vec<(Key, Known, usize)>,
}

impl Difference {
    pub(crate) fn is_empty(&self) -> bool {
        self.unexpected.is_empty() && self.gone.is_empty() && self.counted.is_empty()
    }
}

fn issues(text: &str) -> Result<Vec<String>, String> {
    if text == "?" {
        return Ok(Vec::new());
    }
    let issue = |i: &str| match filed(i).is_some() || unfiled(i) {
        true => Ok(i.to_string()),
        false => Err(format!(
            "`{i}` isn't an issue (`#274`, or `?word` for one to file)"
        )),
    };
    text.split(',').map(issue).collect()
}

pub(crate) fn spelled(issues: &[String]) -> String {
    match issues {
        [] => "?".into(),
        _ => issues.join(","),
    }
}

impl Ledger {
    pub(crate) fn parse(text: &str) -> Result<Ledger, String> {
        let mut ledger = Ledger::default();
        let mut lines = text.lines().enumerate().peekable();
        while let Some((_, line)) = lines.next_if(|(_, l)| l.starts_with("//") || l.is_empty()) {
            let _ = writeln!(ledger.header, "{line}");
        }
        for (n, line) in lines {
            if line.starts_with("//") || line.trim().is_empty() {
                continue;
            }
            let fail = |m: String| format!("line {}: {m}\n  {line}", n + 1);
            let mut fields = line.splitn(6, ' ');
            let mut field = || fields.next().filter(|f| !f.is_empty());
            let (Some(issue), Some(corpus), Some(stage), Some(configs), Some(count)) =
                (field(), field(), field(), field(), field())
            else {
                return Err(fail(
                    "a line is `<issues> <corpus> <stage> <configs> <count> <signature>`".into(),
                ));
            };
            let signature = fields.next().unwrap_or_default();
            let known = Known {
                issues: issues(issue).map_err(fail)?,
                count: count
                    .parse()
                    .map_err(|_| fail(format!("`{count}` isn't a count")))?,
            };
            for config in configs.split(',') {
                let key = Key {
                    corpus: corpus.into(),
                    stage: stage.into(),
                    config: config.into(),
                    signature: signature.into(),
                };
                if ledger.entries.insert(key, known.clone()).is_some() {
                    return Err(fail(format!("a second line for it under `{config}`")));
                }
            }
        }
        Ok(ledger)
    }

    /// The ledger's text: a line for each failure, with the
    /// configurations it's found alike under, in the order `rank` gives a
    /// corpus, a stage and a configuration.
    pub(crate) fn print(&self, rank: &dyn Fn(&str) -> usize) -> String {
        type Line<'a> = (
            (usize, usize, &'a str, &'a [String], usize),
            (&'a str, &'a str),
        );
        let mut lines: BTreeMap<Line<'_>, BTreeSet<(usize, &str)>> = BTreeMap::new();
        for (key, known) in &self.entries {
            let place = (rank(&key.corpus), rank(&key.stage));
            let line = (
                (
                    place.0,
                    place.1,
                    &*key.signature,
                    &*known.issues,
                    known.count,
                ),
                (&*key.corpus, &*key.stage),
            );
            let configs = lines.entry(line).or_default();
            configs.insert((rank(&key.config), &key.config));
        }
        let mut out = self.header.clone();
        for (((_, _, signature, issues, count), (corpus, stage)), configs) in lines {
            let configs: Vec<&str> = configs.into_iter().map(|(_, c)| c).collect();
            let _ = writeln!(
                out,
                "{} {corpus} {stage} {} {count} {signature}",
                spelled(issues),
                configs.join(",")
            );
        }
        out
    }

    /// How the lines of the stages that `ran`, each a corpus and a stage,
    /// differ from what they `found`.
    pub(crate) fn differs(
        &self,
        found: &BTreeMap<Key, usize>,
        ran: &dyn Fn(&Key) -> bool,
    ) -> Difference {
        let mut d = Difference::default();
        for (key, count) in found {
            match self.entries.get(key) {
                None => d.unexpected.push((key.clone(), *count)),
                Some(known) if known.count != *count => {
                    d.counted.push((key.clone(), known.clone(), *count))
                }
                Some(_) => {}
            }
        }
        for (key, known) in self.entries.iter().filter(|(key, _)| ran(key)) {
            if !found.contains_key(key) {
                d.gone.push((key.clone(), known.clone()));
            }
        }
        d
    }

    /// The ledger of what the stages that `ran` `found`, and of this
    /// one's lines for the rest. A failure keeps the issues it has here,
    /// under this configuration or another, and has none otherwise.
    pub(crate) fn blessed(
        &self,
        found: &BTreeMap<Key, usize>,
        ran: &dyn Fn(&Key) -> bool,
    ) -> Ledger {
        let mut entries: BTreeMap<Key, Known> = BTreeMap::new();
        let kept = self.entries.iter().filter(|(key, _)| !ran(key));
        entries.extend(kept.map(|(key, known)| (key.clone(), known.clone())));
        for (key, count) in found {
            let alike = |other: &&Key| {
                (&other.corpus, &other.stage, &other.signature)
                    == (&key.corpus, &key.stage, &key.signature)
            };
            let issues = match self.entries.get(key) {
                Some(known) => known.issues.clone(),
                None => {
                    let other = self.entries.keys().find(alike);
                    other.map_or(Vec::new(), |other| self.entries[other].issues.clone())
                }
            };
            let count = *count;
            entries.insert(key.clone(), Known { issues, count });
        }
        Ledger {
            header: self.header.clone(),
            entries,
        }
    }

    /// What is wrong with the ledger's issues, whatever a run finds:
    /// a line with no issue, or with one that is neither a gap's nor of
    /// `table`, and an issue of `table` that is a gap's or that no line
    /// has.
    pub(crate) fn unsound(&self, table: &[String], gap: &dyn Fn(u32) -> bool) -> Vec<String> {
        let gap = |issue: &str| filed(issue).is_some_and(gap);
        let mut out = Vec::new();
        let mut cited = BTreeSet::new();
        for (key, known) in &self.entries {
            let line = format!(
                "{} {} {} {}",
                key.corpus, key.stage, key.config, key.signature
            );
            if known.issues.is_empty() {
                out.push(format!("no issue is named for: {line}"));
            }
            for issue in &known.issues {
                cited.insert(issue);
                if !gap(issue) && !table.contains(issue) {
                    out.push(format!(
                        "{issue} is neither a gap of gaps.rs nor an issue of issues.txt: {line}"
                    ));
                }
            }
        }
        for issue in table {
            if gap(issue) {
                out.push(format!("{issue} of issues.txt is a gap of gaps.rs"));
            }
            if !cited.contains(issue) {
                out.push(format!("{issue} of issues.txt has no line in the ledger"));
            }
        }
        out
    }

    /// The defects the ledger has that no issue is filed for.
    pub(crate) fn to_file(&self) -> BTreeSet<&str> {
        let issues = self.entries.values().flat_map(|known| &known.issues);
        issues.filter(|i| unfiled(i)).map(String::as_str).collect()
    }
}

/// The issues of `issues.txt`: a line each, `#324 <title>`, or `?word
/// <title>` for a defect to file.
pub(crate) fn table(text: &str) -> Result<Vec<String>, String> {
    let lines = text
        .lines()
        .filter(|l| !l.starts_with("//") && !l.trim().is_empty());
    let issue = |line: &str| {
        let issue = line.split(' ').next().unwrap_or_default();
        match filed(issue).is_some() || unfiled(issue) {
            true => Ok(issue.to_string()),
            false => Err(format!(
                "issues.txt: a line is `#<issue> <title>`, or `?<word> <title>`\n  {line}"
            )),
        }
    };
    lines.map(issue).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "// The header.\n\
        #274 wt bridge gc,host 1 C#m(fn(T)): layout: `…` names nothing declared\n\
        #275,#276 wt bridge gc 2 enum E: it must export a `tw:call`\n\
        #302 dom rust default 3 isolate \"a b\" as \"c\"\n\
        ?left-over dom shape strict 1 K: an enum nothing names\n";

    fn rank(name: &str) -> usize {
        [
            "wt", "dom", "bridge", "rust", "shape", "gc", "host", "default", "strict",
        ]
        .iter()
        .position(|n| *n == name)
        .unwrap_or(usize::MAX)
    }

    fn found(ledger: &Ledger) -> BTreeMap<Key, usize> {
        let counts = ledger.entries.iter();
        counts
            .map(|(key, known)| (key.clone(), known.count))
            .collect()
    }

    #[test]
    fn the_text_reads_back() {
        let ledger = Ledger::parse(TEXT).unwrap();
        assert_eq!(ledger.entries.len(), 5);
        assert_eq!(
            ledger.to_file().into_iter().collect::<Vec<_>>(),
            ["?left-over"]
        );
        assert_eq!(ledger.print(&rank), TEXT);
        let signature = "isolate \"a b\" as \"c\"";
        assert!(ledger.entries.keys().any(|k| k.signature == signature));
    }

    #[test]
    fn a_line_is_read_or_refused() {
        for bad in [
            "#274 wt bridge gc\n",
            "274 wt bridge gc 1 x\n",
            "#274 wt bridge gc one x\n",
            "#274 wt bridge gc,gc 1 x\n",
            "?Left wt bridge gc 1 x\n",
            "?? wt bridge gc 1 x\n",
        ] {
            assert!(Ledger::parse(bad).is_err(), "{bad}");
        }
        let unnamed = Ledger::parse("? wt bridge gc 1 x\n").unwrap();
        assert!(unnamed.entries.values().all(|k| k.issues.is_empty()));
    }

    /// The check is red both ways: for a failure the ledger doesn't
    /// have, and for a line nothing is found for, or found another
    /// number of times.
    #[test]
    fn a_difference_is_either_way() {
        let ledger = Ledger::parse(TEXT).unwrap();
        let all = |_: &Key| true;
        assert!(ledger.differs(&found(&ledger), &all).is_empty());

        let mut more = found(&ledger);
        let new = Key {
            signature: "C#n(): another".into(),
            ..more.keys().next().unwrap().clone()
        };
        more.insert(new.clone(), 1);
        let d = ledger.differs(&more, &all);
        assert_eq!(
            (d.unexpected.len(), d.gone.len(), d.counted.len()),
            (1, 0, 0)
        );
        assert_eq!(d.unexpected[0].0, new);

        let mut fewer = found(&ledger);
        let fixed = fewer.keys().next().unwrap().clone();
        fewer.remove(&fixed);
        let d = ledger.differs(&fewer, &all);
        assert_eq!(
            (d.unexpected.len(), d.gone.len(), d.counted.len()),
            (0, 1, 0)
        );
        assert_eq!(d.gone[0].0, fixed);

        let mut counted = found(&ledger);
        *counted.values_mut().next().unwrap() += 1;
        let d = ledger.differs(&counted, &all);
        assert_eq!(
            (d.unexpected.len(), d.gone.len(), d.counted.len()),
            (0, 0, 1)
        );

        // A stage that didn't run isn't held to its lines.
        let rust = |key: &Key| key.stage == "rust";
        let d = ledger.differs(&BTreeMap::new(), &rust);
        assert_eq!(d.gone.len(), 1);
    }

    #[test]
    fn a_blessing_keeps_the_issues_it_knows() {
        let ledger = Ledger::parse(TEXT).unwrap();
        let bridge = |key: &Key| key.stage == "bridge";
        let mut now = BTreeMap::new();
        let key = |config: &str, signature: &str| Key {
            corpus: "wt".into(),
            stage: "bridge".into(),
            config: config.into(),
            signature: signature.into(),
        };
        let named = "C#m(fn(T)): layout: `…` names nothing declared";
        now.insert(key("gc", named), 1);
        now.insert(key("linear", named), 1);
        now.insert(key("gc", "C#n(): another"), 2);
        let blessed = ledger.blessed(&now, &bridge);
        let issues = |k: &Key| blessed.entries[k].issues.clone();
        assert_eq!(issues(&key("gc", named)), ["#274"]);
        assert_eq!(issues(&key("linear", named)), ["#274"]);
        assert_eq!(issues(&key("gc", "C#n(): another")), [""; 0]);
        // The stages that didn't run keep their lines, and the fixed one is gone.
        assert_eq!(blessed.entries.len(), 5);
        assert!(blessed.print(&rank).starts_with("// The header.\n"));
        assert!(blessed.differs(&now, &bridge).is_empty());
    }

    #[test]
    fn an_issue_is_a_gaps_or_the_tables() {
        let ledger = Ledger::parse(TEXT).unwrap();
        let gap = |n: u32| [274, 275, 276].contains(&n);
        let table = |issues: &[&str]| issues.iter().map(|i| i.to_string()).collect::<Vec<_>>();
        assert_eq!(
            ledger.unsound(&table(&["#302", "?left-over"]), &gap),
            [""; 0]
        );
        let wrong = ledger.unsound(&table(&["#274", "#999", "?left-over"]), &gap);
        assert_eq!(wrong.len(), 3, "{wrong:?}");
        assert!(wrong[0].starts_with("#302 is neither"));
        assert!(wrong[1].starts_with("#274 of issues.txt is a gap"));
        assert!(wrong[2].starts_with("#999 of issues.txt has no line"));
        let wrong = ledger.unsound(&table(&["#302"]), &gap);
        assert!(wrong[0].starts_with("?left-over is neither"), "{wrong:?}");
        let unnamed = Ledger::parse("? wt bridge gc 1 x\n").unwrap();
        assert_eq!(unnamed.unsound(&[], &gap).len(), 1);
        let text = "// Issues.\n#324 A title\n?left-over Another\n";
        assert_eq!(super::table(text).unwrap(), ["#324", "?left-over"]);
        assert!(super::table("324 A title\n").is_err());
    }
}
