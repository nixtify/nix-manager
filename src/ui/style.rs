//! The style sheet, written from the theme so that shape and size follow it as well.

use crate::theme::Theme;

/// Size of ordinary text at 100%. The interface only takes sizes at which this is a whole number of pixels.
pub const BODY: f32 = 14.0;
/// Size of everything that stands beside it.
pub const CAPTION: f32 = 13.0;

// Lengths at 100% for what the style sheet cannot place.

/// Width of the sidebar: with symbols only, and with words.
pub const SIDEBAR: (f32, f32) = (60.0, 204.0);
/// The words in the bar have at least this much room before its buttons get shorter.
pub const WORDS: f32 = 190.0;
/// How far a message is above the bar and above the next one.
pub const ABOVE: f32 = 14.0;
/// Letters in a line of a message.
pub const READABLE: i32 = 64;
/// Between the parts of a page.
pub const GAP: f32 = 20.0;
/// How tall the title of a pane is. The line of its frame goes through the middle.
pub const ROW: f32 = 26.0;
/// From the frame of a pane to what is inside, and to its title.
pub const INSIDE: (f32, f32) = (16.0, 12.0);
/// A pane that scrolls keeps at least this much for it.
pub const LEAST: f32 = 96.0;
/// How strong the colors are behind lines that came and lines that went.
pub const TINTS: (f32, f32) = (0.1, 0.14);
/// The sign in front of a line of a file.
pub const SIGN: f32 = 16.0;
/// Above and below each of its lines, and above the next file.
pub const AIR: (f32, f32) = (3.0, 16.0);
/// How much brighter the chosen row is than a card.
pub const CHOSEN: f32 = 0.13;
/// How far the text of a row is inside of it.
pub const INSET: f32 = 8.0;
/// Height of questions about many files at most. Half a row says that there are more.
pub const QUESTIONS: f32 = 176.0;
/// Where more is hidden, this much fades out.
pub const SOFT: f32 = 22.0;

pub fn sheet(theme: &Theme, scale: f32) -> String {
    let p = &theme.palette;
    let px = |value: f32| format!("{}px", (value * scale).round().max(1.0));
    let radius = |value: f32| format!("{}px", (value * scale * theme.corners).round());
    // Fully round shapes turn square together with everything else.
    let pill = |size: f32| format!("{}px", (size * scale * theme.corners.min(1.0)).round());
    // With the borders of its buttons, so that the bar is as tall without any.
    let dock = format!("{}px", (42.0 * scale).round() + 2.0);
    let card_border = if theme.borders { p.outline.to_string() } else { "transparent".into() };
    let speed = if theme.animations { "120ms ease-out" } else { "0ms" };
    let turn = if theme.animations { "900ms" } else { "0ms" };
    // A row that can hold a button of the height of a row, with its border.
    let held = format!("{}px", (ROW * scale).round() + 2.0);
    let font =
        theme.font.as_ref().map(|name| format!("font-family: \"{name}\", sans-serif;")).unwrap_or_default();

    format!(
        r#"
/* Dialogs that GTK brings along. */
window {{ background: {surface}; color: {on_surface}; }}
headerbar, .sidebar {{ background: {low}; color: {on_surface}; }}
.view, columnview, listview {{ background: {surface}; color: {on_surface}; }}

window.tool {{ background: transparent; color: {on_surface}; font-size: {body}; {font} }}
window.tool.plain {{ background: {surface}; }}
.tool label, .tool image {{ -gtk-icon-shadow: none; text-shadow: none; }}
.scrim {{ background: rgba(0, 0, 0, 0.45); }}

.panel {{ background: {surface}; border: 1px solid {outline}; border-radius: {r_panel}; }}
.plain .panel {{ border: none; border-radius: 0; }}
.sidebar {{ background: {low}; border-right: 1px solid {outline}; padding: {space_m}; }}
.overlay .sidebar {{ border-radius: {r_panel_inner} 0 0 {r_panel_inner}; }}
.page {{ padding: {space_l}; }}
.dock {{ background: {low}; border-top: 1px solid {outline}; padding: {space_m} {space_l}; min-height: {dock}; }}
.dock button {{ min-height: {control_l}; padding: 0 {space_l}; }}
.dock button.primary {{ min-width: {best}; }}
.dock button.tight {{ padding: 0 {space_m}; }}
.dock button.primary.tight {{ min-width: 0; padding: 0 {card}; }}
.dock button.icon {{ min-width: {control}; min-height: {control}; padding: 0; }}
.dock button.bare {{ min-width: {control_l}; padding: 0; }}
progressbar.edge > trough, progressbar.edge > trough > progress {{ min-height: {thin}; border-radius: 0; }}
.message {{
  background: {highest}; border: 1px solid {outline}; border-radius: {r_lg}; padding: {space_s} {card};
  box-shadow: 0 {space_xs} {space_m} rgba(0, 0, 0, 0.35);
}}
.message.wrong {{ border-color: {error}; }}
.message.wrong > widget {{ color: {error}; }}


button.sample {{ background: {surface}; border: 2px solid transparent; border-radius: {r_lg}; padding: {space_m} {space_xs} {space_s}; }}
button.sample:hover {{ background: {surface}; color: {on_surface}; border-color: {outline}; }}
button.sample:checked {{ background: {surface}; color: {on_surface}; border-color: {primary}; }}
button.sample:checked .caption {{ color: {primary}; opacity: 1; font-weight: 600; }}
.rows {{ padding: {space_xs} 0 {space_m}; }}
.rows > separator {{ margin: {space_s} 0; }}

/* The side panel. */
.slim .panel {{ box-shadow: 0 {space_xs} {space_l} rgba(0, 0, 0, 0.4); }}
.slim .scrim {{ border-radius: {r_panel}; }}
.slim .page {{ padding: {card}; }}
.slim .dock {{ padding: {space_m} {card}; }}
.slim .dock button:not(.bare) {{ padding: 0 {space_m}; }}
.slim .dock button.primary {{ min-width: 0; padding: 0 {card}; }}
.strip {{ background: {low}; border-bottom: 1px solid {outline}; padding: {space_s}; }}
.strip button.nav {{ padding: 0 {space_s}; }}

.brand {{ font-size: {header}; font-weight: 700; }}
.title {{ font-size: {display}; font-weight: 700; }}
.heading {{ font-size: {title}; font-weight: 700; }}
.dim {{ color: {variant}; }}
.caption {{ font-size: {caption}; color: {variant}; }}
button .caption {{ color: inherit; opacity: 0.75; }}
/* Heat stays red, also on what can be pressed. */
button .caption.bad {{ color: {error}; opacity: 1; }}
.section {{ font-size: {caption}; font-weight: 600; color: {variant}; }}
.accent {{ color: {primary}; }}
.good {{ color: {tertiary}; }}
.bad {{ color: {error}; }}

.card {{ background: {container}; border: 1px solid {card_border}; border-radius: {r_xl}; padding: {card}; }}
separator {{ background: {outline}; min-height: 1px; }}
/* The color comes up slowly, so that the title stands in the frame without a corner around it. */
framed > .fill, pane > .fill {{ background: linear-gradient(to bottom, {surface}, {low} {fade}); border-radius: {r_md}; }}
.card.framed {{ background: transparent; border-color: {frame}; border-radius: {r_md}; padding: {space_l} {card} {card}; }}
framed > .head {{ padding: 0 {space_m}; }}
framed > .head > .section, framed > .head > .aside, pane.console > .section, pane.console > .aside {{ padding: 0 {space_s}; }}
framed > .head > .section, pane.console > .section {{ font-family: monospace; text-transform: lowercase; color: {secondary}; }}
.card separator {{ margin: {space_s} 0; }}
pane > .card {{ padding: 0; }}
lanes {{ padding-top: {space_xs}; }}
pane .content {{ padding-bottom: {space_m}; }}
shelf {{ outline: none; }}
shelf > * {{ outline: 2px solid transparent; outline-offset: -2px; border-radius: {r_md}; }}
shelf:focus-visible > .chosen {{ outline-color: {secondary}; }}
shelf.choosing > :hover, shelf > .opens:hover, shelf > .below:hover {{ background: {low}; }}
/* What belongs to the row above stands a little further in. */
shelf > .below > .chevron {{ margin-right: {space_m}; }}
shelf.choosing > .part:hover {{ background: transparent; }}
shelf > .part {{ color: {on_surface}; font-weight: 700; }}
shelf > .part > * {{ margin-bottom: {space_xs}; }}
/* At half the height of the words. */
shelf > .part > separator {{ margin-bottom: {space_m}; }}
shelf.choosing > .chosen {{ background: {chosen}; }}
/* Where nothing can be chosen, this only says where the keyboard is. */
shelf.opening:focus > .chosen {{ background: {chosen}; }}
shelf.choosing > .chosen, shelf.choosing > .chosen .caption {{ color: {on_surface}; }}
.tabs button {{ background: transparent; border-color: transparent; color: {variant}; min-height: {row}; }}
.tabs button:hover {{ background: {hover}; color: {on_hover}; }}
.tabs button:checked {{ background: {container}; border-color: {outline}; color: {on_surface}; }}
.source {{ border-bottom: 1px solid {outline}; padding: {space_xs} 0; }}
.source.still {{ color: {variant}; }}
.choice {{ padding: {space_s} 0; }}
.choice .choice {{ padding: {space_xs} 0; }}
.choice .details {{ padding-bottom: 0; }}
.switches > .group:first-child {{ padding-top: {space_s}; }}
.group {{ padding: {space_l} 0 {space_s} 0; }}
.takes {{ min-height: {held}; margin-top: {space_m}; border-top: 1px solid {outline}; padding: {space_s} 0; }}
.takes.blank {{ border-color: transparent; }}
.chevron {{ transition: transform {speed}; }}
.chevron.down {{ transform: rotate(90deg); }}
@keyframes turn {{ to {{ transform: rotate(1turn); }} }}
.turning widget {{ animation: turn {turn} linear infinite; }}
.after {{ color: {variant}; }}
.removed .after {{ color: {error}; }}
.parts button {{ background: transparent; border-color: transparent; font-weight: 400; padding: {space_xs} {space_s}; }}
.parts button:hover {{ background: {low}; color: {on_surface}; }}
.parts {{ padding-bottom: {space_m}; }}
.parts button:checked {{ background: {chosen}; color: {on_surface}; border-color: transparent; }}
.package {{ padding: 0 {space_s}; min-height: {row}; }}
.package:hover .copies {{ color: {on_surface}; }}
.copies {{ color: {variant}; }}
.keepers {{ padding-bottom: {space_s}; border-bottom: 1px solid {outline}; }}
.gain {{ padding: {space_xs} {space_s}; border-radius: {r_md}; }}
.gain:hover {{ background: {low}; }}
.gain button {{ background: transparent; }}
.foot {{ padding: {space_s}; }}
.tabs {{ border: 1px solid {outline}; border-radius: {r_md}; padding: {tab}; }}

button {{
  background: {container}; color: {on_surface}; border: 1px solid {outline}; border-radius: {r_md};
  min-height: {control}; min-width: 0; padding: 0 {space_m};
  box-shadow: none; outline: none; font-weight: 500;
  transition: background {speed}, color {speed}, border-color {speed};
}}
button:hover {{ background: {hover}; color: {on_hover}; border-color: transparent; }}
button:active, button:checked {{ background: {primary}; color: {on_primary}; border-color: {primary}; }}
button:focus-visible {{ outline: 2px solid {secondary}; outline-offset: 1px; }}
lane.chosen {{ outline: 2px solid {secondary}; outline-offset: 4px; border-radius: {r_md}; }}
button:disabled {{ opacity: 0.5; }}
.card button {{ background: {surface}; }}
.card button:hover {{ background: {hover}; color: {on_hover}; }}
.card button:active, .card button:checked {{ background: {primary}; color: {on_primary}; }}
button.primary, .card button.primary {{ background: {primary}; color: {on_primary}; border-color: transparent; font-weight: 600; }}
button.primary:hover, .card button.primary:hover {{ background: {hover}; color: {on_hover}; }}
button.danger, .card button.danger {{ background: {error}; color: {on_error}; border-color: transparent; }}
button.danger:hover, .card button.danger:hover {{ background: {hover}; color: {on_hover}; }}
button.ghost, .card button.ghost {{ background: transparent; border-color: transparent; }}
button.ghost:hover, .card button.ghost:hover {{ background: {hover}; color: {on_hover}; }}
button.icon {{ padding: 0; min-width: {control}; }}
button.nav {{ background: transparent; border-color: transparent; color: {variant}; padding: 0 {space_m}; }}
button.nav:hover {{ background: {hover}; color: {on_hover}; }}
button.nav:checked {{ background: {primary}; color: {on_primary}; }}
/* The place for the job. */
button.spot.running:not(:checked):not(:hover), button.spot.done:not(:checked):not(:hover) {{ color: {on_surface}; }}
button.spot.failed:not(:checked):not(:hover) {{ color: {error}; }}
.dock button.spot {{ padding: 0; min-width: {control}; min-height: {control}; }}
.compact button {{ padding: 0; min-width: {control_l}; }}

.segments button {{ border-radius: 0; margin-left: -1px; padding: 0 {space_m}; }}
.segments button:first-child {{ border-radius: {r_md} 0 0 {r_md}; margin-left: 0; }}
.segments button:last-child {{ border-radius: 0 {r_md} {r_md} 0; }}

switch {{
  background: {outline}; border: 1px solid {outline}; border-radius: {track}; outline: none;
  min-width: {switch_width}; min-height: {switch_height}; box-shadow: none; padding: 0;
  transition: background {speed};
}}
switch:hover {{ border-color: {hover}; }}
switch:checked {{ background: {primary}; border-color: {primary}; }}
switch:focus-visible {{ outline: 2px solid {secondary}; outline-offset: 1px; }}
switch > image {{ opacity: 0; min-width: 0; min-height: 0; }}
switch > slider {{
  background: {on_surface}; border: none; box-shadow: none; border-radius: {thumb_radius};
  min-width: {thumb}; min-height: {thumb}; margin: {inset};
}}
switch:checked > slider {{ background: {on_primary}; }}

entry, spinbutton {{
  background: {surface}; color: {on_surface}; border: 1px solid {outline}; border-radius: {r_md};
  min-height: {control}; padding: 0 {space_m}; box-shadow: none; outline: none; caret-color: {primary};
}}
entry:hover {{ border-color: {hover}; }}
entry:focus-within {{ border-color: {primary}; }}
entry selection, label > selection {{ background: {primary}; color: {on_primary}; }}

checkbutton {{ padding: {space_xs} 0; outline: none; }}
checkbutton > check {{
  background: {surface}; border: 1px solid {outline}; border-radius: {r_sm}; min-width: {thumb}; min-height: {thumb};
  box-shadow: none; color: transparent; margin-right: {space_s}; -gtk-icon-size: {thumb};
}}
checkbutton:hover > check {{ border-color: {hover}; }}
checkbutton > check:checked {{ background: {primary}; border-color: {primary}; color: {on_primary}; }}
checkbutton:focus-visible > check {{ outline: 2px solid {secondary}; outline-offset: 1px; }}

dropdown > button {{ padding: 0 {space_m}; }}
dropdown arrow {{ color: inherit; min-width: {space_l}; min-height: {space_l}; }}
popover {{ font: inherit; }}
popover > contents {{
  background: {container}; color: {on_surface}; border: 1px solid {outline}; border-radius: {r_lg};
  padding: {space_xs}; box-shadow: 0 2px 8px rgba(0, 0, 0, 0.35);
}}
popover > arrow {{ background: transparent; border: none; }}
popover .view, popover scrolledwindow, popover listview {{ background: transparent; color: {on_surface}; }}
popover listview > row {{ border-radius: {r_md}; padding: {space_xs} {space_s}; min-height: {row}; }}
popover listview > row > box {{ border-spacing: {space_s}; }}
popover listview > row:focus-visible {{ outline: 2px solid {secondary}; outline-offset: -2px; }}
popover listview > row:hover {{ background: {hover}; color: {on_hover}; }}
popover listview > row:selected {{ background: {primary}; color: {on_primary}; }}
tooltip {{ background: {highest}; color: {on_surface}; border: 1px solid {outline}; border-radius: {r_md}; box-shadow: none; }}
tooltip label {{ padding: {space_xs}; }}

progressbar > trough {{ background: {highest}; border: none; border-radius: {bar_radius}; min-height: {bar}; min-width: 0; }}
progressbar > trough > progress {{ margin: 0; background: {primary}; border: none; border-radius: {bar_radius}; min-height: {bar}; min-width: 0; }}

list {{ background: transparent; color: inherit; }}
list > row {{ background: transparent; color: inherit; border-radius: {r_lg}; padding: 0; outline: none; }}
list > row:focus-visible {{ outline: 2px solid {secondary}; outline-offset: -2px; }}
.item {{ padding: {space_s} {space_m}; border-radius: {r_lg}; border: 1px solid transparent; }}
row:hover .item {{ background: {container}; }}
.item.open {{ background: {container}; border-color: {card_border}; }}
.badge {{ font-size: {mini}; font-weight: 600; color: {variant}; border: 1px solid {outline}; border-radius: {r_sm}; padding: 0 {space_xs}; }}
.badge.new {{ color: {on_primary}; background: {primary}; border-color: {primary}; }}
.badge.good {{ color: {tertiary}; border-color: {tertiary}; }}
.badge.mild {{ color: {secondary}; border-color: {secondary}; }}
.badge.stale {{ color: {on_error}; background: {error}; border-color: {error}; }}

.sheet {{ background: {surface}; border: 1px solid {outline}; border-radius: {r_panel}; padding: {space_xl}; }}
.notice {{ background: {error_tint}; border: 1px solid {error}; border-radius: {r_md}; padding: {space_s} {space_m}; }}
.notice.mild {{ background: {container}; border-color: {secondary}; }}

flowbox, flowboxchild {{ padding: 0; margin: 0; background: transparent; }}
.line {{ padding: {space_xs} 0; min-height: {control}; }}
.version {{ font-variant-numeric: tabular-nums; }}
.quiet {{ color: {variant}; }}
.diff {{ padding: {space_xs} {space_s}; border-radius: {r_md}; }}
.diff:hover {{ background: {surface}; }}
.diff .sign {{ min-width: {space_m}; font-weight: 700; }}
.diff.heads {{ color: {secondary}; font-weight: 700; }}
.diff.heads:hover, .diff.gap:hover {{ background: transparent; }}
.diff.added {{ background: {good_tint}; }}
.diff.removed {{ background: {error_tint}; }}
.added .sign, label.added, .filters .added {{ color: {tertiary}; }}
.removed .sign, label.removed, .filters .removed {{ color: {error}; }}
.changed .sign, label.changed, .filters .changed {{ color: {secondary}; }}
.diff .more, .diff .less {{ color: {variant}; }}
.filters button {{ background: transparent; border-color: transparent; min-height: {row}; padding: 0 {space_s}; font-size: {caption}; }}
.filters button:hover {{ background: {hover}; color: {on_hover}; }}
.filters button:checked {{ background: {container}; border-color: {outline}; }}
.filters button.all:checked {{ color: {on_surface}; }}
/* Programs. */
.wanted {{ padding: 0 {space_s}; min-height: {row}; }}
.wanted.off label {{ color: {variant}; }}
.wanted.off button label {{ color: inherit; }}
.wanted .gone {{ text-decoration: line-through; }}
.wanted .face {{ color: {outline}; }}
.wanted.chosen .face {{ color: {variant}; }}
.wanted.off .face {{ opacity: 0.6; }}
.wanted button {{ min-height: {mark_row}; padding: 0 {space_s}; }}
.wanted button.badge {{ font-size: {caption}; }}
.wanted button.badge.new:hover {{ background: {hover}; color: {on_hover}; }}
.wanted button.act {{ background: {container}; color: {on_surface}; opacity: 0; }}
.wanted:hover button.act, .wanted.new.chosen button.act {{ opacity: 1; }}
.wanted button.act:hover {{ background: {hover}; color: {on_hover}; }}
.wanted.offers:hover .sign {{ opacity: 0; }}
.top {{ padding: {space_s} 0 {space_m}; }}
.top .face {{ color: {outline}; }}
.top .about {{ margin: {space_s} 0 0; }}
.acts {{ margin: {space_m} 0 0; }}
.selected {{ padding: 0 0 {space_s}; }}
.selected > .heading {{ margin-bottom: {space_xs}; }}
picture:focus-visible {{ outline: 2px solid {secondary}; outline-offset: 1px; }}
.gallery {{ margin: 0 0 {space_m}; }}
.shot, .card.framed.shot {{ padding: {space_m}; }}
/* What somebody wrote stays as it is. */
framed > .head > .section.words {{ text-transform: none; }}
.turns button {{ background: transparent; border-color: transparent; padding: 0; min-width: {row}; }}
.turns button:hover {{ background: {hover}; color: {on_hover}; }}
/* Most pictures are there before anybody has read that. */
@keyframes late {{ from {{ opacity: 0; }} }}
.late {{ animation: late 150ms 400ms backwards; }}
/* The frame of the picture is the only line around it. */
.sheet.large {{ border: none; padding: {space_m}; }}
.facts {{ padding: {space_xs} 0; }}
/* The line is as high with a button as without. */
.facts button {{ margin: calc(-1 * {space_s}) 0; }}
.links {{ padding: {space_s} 0 {space_m}; }}
.fold {{ min-height: {row}; }}
.folded {{ padding: {space_xs} 0 {space_m}; }}
.fact-line {{ min-height: {row}; }}
.warning {{ border-left: {edge} solid {on_surface}; padding: 0 0 0 {space_m}; margin: 0 0 {space_m}; }}
.warning.wrong {{ border-color: {error}; }}
.step {{ margin-top: {space_l}; }}
/* Lists of changes, sources and generations. */
.diff label {{ min-height: 0; }}
.diff .new {{ color: {tertiary}; }}
.diff .old {{ color: {error}; }}
/* As in a terminal: no frame, only a line below it that is lit while somebody types. */
.seek {{ color: {variant}; padding: 0 {space_s} {space_xs} {space_s}; margin-bottom: {space_xs}; border-bottom: 1px solid {outline}; }}
.seek entry, .seek entry:hover, .seek entry:focus-within {{ background: transparent; border-color: transparent; padding: 0; min-height: {row}; }}
.seek:focus-within {{ color: {primary}; border-color: {variant}; }}
framed > .head > dropdown.aside, pane.console > dropdown.aside {{ padding: 0; }}
dropdown.aside > button {{ background: transparent; border-color: transparent; min-height: {row}; padding: 0 {space_xs}; font-size: {caption}; }}
dropdown.aside > button:hover {{ background: {hover}; color: {on_hover}; }}
dropdown.aside > button:checked:not(:hover) {{ color: {on_surface}; }}
button.small {{ min-height: {row}; padding: 0 {space_s}; font-size: {caption}; }}
.inside {{ padding: {space_xs} 0 {space_m} 0; }}
.moment {{ border-radius: {r_md}; padding: 0 {space_s} 0 0; }}
.moment:hover, .moment.opened {{ background: {surface}; }}
.moment checkbutton {{ opacity: 0.6; }}
checkbutton.mark > check {{ margin: 0; }}
.moment:hover checkbutton, .moment checkbutton:checked, .moment checkbutton:focus-within, .marking checkbutton {{ opacity: 1; }}
.leaving label {{ color: {variant}; }}
.mono {{ font-family: monospace; font-size: {caption}; }}
.excerpt {{ font-family: monospace; font-size: {caption}; color: {variant}; }}
.empty {{ padding: {space_xl} 0; color: {variant}; }}
.empty .heading {{ color: {on_surface}; }}
.figure {{ font-size: {header}; font-weight: 700; font-variant-numeric: tabular-nums; }}
logo {{ color: {primary}; }}

/* Overview */
.key {{ font-size: {caption}; font-weight: 600; }}
.data {{ color: {variant}; }}
.fact {{ color: {secondary}; font-weight: 600; }}
.second, .lamps {{ color: {secondary}; }}
.title.large {{ font-size: {huge}; }}
button.way {{ background: transparent; border: none; padding: 0; font-weight: 400; border-radius: {r_md}; }}
button.way:hover {{ background: transparent; color: {on_surface}; }}
button.way:hover .fill {{ background: linear-gradient(to bottom, {surface}, {container} {fade}); }}
button.way:hover .framed {{ border-color: {hover}; }}
button.way:hover .head > .section, button.way:hover .key {{ color: {hover}; }}
/* A block like those of the bars says that this is what waits for somebody. */
.way.marked .head > .section, .way.marked .key {{
  color: {primary}; padding-right: calc(2 * {space_s} + {mark});
  background: linear-gradient(currentColor, currentColor) no-repeat calc(100% - {space_s}) 50% / {mark} {mark};
}}
.way.marked .key {{ padding-right: calc({space_s} + {mark}); background-position: 100% 50%; }}
button.way.filled {{
  background: {container}; border: 1px solid {card_border}; border-radius: {r_xl}; padding: {card};
}}
button.way.filled:hover {{ background: {hover}; color: {on_hover}; border-color: transparent; }}
.way.filled:hover .dim, .way.filled:hover .data {{ color: inherit; opacity: 0.75; }}
.way.filled:hover .mono, .way.filled:hover .lamps, .way.filled:hover .fact, .way.filled:hover .key {{ color: inherit; }}
.block {{ background: {highest}; color: {on_surface}; border-radius: {r_md}; min-height: {control}; font-size: {caption}; font-weight: 600; font-variant-numeric: tabular-nums; }}
.framed .block {{ font-family: monospace; }}
.block.running {{ background: {secondary}; color: {surface}; }}
.block.next {{ box-shadow: inset 0 0 0 1px {secondary}; }}
.block.rest {{ background: transparent; color: {variant}; }}
.block.none {{ background: transparent; }}
button.shortcut {{ background: {container}; border-color: transparent; }}
.commit {{ padding: {space_xs} 0; }}
.card.keyboard {{ padding-left: {space_s}; padding-right: {space_s}; }}
.card button.shortcut {{ background: transparent; padding: 0 {space_s}; }}
.card button.shortcut:hover {{ background: {hover}; color: {on_hover}; }}
.card button.shortcut.primary {{ background: {primary}; color: {on_primary}; }}
.card button.shortcut.primary:hover {{ background: {hover}; color: {on_hover}; }}
.keys {{ font-family: monospace; font-size: {caption}; opacity: 0.6; }}
.head.wrong > .section {{ color: {error}; }}
.card.wrong {{ color: {error}; border-color: {error}; background: {error_tint}; }}
/* Dots */
.folder {{ padding: 0 {space_s}; min-height: {control}; }}
.folder.faint {{ color: {variant}; }}
.offer {{ padding: 0 {space_s} {space_m}; margin-bottom: {space_s}; border-bottom: 1px solid {outline}; }}
.questions {{ padding: 0 0 {space_m}; margin-bottom: {space_s}; border-bottom: 1px solid {outline}; }}
.questions > viewport > box {{ padding: 0 {space_s}; }}
.questions button:not(:checked):not(:hover) {{ background: transparent; color: {variant}; }}
/* Only the bar has a bright button. */
.questions button:checked {{ background: {highest}; border-color: {outline}; color: {on_surface}; }}
.paper {{ background: transparent; }}
/* Nobody sees these two. But letters are only drawn again where they were, and a part of their soft edge would stay. When
the background is another one, everything is drawn. */
.paper text {{ background: {veil}; }}
.paper.other text {{ background: {other_veil}; }}
verses {{ color: {on_surface}; }}

/* Performance */
canvas {{ font-size: {caption}; font-variant-numeric: tabular-nums; }}
pane.console canvas, pane.console .number, pane.console .figure-now, pane.console .figure-heat {{ font-family: monospace; }}
.number, .figure-now {{ font-size: {caption}; font-weight: 600; font-variant-numeric: tabular-nums; }}
.figure-heat {{ font-size: {caption}; font-variant-numeric: tabular-nums; color: {variant}; }}
.figure-heat.bad, .number.bad {{ color: {error}; }}
.number.none, .figure-now.idle, .idle .number {{ color: {variant}; font-weight: 400; }}
.captioned {{ min-height: {row}; }}
.captioned.low {{ min-height: {low_row}; }}
button.small.icon {{ min-width: {row}; padding: 0; }}
button.grow, .heads button {{ background: transparent; border-color: transparent; color: {variant}; }}
button.grow {{ opacity: 0.6; margin: 0 -{space_s} 0 -{space_xs}; }}
.devices button {{ background: transparent; border-color: transparent; padding: 0 {space_s}; min-height: {row}; }}
.devices button:hover {{ background: {hover}; color: {on_hover}; }}
.devices button:hover label {{ color: inherit; }}
pane.large > .card {{ border-color: {variant}; }}
button.grow:hover, .heads button:hover {{ background: {hover}; color: {on_hover}; opacity: 1; }}
button.grow:focus-visible {{ opacity: 1; }}
.heads {{ padding: 0 {space_s} {space_xs}; }}
.heads button {{ min-height: {row}; padding: 0; font-size: {caption}; font-weight: 400; }}
.heads button.sorted:not(:hover) {{ color: {on_surface}; }}
.program {{ min-height: {program}; padding: 0 {space_s}; }}
.program .name {{ color: {variant}; }}
.program.main .name {{ color: {on_surface}; font-weight: 600; }}
.program.process .name {{ margin-left: {space_m}; }}
.program.foreign {{ opacity: 0.65; }}
.remark {{ box-shadow: inset {edge} 0 0 0 {secondary}; padding: {space_xs} 0 {space_xs} {space_m}; }}

.card button.open, button.open {{ background: transparent; border-color: transparent; padding: 0; font-weight: 400; outline-offset: {space_xs}; }}
.card button.open:hover, button.open:hover {{ background: transparent; color: {primary}; border-color: transparent; }}
.card button.open:active, button.open:active {{ background: transparent; color: {primary}; }}
.details {{ padding: {space_xs} 0 {space_s} {space_l}; }}

.activity {{ color: {primary}; }}
.lane progressbar > trough, .lane progressbar > trough > progress {{ min-height: {hair}; border-radius: {bar_radius}; }}
.percent {{ font-size: {percent}; font-weight: 800; font-variant-numeric: tabular-nums; }}

spinner {{ color: {primary}; min-width: {thumb}; min-height: {thumb}; -gtk-icon-size: {thumb}; }}

scrollbar {{ background: transparent; border: none; }}
scrollbar slider {{ background: {outline}; border: none; border-radius: {bar_radius}; min-width: {scroll}; min-height: {scroll}; margin: 2px; }}
scrollbar slider:hover {{ background: {variant}; }}
scrolledwindow undershoot, scrolledwindow overshoot {{ background: none; }}
"#,
        on_surface = p.on_surface,
        surface = p.surface,
        outline = p.outline,
        low = p.surface_low,
        container = p.surface_container,
        highest = p.surface_highest,
        chosen = p.surface_container.mix(p.on_surface, CHOSEN),
        variant = p.on_surface_variant,
        primary = p.primary,
        on_primary = p.on_primary,
        secondary = p.secondary,
        tertiary = p.tertiary,
        error = p.error,
        on_error = p.on_error,
        hover = p.hover,
        on_hover = p.on_hover,
        frame = p.outline.mix(p.on_surface_variant, 0.25),
        error_tint = p.error.alpha(TINTS.1),
        good_tint = p.tertiary.alpha(TINTS.0),
        veil = p.surface.alpha(0.02),
        other_veil = p.surface.alpha(0.03),
        body = px(BODY),
        mini = px(11.0),
        caption = px(CAPTION),
        title = px(16.0),
        header = px(20.0),
        display = px(26.0),
        huge = px(38.0),
        percent = px(52.0),
        best = px(132.0),
        hair = px(4.0),
        thin = px(3.0),
        tab = px(3.0),
        edge = px(2.0),
        mark = px(7.0),
        space_xs = px(4.0),
        space_s = px(8.0),
        space_m = px(12.0),
        space_l = px(20.0),
        space_xl = px(24.0),
        card = px(16.0),
        fade = px(56.0),
        control = px(34.0),
        control_l = px(42.0),
        row = px(ROW),
        mark_row = px(20.0),
        program = px(30.0),
        low_row = px(21.0),
        r_sm = radius(3.0),
        r_md = radius(6.0),
        r_lg = radius(9.0),
        r_xl = radius(12.0),
        r_panel = radius(16.0),
        r_panel_inner = radius(15.0),
        track = pill(12.0),
        thumb = px(16.0),
        thumb_radius = pill(8.0),
        inset = px(3.0),
        switch_width = px(40.0),
        switch_height = px(22.0),
        bar = px(6.0),
        bar_radius = pill(3.0),
        scroll = px(5.0),
    )
}
