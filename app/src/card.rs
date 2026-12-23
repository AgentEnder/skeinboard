//! One task's card.

use gpui::assets::IconName;
use gpui::component::tag::Tag;
use gpui::{
    AnyElement, BoxShadow, FontWeight, Rgba, SharedString, div, linear_color_stop, linear_gradient, prelude::*, px,
};

use crate::derive::{self, CiShape, Tone};
use crate::kit::{marked, sign};
use crate::model::{Herdr, Ref, Task};
use crate::overlay::tip;
use crate::theme::{BLACK, CLEAR, Palette, WHITE, alpha, lightness, mix};

pub use crate::fonts::MONO;

/// Go to another task's card. Stack chips use it.
pub type Jump = std::rc::Rc<dyn Fn(&str, &mut gpui::App)>;

fn text(s: impl Into<String>) -> SharedString {
    SharedString::from(s.into())
}

/// A lit top edge and a shadowed bottom one, which follow the rounded corners.
/// Both reach a pixel further than they show, because a one-pixel border covers the first.
pub fn bevel(light: f32, dark: f32) -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(2.), alpha(WHITE, light)).inset(),
        BoxShadow::new(px(0.), px(-3.), alpha(BLACK, dark)).inset(),
    ]
}

/// The edge of something that stands up from its panel: the bevel, or under
/// hard edges two tones a pixel wide, lit from the top left.
pub fn raised(p: &Palette, light: f32, dark: f32) -> Vec<BoxShadow> {
    if !p.hard {
        return bevel(light, dark);
    }
    vec![
        BoxShadow::new(px(1.), px(1.), alpha(WHITE, 0.9)).inset(),
        BoxShadow::new(px(-1.), px(-1.), alpha(BLACK, 0.55)).inset(),
        BoxShadow::new(px(-2.), px(-2.), alpha(BLACK, 0.2)).inset(),
    ]
}

/// Beveled cartridge-era lettering: the text over a darker copy of itself a
/// pixel down, and a black one under that. On light panels the shadows would
/// smudge dark text, so it is plain there.
pub fn lettering(text: impl Into<SharedString>, size: f32, p: &Palette) -> gpui::Div {
    if p.light() {
        return letters(text, size, p, p.accent, &[]);
    }
    letters(text, size, p, p.accent_lt, &[(2., alpha(BLACK, 0.65)), (1., p.accent_dk.into())])
}

/// Lettering on a title bar, which is the accent colour.
pub fn bar_lettering(text: impl Into<SharedString>, size: f32, p: &Palette) -> gpui::Div {
    // Light lettering stands off a dark bar on a shadow. Dark lettering needs none.
    if lightness(p.title_ink) < lightness(p.title) {
        return letters(text, size, p, p.title_ink, &[]);
    }
    letters(text, size, p, p.title_ink, &[(1., mix(p.title, BLACK, 0.45).into())])
}

/// Lettering on the header, where the pack gives it a colour of its own.
pub fn strip_lettering(text: impl Into<SharedString>, size: f32, p: &Palette) -> gpui::Div {
    letters(text, size, p, p.strip_ink, &[])
}

/// Heavy text in the pack's heading font, over copies of itself that each sit
/// a few pixels down in their own colour.
fn letters(
    text: impl Into<SharedString>,
    size: f32,
    p: &Palette,
    color: gpui::Rgba,
    under: &[(f32, gpui::Hsla)],
) -> gpui::Div {
    let text = text.into();
    let layer =
        |&(dy, color): &(f32, gpui::Hsla)| div().absolute().left_0().top(px(dy)).text_color(color).child(text.clone());
    div()
        .relative()
        .flex_none()
        .text_size(px(size))
        .line_height(px(size * 1.15))
        .font_weight(FontWeight::EXTRA_BOLD)
        // Few fonts go past bold, and asking one for more gets its regular weight.
        .when_some(p.heading_font, |letters, family| letters.font_family(family).font_weight(FontWeight::BOLD))
        .whitespace_nowrap()
        .children(under.iter().map(layer))
        .child(div().relative().text_color(color).child(text.clone()))
}

/// The small mono chip most of a card is built from.
fn chip(p: &Palette) -> gpui::Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(3.))
        .rounded(px(p.corner(4.)))
        .border_1()
        .border_color(p.line)
        .bg(alpha(BLACK, 0.3))
        .font_family(MONO)
        .text_size(px(10.))
        .text_color(p.ink_dim)
}

#[allow(clippy::too_many_arguments)]
pub fn card(
    t: &Task,
    lane: &str,
    p: &Palette,
    now: i64,
    lit: bool,
    compact: bool,
    see_through: bool,
    skin: Option<AnyElement>,
    jump: &Jump,
    title: AnyElement,
    wait: Option<(String, String)>,
    buttons: Vec<AnyElement>,
) -> AnyElement {
    let (clock, stale) = derive::clock_of(t, lane, now);
    let stacked = t.stack.as_ref().is_some_and(|s| !s.on.is_empty());
    let refs = t.issues.iter().chain(&t.prs);
    // Under its own card's title, a ref with the same one says nothing new.
    let titled = |r: &Ref| lane != "todo" && r.title.as_ref() != Some(&t.title);
    let skinned = skin.is_some();

    div()
        .flex()
        .flex_col()
        .flex_none()
        .px(px(if compact { 8. } else { 10. }))
        .py(px(if compact { 6. } else { 9. }))
        .bg(if skin.is_some() {
            gpui::Background::from(CLEAR)
        } else if see_through {
            gpui::Background::from(mix(p.card, CLEAR, 0.8))
        } else {
            linear_gradient(180., linear_color_stop(p.card, 0.), linear_color_stop(mix(p.card, p.bg, 0.72), 1.))
        })
        .border_1()
        .border_color(if lit {
            p.accent
        } else if skin.is_some() {
            CLEAR
        } else if p.chrome.solid() {
            p.line
        } else {
            p.bg
        })
        .rounded(px(p.radius))
        .when(stacked, |card| card.border_dashed())
        .relative()
        .shadow(if skin.is_some() { vec![] } else { raised(p, 0.08, 0.4) })
        .hover(move |card| {
            // Lifted a pixel, and lit where no picture covers it.
            let card = card.top(px(-1.));
            if skinned {
                return card;
            }
            card.bg(linear_gradient(
                180.,
                linear_color_stop(p.card_hi, 0.),
                linear_color_stop(mix(p.card_hi, p.bg, 0.8), 1.),
            ))
        })
        .children(skin)
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(7.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .text_size(px(if compact { 12. } else { 13. }))
                        .line_height(px(17.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if stacked { p.ink_dim } else { p.ink })
                        .line_clamp(if compact { 1 } else { 2 })
                        .text_ellipsis()
                        .child(title),
                )
                .when(!clock.is_empty(), |top| {
                    top.child(
                        div()
                            .flex_none()
                            .font_family(MONO)
                            .text_size(px(10.))
                            .text_color(if stale { p.mine } else { p.ink_faint })
                            .child(text(clock)),
                    )
                }),
        )
        .children(tags(t, p))
        .children(reasons(t, p))
        .children(stack_row(t, p, jump))
        .child(div().flex().flex_col().gap(px(3.)).mt(px(7.)).children(refs.map(|r| ref_row(r, titled(r), p))))
        .children(foot(t, lane, p, wait, buttons))
        .into_any_element()
}

fn tags(t: &Task, p: &Palette) -> Option<impl IntoElement> {
    if t.priority.is_none() && t.projects.is_empty() && t.labels.is_empty() {
        return None;
    }
    // The kit's tag, dressed as the board's pill. The box around it holds the tooltip.
    let pill = || {
        Tag::new()
            .block()
            .line_height(gpui::phi())
            .px(px(5.))
            .py(px(2.))
            .rounded(px(p.pill()))
            .bg(CLEAR)
            .border_color(p.line)
            .font_family(MONO)
            .text_size(px(10.))
            .text_color(p.ink_faint)
            .overflow_hidden()
            .line_clamp(1)
            .text_ellipsis()
    };
    let tag = |name: String, about: String, pill: Tag| {
        div()
            .id(SharedString::from(name))
            .tooltip(tip(about))
            .flex_none()
            .max_w(px(130.))
            // One line of text. A measuring pass that wraps the name cannot grow the tag.
            .max_h(px(23.))
            .child(pill.max_w(px(130.)).max_h(px(23.)))
    };
    let priority = t.priority.as_ref().map(|pri| {
        let label = marked(derive::priority_icon(pri.rank), pri.name.clone());
        let base = pill().font_weight(FontWeight::SEMIBOLD).text_color(p.ink);
        let dressed = match pri.rank {
            1 => base.bg(p.accent_lt).border_color(p.accent_lt).text_color(gpui::rgb(0x111111)),
            2 => base.border_color(p.accent_lt).text_color(p.accent_lt),
            4 => base.font_weight(FontWeight::NORMAL).text_color(p.ink_faint),
            _ => base,
        };
        tag("tag-priority".into(), format!("priority: {}", pri.name), dressed.child(label))
    });
    // The labels share what the pills leave of the line, and the tooltip has them whole.
    let labels = (!t.labels.is_empty()).then(|| {
        let names: Vec<&str> = t.labels.iter().map(|label| derive::bare_label(label)).collect();
        div()
            .id("tag-labels")
            .tooltip(tip(t.labels.join(", ")))
            .flex_1()
            .min_w(px(0.))
            .truncate()
            .font_family(MONO)
            .text_size(px(10.))
            .text_color(p.ink_faint)
            .child(SharedString::from(names.join(" \u{b7} ")))
    });
    Some(
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .mt(px(6.))
            .children(priority)
            .children(t.projects.iter().map(|name| {
                let pill = pill().border_dashed().text_color(p.ink_dim).child(marked(IconName::Box, name.clone()));
                tag(format!("tag-project-{name}"), format!("Linear project: {name}"), pill)
                    .flex_shrink(1.)
                    .min_w(px(0.))
            }))
            .children(labels),
    )
}

fn reasons(t: &Task, p: &Palette) -> Option<impl IntoElement> {
    let lines = derive::card_reasons(t);
    if lines.is_empty() {
        return None;
    }
    // One line each, cut with an ellipsis. The details view has the whole text.
    Some(div().flex().flex_col().gap(px(4.)).mt(px(7.)).children(lines.into_iter().map(|reason| {
        // The row is what lets a chip shrink to the card instead of running past it.
        div().flex().child(
            div()
                .min_w(px(0.))
                .overflow_hidden()
                .line_clamp(1)
                .text_ellipsis()
                .px(px(6.))
                .py(px(3.))
                .rounded(px(p.corner(4.)))
                .border_1()
                .border_color(mix(p.mine, CLEAR, 0.34))
                .bg(mix(p.mine, CLEAR, 0.14))
                .font_family(MONO)
                .text_size(px(10.))
                .text_color(mix(p.mine, WHITE, 0.42))
                // gpui 0.2.2 can lay a cut line out with the uncut text, and
                // panics when the cut lands inside a multi-byte character. A
                // line that is cut is kept to single-byte characters.
                .child(text(plain_ascii(&derive::shorten(reason, t)))),
        )
    })))
}

/// The text with every character outside ASCII swapped for a plain stand-in.
fn plain_ascii(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            c if c.is_ascii() => out.push(c),
            '\u{2014}' | '\u{2013}' => out.push('-'),
            '\u{2026}' => out.push_str("..."),
            '\u{2018}' | '\u{2019}' => out.push('\''),
            '\u{201c}' | '\u{201d}' => out.push('"'),
            '\u{2192}' => out.push_str("->"),
            _ => out.push('?'),
        }
    }
    out
}

fn stack_row(t: &Task, p: &Palette, jump: &Jump) -> Option<impl IntoElement> {
    let stack = t.stack.as_ref()?;
    let link = |icon: IconName, label: String, to: &str, about: String| {
        let (jump, to) = (jump.clone(), to.to_string());
        chip(p)
            .id(SharedString::from(format!("stack-{to}")))
            .tooltip(tip(about))
            .border_dashed()
            .cursor_pointer()
            .child(marked(icon, label))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                jump(&to, cx);
            })
    };
    Some(
        div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .mt(px(6.))
            .children(stack.on.iter().map(|l| {
                let number = l.label.rsplit('#').next().unwrap_or_default();
                link(IconName::ArrowDown, format!("on #{number}"), &l.id, format!("sits on: {}", l.title))
                    .text_color(p.accent_lt)
                    .border_color(mix(p.accent, CLEAR, 0.45))
            }))
            .children(stack.under.iter().map(|l| {
                let number = l.label.rsplit('#').next().unwrap_or_default();
                link(IconName::ArrowUp, format!("#{number}"), &l.id, format!("on top of this: {}", l.title))
            })),
    )
}

fn tone(t: Tone, p: &Palette) -> Rgba {
    match t {
        Tone::Good => p.good,
        Tone::Bad => p.bad,
        Tone::Warn => p.mine,
        Tone::Dim => p.ink_faint,
        Tone::Draft => p.ink,
    }
}

fn ref_row(r: &Ref, titled: bool, p: &Palette) -> impl IntoElement {
    let is_pr = r.kind == "pr";
    let kind = derive::ref_icon(r);
    let kind_color = match (r.provider.as_str(), is_pr) {
        (_, true) => p.active,
        ("github", _) => p.review,
        _ => p.ink_dim,
    };
    let state = if is_pr {
        derive::pr_state(r).map(|(icon, word, t)| (Some(icon), word.to_string(), t))
    } else {
        r.state.clone().filter(|state| !state.is_empty() && state != "open").map(|state| (None, state, Tone::Dim))
    };
    let title = match (titled, r.unresolved) {
        (false, _) => String::new(),
        (true, true) => "not in the last scan".into(),
        (true, false) => r.title.clone().unwrap_or_default(),
    };
    let about = match r.title.as_deref().filter(|title| !title.is_empty()) {
        Some(title) => format!("{} {title}", r.label),
        None => r.label.clone(),
    };
    let ci = if is_pr { derive::ci_badge(r) } else { None };

    let url = r.url.clone();
    div()
        .id(SharedString::from(format!("ref-{}", r.label)))
        .tooltip(tip(about))
        .when_some(url, |row, url| {
            row.cursor_pointer().on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&url);
            })
        })
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(6.))
        .gap_y(px(4.))
        .px(px(6.))
        .py(px(4.))
        .rounded(px(p.corner(5.)))
        .bg(alpha(BLACK, 0.26))
        .text_color(p.ink_dim)
        .child(
            div()
                .flex_none()
                .p(px(3.))
                .rounded(px(3.))
                .bg(mix(kind_color, CLEAR, 0.2))
                .text_color(kind_color)
                .child(sign(kind, 12.)),
        )
        .child(
            div()
                .flex_none()
                .font_family(MONO)
                .text_size(px(10.))
                .text_color(p.ink)
                .child(text(derive::short_label(r))),
        )
        .children(r.author.as_ref().filter(|_| r.theirs).map(|author| {
            div()
                .min_w(px(0.))
                .font_family(MONO)
                .text_size(px(10.))
                .text_color(p.accent_lt)
                .overflow_hidden()
                .line_clamp(1)
                .text_ellipsis()
                .child(text(format!("@{author}")))
        }))
        .child(
            // With less room than its least width the title wraps under the spacer, where it is cut off.
            div()
                .flex()
                .flex_wrap()
                .content_start()
                .flex_1()
                .min_w(px(0.))
                .h(px(16.))
                .overflow_hidden()
                .text_size(px(11.))
                .line_height(px(16.))
                .child(div().w(px(1.)).h(px(16.)))
                .child(div().flex_1().min_w(px(48.)).h(px(16.)).truncate().child(text(title))),
        )
        .children(derive::read_only_badge(r).map(|word| {
            div()
                .id(SharedString::from(format!("read-only-{}", r.label)))
                .tooltip(tip("the author did not allow maintainer edits"))
                .flex_none()
                .px(px(5.))
                .py(px(1.))
                .rounded(px(p.corner(4.)))
                .border_1()
                .border_color(p.ink_faint)
                .font_family(MONO)
                .text_size(px(10.))
                .text_color(p.ink_dim)
                .child(word)
        }))
        .children(ci.map(|(icon, word, shape)| {
            // A build that needs nothing from you is an icon, which leaves the row to the title.
            let quiet = matches!(shape, CiShape::Run | CiShape::Pass);
            if quiet {
                return div()
                    .id(SharedString::from(format!("ci-{}", r.label)))
                    .tooltip(tip(word))
                    .flex_none()
                    .child(match shape {
                        CiShape::Run => crate::throb::arc(p.active, 13.),
                        _ => div().text_color(p.good).child(sign(icon, 13.)),
                    })
                    .into_any_element();
            }
            div()
                .id(SharedString::from(format!("ci-{}", r.label)))
                .when(word == "CI held", |ci| ci.tooltip(tip("its workflow runs wait for approval")))
                .flex_none()
                .ml_auto()
                .px(px(5.))
                .py(px(2.))
                .rounded(px(p.corner(4.)))
                .font_family(MONO)
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(p.bad)
                .text_color(gpui::rgb(0x14060a))
                .child(marked(icon, word))
                .into_any_element()
        }))
        .children(state.map(|(icon, state, state_tone)| {
            let st = div()
                .id(SharedString::from(format!("state-{}", r.label)))
                .when_some(derive::pr_state_about(&state, r).filter(|_| is_pr), |st, about| st.tooltip(tip(about)))
                .flex_none()
                // On a line of its own it keeps to the right edge.
                .ml_auto()
                .font_family(MONO)
                .text_size(px(10.))
                .text_color(tone(state_tone, p));
            if state_tone == Tone::Draft {
                st.px(px(5.))
                    .py(px(2.))
                    .rounded(px(p.corner(4.)))
                    .border_1()
                    .border_dashed()
                    .border_color(p.ink_dim)
                    .font_weight(FontWeight::SEMIBOLD)
            } else {
                st
            }
            .child(match icon {
                Some(icon) => marked(icon, state),
                None => div().child(text(state)),
            })
        }))
}

fn agent_pip(h: &Herdr, p: &Palette) -> impl IntoElement {
    let state = h.status.as_deref().unwrap_or("gone");
    let icon = match state {
        "working" => IconName::CirclePlay,
        "blocked" => IconName::OctagonAlert,
        "idle" => IconName::CirclePause,
        _ => IconName::Unplug,
    };
    let what = h.action.as_deref().map_or("agent".to_string(), |a| format!("{a} agent"));
    let label = match state {
        "blocked" => format!("{what} is blocked"),
        "working" => format!("{what} is working"),
        "idle" => format!("{what} is idle; it may be done or waiting on you"),
        _ => format!("{what}'s pane is gone"),
    };
    let pip = chip(p).id("pip").tooltip(tip(label));
    match state {
        "working" => pip.text_color(p.accent).border_color(mix(p.accent, CLEAR, 0.45)),
        "blocked" => pip.text_color(p.bad).border_color(mix(p.bad, CLEAR, 0.5)).bg(mix(p.bad, CLEAR, 0.13)),
        "idle" => pip.text_color(p.review).border_color(mix(p.review, CLEAR, 0.4)),
        _ => pip.text_color(p.ink_faint),
    }
    .child(marked(icon, state.to_string()))
}

fn foot(
    t: &Task,
    lane: &str,
    p: &Palette,
    wait: Option<(String, String)>,
    buttons: Vec<AnyElement>,
) -> Option<impl IntoElement> {
    let asking = match t.status.as_deref() {
        Some("failed") if t.herdr().is_some_and(|m| m.action.as_deref() == Some("review")) => {
            Some((IconName::CircleX, "review could not finish"))
        }
        Some("failed") if derive::failure_said(t) => None,
        Some("failed") => Some((IconName::CircleX, "agent failed")),
        Some("needs-input") if t.agents.iter().any(|a| a.status.as_deref() == Some("blocked")) => {
            Some((IconName::CircleQuestionMark, "agent is asking"))
        }
        Some("needs-input") => Some((IconName::CircleAlert, "waiting on you")),
        _ => None,
    };
    // An agent that is asking is blocked, and the chip that says so stands in for its own.
    let agents = || t.herdr().into_iter().chain(t.extras());
    let pips =
        || agents().filter(|h| t.status.as_deref() != Some("needs-input") || h.status.as_deref() != Some("blocked"));
    let confidence = t.confidence.as_ref().filter(|_| lane == "todo");
    let any = asking.is_some()
        || confidence.is_some()
        || t.branch.is_some()
        || t.review.is_some()
        || t.auto_review
        || t.request.is_some()
        || wait.is_some()
        || pips().next().is_some()
        || t.session_url.is_some()
        || !buttons.is_empty();
    if !any {
        return None;
    }
    Some(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.))
            .mt(px(8.))
            .children(asking.map(|(icon, word)| {
                let why = t
                    .note
                    .clone()
                    .or_else(|| t.reasons.first().cloned())
                    .unwrap_or_else(|| "the agent stopped without saying why".into());
                let color = if t.status.as_deref() == Some("failed") { p.bad } else { p.mine };
                chip(p)
                    .id("asking")
                    .debug_selector(|| "asking".to_string())
                    .tooltip(tip(why))
                    .text_color(color)
                    .border_color(mix(color, CLEAR, 0.45))
                    .bg(mix(color, CLEAR, 0.14))
                    .child(marked(icon, word))
            }))
            .children(confidence.map(|c| chip(p).child(text(c))))
            // A loop still running will replace this verdict, so its own chip stands in.
            .children(t.review.as_ref().filter(|_| t.review_loop.is_none()).map(|r| {
                let color = if r.passed() { p.good } else { p.bad };
                let about = r.note.clone().unwrap_or_else(|| "what the review found".into());
                chip(p)
                    .id("verdict")
                    .debug_selector(|| "verdict".to_string())
                    .tooltip(tip(about))
                    .text_color(color)
                    .border_color(mix(color, CLEAR, 0.45))
                    .bg(mix(color, CLEAR, 0.14))
                    .opacity(if r.stale { 0.6 } else { 1. })
                    .child(marked(if r.passed() { IconName::CircleCheck } else { IconName::CircleX }, r.label()))
            }))
            .children(t.review_loop.as_ref().map(|l| {
                // A loop that has not sent a review yet is drawn dim, so a running review stands out.
                let color = if l.lost {
                    p.bad
                } else if l.waits() {
                    p.ink_faint
                } else {
                    p.active
                };
                chip(p)
                    .id("review-loop")
                    .debug_selector(|| "review-loop".to_string())
                    .tooltip(tip(l.about()))
                    .text_color(color)
                    .border_color(mix(color, CLEAR, 0.45))
                    .when(!l.waits(), |chip| chip.bg(mix(color, CLEAR, 0.14)))
                    .child(marked(if l.lost { IconName::CircleX } else { IconName::Repeat }, l.label()))
            }))
            .children(t.auto_review.then(|| {
                chip(p)
                    .id("auto-review")
                    .debug_selector(|| "auto-review".to_string())
                    .tooltip(tip("reviews again when a push follows requested changes"))
                    .child(marked(IconName::RefreshCw, "auto review"))
            }))
            .children(
                t.branch
                    .as_ref()
                    .map(|b| chip(p).max_w(px(150.)).max_h(px(25.)).child(marked(IconName::GitBranch, b.clone()))),
            )
            // The place in the queue says more than the request it came from.
            .children(t.request.as_ref().filter(|_| wait.is_none()).map(|r| {
                chip(p)
                    .text_color(p.active)
                    .border_color(mix(p.active, CLEAR, 0.45))
                    .bg(mix(p.active, CLEAR, 0.14))
                    .child(marked(IconName::Clock, format!("{} queued", r.action)))
            }))
            .children(wait.map(|(word, why)| {
                chip(p)
                    .id("wait")
                    .debug_selector(|| "wait".to_string())
                    .tooltip(tip(why))
                    .text_color(p.active)
                    .border_color(mix(p.active, CLEAR, 0.45))
                    .bg(mix(p.active, CLEAR, 0.14))
                    .child(marked(IconName::Hourglass, word))
            }))
            .children(pips().map(|h| agent_pip(h, p)))
            .children(t.session_url.clone().map(|url| {
                chip(p).id("session").cursor_pointer().child(marked(IconName::ExternalLink, "session")).on_click(
                    move |_, _, cx| {
                        cx.stop_propagation();
                        cx.open_url(&url);
                    },
                )
            }))
            // The buttons wrap onto another row when the card is too narrow for them.
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .max_w_full()
                    .min_w(px(0.))
                    .gap(px(5.))
                    .ml_auto()
                    .children(buttons),
            ),
    )
}
