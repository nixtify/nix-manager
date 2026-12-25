//! A job as a text for somebody who helps, a person or an AI. Whatever says who asks is taken out.

use std::time::Duration;

use super::{
    explain::Problem,
    history::{End, History, Record, Subject, Task, Versions},
    live::{Live, StepState},
    nixlog::{builder, duration},
    redact::{self, Person},
};
use crate::{TITLE, util};

/// How many lines of the log come along: the last ones of all, and the last ones of the build that failed.
const LAST: usize = 200;
const OWN: usize = 80;
/// Nobody reads longer lines.
const LINE: usize = 500;

/// Everything about a job in Markdown, without anything about this person.
pub fn write(history: &History, record: &Record, person: Option<&Person>) -> String {
    let log = history.log(record.number);
    // They only say how far Nix was, and there are thousands of them.
    let lines: Vec<&str> = log.lines().filter(|line| !line.starts_with("evaluating file '")).collect();
    let parts = [
        head(record),
        about(&record.versions),
        tried(&record.subject, &history.picture(record)),
        record.problem.as_ref().map(reason).unwrap_or_default(),
        failed_build(&log).map(|path| own_log(path, &lines)).unwrap_or_default(),
        format!("## The last lines of the log\n\n{}", block(last(&lines, LAST))),
    ];
    let text = parts.iter().filter(|part| !part.is_empty()).map(|part| part.trim_end()).collect::<Vec<_>>();
    redact::for_others(&(text.join("\n\n") + "\n"), person)
}

fn head(record: &Record) -> String {
    let how = match record.end {
        End::Running => "It is still running",
        End::Worked => "It worked",
        End::Failed => "It failed",
        End::Stopped => "Somebody stopped it",
        End::CutOff => "It was cut off, because the program or the computer stopped",
        End::Unknown => "Nobody knows how it ended",
    };
    let place =
        if record.step.is_empty() { String::new() } else { format!(" in the step “{}”", record.step) };
    let time = duration(Duration::from_secs(record.seconds));
    let changed = record.changed.map(|changed| format!(" {}", changed.sentence())).unwrap_or_default();
    format!("# {}\n\n{how}{place}, after {time}.{changed}", record.subject.title)
}

fn about(versions: &Versions) -> String {
    let list = [
        (TITLE, &versions.program),
        ("NixOS", &versions.system),
        ("Nix", &versions.nix),
        ("Architecture", &versions.architecture),
    ];
    let known = list.iter().filter(|(_, version)| !version.is_empty());
    known.map(|(name, version)| format!("- {name}: {version}\n")).collect()
}

/// What the job was for, and how far it came.
fn tried(subject: &Subject, live: &Live) -> String {
    let mut text = String::from("## What was tried\n\n");
    for (name, before, after) in &subject.sources {
        text += &format!("- Source {name}: {before} → {after}\n");
    }
    if let Task::Prepare { switches, programs, .. } = &subject.task {
        for (name, value) in switches {
            text += &format!("- Setting {name}: {}\n", value.text());
        }
        for change in programs {
            text += &format!("- Program {} in {}: {}\n", change.name, change.list, change.action.text());
        }
    }
    for step in &live.lock().steps {
        let state = match step.state {
            StepState::Waiting => "not reached",
            StepState::Active => "not finished",
            StepState::Done => "done",
            StepState::Skipped => "not needed",
            StepState::Failed => "failed",
        };
        let time = step.took.map(duration).unwrap_or_default();
        let notes = [state, &step.result, &time].into_iter().filter(|note| !note.is_empty());
        text += &format!("- Step “{}”: {}\n", step.name, notes.collect::<Vec<_>>().join(", "));
    }
    text
}

fn reason(problem: &Problem) -> String {
    let mut text = format!("## What went wrong\n\n{}\n", problem.title);
    if !problem.text().is_empty() {
        text += &format!("\n{}\n", problem.text());
    }
    if !problem.excerpt.is_empty() {
        text += &format!("\n{}", block(&problem.excerpt.lines().collect::<Vec<_>>()));
    }
    text
}

/// The end of what one build said.
fn own_log(path: &str, lines: &[&str]) -> String {
    let start = format!("{}> ", builder(path));
    let own: Vec<&str> = lines.iter().filter_map(|line| line.strip_prefix(&start)).collect();
    format!("## The build that failed\n\n`{path}`\n\n{}", block(last(&own, OWN)))
}

/// The build that everything else failed because of. Nix names it before those that needed it.
fn failed_build(log: &str) -> Option<&str> {
    let lines = log.lines().skip_while(|line| !line.starts_with("error"));
    lines.filter_map(|line| line.split('\'').find(|part| part.ends_with(".drv"))).next()
}

fn last<'a>(lines: &'a [&'a str], count: usize) -> &'a [&'a str] {
    &lines[lines.len().saturating_sub(count)..]
}

/// Text between two fences that are longer than any in the text itself.
fn block(lines: &[&str]) -> String {
    if lines.is_empty() {
        return "Nothing\n".into();
    }
    let count = lines.iter().map(|line| line.len() - line.trim_start_matches('`').len()).max().unwrap_or(0);
    let fence = "`".repeat(3.max(count + 1));
    let text: String = lines.iter().map(|line| util::shorten(line, LINE) + "\n").collect();
    format!("{fence}\n{text}{fence}\n")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{engine::history::piece_name, util::Scratch};

    const LOG: &str = "\
== Download and build
$ nix build '/nix/store/0w772i5xyyacdxa8qnhrkcmnzfm31rrf-nixos-system-desk-27.05.drv^out'
evaluating file '/nix/store/x/default.nix'
warning: Git tree '/home/demo/f1' is dirty
these 2 derivations will be built:
  /nix/store/4q77zqfavri7qgnhcsla2lhjbplxqjdv-bad-1.0.drv
building '/nix/store/4q77zqfavri7qgnhcsla2lhjbplxqjdv-bad-1.0.drv'
bad-1.0> compiling
other-2.0> error: '/nix/store/y-fine.drv' is only a line of a build
bad-1.0> ```
bad-1.0> make: *** [Makefile:12: all] Error 1
error: Cannot build '/nix/store/4q77zqfavri7qgnhcsla2lhjbplxqjdv-bad-1.0.drv'.
       Reason: builder failed with exit code 2.
error: Cannot build '/nix/store/0w772i5xyyacdxa8qnhrkcmnzfm31rrf-nixos-system-desk-27.05.drv'.
       Reason: 1 dependency failed.
";

    const REPORT: &str = "\
# Updating 1 source

It failed in the step “Download and build”, after 1 min 05 s. Nothing was changed.

- Nix Manager: 1.2.3
- NixOS: 27.05
- Architecture: x86_64

## What was tried

- Source nixpkgs: abc → def
- Setting my.kernel: latest
- Step “Look up”: done, 1 source, 2 s
- Step “Download and build”: failed
- Step “Compare”: not reached

## What went wrong

bad 1.0 does not build

It broke. Wait for a fix.

````
```
make: *** [Makefile:12: all] Error 1
````

## The build that failed

`/nix/store/4q77zqfavri7qgnhcsla2lhjbplxqjdv-bad-1.0.drv`

````
compiling
```
make: *** [Makefile:12: all] Error 1
````

## The last lines of the log

```
== Download and build
$ nix build '/nix/store/0w772i5xyyacdxa8qnhrkcmnzfm31rrf-nixos-system-[computer]-27.05.drv^out'
warning: Git tree '~/f1' is dirty
these 2 derivations will be built:
  /nix/store/4q77zqfavri7qgnhcsla2lhjbplxqjdv-bad-1.0.drv
building '/nix/store/4q77zqfavri7qgnhcsla2lhjbplxqjdv-bad-1.0.drv'
bad-1.0> compiling
other-2.0> error: '/nix/store/y-fine.drv' is only a line of a build
bad-1.0> ```
bad-1.0> make: *** [Makefile:12: all] Error 1
error: Cannot build '/nix/store/4q77zqfavri7qgnhcsla2lhjbplxqjdv-bad-1.0.drv'.
       Reason: builder failed with exit code 2.
error: Cannot build '/nix/store/0w772i5xyyacdxa8qnhrkcmnzfm31rrf-nixos-system-[computer]-27.05.drv'.
       Reason: 1 dependency failed.
```
";

    #[test]
    fn a_report_says_what_and_not_who() {
        let scratch = Scratch::new("report");
        let history = History::at(scratch.0.clone());
        fs::create_dir_all(history.folder(1)).unwrap();
        fs::write(history.folder(1).join(piece_name(0)), LOG).unwrap();
        let state = r#"{"steps":[
            {"name":"Look up","state":"Done","took":{"secs":2,"nanos":0},"result":"1 source"},
            {"name":"Download and build","state":"Failed"},
            {"name":"Compare","state":"Waiting"}]}"#;
        fs::write(history.folder(1).join("state.json"), state).unwrap();
        let record = r#"{"title":"Updating 1 source","seconds":65,"step":"Download and build","end":"Failed","changed":"Nothing",
            "task":{"Prepare":{"updates":{"nixpkgs":"def"},"switches":{"my.kernel":"latest"}}},
            "sources":[["nixpkgs","abc","def"]],
            "problem":{"title":"bad 1.0 does not build","reason":"It broke.","advice":"Wait for a fix.",
                "excerpt":"```\nmake: *** [Makefile:12: all] Error 1"},
            "versions":{"program":"1.2.3","system":"27.05","architecture":"x86_64"}}"#;
        let record = Record { number: 1, ..serde_json::from_str(record).unwrap() };
        let person =
            Person { home: "/home/demo".into(), names: vec!["demo".into()], computers: vec!["desk".into()] };
        assert_eq!(write(&history, &record, Some(&person)), REPORT);
    }
}
