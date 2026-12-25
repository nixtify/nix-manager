//! Says what stopped Git, in a way that helps.

use anyhow::Error;

use super::{Need, git::Repo};
use crate::engine::{
    explain::Problem,
    login::{Answer, Server},
};

/// Words of Git or of a server, what they mean, and what helps. The first one that fits counts.
const REASONS: &[(&[&str], &str, &str)] = &[
    (
        &["No space left on device"],
        "The disk is full",
        "Free some space on the page Storage, then try again.",
    ),
    (
        &["would be overwritten by merge", "would lose untracked files"],
        "Files that you have changed are in the way",
        "The other computer has changed them as well, and yours are in no commit yet. Commit them or take your \
         changes back, then try again.",
    ),
    (
        &[".lock': File exists"],
        "Something else is working with the repository",
        "That can be the automatic sync. Try again in a moment.",
    ),
    (
        &["Please tell me who you are", "unable to auto-detect email address", "empty ident name"],
        "Git does not know who you are",
        "Every commit has a name and a mail address in it. Set “user.name” and “user.email” for Git in your \
         configuration.",
    ),
    (
        &["failed to sign", "failed to write commit object"],
        "The commit could not be signed",
        "Git is told to sign every commit, and the key did not answer.",
    ),
    (
        &["cannot contain secrets", "GH009"],
        "GitHub has found a password or a token",
        "It is in one of the files and was not taken. Take it out of the file and of the commit, and get a new one, \
         to be on the safe side.",
    ),
    (
        &["GH001", "exceeds GitHub's file size limit"],
        "A file is too large for GitHub",
        "Take the commit with this file back in the repository, then try again.",
    ),
    (
        &["GH006", "GH013", "protected branch", "repository rule violations", "pre-receive hook declined"],
        "The server does not take changes to this branch",
        "It has a rule against that. Whoever owns the repository can change it.",
    ),
    (
        &["dubious ownership"],
        "The repository belongs to somebody else",
        "Git only works in folders of your own. Look at who owns the folder.",
    ),
    (
        &["insufficient permission", "Permission denied"],
        "Git may not write here",
        "Some files in the repository belong to somebody else, often to root after a command with sudo.",
    ),
];

/// How many lines of Git are shown.
const LINES: usize = 12;

pub fn explain(said: &str) -> Problem {
    let excerpt = excerpt(said);
    let is_it = |(words, _, _): &&(&[&str], _, _)| words.iter().any(|word| said.contains(word));
    if let Some((_, title, advice)) = REASONS.iter().find(is_it) {
        return Problem { excerpt, ..Problem::new(*title, *advice) };
    }
    // The first one is the cause. What follows are mostly consequences.
    let line = said
        .lines()
        .map(|line| line.strip_prefix("remote: ").unwrap_or(line))
        .find_map(|line| ["fatal: ", "error: "].iter().find_map(|start| line.strip_prefix(start)));
    let title = match line {
        Some(line) => format!("Git stopped: {}", line.trim_end_matches('.')),
        None => "Git stopped without a reason".into(),
    };
    Problem { excerpt, ..Problem::new(title, "") }
}

pub fn unknown_branch(branch: &str) -> Problem {
    Problem::new(
        format!("The server does not know the branch “{branch}”"),
        "So nobody else gets what is in it. Switch to the branch that your computers share, or send this one with Git \
         once.",
    )
}

/// The same for something that a server had a part in.
pub fn with_server(repo: &Repo, branch: &str, said: &str) -> Error {
    if said.contains("couldn't find remote ref") {
        return unknown_branch(branch).into();
    }
    let answer = Answer::of(said);
    let server = Server::of(repo).filter(|_| !matches!(answer, Answer::Other(_)));
    let Some(server) = server else { return explain(said).into() };
    let problem = Problem { excerpt: excerpt(said), ..server.advice(&answer) };
    if server.lets_in_after(&answer) { Need::Login.with(problem) } else { problem.into() }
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
            ("", "Git stopped without a reason"),
        ] {
            assert_eq!(explain(said).title, title);
        }
        let excerpt = explain("error: a\nhint: b\n\n\tother.nix\n").excerpt;
        assert_eq!(excerpt, "error: a\n\tother.nix");
    }
}
