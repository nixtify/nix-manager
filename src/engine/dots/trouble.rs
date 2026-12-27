//! Says what stopped Git, in a way that helps.

use anyhow::Error;

use super::{Need, git::Repo};
use crate::engine::{
    explain::{ASK_FOR_HELP, Problem},
    known::Known,
    login::{Answer, Server},
    rules::{self, Facts, Rule, when},
};

/// What Git and servers say when something about a repository is not right. What they have in common with the sources of
/// a configuration stands in `reasons.rs`.
const RULES: &[Rule] = &[
    when(
        &["untracked working tree files would be overwritten", "would lose untracked files"],
        "Files that Git does not know are in the way",
    )
    .because("Something new has the same name, and yours would be lost.")
    .advice("Move yours to another place, then try again.")
    .after_change(),
    when(&["would be overwritten by merge"], "Files that you have changed are in the way")
        .because("The other computer has changed them as well, and yours are in no commit yet.")
        .advice("Commit them or take your changes back, then try again.")
        .after_change(),
    when(
        &[".lock': File exists", "cannot lock ref", "Not possible to fast-forward"],
        "Something else is working with the repository",
    )
    .because("That can be the automatic sync.")
    .advice("Try again in a moment."),
    when(&["unable to write file"], "A file could not be written")
        .because("Most likely the disk is full.")
        .advice("Free some space, then try again.")
        .after_change(),
    when(
        &["Please tell me who you are", "unable to auto-detect email address", "empty ident name"],
        "Git does not know who you are",
    )
    .because("Every commit has a name and a mail address in it.")
    .advice("Set “user.name” and “user.email” for Git in your configuration.")
    .after_change(),
    when(&["failed to sign", "failed to write commit object"], "The commit could not be signed")
        .because("Git is told to sign every commit, and the key did not answer.")
        .advice("Look whether your key is unlocked, then try again."),
    when(&["cannot contain secrets", "GH009"], "GitHub has found a password or a token")
        .because("It is in one of the files and was not taken.")
        .advice("Take it out of the file and of the commit, and get a new one, to be on the safe side.")
        .after_change(),
    when(&["GH001", "exceeds GitHub's file size limit"], "A file is too large for GitHub")
        .because("It is in a commit that was never sent.")
        .advice("Take this commit back in the repository, then try again.")
        .after_change(),
    when(
        &["GH006", "GH013", "protected branch", "repository rule violations", "pre-receive hook declined"],
        "The server does not take changes to this branch",
    )
    .because("It has a rule against that.")
    .advice("Ask whoever owns the repository to change it.")
    .after_change(),
    when(&["dubious ownership"], "The repository belongs to somebody else")
        .because("Git only works in folders of your own.")
        .advice("Look at who owns the folder.")
        .after_change(),
    when(&["insufficient permission", "Permission denied"], "Git may not write here")
        .because("Some files belong to somebody else, often to root after a command with sudo.")
        .advice("Give the files in the repository back to yourself, then try again.")
        .after_change(),
];

/// How many lines of Git are shown.
const LINES: usize = 12;

/// What Git means with everything that it has said.
pub fn explain(said: &str) -> Problem {
    let known = rules::first(RULES, said, said, &Facts::default(), &Known::default());
    let problem = known.map(|(_, problem)| problem).or_else(|| Problem::known(said, None));
    problem.unwrap_or_else(|| unknown(said)).showing(excerpt(said))
}

fn unknown(said: &str) -> Problem {
    // The first one is the cause. What follows are mostly consequences.
    let line = said
        .lines()
        .map(|line| line.strip_prefix("remote: ").unwrap_or(line))
        .find_map(|line| ["fatal: ", "error: "].iter().find_map(|start| line.strip_prefix(start)));
    let title = match line {
        Some(line) => format!("Git stopped: {}", line.trim_end_matches('.')),
        None => "Git stopped without a reason".into(),
    };
    Problem::new(title, ASK_FOR_HELP).because("What it said stands below.")
}

pub fn unknown_branch(branch: &str) -> Problem {
    Problem::new(
        format!("The server does not know the branch “{branch}”"),
        "Switch to the branch that your computers share, or send this one with Git once.",
    )
    .because("So nobody else gets what is in it.")
    .after_change()
}

/// The same for something that a server had a part in.
pub fn with_server(repo: &Repo, branch: &str, said: &str) -> Error {
    if said.contains("couldn't find remote ref") {
        return unknown_branch(branch).into();
    }
    let answer = Answer::of(said);
    let server = Server::of(repo).filter(|_| !matches!(answer, Answer::Other(_)));
    let Some(server) = server else { return explain(said).into() };
    let problem = server.advice(&answer).showing(excerpt(said));
    if server.lets_in_after(&answer) { Need::Login.with(problem) } else { problem.into() }
}

/// The server has said nothing at all.
pub fn in_silence(repo: &Repo, error: Error) -> Error {
    let Some(server) = Server::of(repo) else { return error };
    server.advice(&Answer::Offline).showing(error.to_string()).into()
}

/// What was said, without the tips for people at a terminal.
fn excerpt(said: &str) -> String {
    let lines =
        said.lines().map(str::trim_end).filter(|line| !line.is_empty() && !line.starts_with("hint: "));
    lines.take(LINES).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_git_says_becomes_a_reason() {
        for (said, title) in [
            (
                "error: Your local changes to the following files would be overwritten by merge:\n\tother.nix\n",
                "Files that you have changed are in the way",
            ),
            (
                "error: The following untracked working tree files would be overwritten by merge:\n\tnotes\n",
                "Files that Git does not know are in the way",
            ),
            ("error: unable to write file config/a/x", "A file could not be written"),
            (
                "fatal: Unable to create '/x/.git/index.lock': File exists.\n\nAnother git process seems to be running",
                "Something else is working with the repository",
            ),
            ("Author identity unknown\n\n*** Please tell me who you are.\n", "Git does not know who you are"),
            (
                "remote: - Push cannot contain secrets\nremote: GH013: x",
                "GitHub has found a password or a token",
            ),
            ("remote: error: GH006: Protected branch", "The server does not take changes to this branch"),
            ("remote: error: bad object x.\nerror: y", "Git stopped: bad object x"),
            ("fatal: write error: No space left on device", "The disk is full"),
            (
                "fatal: unable to access 'https://example.org/a/b/': The requested URL returned error: 429",
                "example.org wants a break",
            ),
            ("", "Git stopped without a reason"),
        ] {
            let problem = explain(said);
            assert_eq!(problem.title, title);
            assert!(!problem.reason.is_empty() && !problem.advice.is_empty(), "{problem:?}");
        }
        let excerpt = explain("error: a\nhint: b\n\n\tother.nix\n").excerpt;
        assert_eq!(&*excerpt, "error: a\n\tother.nix");
    }
}
