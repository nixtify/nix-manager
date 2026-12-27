//! What can go wrong, and what to say about it. Nix, Lix, Git and the builds say it in their own words, which stand
//! first in every rule. The first rule that fits wins, so what is special comes before what is general.
//!
//! `failures.txt` has a real example for most of them, together with what comes out.

use super::{
    explain::TITLE,
    known::{self, Known},
    rules::{Facts, Rule, when},
};

const NEXT_UPDATE: &str = "Often the next update brings a version that works.";
const CORRECT: &str = "Correct the file, then build again.";
const LATER: &str = "Try again later.";

const FULL: &[&str] = &[
    "No space left on device",
    "database or disk is full",
    "Disk quota exceeded",
    "not enough free disk space",
];

const NO_ANSWER: &[&str] = &[
    "'{url}': {*}Failed to connect to",
    "'{url}': {*}Could not connect to server",
    "'{url}': {*}Connection refused",
    "'{url}': {*}Network is unreachable",
    "'{url}': {*}No route to host",
    "'{url}': {*}CONNECT tunnel failed",
    "'{url}': {*}Connection timed out",
    "'{url}': {*}Timeout was reached",
    "Failed to connect to {url} port",
    "connect to host {url} port",
];

const NO_NAME: &[&str] = &[
    "Could not resolve host: {url}",
    "ssh: Could not resolve hostname {url}: ",
    "'{url}': {*}Couldn't resolve host",
    "'{url}': {*}Could not resolve host",
    "'{url}': {*}Resolving timed out",
    "'{url}': {*}Temporary failure in name resolution",
];

fn is_offline(_: &Facts, known: &Known) -> bool {
    known.is_offline
}

/// Whether the server has trouble, and not the one who asks.
fn is_its_fault(facts: &Facts, _: &Known) -> bool {
    facts.get("code").is_some_and(|code| code.starts_with('5'))
}

fn is_there(facts: &Facts, known: &Known) -> bool {
    facts.get("path").is_some_and(|path| known.is_there(path))
}

fn is_in_submodule(facts: &Facts, known: &Known) -> bool {
    facts.get("path").is_some_and(|path| known.is_in_submodule(path))
}

fn is_refused(facts: &Facts, _: &Known) -> bool {
    facts.get("code").is_some_and(|code| code.starts_with('4'))
}

/// Whether a message can be a title.
fn is_short(facts: &Facts, _: &Known) -> bool {
    facts.get("text").is_some_and(|text| text.chars().count() <= TITLE && !text.contains('\n'))
}

/// A sentence that begins like the one about a package is about something else.
fn is_one_word(facts: &Facts, _: &Known) -> bool {
    facts.get("name").is_some_and(|name| !name.contains([' ', '\'']))
}

fn is_same_package(facts: &Facts, _: &Known) -> bool {
    facts.get("one").map(known::package) == facts.get("two").map(known::package)
}

fn is_own(facts: &Facts, known: &Known) -> bool {
    facts.get("place").is_some_and(|place| known.is_own(place))
}

/// The computer is in the way, whatever Nix was busy with.
pub const COMPUTER: &[Rule] = &[
    when(FULL, "The disk is full")
        .because("There is no room left for new files.")
        .advice("Free some space on the page Storage, then try again.")
        .after_change()
        .shows_match(),
    when(&["out of memory", "Cannot allocate memory", "std::bad_alloc"], "The memory is full")
        .because("Nix needed more memory than there was.")
        .advice("Close large programs, then try again.")
        .shows_match(),
    when(&["Read-only file system", "attempt to write a readonly database"], "The disk cannot be written")
        .because("Linux makes a disk read-only when it finds damage on it.")
        .advice("Restart the computer. If it stays like this, look after the disk before anything else.")
        .after_change()
        .shows_match(),
    when(
        &[
            "cannot connect to socket at '{path}'",
            "cannot connect to daemon at",
            "Could not connect to any lix socket",
        ],
        "Nix does not answer",
    )
    .because("Its service “nix-daemon” does not run, and only that can build.")
    .advice("Restart the computer, then try again."),
    when(
        &["Nix daemon disconnected unexpectedly", "unexpected end-of-file", "unexpected EOF reading"],
        "Nix stopped in the middle",
    )
    .because("Its service “nix-daemon” ended. That happens when the memory is full.")
    .advice("Close large programs, then try again."),
    when(&["SQLite database '{*}' is busy", "database is locked"], "Another program uses Nix")
        .because("It holds the list of everything that is installed.")
        .advice("Wait until it is done, then try again."),
    when(&["path '{path}' is not valid"], "Something cleaned up in the meantime")
        .because("{path:package} is gone, although it was needed.")
        .advice("Try again. What is missing is downloaded once more."),
    when(&["interrupted by the user"], "Nix was stopped")
        .because("Something outside of this program told it to stop.")
        .advice("Try again.")
        .shows_nothing(),
];

/// What the last lines of a build say. `{package}` is the one that was built, `{versioned}` is the same if it has a
/// version, and `{asked}` if the configuration needs it to be read at all. The first line says how the build ended, and
/// the second one names its last phase.
pub const BUILDS: &[Rule] = &[
    when(FULL, "The disk is full")
        .because("There was no room left while {package} was built.")
        .advice("Free some space on the page Storage, then try again.")
        .after_change()
        .blames_no_package(),
    when(
        &[
            "Killed signal terminated program",
            "virtual memory exhausted",
            "std::bad_alloc",
            "Cannot allocate memory",
            "ut of memory",
            "signal: 9, SIGKILL",
            "due to signal 9 ",
        ],
        "{package} needs more memory than there is",
    )
    .because("A part of its build was stopped, because the memory was full.")
    .advice("Close large programs, then try again. Later on it can often be downloaded instead."),
    when(
        &["two given paths contain a conflicting subpath:\n`{one}' and\n`{two}'"],
        "Two packages bring the same file {one:inside}",
    )
    .only_if(is_same_package)
    .because("Both are called {one:package}, and only one of them can have it.")
    .advice("Remove one of them from your packages, or say with lib.hiPrio which one wins.")
    .after_change()
    .shows_match(),
    when(
        &["two given paths contain a conflicting subpath:\n`{one}' and\n`{two}'"],
        "Two packages bring the same file {one:inside}",
    )
    .because("They are {one:package} and {two:package}. Only one of them can have it.")
    .advice("Remove one of them from your packages, or say with lib.hiPrio which one wins.")
    .after_change()
    .shows_match(),
    when(
        &[
            "unable to download '{url}': HTTP error {code}\n",
            "unable to download '{url}': HTTP error {code} ",
            "trying {url}\n{*}The requested URL returned error: {code}\n",
        ],
        "The source of {package} cannot be downloaded",
    )
    .because("{url:server} answered with error {code}.")
    .advice("The file may have moved. Often the next update knows where it is.")
    .after_change()
    .shows_match(),
    when(
        &["Could not resolve host: {url}\n{*}cannot download {*} from any mirror"],
        "The source of {package} cannot be downloaded",
    )
    .because("The name {url} is not known here, or there is no connection to the internet.")
    .advice("Look whether you are online, then try again.")
    .blames_no_package(),
    when(&["cannot download {*} from any mirror"], "The source of {package} cannot be downloaded")
        .because("None of the servers that should have it gave it out.")
        .advice(LATER),
    when(
        &["Could not resolve host", "Temporary failure in name resolution", "Name or service not known"],
        "{package} could not be built",
    )
    .because("It wants to load something from the internet, and builds have no connection to it.")
    .advice("This is a mistake of the package. Often the next update brings a version that works.")
    .after_change(),
    when(&["phase: {*}heckPhase"], "The tests of {package} fail")
        .because("It was built, but its own tests say that something is wrong.")
        .advice("Some tests fail by chance, so try it once more. After that, wait for the next update."),
    when(&["{how}\nphase:"], "{asked} could not be made")
        .because("The configuration cannot be read without it. Its build ended {how}.")
        .advice("Look at the last lines. They say what is wrong with it.")
        .after_change(),
    when(&["{how}\nphase:"], "{versioned} could not be built")
        .because("Its build ended {how}.")
        .advice(NEXT_UPDATE)
        .after_change(),
    when(&["{how}\nphase:"], "{package} could not be built")
        .because(
            "Its build ended {how}. It has no version, so it is most likely made from your configuration.",
        )
        .advice("Look at the last lines. They say what is wrong with it.")
        .after_change(),
];

/// What Nix and Git say. `{input}` is a source of the configuration.
pub const MESSAGES: &[Rule] = &[
    // Downloads that had begun
    when(
        &[
            "'{url}': {*}partial file",
            "'{url}': {*}HTTP/2",
            "'{url}': {*}Connection reset",
            "'{url}': {*}transfer closed",
            "'{url}': HTTP error 200 {*}Failure when receiving data",
        ],
        "The download was cut off",
    )
    .because("The connection to {url:server} ended in the middle.")
    .advice("Try again. What has arrived already is still there.")
    .shows_nothing(),
    when(&["'{url}': HTTP error 200 {*}Timeout was reached", "'{url}': {*}too slow"], "The download stood still")
        .because("Nothing more came from {url:server}, so Nix gave up.")
        .advice("Try again. What has arrived already is still there.")
        .shows_nothing(),
    // Sources and servers
    when(
        &[
            "'{url}': HTTP error {*}rate limit exceeded",
            "'{url}': HTTP error 429",
            "'{url}': The requested URL returned error: 429",
            "{url} API rate limit exceeded",
        ],
        "{url:server} wants a break",
    )
    .because("There were too many questions in a short time.")
    .advice("Try again in an hour.")
    .shows_nothing(),
    when(
        &[
            "'{url}': HTTP error {code}\n",
            "'{url}': HTTP error {code})",
            "'{url}': HTTP error {code}",
            "'{url}': The requested URL returned error: {code}",
        ],
        "The server of {input} has trouble",
    )
    .only_if(is_its_fault)
    .because("{url:server} answered with error {code}. That is not your configuration.")
    .advice("Try again later, or leave {input} out of this update.")
    .shows_match(),
    when(
        &[
            "'{url}': HTTP error {code}\n",
            "'{url}': HTTP error {code})",
            "'{url}': The requested URL returned error: {code}",
        ],
        "The source {input} cannot be read",
    )
    .only_if(is_refused)
    .because("{url:server} says that it is not there or not for you. It was renamed or deleted, or it is private.")
    .advice("Look at its address in flake.nix. A private one needs a key in “access-tokens” of Nix.")
    .after_change()
    .shows_match(),
    when(NO_NAME, "There is no connection to the internet")
        .only_if(is_offline)
        .because("Nix wanted to ask {url:server}.")
        .advice("Try again when you are online.")
        .shows_nothing(),
    when(NO_ANSWER, "There is no connection to the internet")
        .only_if(is_offline)
        .because("Nix wanted to ask {url:server}.")
        .advice("Try again when you are online.")
        .shows_nothing(),
    when(NO_NAME, "{url:server} cannot be found")
        .because("There is no answer to this name. Either it is wrong, or the internet cannot be reached.")
        .advice("Open a page in the browser. If that works, look at the address in flake.nix.")
        .shows_match(),
    when(NO_ANSWER, "{url:server} does not answer")
        .because("The source {input} comes from there.")
        .advice("Try again later, or leave {input} out of this update.")
        .shows_match(),
    when(NO_ANSWER, "{url:server} does not answer")
        .because("Either it has trouble, or the internet cannot be reached.")
        .advice(LATER)
        .shows_match(),
    when(&["Failed to fetch git repository '{url}'"], "{url:server} is not known to this computer")
        .with("Host key verification failed")
        .because("SSH connects only to servers that somebody has allowed once. {input} comes from there.")
        .advice("Run “ssh {url:server}” once and say yes, then try again.")
        .after_change(),
    when(&["Failed to fetch git repository 'ssh://{url}'"], "No access to {input} over SSH")
        .because("{url:server} did not let this computer in.")
        .advice("Look whether your SSH key is loaded, for example with “ssh-add -l”. Then try again."),
    when(&["Failed to fetch git repository '{url}'"], "The source {input} cannot be read")
        .because("{url:server} did not give it out. It was renamed or deleted, or it is private.")
        .advice("Look at its address in flake.nix.")
        .after_change(),
    when(&["There is no branch called {branch}"], "The branch {branch} of {input} is gone")
        .because("Its server has answered, but does not know this name any more.")
        .advice("Look for the new name on its page, and write that into flake.nix.")
        .after_change(),
    when(&["path '{path}' does not exist"], "{input} points to a folder that is not there")
        .because("There is nothing at {path:file}.")
        .advice("Put the folder back, or change the address of {input} in flake.nix.")
        .after_change(),
    when(&["NAR hash mismatch in input '{*}'"], "{input} is not what flake.lock says")
        .because("Its content has changed, although its version is the same.")
        .advice("Update {input}. That writes down what it is now.")
        .after_change(),
    when(
        &["Permission denied (publickey", "Could not read from remote repository"],
        "The source {input} did not let this computer in",
    )
    .because("It is asked over SSH, and no key was accepted.")
    .advice("Look whether your SSH key is loaded, for example with “ssh-add -l”.")
    .after_change(),
    when(
        &["could not read Username for '{url}'", "repository '{url}' not found", "Repository not found"],
        "The source {input} cannot be read",
    )
    .because("It was renamed or deleted, or it is private.")
    .advice("Look at its address in flake.nix.")
    .after_change(),
    // Downloads
    when(
        &["NAR info file '{*}' is corrupt", "'{url}' does not appear to be a binary cache"],
        "This network wants you to log in first",
    )
    .because("Something in between answers in place of the cache, as in a hotel or a train.")
    .advice("Open any page in the browser and log in, then try again."),
    when(&["hash mismatch importing path '{path}'"], "{path:package} arrived damaged")
        .because("What came is not what the cache has promised.")
        .advice("Try again. If it happens every time, something in your network changes files.")
        .shows_nothing(),
    when(
        &["'{url}': {*}certificate", "'{url}': {*}SSL", "'{url}': {*}TLS"],
        "The connection to {url:server} is not safe",
    )
    .because("Its certificate was not accepted. That also happens when the clock of this computer is wrong.")
    .advice("Look at the date and the time, then try again.")
    .shows_match(),
    when(&["'{url}': HTTP error {code}\n", "'{url}': HTTP error {code}"], "{url:server} has trouble")
        .only_if(is_its_fault)
        .because("It answered with error {code}. That is not your configuration.")
        .advice(LATER)
        .shows_nothing(),
    when(&["'{url}': HTTP error {code}\n", "'{url}': HTTP error {code}"], "{url:server} does not give out a file")
        .only_if(is_refused)
        .because("It answered with error {code}.")
        .advice(LATER)
        .shows_match(),
    // Builds that never began
    when(
        &["timed out after {seconds} seconds of silence", "timed out after {seconds} seconds"],
        "{package} took too long",
    )
    .because("Its build was stopped after {seconds:time}, because the settings of Nix allow no more.")
    .advice("Raise “timeout” or “max-silent-time” in nix.settings, then try again.")
    .after_change()
    .shows_nothing(),
    when(
        &[
            "Cannot build '{path}'.\nReason: missing system features\nRequired features: {needed}\nAvailable features: {offered}\n",
            "Cannot build '{path}'.\nReason: missing system features\nRequired features: {needed}\nAvailable features: {offered}",
            "a '{system}' with features {needed} is required to build '{path}', but I am a '{system}' with features {offered}",
        ],
        "{path:package} cannot be built on this computer",
    )
    .because("It needs something that this computer does not offer: {missing}.")
    .advice("If the computer can do it, add it to “system-features” in nix.settings.")
    .after_change()
    .shows_nothing(),
    when(
        &[
            "Cannot build '{path}'.\nReason: platform mismatch\nRequired system: '{system}'",
            "a '{system}' with features {*} is required to build '{path}', but I am a",
        ],
        "{path:package} is made for another kind of computer",
    )
    .because("Only {system:computers} can build it.")
    .advice("Remove it, or add “{system}” to boot.binfmt.emulatedSystems.")
    .after_change()
    .shows_nothing(),
    when(&["builder for '{path}' failed to produce output path"], "{path:package} made no files")
        .because("Its build ended without an error, but there is no result. This is a mistake of the package.")
        .advice(NEXT_UPDATE)
        .after_change(),
    when(
        &["hash mismatch in fixed-output derivation '{path}':\nspecified: {old}\ngot: {new}"],
        "The download of {path:package} is not what it should be",
    )
    .because("It does not match the checksum in the configuration. Mostly its author has changed the file.")
    .advice("Usually the next update knows the new one. In a package of your own, write it in yourself.")
    .after_change(),
    // Files of the configuration
    when(
        &["Path '{path}' in the repository {*} is not tracked by Git"],
        "Git does not know {path:file} yet",
    )
    .because("Nix sees only files that Git knows.")
    .advice("Run “git add {path:file}” in the folder of the configuration, then try again.")
    .after_change()
    .shows_nothing(),
    when(MISSING, "Git does not know {path:file} yet")
        .only_if(is_there)
        .because("Nix sees only files that Git knows.")
        .advice("Run “git add {path:file}” in the folder of the configuration, then try again.")
        .after_change()
        .shows_nothing(),
    when(MISSING, "{path:file} is left out")
        .only_if(is_in_submodule)
        .because("It lies in a Git submodule, and Nix leaves those out.")
        .advice("Add “inputs.self.submodules = true” to flake.nix, or copy the file into the folder.")
        .after_change()
        .shows_nothing(),
    when(MISSING, "{path:file} is missing")
        .because("The configuration needs this file, but it is not there.")
        .advice("Bring it back, or remove the line that names it.")
        .after_change()
        .shows_nothing(),
    when(
        &["is not part of a flake", "does not contain a '{*}flake.nix'", "could not find a flake.nix file"],
        "There is no flake.nix in this folder",
    )
    .because("Without this file, Nix does not know what to build.")
    .advice("Choose the folder of your configuration on the page Settings.")
    .after_change()
    .shows_nothing(),
    when(
        &["does not provide attribute {*}nixosConfigurations.\"{name}\""],
        "There is no computer called {name} in flake.nix",
    )
    .because("This is the name that the program looks for.")
    .advice("Choose the right name on the page Settings.")
    .after_change()
    .shows_nothing(),
    when(&["Could not parse '{path}flake.lock': {*}last read: '<", "flake.lock{*}<<<<<<<"], "flake.lock cannot be read")
        .because("It has the marks of a merge conflict.")
        .advice("Take the version of one side with Git, then try again.")
        .after_change()
        .shows_nothing(),
    when(
        &["Could not parse '{path}flake.lock'", "flake.lock' has {why}", "flake.lock' does not {why}"],
        "flake.lock cannot be read",
    )
    .because("Something in this file is damaged.")
    .advice("Take back the last version from Git, for example with “git restore flake.lock”.")
    .after_change()
    .shows_match(),
    when(
        &["access to absolute path '{path}' is forbidden", "access to path '{path}' is forbidden"],
        "The configuration reads a file outside of its folder",
    )
    .because("It needs {path:file}, and Nix does not allow that.")
    .advice("Copy the file into the folder, add it to Git, and use the copy.")
    .after_change()
    .shows_nothing(),
    when(
        &["repository path '{path}' is not owned by current user", "detected dubious ownership in repository at '{path}'"],
        "The configuration belongs to somebody else",
    )
    .because("Git does not read {path:file}, because the folder is not yours.")
    .advice("Give the folder to your own user, then try again.")
    .after_change()
    .shows_nothing(),
    when(
        &["opening file '{path}': Permission denied", "{path}: Permission denied", "'{path}': Permission denied"],
        "{path:file} cannot be opened",
    )
    .because("Your user has no right to do that.")
    .advice("Give the file to your own user, then try again.")
    .after_change()
    .shows_nothing(),
    // Mistakes in the configuration
    when(
        &[
            "syntax error, {*}\nat {place}:\n{*}<<<<<<<",
            "syntax error, {*}\nat {place}:\n{*}>>>>>>>",
            "syntax error, {*}\nat {place}:\n{*}=======",
        ],
        "{place:place} has an unsolved merge conflict",
    )
    .because("The marks of Git are still in the file.")
    .advice("Decide which side is right and remove the marks, then build again.")
    .after_change(),
    when(&["syntax error, unexpected {what}, expecting {wanted}\nat {place}:\n"], "Syntax error in {place:place}")
        .because("There is {what} where {wanted} should be. Often the mistake is at the end of the line before.")
        .advice(CORRECT)
        .after_change(),
    when(&["syntax error, unexpected {what}\nat {place}:\n"], "Syntax error in {place:place}")
        .because("There is {what} where nobody expects it. Often a bracket is missing before it.")
        .advice(CORRECT)
        .after_change(),
    when(&["syntax error, {what}\nat {place}:\n"], "Syntax error in {place:place}")
        .because("{what:sentence}")
        .advice(CORRECT)
        .after_change(),
    when(
        &["infinite recursion encountered\nat {place}:\n", "max-call-depth exceeded\nat {place}:\n"],
        "The configuration refers to itself without end",
    )
    .because("Something at {place:place} needs itself before it is known.")
    .advice("Look for “config” in “imports”, or in the condition of the value that it reads.")
    .after_change(),
    when(
        &["infinite recursion encountered", "max-call-depth exceeded"],
        "The configuration refers to itself without end",
    )
    .because("A value needs itself before it is known.")
    .advice("Look for “config” in “imports”, or in the condition of the value that it reads.")
    .after_change(),
    when(&["attribute '{name}' missing"], "A module asks for “{name}”, but nobody passes it")
        .with("argument `{name}` is not externally provided")
        .because("It is one of the names at the top of {near:file}.")
        .advice("Add “{name}” to “specialArgs” in flake.nix.")
        .after_change()
        .shows_nothing(),
    when(&["undefined variable '{name}'\nat {place}:\n"], "There is nothing called {name}")
        .because("{place:place} uses this name.")
        .advice("If it is a package, look for its right name on the page Programs.")
        .after_change(),
    when(&["attribute '{name}' missing\nat {place}:\n"], "There is nothing called {name}")
        .only_if(is_own)
        .because("{place:place} asks for it.")
        .advice("If it is a package, look for its right name on the page Programs.")
        .after_change(),
    when(
        &["The option `{option}' does not exist. Definition values:\n- In `{file}'{*}\nDid you mean {other*}?"],
        "There is no option {option}",
    )
    .because("It is set in {at}. Did you mean {other:words}?")
    .advice("Correct the name, or remove the line.")
    .after_change(),
    when(&["The option `{option}' does not exist. Definition values:\n- In `{file}'"], "There is no option {option}")
        .because("It is set in {at}. Another version of NixOS may have had it.")
        .advice("Correct the name, or remove the line.")
        .after_change(),
    when(
        &["The option `{option}' was accessed but has no value defined", "The option `{option}' is used but not defined"],
        "{option} needs a value",
    )
    .because("Something in the configuration reads it, but nothing sets it.")
    .advice("Set it, then build again.")
    .after_change(),
    when(
        &[
            "The option `{option}' has conflicting definition values:\n- In `{file}': {one}\n- In `{file}': {two}\n",
            "The option `{option}' is defined multiple times {*}Definition values:\n- In `{file}': {one}\n- In `{file}': {two}\n",
        ],
        "{option} is set twice",
    )
    .because("{file:file} says {one:short} and {two:short}.")
    .advice("Remove one of them, or let one win with lib.mkForce.")
    .after_change()
    .shows_nothing(),
    when(
        &[
            "The option `{option}' has conflicting definition values:\n- In `{file}'{*}\n- In `{other}'",
            "The option `{option}' is defined multiple times {*}Definition values:\n- In `{file}'{*}\n- In `{other}'",
        ],
        "{option} is set twice",
    )
    .because("{at} and {at other} say something different.")
    .advice("Remove one of them, or let one win with lib.mkForce.")
    .after_change(),
    when(
        &[
            "A definition for option `{option}' is not of type `{type}'. Definition values:\n- In `{file}': {value}\n",
            "A definition for option `{option}' is not of type `{type}'. Definition values:\n- In `{file}': {value}",
        ],
        "{option} has the wrong kind of value",
    )
    .because("{file:file} gives {value:short}. It has to be: {type:kind}.")
    .advice(CORRECT)
    .after_change()
    .shows_nothing(),
    when(
        &["A definition for option `{option}' is not of type `{type}'"],
        "{option} has the wrong kind of value",
    )
    .because("It has to be: {type:kind}.")
    .advice(CORRECT)
    .after_change(),
    when(
        &["Failed assertions:\n- The option definition `{option}' in `{file}' no longer has any effect{*}remove it.\n{why*}"],
        "The option {option} is gone",
    )
    .because("NixOS does not have it any more. {why:first}")
    .advice("Remove it from {at}.")
    .after_change()
    .blames_nixpkgs(),
    when(&["Failed assertions:\n- {why*}"], "NixOS refuses this configuration")
        .because("{why:first}")
        .advice("Change what is named there, then build again.")
        .after_change(),
    when(
        &["'{name}' has been renamed to/replaced by '{new}'", "'{name}' has been renamed to '{new}'"],
        "{name} has a new name",
    )
    .because("In nixpkgs it is called {new} now.")
    .advice("Write the new name into the configuration.")
    .after_change()
    .blames_nixpkgs()
    .shows_nothing(),
    when(REMOVED, "{name} is gone from nixpkgs")
        .only_if(is_one_word)
        .because("It was removed {why:first}")
        .advice("Remove it from the configuration, or take something else.")
        .after_change()
        .blames_nixpkgs()
        .shows_nothing(),
    // Packages that nixpkgs refuses
    when(
        &[
            "Refusing to evaluate package '{name}' in {*} because it has an unfree license (‘{license}’)",
            "Package ‘{name}’ in {*} has an unfree license (‘{license}’)",
        ],
        "{name:package} is not free software",
    )
    .because("Nixpkgs installs it only if the configuration allows that.")
    .advice("If you want it, set “nixpkgs.config.allowUnfree = true”.")
    .after_change()
    .shows_nothing(),
    when(
        &[
            "Refusing to evaluate package '{name}' in {*} is marked as insecure\nKnown issues:\n{issues*}\nYou can",
            "Package ‘{name}’ in {*} is marked as insecure{*}\nKnown issues:\n{issues*}\nYou can",
        ],
        "{name:package} has known security holes",
    )
    .because("Nobody repairs them, so nixpkgs refuses it: {issues:list}")
    .advice("Remove it. If you need it anyway, add it to “nixpkgs.config.permittedInsecurePackages”.")
    .after_change()
    .blames_nixpkgs()
    .shows_nothing(),
    when(
        &[
            "Refusing to evaluate package '{name}' in {*} because it has problems:\n- broken: {why}",
            "Refusing to evaluate package '{name}' in {*} because it is marked as {why}",
        ],
        "{name:package} is marked as broken in nixpkgs",
    )
    .because("Nixpkgs says: {why:sentence}")
    .advice("Leave it out until an update repairs it.")
    .after_change()
    .blames_nixpkgs()
    .shows_nothing(),
    when(&["Package ‘{name}’ in {*} is marked as broken"], "{name:package} is marked as broken in nixpkgs")
        .because("Nobody could build it when this version came out.")
    .advice("Leave it out until an update repairs it.")
    .after_change()
    .blames_nixpkgs()
    .shows_nothing(),
    when(
        &[
            "Refusing to evaluate package '{name}' in {*} because it is not available on the requested hostPlatform:",
            "Package ‘{name}’ in {*} is not available on the requested hostPlatform",
        ],
        "{name:package} does not run on this computer",
    )
    .because("It is made for another processor or system.")
    .advice("Remove it from the configuration.")
    .after_change()
    .shows_nothing(),
    when(&["Refusing to evaluate package '{name}' in {*} because {why*}"], "Nixpkgs refuses {name:package}")
        .because("It says: {why:first}")
        .advice("Remove it from the configuration, or wait for an update.")
        .after_change()
        .blames_nixpkgs(),
    // Everything else that names a place
    when(&["evaluation aborted with the following error message: '{text*}'"], "{text:capital}")
        .because("This is a message of the configuration itself. It stops on purpose.")
        .advice("Change what it asks for, then build again.")
        .after_change()
        .shows_nothing(),
    when(&["{text*}"], "{text:capital}")
        .with("while calling the 'throw' builtin")
        .only_if(is_short)
        .because("This is a message of the configuration or of a package. It stops on purpose.")
        .advice("Change what it asks for, then build again.")
        .after_change()
        .shows_nothing(),
    when(&["{what}\nat {place}:\n"], "There is a mistake in {place:place}")
        .only_if(is_own)
        .because("{what:sentence}")
        .advice(CORRECT)
        .after_change(),
    when(&["{what}\nat {place}:\n"], "{what:capital}")
        .because("Nix noticed it in {place:place}. What leads there begins in {near:file}.")
        .advice("Look at what is new in this file. If nothing is, wait for the next update.")
        .after_change(),
];

const REMOVED: &[&str] = &[
    "'{name}' has been removed, {why*}",
    "'{name}' has been removed {why*}",
    "'{name}' was removed {why*}",
    "{name} has been removed, {why*}",
    "{name} has been removed {why*}",
];

const MISSING: &[&str] = &[
    "Path '{path}' does not exist in Git repository",
    "path '{path}' does not exist",
    "getting status of '{path}': No such file or directory",
    "opening file '{path}': No such file or directory",
];

/// What Nix only warned about. It is the reason if a package had to be built and could not.
pub const WARNINGS: &[Rule] = &[
    when(
        &["ignoring substitute for '{path}' from '{url}', as it's not signed by any of the keys"],
        "{url:server} is not trusted",
    )
    .because("It has {path:package}, but Nix does not know the key of this cache.")
    .advice("Add its key to “trusted-public-keys” in nix.settings, or remove the cache.")
    .after_change()
    .shows_nothing(),
    when(&["file '{*}' does not exist in binary cache '{url}'"], "{package} is not in the cache any more")
        .because("{url:server} has lost it, and this computer is not allowed to build it itself.")
        .advice("Allow builds with “max-jobs” in nix.settings, or wait for the next update.")
        .after_change()
        .shows_nothing(),
    when(
        &[
            "unable to download '{url}/nix-cache-info'",
            "unable to download '{url}.narinfo'",
            "disabling binary cache '{url}'",
        ],
        "{url:server} does not answer",
    )
    .because("Everything that is new comes from this cache. Without it, this computer has to build it all.")
    .advice(LATER)
    .shows_match(),
];

/// What the configuration warns about although it works. Only the titles are used.
pub const NOTES: &[Rule] = &[
    when(
        &["evaluation warning: The option `{option}' defined in `{file}' has been renamed to `{new}'"],
        "{option} is called {new} now. It is in {at}",
    ),
    when(&["evaluation warning: {text*}"], "{text:first}"),
];

/// What says little, for when there is nothing better.
pub const LATE: &[Rule] = &[
    when(&["Cannot build '{path}'.\nReason: local builds are disabled"], "{path:package} is in no cache")
        .because("It would have to be built, but the settings of Nix do not allow that here.")
        .advice("Set “max-jobs” in nix.settings to more than 0.")
        .after_change()
        .shows_nothing(),
    when(&["path '{path}' is required, but there is no substituter"], "{path:package} is in no cache")
        .because("It cannot be downloaded, and nobody knows how to build it.")
        .advice(LATER)
        .shows_nothing(),
];

/// What the part for admin rights says about a switch. The first line is the code that the switch ended with.
pub const SWITCH: &[Rule] = &[
    when(&["was already loaded", "Could not acquire lock", "already exists"], "Another switch is running")
        .because("Only one at a time can change the system.")
        .advice("Wait until it is done, then try again.")
        .shows_nothing(),
    when(
        &["{*}No space left on device{*}/boot", "{*}/boot{*}No space left on device"],
        "There is no room in /boot",
    )
    .because("What the computer needs to start has a place of its own, and that is full.")
    .advice("Remove old generations on the page Generations, then try again.")
    .after_change(),
    when(FULL, "The disk is full")
        .because("There was no room left while the system was being changed.")
        .advice("Free some space on the page Storage, then try again.")
        .after_change(),
    when(&["Failed to install bootloader"], "The boot menu could not be written")
        .because("So your computer still starts the system that it started before.")
        .advice("Try again. If it happens every time, copy the report and ask for help."),
    when(&["Pre-switch checks failed"], "NixOS refused to switch")
        .because("Its own checks found something that would not work after the switch.")
        .advice("The last lines say what it is. Correct that in the configuration, then build again.")
        .after_change(),
    when(&["code 2\n{*}Activation script snippet '{name}' failed"], "“{name}” did not work")
        .because(
            "It is one of the steps of the switch. The new system runs, but this part of it is not ready.",
        )
        .advice("Try again. If it stays like this, go back to the generation before."),
    when(&["code 2\n"], "A part of the new system did not start")
        .because("One of the steps of the switch did not work. The rest of it went on.")
        .advice("Try again. If it stays like this, go back to the generation before."),
    when(&["code {code}\n"], "The switch did not work")
        .because("It ended with code {code}.")
        .advice("Try again. If it happens every time, copy the report and ask for help."),
];
