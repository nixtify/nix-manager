//! The first file of a kind, such as the list of programs: what it takes, and making it.

use super::{app::App, menu::Menu};
use crate::engine::marked::Proposal;

/// What is still to do, in words.
pub fn lines(proposal: &Proposal) -> Vec<String> {
    let first = if proposal.is_made {
        format!("{} is there, but nothing leads to it. Add this line to the file next to it:", proposal.name)
    } else {
        let name = &proposal.name;
        format!(
            "Enter makes an empty one: {name}. After that, this line leads to it, in the file next to it:"
        )
    };
    vec![first, String::new(), proposal.line.clone()]
}

/// Asks, then makes the file. If it is there already, somebody may have written the line in the meantime.
pub fn make(app: &mut App, proposal: Proposal) {
    if proposal.is_made {
        return app.load(false);
    }
    let Some(place) = app.data.place.clone() else { return };
    let title = format!("Make {}?", proposal.name);
    let text = format!("After that, the file next to it needs this line: {}", proposal.line);
    let make = move |app: &mut App| match proposal.make(&place) {
        Ok(()) => {
            app.tell(format!("Made {}", proposal.name), false);
            app.load(false);
        }
        Err(error) => app.tell(format!("{error:#}"), true),
    };
    app.menu = Some(Menu::confirm(title, text, "Make it", make));
}
