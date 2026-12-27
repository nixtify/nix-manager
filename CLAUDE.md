# nix-manager

Graphical manager for NixOS systems that are built from a flake, also for a terminal. Rust, GTK 4, Ratatui. The name in
the interface is "Nix Manager".

## Layout

There are three programs. `nix-manager` (`src/main.rs`) is the window and `nix-manager-tui` (`src/tui/main.rs`) the same for
a terminal. Both run as the user, and everything that they have in common is the library (`src/lib.rs`).
`nix-manager-helper` (`src/helper.rs`) runs as root, started through Polkit, or `sudo` in a terminal.

- `src/engine/`: everything about Nix, without GTK.
  - `place.rs`, `lock.rs`, `check.rs`, `commits.rs`, `pull.rs`: the configuration, its sources, and
    what is new.
  - `prepare.rs`: update and build. `ahead.rs` looks for what would go wrong before that. `nixlog.rs` reads what Nix says
    about it into `live.rs`, with `silence.rs` for what a job waits for, `course.rs` for how fast it went, `reading.rs`
    for the files that Nix reads, and `past.rs` for how long everything took the last times. `parts.rs` sorts what is
    different into the groups that people think in.
  - `explain.rs` turns errors into a `Problem` that people understand. `reasons.rs` has the texts as rules, `rules.rs`
    finds the one that fits, `known.rs` gives names to what Nix names by its path, `blame.rs` says which source brought
    it. `failures.txt` has real failures and what comes out of each. `without.rs` finds the programs of the lists that a
    job stops at, and makes the same job without them.
  - `changed.rs`: what a job has changed, by comparing before and after.
  - `store.rs`: the graph of the store, and the difference between two systems. `preview.rs` guesses the difference
    before anything is downloaded, with the list of packages from `index.rs`.
  - `usage.rs`: how the store divides into parts that add up, and what becomes free without one thing. `links.rs` finds
    the links that keep a build, and takes them away or back.
  - `generations.rs`, `storage.rs`, `profiles.rs`, `splash.rs`: one page each.
  - `history.rs`: the record that every job leaves, so that no result is lost. `recorder.rs` writes it while the job
    runs, `redact.rs` takes out what is secret or private, `report.rs` makes a text for somebody who helps.
  - `marked.rs`: finds the files of this computer that this program may change, because a line at their top says so. It
    collects how they look after some changes, and makes a first one. `syntax.rs` has what is the same in all of them.
  - `lists.rs`: the lists of programs, such as `programs.nix`, and what the running system was built from. `listfile.rs`
    changes one line in the text of a list, and `linediff.rs` marks it.
  - `switches.rs`: the files with switches, such as `switches.nix`, with what NixOS knows about each option.
    `switchfile.rs` finds the settings in the text of one, and changes the letters of one value.
  - `draft.rs` keeps what somebody wants to change until it is built, programs and switches together. `edit.rs` writes
    files of the configuration and takes that back, also after a crash.
  - `details.rs`: what there is to know about one package, and what to know before it goes into a list. `modules.rs` finds
    the module of NixOS for it, `weight.rs` asks Nix what it would download.
  - `pictures.rs`: which programs have an icon and screenshots, for a whole channel. In `pictures/`, `server.rs` asks
    the search page of NixOS with the key that this page gives to every browser, and `files.rs` keeps the pictures.
  - `dots/`: folders of `~/.config` that the command `dots` keeps in the repository of the configuration. `mod.rs` has the
    state and the orders. `git.rs` is the only one that knows Git, `folders.rs` says where each folder stands and
    `caution.rs` why it is better left out, `files.rs` what is in it, `changes.rs` and `lines.rs` what is different,
    `sync.rs` brings both sides together, `advance.rs` writes what is new and goes back if that stops half way,
    `moves.rs` takes folders in and out, `versions.rs` takes back earlier ones, `copies.rs` keeps what is replaced,
    `trouble.rs` explains what Git says.
  - `login.rs`: whether the server of a repository lets somebody in, and signing in to GitHub.
  - `status.rs`: what `nix-manager status` and `check` print for bars and scripts.
  - `facts.rs` says what computer this is and what is wrong with it, `vitals.rs` how busy it is right now, and
    `performance.rs` the same with everything that runs. Both use the same parts: `kernel.rs` reads the files of the
    kernel, and `processor.rs`, `gpu.rs` (with `nvml.rs` for NVIDIA), `memory.rs`, `traffic.rs`, `battery.rs` and
    `heat.rs` know one thing each. A card that sleeps is never woken up.
  - `processes.rs`: what runs. `groups.rs` makes programs of it, `origin.rs` says which of them are older than the
    system, and `signals.rs` ends or halts one.
  - `root.rs`: starts the helper. `run.rs`: starts everything else. `turn.rs`: one job at a time, also if the window and
    the terminal are both open.
- `src/view/`: what both of them show and in which words, without saying how it looks. `data.rs` has what the pages know.
  `jobs.rs` has every job with its name, its steps, what is said about it afterwards, and the ways to go on after a
  failure. `programs.rs` has the lines of the list, `subject.rs` what the chosen program is, `about.rs` what there is to
  say about it, and `system.rs` the page System. `words.rs` writes numbers and times.
- `src/tui/`: the terminal. `app.rs` has the state, the keys that work everywhere, and the loop that waits for keys and
  answers. Each page has its own file. `job.rs` is the one of a job, from its start to the new system that waits. `list.rs`
  is a list in which something is chosen, `menu.rs` a question, `look.rs` the colors and frames, and `start.rs` makes the
  first file for a page.
- `src/ui/`: the window. `mod.rs` holds the state.
  - The frame: `window.rs` builds the three forms (floating, window, side panel). `sidebar.rs` leads to the pages and
    `spot.rs` is the place for the job in it, `bar.rs` the bar at the bottom, `messages.rs` what is said in passing,
    `sheets.rs` questions, `keys.rs` the keyboard.
  - What pages are made of: `page.rs` has the trait `Living` and brings pages in line, `head.rs` their top, `pane.rs` a
    frame in which only the inside scrolls, `arrangement.rs` puts panes where a map of letters says and makes tabs of
    them where it is narrow, `list.rs` long lists, `columns.rs` their rows, `seek.rs` the search in them. `draft.rs` is
    the bar for what is changed and not built yet, the same on every page that changes something. `halves.rs` puts panes
    into two columns, and `start.rs` says how to make the first file for a page.
  - Each page has its own file, and a folder if it has parts. The Overview is made of modules: `mosaic.rs` lays them
    out, `pulse.rs` has those with live numbers, and in `overview/` each of the others has a file, with what they have in
    common in `module.rs`. In `programs/`, `known.rs` and `facts.rs` find out what the page says: the first from the
    index and at once, the second in the background and for the chosen program only. `rows.rs` draws the list, `top.rs`
    says what the chosen program is, `acts.rs` what can be done with it and `selected.rs` everything else. `album.rs`
    has the pictures that somebody can see, `pixels.rs` reads them, and `gallery.rs` shows the screenshots.
  - `activity/` is the page of a job. `stage.rs` has everything while it runs, and stays when the job is over.
    `verses.rs` are its steps, each with its details: `sources.rs` to look up, `load.rs` to download and build, and
    `counting.rs` for all others, with the largest things from `ranking.rs`. `lanes.rs` has the packages in progress,
    each a `lane.rs`, and `seats.rs` says who gets a row. `latest.rs` is what is done. After that come `review.rs` with
    the list from `brings.rs`, `landing.rs` or `failure.rs`.
  - What moves on that page: `flow.rs` has numbers that run to their goal and says when words may change, `arrival.rs`
    the rhythm in which rows come and how they come and go. Both know no clock and no GTK, so they have tests.
    `phrase.rs` is a line of text with such a number, `names.rs` a list of `row.rs`, and `pen.rs` writes and fades for
    parts that draw themselves.
  - `dots/`: `known.rs` has what is known and chosen, `loading.rs` reads it, `orders.rs` asks and starts what changes
    something, and the others show one part each.
  - `performance/`: `mod.rs` is the page, `feed.rs` asks for numbers while somebody can see it, and `record.rs` keeps the
    last ones. `picture.rs` is what all drawings have in common, `columns.rs`, `cores.rs` and `blocks.rs` are the
    drawings, `device.rs` is a pane that can grow, `plans.rs` its maps. `order.rs` sorts the list, `ending.rs` asks
    before something is ended, `halting.rs` lets it stand still for a while, `depends.rs` knows what the desktop needs,
    and `bar.rs` is what stands in the bar.
  - `storage/`: `bar.rs` is the bar, `parts.rs` its legend, `content.rs` what is in one part, `why.rs` says who needs a
    version, and `gains.rs` has the ways to get more room. `settings/`: `rows.rs` has rows that know their value in the
    file and say when it is wrong. `system/`: `rows.rs` has the pane of one category. What stands in it, in which order
    and in which words, comes from `src/view/system.rs`.
  - `jobs.rs` runs a job from its start to its end. In `jobs/`, `orders.rs` starts one and puts in place what came out,
    `finding.rs` reads the system and looks for updates, `records.rs` shows jobs that are over. `outlook.rs` finds out
    what the chosen update would bring.
  - Drawing: `style.rs` writes the CSS, `widgets.rs` has the building blocks, `logo.rs` draws the logo of NixOS,
    `logo/shape.rs` knows its shape and `logo/ripple.rs` what it does at rest, `drawings.rs` draws the rest, `diff.rs`
    lists what changes, and `versions.rs` has the rows of long lists of it, in which a package opens into its versions.
    `rail.rs` draws the line of a timeline, `motion.rs` has the springs, and timers that rest while nobody can see what
    they move.
  - Only in debug builds: `film.rs` films the start, `places.rs` writes down where everything is.
- `src/theme.rs`: colors and shape from Noctalia.
- `src/config.rs`: settings in `~/.config/nix-manager/config.toml`. Each value is read on its own, and the page
  Settings says which of them mean nothing.
- `nix/`, `data/`: packages. `nix/programs.nix` is the part of the module that adds other releases and writes down which
  lists a system was built from. `nix/switches.nix` does the same for files with switches, with what NixOS knows about
  their options, and `nix/files.nix` has what both need. `nix/lists-test/` builds a system from some of these files.
- `noctalia/nix-manager/`: plugin for Noctalia, in Luau. It only runs commands of `nix-manager`. `logo-font.py` makes its font
  from the logo.

## Rules

- What the window can do with programs, switches, updates and generations, the terminal can do as well. A new job goes into
  `Job::of`, and a text that both need into `src/view/`. Nothing below `src/engine/` and `src/view/` knows GTK or Ratatui.
- The terminal only uses the colors that it has itself. It works at 80 columns, and where there is no room for a list and
  its details, `i` goes from one to the other. The bar at the bottom names the keys that do something right now.
- Sizes and colors come from `style.rs`, `px()`, `look()` and the theme. No fixed values elsewhere.
- The scale is always one at which text has whole pixels. The size of the window is a setting of its own and changes
  nothing about the size of text.
- What moves is moved by whole pixels of the monitor (`motion::whole`), and what comes in never gets darker again
  (`motion::light_up`). Otherwise lines flicker.
- The page of a job never beats like a heart. What asks about the job only says where everything goes (`Flow::aim`,
  `Names::bring`), and a `Motor` takes it there. Numbers run, rows come one after another (`Turns`), and words change
  each at their own time (`Calm`). Everything is counted in seconds, not in pictures. Without animations, the same
  things jump when `Calm` says so.
- Text is drawn without hinting (`whole_letters`). Without that, GTK cuts letters off at the top.
- Slow work runs through `App::start` or `background`, never in the thread of the window. One job at a time.
- The first answer has to be there in a moment. Show what is cached or guessed, say so, and make it exact later.
- No terminal and no log while a job runs. Progress is a drawing with words. An error is a title, a reason and one advice,
  and behind it are the last lines and a report to copy.
- "Nothing was changed" is only said by `changed.rs`, never by a text of an error. If it is not certain, say that.
- What a server sends is foreign: names, sizes and pixels are checked before anything is made of them, and its words are
  never markup. No key or password stands in the arguments of a command, `curl` reads it.
- What was found before a job is a question (`Ask`). A check that does not work finds nothing and stops nobody.
- No answer is not "up to date". Say who did not answer, and keep what was known.
- No error is lost: `background` gives a `Result`, also after a panic, and whoever calls it says what went wrong.
- An update changes `flake.lock` only after a build that worked. Commits of others can bring another one, but only when
  somebody gets them, and one that is in no commit stays. Nothing is ever committed or pushed, except for the dots
  after somebody has asked for it.
- Two things in the configuration are written: files with switches, one value at a time, and lists of programs, one line
  at a time. They have `# nix-manager: switches` or `# nix-manager: programs` at their top, and no other `.nix` file is
  touched. A changed file is read again, and nothing is written if more than this value or line is different. Everything
  that is written goes through `Edit`. A new file is made known with `git add`, never with `-N`.
- The pages Programs and System show what stands in these files, and nothing else of the configuration. Whoever writes
  the configuration decides what is a program and what is a switch. No option is known here by its name, except for the
  theme of the boot splash, which has a preview.
- The repository of the dots also has other things in it: what lies outside of `config/` only changes with the commits of
  others, which the page says, and is never sent without a yes. No commit is ever rewritten, and what is replaced goes into the copies. Git replaces what it ignores
  without a word, so every merge says `--no-overwrite-ignore`.
- The helper trusts nothing it is given, and does as little as possible. Think twice before you add a command.
- Things put into a `FlowBox` go through `insert`, or the keyboard gets stuck on them.
- Nothing moves that is not the thing itself. A page is built once and then only updated: scroll position, focus and
  typed text stay. It fills the window, and only the inside of a pane scrolls. What comes later has its room from the
  start.
- A page has no state of its own. What somebody chooses goes into `App::choices`, then `App::changed` says what is
  different, and `Living::update` shows it. Never hold a `RefCell` while you change a widget that can answer.
- What can be done with a page stands in the bar below it, the best action last: `Living::bar` returns it as a value.
  Something for the page as a whole, like "Check", stands at the right of its `Head`. That something has worked is said
  by the button itself (`App::answer`), everything else that is said in passing by a message (`App::tell`).
- A list of many things is a `List`. Its rows have a key, and their order never changes under the mouse. A row that
  opens says so with `Row::opens`, and what is below it are rows of the list as well. No row ever gets taller. Its
  search is a `Seek`, flat in the first row of the pane, so that Ctrl+F, "/" and Esc work.
- A new job needs its words in `Name::of` (`spot.rs`), short enough for the sidebar.
- One `primary` button per page, and one for the program that is chosen. The window stays usable at half and a third of
  a monitor, and at the 460 px of the side panel.
- Check a page in both styles, Console first.
- Everything in the repository is short, plain English: interface, code, documents and commit messages. No personal data,
  and nothing about any private configuration.

## Try it without risk

`NIX_MANAGER_HELPER=/path/to/script` replaces the helper in debug builds, so that nothing is switched. `root.rs`
says what the script has to print. Everything else is real: "Clean up" deletes at once.

`NIX_MANAGER_DOTS=/some/file` replaces `/etc/dots.conf` in debug builds. Two clones of a bare repository are enough to
try the dots.

`NIX_MANAGER_FILM=/some/folder` saves the first pictures of the window in debug builds, and a report that shows what
flickers. Look at it after every change to an animation.

`NIX_MANAGER_PLACES=/some/file` writes down in debug builds where the named parts of the window are, after every picture
in which one of them is somewhere else. Use it to prove that nothing moves. A widget takes part as soon as it has a name
that starts with a small letter (`set_widget_name`); panes, heads and the bar have one.

`NIX_MANAGER_COMPUTER=/some/folder` lets debug builds read `/proc`, `/sys` and `/run` from there. So a computer with
other parts can be tried, or one that is hot.

## When Nix says something new

Add what it said to `src/engine/failures.txt`, short and without private names, and a rule to `reasons.rs`. Then write
the answers with `NIX_MANAGER_BLESS=1 cargo test`, and read every line that has changed. To try whole logs:
`NIX_MANAGER_LOGS=/some/folder cargo test -- --ignored logs --nocapture`.

## Commands

```bash
nix develop
cargo run --bin nix-manager-tui
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt
nix flake check
nix build .#legacyPackages.x86_64-linux.vm-test   # switches for real, in a virtual machine
```

After a change to the plugin: `noctalia plugins lint noctalia/nix-manager`. New texts go into every file of
`translations/`.

Run the last command above after every change to `src/helper.rs` or `nix/nixos.nix`.
After one to `nix/programs.nix` or `nix/switches.nix`: `nix build .#checks.x86_64-linux.lists`.
