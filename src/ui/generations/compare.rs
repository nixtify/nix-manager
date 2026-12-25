//! What every generation has changed, found out one after the other while somebody looks at them.

use std::{rc::Rc, time::Duration};

use gtk::glib;

use super::super::{
    App,
    page::{Page, What},
};
use crate::engine::{generations, store::Changes};

/// Results come in one by one. The page does not take each of them on its own.
const PAUSE: Duration = Duration::from_millis(250);

/// What a generation changed, seen from the one before.
#[derive(Clone, Debug, PartialEq)]
pub enum Difference {
    Known(Rc<Changes>),
    Gone(String),
}

/// Every generation with the one before: its number and both systems, newest first.
fn pairs(app: &App) -> Vec<(u32, String, String)> {
    let data = app.data.borrow();
    data.generations.windows(2).map(|two| (two[0].number, two[1].path.clone(), two[0].path.clone())).collect()
}

/// Compares every generation with the one before, newest first and one at a time. It stops when the page is left.
pub fn compare(app: &Rc<App>) {
    let all = pairs(app);
    let missing: Vec<_> = {
        let known = app.differences.borrow();
        all.iter().filter(|(number, ..)| !known.contains_key(number)).cloned().collect()
    };
    if missing.is_empty() || app.busy.comparing.replace(true) {
        return;
    }
    let (sender, receiver) = async_channel::unbounded();
    let asked = all.clone();
    std::thread::spawn(move || {
        generations::compare(&missing, &all, |number, result| sender.send_blocking((number, result)).is_ok());
    });
    let app = Rc::clone(app);
    glib::spawn_future_local(async move {
        let pages = [Page::Generations, Page::Updates];
        while let Ok(first) = receiver.recv().await {
            // Some were removed in the meantime, so the rest is compared with others now.
            if pairs(&app) != asked {
                break;
            }
            let found = std::iter::once(first).chain(std::iter::from_fn(|| receiver.try_recv().ok()));
            for (number, result) in found {
                let difference = match result {
                    Ok(changes) => Difference::Known(Rc::new(changes)),
                    Err(error) => Difference::Gone(error.to_string()),
                };
                app.differences.borrow_mut().insert(number, difference);
            }
            app.changed_on(&pages, What::DATA);
            if !pages.contains(&app.page.get()) || app.view.borrow().is_none() {
                break;
            }
            glib::timeout_future(PAUSE).await;
        }
        app.busy.comparing.set(false);
        if pairs(&app) != asked {
            app.changed_on(&pages, What::DATA);
        }
    });
}
