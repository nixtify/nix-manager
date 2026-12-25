//! What takes how much room, and what can go.

use std::rc::Rc;

use gtk::{Align, prelude::*};

use super::{
    App,
    drawings::{self, Part},
    widgets::{
        Section, button, card, clear, column, columns, insert, label, line, paragraph, px, setting, spinner,
        titled,
    },
    words,
};
use crate::{
    engine::usage::Part as Owner,
    paths,
    theme::{Color, Palette},
};

type Paint = fn(&Palette) -> Color;

pub fn fill(app: &Rc<App>, content: &gtk::Box) {
    clear(content);
    app.weigh();
    let data = app.data.borrow();
    let usage = &data.usage;
    let top = line(12.0);
    let words = column(4.0);
    words.set_hexpand(true);
    let title =
        if usage.total > 0 { format!("Nix uses {}", words::size(usage.total)) } else { "Storage".into() };
    words.append(&paragraph(&title, &["title"]));
    let left = data
        .disk
        .map(|disk| format!("{} of {} are left on the disk", words::size(disk.left), words::size(disk.size)));
    words.append(&paragraph(&left.unwrap_or_default(), &["dim"]));
    top.append(&words);
    if app.busy.weighing.get() {
        top.append(&spinner());
        top.append(&label("Measuring", &["caption"]));
    }
    content.append(&top);

    if usage.total > 0 {
        let parts: [(&str, u64, Paint); 5] = [
            ("Your system", usage.system, |palette| palette.primary),
            ("Older generations", usage.older, |palette| palette.primary.mix(palette.surface, 0.4)),
            ("Your programs", usage.programs, |palette| palette.primary.mix(palette.surface, 0.65)),
            ("Other things in use", usage.other, |palette| palette.on_surface_variant),
            ("Not needed", usage.free, |palette| palette.error),
        ];
        let card = card(16.0);
        let bar =
            parts.iter().map(|(name, size, color)| Part { name: (*name).into(), size: *size, color: *color });
        card.append(&drawings::bar(bar.collect(), 22.0));
        let legend = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(px(24.0) as u32)
            .row_spacing(px(8.0) as u32)
            .max_children_per_line(5)
            .homogeneous(true)
            .build();
        for (name, size, color) in parts {
            insert(&legend, &drawings::legend(name, &words::size(size), color));
        }
        card.append(&legend);
        content.append(&titled("In the store", None, &card));
    }

    let section = Section::new(content, "Make room");
    let cleaning = Rc::clone(app);
    let has_old = usage.free > 1_000_000 || usage.total == 0;
    let clean =
        button("sparkles", "Clean up", if has_old { &["primary"] } else { &[] }, move || cleaning.clean_up());
    clean.set_sensitive(!app.is_working());
    let text = match usage.free {
        ..1_000_000 if usage.total > 0 => "Nothing to delete. Removing old generations frees more".into(),
        free if usage.total > 0 => format!("Deletes {} that nothing uses", words::size(free)),
        _ => "Deletes what nothing uses".to_string(),
    };
    section.add(&setting("Clean up", &text, &clean));
    let linking = Rc::clone(app);
    let optimise = button("link", "Optimise", &[], move || linking.optimise());
    optimise.set_sensitive(!app.is_working());
    let text = if usage.is_optimised {
        "Your system already does this after every build"
    } else {
        "Stores identical files only once. This can take a few minutes"
    };
    section.add(&setting("Optimise", text, &optimise));

    let mut parts = Vec::new();
    let biggest =
        usage.contents.get(&Owner::System).map(|content| content.largest.as_slice()).unwrap_or_default();
    if !biggest.is_empty() {
        let part = column(18.0);
        let section = Section::new(&part, "The largest packages of your system");
        let largest = biggest.first().map_or(1, |item| item.size).max(1);
        for item in biggest.iter().filter(|item| item.name != "source").take(12) {
            let (name, version, size) = (&item.name, item.versions.join(", "), &item.size);
            let row = line(12.0);
            row.add_css_class("line");
            let words = line(8.0);
            words.append(&label(name, &[]));
            words.append(&label(&version, &["caption", "version"]));
            words.set_hexpand(true);
            row.append(&words);
            let meter = drawings::meter(*size as f64 / largest as f64);
            meter.set_size_request(px(120.0), -1);
            row.append(&meter);
            let size = label(&words::size(*size), &["caption", "version"]);
            size.set_width_chars(9);
            size.set_xalign(1.0);
            row.append(&size);
            section.add(&row);
        }
        parts.push((12, part.upcast()));
    }
    if !usage.holders.is_empty() {
        let part = column(10.0);
        let section = Section::new(&part, "Other things that are in use");
        for holder in usage.holders.iter().take(12) {
            let place = holder.link.places.first().map(|place| place.display().to_string());
            let (link, size) = (&place.unwrap_or_default(), &holder.alone);
            let row = line(12.0);
            row.add_css_class("line");
            let shown = if link.starts_with('/') { paths::display(link.as_ref()) } else { link.clone() };
            let name = label(&shown, &[]);
            name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            name.set_tooltip_text(Some(link));
            name.set_hexpand(true);
            row.append(&name);
            let size = label(&words::size(*size), &["caption", "version"]);
            size.set_valign(Align::Center);
            row.append(&size);
            section.add(&row);
        }
        let text = "A link to a build, such as “result” in a project, keeps everything the build needs. To get the room back, delete the link and clean up.";
        part.append(&paragraph(text, &["caption"]));
        parts.push((12, part.upcast()));
    }
    content.append(&columns(parts));
}
