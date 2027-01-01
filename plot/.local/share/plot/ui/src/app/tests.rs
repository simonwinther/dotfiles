use super::*;
use crate::paint::{Shapes, Stamps};
use gtk::{
    gdk::{Key, ModifierType},
    pango::prelude::*,
};
use std::time::Instant;

const PLAIN: ModifierType = ModifierType::empty();
const CONTROL: ModifierType = ModifierType::CONTROL_MASK;
const SHIFT: ModifierType = ModifierType::SHIFT_MASK;

/// A window with these formulas, once everything has come to rest.
fn app(texts: &[&str]) -> App {
    let context = pangocairo::FontMap::default().create_context();
    let mut app = App::new(context, Worker::new(|| {}).unwrap(), Palette::default());
    app.resize([1200.0, 760.0], 1.0);
    let rows: Vec<Row> = texts.iter().map(|t| Row::new(*t)).collect();
    app.load(&Saved::new(&rows, None, None, false), None);
    rest(&mut app);
    app
}
/// Let time pass until nothing moves and everything has been drawn.
fn rest(app: &mut App) {
    let start = Instant::now();
    loop {
        let moving = app.advance(app.now + 0.016);
        if !moving && !app.posted && !app.stale && app.moved.is_none() {
            return;
        }
        assert!(
            start.elapsed().as_secs() < 20,
            "the picture never comes to rest"
        );
    }
}
fn press(app: &mut App, key: Key) -> Taken {
    let taken = app.key(key, PLAIN);
    rest(app);
    taken
}
/// Type as the entry does, one character after the other.
fn write(app: &mut App, text: &str) {
    if app.editing.is_none() {
        assert_eq!(app.key(Key::from_name("x").unwrap(), PLAIN), Taken::Written);
    }
    for end in text.char_indices().map(|(at, c)| at + c.len_utf8()) {
        app.typed(&text[..end], end);
        app.advance(app.now + 0.016);
    }
    rest(app);
}
fn click(app: &mut App, button: u32, at: Spot) {
    click_with(app, PLAIN, button, at);
}
fn click_with(app: &mut App, state: ModifierType, button: u32, at: Spot) {
    app.motion(Some(at));
    app.press(button, at, 1, state);
    app.release(at);
    rest(app);
}
fn drag(app: &mut App, from: Spot, to: Spot) {
    app.motion(Some(from));
    app.press(1, from, 1, PLAIN);
    for i in 1..=8 {
        let share = f64::from(i) / 8.0;
        app.motion(Some([
            from[0] + share * (to[0] - from[0]),
            from[1] + share * (to[1] - from[1]),
        ]));
        app.advance(app.now + 0.016);
    }
    app.release(to);
    rest(app);
}
fn texts(app: &App) -> Vec<&str> {
    app.document.rows.iter().map(|r| r.text.as_str()).collect()
}
/// The middle of a line's card.
fn card(app: &App, row: usize) -> Spot {
    let card = app.list.cards[row].bounds;
    [card.x + 0.45 * card.width, card.y + 16.0]
}
/// Open the ring a little beside a place on the plane.
fn act_near(app: &mut App, place: Spot) {
    let at = app.view.to_screen(place);
    click(app, 3, [at[0] - 3.0, at[1] + 2.0]);
}
/// What the entry was last told to select.
fn selected_text(app: &mut App) -> Option<String> {
    let wishes = app.take_wishes().into_iter().rev();
    let mut edits = wishes.filter_map(|wish| match wish {
        Wish::Edit(text, select) => Some(text[select].to_owned()),
        _ => None,
    });
    edits.next()
}
/// Choose an entry of the open ring by its name.
fn choose(app: &mut App, label: &str) {
    let entries = app.ring.as_ref().unwrap().entries();
    let index = entries
        .iter()
        .position(|e| e.label == label)
        .unwrap_or_else(|| panic!("{label} is not in the ring"));
    app.choose(index);
    rest(app);
}

#[test]
fn typing_draws_and_unknown_letters_become_sliders() {
    let mut app = app(&[]);
    write(&mut app, "a x^2");
    assert_eq!(texts(&app), ["a x^2"], "no sliders while typing");
    press(&mut app, Key::Return);
    assert_eq!(texts(&app), ["a x^2", "a = 1"]);
    assert_eq!(app.selected.rows, [1], "the arrow keys move the slider");
    press(&mut app, Key::Right);
    assert_eq!(app.document.rows[1].text, "a = 1.2");
    write(&mut app, "f(x) = b x, (1, 2)");
    press(&mut app, Key::Escape);
    assert_eq!(
        texts(&app),
        ["a x^2", "a = 1.2", "f(x) = b x", "b = 1", "(1, 2)"]
    );
    assert_eq!(app.title(), "a x^2 – Plot");
}

#[test]
fn the_list_keeps_up_with_fast_typing() {
    for text in ["x^2 + sin(x)", "x^2 + y^2 < 4 y", "ω' = -sin(θ) - ω/2"] {
        let mut calm = app(&[text]);
        let mut hasty = app(&[]);
        write(&mut hasty, &text[..text.len() - 2]);
        // The list is painted before the drawing knows the rest.
        hasty.typed(text, text.len());
        hasty.arrange();
        press(&mut hasty, Key::Return);
        hasty.select(None);
        let shown = [&mut calm, &mut hasty].map(|app| pixels(app, Layer::List));
        assert!(shown[0] == shown[1], "{text}");
    }
}

#[test]
fn the_line_under_the_pointer_stands_out() {
    let mut app = app(&["sin(x)", "x^2/4 - 2"]);
    let calm = pixels(&mut app, Layer::Graph);
    app.take_dirty(Layer::Graph);
    let mut at = card(&app, 1);
    app.motion(Some(at));
    assert!(app.take_dirty(Layer::Graph));
    assert!(pixels(&mut app, Layer::Graph) != calm);
    at[0] += 9.0;
    app.motion(Some(at));
    assert!(!app.take_dirty(Layer::Graph), "nothing else stands out now");
    app.motion(Some([700.0, 700.0]));
    assert!(app.take_dirty(Layer::Graph));
    assert!(pixels(&mut app, Layer::Graph) == calm);
}

#[test]
fn the_pointer_names_places_of_rest() {
    let mut app = app(&["x' = [1, 2; 2, 1] x"]);
    app.take_dirty(Layer::Graph);
    let at = app.view.to_screen([0.0, 0.0]);
    app.motion(Some([at[0] + 3.0, at[1] - 2.0]));
    assert_eq!(app.found.as_ref().unwrap().text, "Saddle  (0, 0)");
    assert!(!app.take_dirty(Layer::Graph), "the flow stays as it is");
    let at = app.view.to_screen([1.0, 0.0]);
    app.motion(Some(at));
    assert_eq!(app.found.as_ref().unwrap().text, "(1, 0) ↦ (1, 2)");
}

#[test]
fn the_equations_of_a_system_stay_together() {
    let mut app = app(&[]);
    write(&mut app, "x' = a y, y' = -b x");
    press(&mut app, Key::Return);
    assert_eq!(texts(&app), ["x' = a y", "y' = -b x", "a = 1", "b = 1"]);
    assert_eq!(app.selected.rows, [2]);
    press(&mut app, Key::Up);
    press(&mut app, Key::space);
    choose(&mut app, "Solution");
    assert_eq!(
        texts(&app)[..4],
        [
            "x' = a y",
            "y' = -b x",
            "ode(x' = a y, y' = -b x, P)",
            "P = (2, 1)"
        ]
    );
    assert_eq!(app.selected.rows, [3], "the start is ready to be moved");
}

#[test]
fn held_keys_move_but_never_choose() {
    let mut app = app(&["x^2", "a = 1"]);
    press(&mut app, Key::Up);
    press(&mut app, Key::Right);
    for _ in 0..5 {
        app.repeat(Key::Right, PLAIN);
    }
    rest(&mut app);
    assert_eq!(app.document.rows[1].text, "a = 2.2");
    app.key(Key::z, CONTROL);
    assert_eq!(
        app.document.rows[1].text, "a = 1",
        "one step back for all of them"
    );
    press(&mut app, Key::space);
    for _ in 0..20 {
        app.repeat(Key::space, PLAIN);
    }
    assert!(app.ring.is_some());
    assert_eq!(texts(&app), ["x^2", "a = 1"]);
}

#[test]
fn escape_goes_back_step_by_step() {
    let mut app = app(&["f(x) = x"]);
    press(&mut app, Key::Down);
    press(&mut app, Key::space);
    choose(&mut app, "More");
    choose(&mut app, "Color");
    app.take_wishes();
    for (ring, selected) in [(true, true), (true, true), (false, true), (false, false)] {
        press(&mut app, Key::Escape);
        assert_eq!(
            (app.ring.is_some(), app.selected.last().is_some()),
            (ring, selected)
        );
    }
    assert_eq!(app.take_wishes(), []);
    press(&mut app, Key::Escape);
    assert_eq!(app.take_wishes(), [Wish::Close]);
}

#[test]
fn the_ring_adds_lines_and_undo_removes_them() {
    let mut app = app(&["x^3 - 3x"]);
    press(&mut app, Key::Down);
    press(&mut app, Key::space);
    choose(&mut app, "Tangent");
    assert_eq!(texts(&app), ["f(x) = x^3 - 3x", "tangent(f, a)", "a = 1"]);
    assert_eq!(app.selected.rows, [2]);
    app.key(Key::z, CONTROL);
    assert_eq!(texts(&app), ["x^3 - 3x"]);
    app.key(Key::y, CONTROL);
    rest(&mut app);
    assert_eq!(app.document.rows.len(), 3);

    app.select(None);
    press(&mut app, Key::space);
    choose(&mut app, "Vector");
    let replaced = selected_text(&mut app);
    assert_eq!(replaced.as_deref(), Some("(2, 1)"), "ready to be replaced");
}

#[test]
fn points_and_vectors_go_where_the_ring_was_opened() {
    let mut app = app(&["P = (1, 2)"]);
    for (place, label, line) in [
        ([3.0, 1.0], "Point", "Q = (3, 1)"),
        ([0.0, 0.0], "Point", "R = (0, 0)"),
        ([-2.0, -3.5], "Vector", "v = (-2, -3.5)"),
    ] {
        let view = app.view;
        act_near(&mut app, place);
        choose(&mut app, label);
        assert_eq!(texts(&app).last(), Some(&line));
        assert!(app.editing.is_none(), "nothing is left to type");
        assert_eq!(app.selected.rows, [app.document.rows.len() - 1]);
        assert_eq!(app.view, view);
    }
    for _ in 0..2 {
        app.key(Key::z, CONTROL);
    }
    rest(&mut app);
    assert_eq!(texts(&app), ["P = (1, 2)", "Q = (3, 1)"]);

    // An arrow without a length could not be seen.
    act_near(&mut app, [0.0, 0.0]);
    app.take_wishes();
    choose(&mut app, "Vector");
    assert_eq!(selected_text(&mut app).as_deref(), Some("(2, 1)"));
}

#[test]
fn places_stay_where_they_are_when_the_ring_does_not() {
    let mut app = app(&["x^2"]);
    app.view = View::new((40.0, 60.0), (30.0, 43.0), app.size);
    app.shifted();
    rest(&mut app);
    let view = app.view;
    let far = |a: Spot, b: Spot| (a[0] - b[0]).hypot(a[1] - b[1]);
    let last = |app: &App| {
        let handles = app.document.handles(&app.lines);
        app.view.to_screen(handles.last().unwrap().at)
    };
    // The ring has no room around a place at the edge.
    let edge = [1194.0, 640.0];
    click(&mut app, 3, edge);
    assert!(far(app.ring.as_ref().unwrap().center, edge) > 100.0);
    choose(&mut app, "Point");
    assert!(far(last(&app), edge) < 10.0);

    // Choosing in one movement ends somewhere else.
    let start = [700.0, 300.0];
    app.motion(Some(start));
    app.press(3, start, 1, PLAIN);
    let end = [start[0] + 90.0, start[1] + 90.0];
    app.motion(Some(end));
    app.release(end);
    rest(&mut app);
    assert_eq!(app.document.rows.len(), 3);
    assert!(far(last(&app), start) < 10.0);
    assert_eq!(app.view, view, "the origin may stay out of sight");
}

#[test]
fn keys_use_the_place_under_the_pointer() {
    let mut app = app(&["x^2"]);
    let at = app.view.to_screen([4.0, -1.0]);
    app.motion(Some(at));
    press(&mut app, Key::space);
    choose(&mut app, "Point");
    assert_eq!(texts(&app), ["x^2", "P = (4, -1)"]);

    // Over the list or outside of the window, there is no such place.
    for nowhere in [Some(card(&app, 0)), None] {
        app.finish();
        app.select(None);
        app.motion(nowhere);
        press(&mut app, Key::space);
        choose(&mut app, "Point");
        assert_eq!(selected_text(&mut app).as_deref(), Some("(1, 2)"));
    }

    let mut space = self::app(&["(1, 2, 3)"]);
    assert!(space.deep);
    click(&mut space, 3, [1100.0, 100.0]);
    choose(&mut space, "Point");
    assert_eq!(selected_text(&mut space).as_deref(), Some("(1, 2)"));
}

#[test]
fn tangents_touch_the_curve_where_the_ring_was_opened() {
    let mut app = app(&["sin(x)"]);
    for (x, line) in [(-2.0, "a = -2"), (1.23, "a = 1.23")] {
        let at = app.view.to_screen([x, x.sin()]);
        click(&mut app, 3, at);
        choose(&mut app, "Tangent");
        assert_eq!(texts(&app), ["f(x) = sin(x)", "tangent(f, a)", line]);
        app.key(Key::z, CONTROL);
        rest(&mut app);
    }
    // The grid is close to the maximum, but the marked place counts.
    act_near(&mut app, [FRAC_PI_2, 1.0]);
    choose(&mut app, "Tangent");
    let shown = app.lines[1].shown.as_ref().map(write::plain);
    assert_eq!(shown.as_deref(), Some("1"), "exactly level");

    // A function without a value there gets the usual tangent.
    for (formula, line) in [("ln(x)", "a = 1"), ("x^2", "a = -3")] {
        let mut app = self::app(&[formula]);
        app.select(Some(0));
        let at = app.view.to_screen([-3.0, -2.0]);
        app.motion(Some(at));
        press(&mut app, Key::space);
        choose(&mut app, "Tangent");
        assert_eq!(texts(&app).last(), Some(&line));
    }
}

#[test]
fn solutions_pass_through_the_place_under_the_pointer() {
    for (sheet, place) in [
        (&["y' = x - y"][..], "P = (3, 1)"),
        (&["x' = y, y' = -x"], "P = (3, 1)"),
        (&["x' = [y, -x, z]"], "P = (2, 1, 1)"),
    ] {
        let mut app = app(sheet);
        if app.deep {
            press(&mut app, Key::Tab);
        }
        app.select(Some(0));
        let at = app.view.to_screen([3.0, 1.0]);
        app.motion(Some(at));
        press(&mut app, Key::space);
        choose(&mut app, "Solution");
        assert_eq!(texts(&app).last(), Some(&place), "{sheet:?}");
        assert!(app.lines.iter().all(|line| line.problem.is_none()));
    }
}

#[test]
fn several_curves_are_chosen_with_shift_and_make_something_together() {
    let mut app = app(&["x^2", "x + 2", "a = 1"]);
    let on = |app: &App, x: f64, y: f64| app.view.to_screen([x, y]);
    let (parabola, line) = (on(&app, 1.0, 1.0), on(&app, -4.0, -2.0));
    click(&mut app, 1, parabola);
    assert_eq!(app.selected.rows, [0]);
    click_with(&mut app, SHIFT, 1, line);
    assert_eq!(app.selected.rows, [0, 1]);
    let calm = on(&app, 5.0, -3.0);
    click_with(&mut app, SHIFT, 1, calm);
    assert_eq!(app.selected.rows, [0, 1], "missing a curve loses nothing");
    app.motion(Some(calm));
    assert_eq!(app.strong(), [0, 1], "both stand out");

    click(&mut app, 3, calm);
    choose(&mut app, "Intersect");
    let after = ["f(x) = x^2", "g(x) = x + 2", "intersect(f, g)", "a = 1"];
    assert_eq!(texts(&app), after);
    assert_eq!(app.selected.rows, [2]);
    app.key(Key::z, CONTROL);
    assert_eq!(texts(&app), ["x^2", "x + 2", "a = 1"]);
    rest(&mut app);

    // The menu opens on one of them as well, but another line is meant alone.
    click(&mut app, 1, parabola);
    click_with(&mut app, CONTROL, 1, line);
    click(&mut app, 3, parabola);
    assert_eq!(app.selected.rows, [0, 1]);
    choose(&mut app, "Area");
    assert_eq!(texts(&app)[2..], ["area(f, g)", "a = 1"]);
    click_with(&mut app, SHIFT, 1, line);
    assert_eq!(app.selected.rows, [2, 1]);
    click(&mut app, 3, parabola);
    assert_eq!(app.selected.rows, [0]);
    app.close_ring();
    click_with(&mut app, SHIFT, 1, line);
    click_with(&mut app, SHIFT, 1, parabola);
    assert_eq!(app.selected.rows, [1], "a second time takes it out again");
    click(&mut app, 1, calm);
    assert!(app.selected.rows.is_empty());
}

#[test]
fn arrows_in_space_are_chosen_with_shift_and_stand_out() {
    let mut app = app(&["u = [3, 0, 1]", "v = [0, 3, 1]"]);
    assert!(app.deep);
    let on = |app: &App, place: [f64; 3]| {
        let camera = app.drawing.as_ref().unwrap().picture.as_ref().unwrap().1;
        let [x, y, _] = camera.project(app.space.boxed(place));
        [f64::from(x), f64::from(y) + 4.0]
    };
    let (u, v) = (on(&app, [1.5, 0.0, 0.5]), on(&app, [0.0, 1.5, 0.5]));
    let calm = pixels(&mut app, Layer::Graph);
    click(&mut app, 1, u);
    assert_eq!(app.selected.rows, [0]);
    click_with(&mut app, SHIFT, 1, v);
    assert_eq!(app.selected.rows, [0, 1]);
    app.motion(None);
    rest(&mut app);
    let chosen = pixels(&mut app, Layer::Graph);
    let changed = calm.chunks(4).zip(chosen.chunks(4)).filter(|(a, b)| a != b);
    assert!(changed.count() > 600, "both are thicker");

    click(&mut app, 3, u);
    choose(&mut app, "Cross product");
    assert_eq!(texts(&app)[2..], ["cross(u, v)"]);
}

#[test]
fn several_lines_are_chosen_in_the_list_and_with_the_keys() {
    let mut app = app(&["x", "x^2", "x^3", "x^4"]);
    for row in [3, 1] {
        let at = card(&app, row);
        click_with(&mut app, SHIFT, 1, at);
    }
    assert!(app.editing.is_none());
    assert_eq!(app.selected.rows, [3, 1]);
    // A line that is being typed is finished first.
    app.edit(0, None);
    write(&mut app, "x/2, x/3");
    let at = card(&app, 2);
    click_with(&mut app, SHIFT, 1, at);
    assert_eq!(texts(&app), ["x/2", "x/3", "x^2", "x^3", "x^4"]);
    assert_eq!(
        (app.selected.rows.clone(), app.editing.is_none()),
        (vec![0, 3], true)
    );

    press(&mut app, Key::Escape);
    assert!(app.selected.rows.is_empty());
    press(&mut app, Key::Down);
    for (key, rows) in [
        (Key::Down, &[0, 1][..]),
        (Key::Down, &[0, 1, 2]),
        (Key::Up, &[0, 1]),
        (Key::Up, &[0]),
        (Key::Up, &[0]),
    ] {
        app.key(key, CONTROL);
        assert_eq!(app.selected.rows, rows);
    }
    app.key(Key::a, CONTROL);
    assert_eq!(app.selected.rows, [0, 1, 2, 3, 4]);
    press(&mut app, Key::Up);
    assert_eq!(app.selected.rows, [3], "only this one");
}

#[test]
fn several_lines_change_in_one_step() {
    let mut app = app(&["sin(x)", "f(x) = x", "x^2", "x^3"]);
    let choose_two = |app: &mut App| {
        app.select(Some(1));
        app.toggle(3);
    };
    choose_two(&mut app);
    app.take_wishes();
    app.key(Key::c, CONTROL);
    assert_eq!(app.take_wishes(), [Wish::Copy("f(x) = x\nx^3".into())]);

    let hidden = |app: &App| -> Vec<bool> { app.document.rows.iter().map(|r| r.hidden).collect() };
    app.document.rows[3].hidden = true;
    app.key(Key::h, CONTROL);
    assert_eq!(
        hidden(&app),
        [false, true, false, true],
        "first all, then none"
    );
    app.key(Key::h, CONTROL);
    assert_eq!(hidden(&app), [false; 4]);
    app.run(Command::Color(4));
    let colors: Vec<_> = app.document.rows.iter().map(|r| r.color).collect();
    assert_eq!((colors[1], colors[3]), (Some(4), Some(4)));
    assert_ne!(colors[2], Some(4));

    app.key(Key::d, CONTROL);
    rest(&mut app);
    assert_eq!(texts(&app)[4..], ["g(x) = x", "x^3"]);
    assert_eq!(app.selected.rows, [4, 5]);
    app.key(Key::z, CONTROL);
    choose_two(&mut app);
    press(&mut app, Key::Delete);
    assert_eq!(texts(&app), ["sin(x)", "x^2"]);
    assert_eq!(app.selected.rows, [1]);
    app.key(Key::z, CONTROL);
    rest(&mut app);
    assert_eq!(texts(&app), ["sin(x)", "f(x) = x", "x^2", "x^3"]);

    // The cross on a card is only about that card.
    choose_two(&mut app);
    app.remove(0);
    assert_eq!(texts(&app), ["f(x) = x", "x^2", "x^3"]);
    assert_eq!(app.selected.rows, [0, 2]);
}

#[test]
fn clicks_reach_the_right_line_while_another_one_is_typed() {
    // Finishing the first line removes it.
    let mut empty = app(&["x", "sin(x)"]);
    empty.edit(0, None);
    empty.typed("", 0);
    rest(&mut empty);
    let at = card(&empty, 1);
    click(&mut empty, 1, at);
    assert_eq!(
        (texts(&empty), empty.editing.as_ref().map(|e| e.row)),
        (vec!["sin(x)"], Some(0))
    );

    // Finishing the first line makes two of it.
    let mut double = app(&["x", "sin(x)"]);
    double.edit(0, None);
    write(&mut double, "x, 2x");
    let at = card(&double, 1);
    click(&mut double, 1, at);
    assert_eq!(
        (texts(&double), double.editing.as_ref().map(|e| e.row)),
        (vec!["x", "2x", "sin(x)"], Some(2))
    );

    // Moving on with the keys does the same.
    double.typed("cos(x), a x", 11);
    press(&mut double, Key::Up);
    assert_eq!(texts(&double), ["x", "2x", "cos(x)", "a x"]);
    assert_eq!(double.editing.as_ref().map(|e| e.row), Some(1));
}

#[test]
fn points_are_dragged_onto_the_grid() {
    let mut app = app(&["P = (1, 2)"]);
    let at = app.view.to_screen([1.0, 2.0]);
    let to = app.view.to_screen([3.0, 1.0]);
    drag(&mut app, at, [to[0] + 2.0, to[1] - 3.0]);
    assert_eq!(texts(&app), ["P = (3, 1)"]);
    app.key(Key::z, CONTROL);
    assert_eq!(texts(&app), ["P = (1, 2)"]);
    rest(&mut app);
    let place = app.view.to_screen([-2.0, 3.0]);
    app.motion(Some(place));
    app.press(1, place, 1, PLAIN);
    app.release(place);
    app.press(1, place, 2, PLAIN);
    app.release(place);
    assert_eq!(texts(&app), ["P = (1, 2)", "Q = (-2, 3)"]);
}

#[test]
fn a_curve_can_be_chosen_while_something_plays() {
    let mut app = app(&["x", "a = 1", "a x^2 - 4"]);
    app.select(Some(1));
    app.run(Command::Play);
    app.advance(app.now + 0.016);
    let at = app.view.to_screen([2.0, 2.0]);
    app.motion(Some(at));
    app.press(1, at, 1, PLAIN);
    for _ in 0..5 {
        app.advance(app.now + 0.016);
        std::thread::sleep(Duration::from_millis(5));
    }
    app.release(at);
    assert_eq!(app.selected.rows, [0]);
    assert!(app.play.is_some());
    app.key(Key::Escape, PLAIN);
    assert!(app.play.is_none(), "Escape stops first");
    assert_ne!(app.document.rows[1].text, "a = 1");
}

#[test]
fn the_view_moves_zooms_and_returns() {
    let mut app = app(&["sin(x)"]);
    let start = app.view;
    drag(&mut app, [800.0, 200.0], [900.0, 260.0]);
    assert_eq!(app.document.rows.len(), 1);
    let moved = [100.0, 60.0].map(|v: f64| v / start.unit[0]);
    assert!((start.center[0] - app.view.center[0] - moved[0]).abs() < 1e-9);
    app.motion(Some([800.0, 300.0]));
    let below = app.view.to_plane([800.0, 300.0]);
    app.scroll([0.0, -2.0], false, PLAIN);
    rest(&mut app);
    let after = app.view.to_plane([800.0, 300.0]);
    assert!(app.view.unit[0] > 1.4 * start.unit[0]);
    assert!(
        (below[0] - after[0]).abs() < 1e-9,
        "the place below the pointer stays"
    );
    app.scroll([0.0, 1.0], false, SHIFT);
    rest(&mut app);
    assert!(app.view.unit[0] < app.view.unit[1]);
    press(&mut app, Key::Home);
    assert!((app.view.unit[0] - app.view.unit[1]).abs() < 1e-9);
}

#[test]
fn space_opens_by_itself_and_on_request() {
    let mut app = app(&["x y"]);
    assert!(app.deep);
    press(&mut app, Key::Tab);
    assert!(!app.deep);
    write(&mut app, "(1, 2, 3)");
    press(&mut app, Key::Return);
    assert!(!app.deep, "a choice stays");
    press(&mut app, Key::Tab);
    assert!(app.deep);
    let turn = app.space.turn;
    drag(&mut app, [800.0, 300.0], [900.0, 300.0]);
    assert_ne!(app.space.turn, turn);

    let mut typed = self::app(&["sin(x)"]);
    write(&mut typed, "z = x^2");
    assert!(!typed.deep, "nothing turns while typing");
    press(&mut typed, Key::Return);
    assert!(typed.deep);
    press(&mut typed, Key::Delete);
    assert!(!typed.deep);
}

#[test]
fn text_and_pictures_can_be_copied_and_pasted() {
    let mut app = app(&["a = [1, 2; 3, 4]", "a^-1"]);
    app.select(Some(1));
    app.take_wishes();
    app.run(Command::Copy);
    app.run(Command::CopyResult);
    app.run(Command::CopyLatex);
    app.select(None);
    app.key(Key::c, CONTROL);
    let wishes = app.take_wishes();
    assert_eq!(wishes[0], Wish::Copy("a^-1".into()));
    assert_eq!(wishes[1], Wish::Copy("[-2, 1; 1.5, -0.5]".into()));
    assert!(
        matches!(&wishes[2], Wish::Copy(latex) if latex.contains(r"\begin{bmatrix}")),
        "{:?}",
        wishes[2]
    );
    assert_eq!(wishes[3], Wish::CopyPicture);
    app.paste("x^2\ny = 2x, b = 0..4");
    rest(&mut app);
    assert_eq!(texts(&app)[2..], ["x^2", "y = 2x", "b = 2"]);
    assert_eq!(app.document.rows[4].range, Some((0.0, 4.0)));
    app.paste("  \n ");
    assert!(app.message.as_ref().unwrap().problem);
}

#[test]
fn help_adds_examples_and_starts_functions() {
    let mut app = app(&[]);
    press(&mut app, Key::question);
    assert!(app.help.is_some());
    press(&mut app, Key::Escape);
    assert!(app.help.is_none() && app.take_wishes().is_empty());
    app.pick(&Pick::Add("f(x) = x^2/4, tangent(f, a)"));
    rest(&mut app);
    assert_eq!(texts(&app), ["f(x) = x^2/4", "tangent(f, a)"]);
    // Names that are in use get out of the way.
    app.pick(&Pick::Add("f(x) = x^2, g(x) = x + 2, intersect(f, g)"));
    rest(&mut app);
    let added = ["h(x) = x^2", "g(x) = x + 2", "intersect(h, g)"];
    assert_eq!(texts(&app)[2..], added);
    assert!(app.lines.iter().all(|line| line.problem.is_none()));
    app.help = None;
    app.pick(&Pick::Write("sin"));
    assert_eq!(app.editing.as_ref().map(|e| e.cursor), Some(4));
}

#[test]
fn a_sheet_is_saved_once_after_a_change() {
    let mut app = app(&["x"]);
    assert!(!app.take_save(), "opening a sheet changes nothing");
    write(&mut app, "x^2");
    press(&mut app, Key::Return);
    let mut saves = 0;
    for _ in 0..100 {
        app.advance(app.now + 0.05);
        saves += usize::from(app.take_save());
    }
    assert_eq!(saves, 1);
    assert_eq!(app.due(), None, "nothing is left to do");

    let mut again = self::app(&[]);
    again.load(&app.saved(), None);
    rest(&mut again);
    assert_eq!(texts(&again), ["x", "x^2"]);
    assert!((again.view.center[0] - app.view.center[0]).abs() < 1e-9);
}

/// The colors of the graph when GTK paints its shapes.
fn window_pixels(app: &App, stamps: &Stamps) -> Vec<u8> {
    let nowhere = cairo::ImageSurface::create(cairo::Format::A8, 1, 1).unwrap();
    let shapes = Shapes::new(app.size, app.density, stamps);
    let brush = Brush {
        cr: &cairo::Context::new(&nowhere).unwrap(),
        window: Some(&shapes),
    };
    app.paint(Layer::Graph, brush);
    let size = app.size.map(|v| v as i32);
    let mut image = cairo::ImageSurface::create(cairo::Format::Rgb24, size[0], size[1]).unwrap();
    let cr = cairo::Context::new(&image).unwrap();
    shapes.into_node().draw(&cr);
    drop(cr);
    image.flush();
    image.data().unwrap().to_vec()
}

/// The colors of a layer in a picture.
fn pixels(app: &mut App, layer: Layer) -> Vec<u8> {
    let size = app.size.map(|v| v as i32);
    let mut image = cairo::ImageSurface::create(cairo::Format::Rgb24, size[0], size[1]).unwrap();
    let cr = cairo::Context::new(&image).unwrap();
    app.paint(layer, Brush::on(&cr));
    drop(cr);
    image.flush();
    image.data().unwrap().to_vec()
}

/// How bright a picture is, averaged with the nearest pixels. Moving something by a part of a
/// pixel changes little.
fn softened(picture: &[u8], width: usize) -> Vec<u32> {
    let bright: Vec<u32> = picture
        .chunks(4)
        .map(|p| p[..3].iter().map(|v| u32::from(*v)).sum())
        .collect();
    let row = |i: usize| bright.get(i..i + 3).map_or(0, |near| near.iter().sum());
    (0..bright.len())
        .map(|i| (row(i) + row(i + width) + row(i + 2 * width)) / 27)
        .collect()
}

#[test]
fn numbers_that_were_painted_before_look_right_in_every_frame() {
    let mut app = app(&["sin(x)"]);
    let stamps = Stamps::default();
    let light = Palette::new("background = \"#eff1f5\"\nforeground = \"#4c4f69\"");
    for change in 0..4 {
        match change {
            1 => drag(&mut app, [800.0, 200.0], [837.0, 179.0]),
            2 => app.palette = light,
            3 => app.resize([900.0, 500.0], 1.5),
            _ => {}
        }
        rest(&mut app);
        let known = window_pixels(&app, &stamps);
        assert!(known == window_pixels(&app, &Stamps::default()), "{change}");
        assert!(!stamps.borrow().is_empty());
    }
}

#[test]
fn every_kind_of_formula_can_be_seen() {
    let plane = [
        "x^2",
        "x = y^2",
        "x^2 for 0 < x < 1",
        "r = 1 + cos(θ)",
        "(3cos(t), 2sin(2t))",
        "x^2 + y^2 = 9",
        "y > x",
        "y >= x^2",
        "z = sin(x) cos(y)",
        "z = x y",
        "z = x + 1000",
        "[-y, x]",
        "y' = x - y",
        "ode(x - y, (0, 1))",
        "x' = [0, 1; -1, -0.4] x",
        "x' = y, y' = -sin(x)",
        "ode([0, 1; -1, -0.4], (3, 1))",
        "(1, 2)",
        "{(1, 2), (3, 1), (2, 4)}",
        "v = (3, 2)",
        "A = [2, 1; 1, 3]",
        "det([2, 1; 1, 3])",
        "segment((0, 0), (3, 2))",
        "line((0, 0), (3, 2))",
        "polygon((0, 0), (3, 0), (0, 2))",
        "circle((1, 1), 2)",
        "angle((3, 0), (1, 2))",
        "integral(x^2, 0, 2)",
        "histogram({1, 2, 2, 3, 3, 3})",
        "roots(x^2 - 1)",
        "tangent(x^2, 1)",
    ];
    let space = [
        "z = sin(x) cos(y)",
        "x^2 + y^2 + z^2 = 9",
        "(cos(t), sin(t), t/5)",
        "(cos(u) (3 + cos(v)), sin(u) (3 + cos(v)), sin(v))",
        "(1, 2, 3)",
        "v = (1, 2, 3)",
        "[y, -x, z]",
        "x' = (y, -x, -z)",
        "ode((y, -x, 1), (3, 0, 0))",
        "plane((0, 0, 1), (1, 1, 1))",
        "line((0, 0, 0), (1, 1, 1))",
        "intersect(x^2 + y^2, 4)",
        "polygon((0, 0, 0), (3, 0, 0), (0, 2, 2))",
        "A = [1, 0, 0; 0, 2, 0; 0, 0, 1]",
    ];
    for (deep, formula) in plane
        .iter()
        .map(|f| (false, f))
        .chain(space.iter().map(|f| (true, f)))
    {
        let mut app = app(&[formula]);
        if app.deep != deep {
            press(&mut app, Key::Tab);
        }
        assert_eq!(app.deep, deep, "{formula}");
        let shown = pixels(&mut app, Layer::Graph);
        let window = window_pixels(&app, &Stamps::default());
        let [picture, window] = [&shown, &window].map(|p| softened(p, app.size[0] as usize));
        let unlike = picture.iter().zip(&window);
        let unlike = unlike.filter(|(a, b)| a.abs_diff(**b) > 24).count();
        assert!(
            unlike < 60,
            "{formula} has {unlike} other pixels in the window"
        );
        app.document.rows[0].hidden = true;
        app.refresh();
        rest(&mut app);
        let hidden = pixels(&mut app, Layer::Graph);
        let different = shown
            .chunks(4)
            .zip(hidden.chunks(4))
            .filter(|(a, b)| a != b)
            .count();
        assert!(different > 60, "{formula} changes {different} pixels");
    }
}

#[test]
fn everything_can_be_painted_at_any_size() {
    let sheets: [&[&str]; 3] = [
        &[],
        &[
            "f(x) = a sin(x)",
            "a = 2",
            "integral(f, 0, pi)",
            "A = [1, 2; 3, 4]",
            "A^-1",
            "1 +",
            "# note",
            "y > x",
            "y' = x",
        ],
        &["z = x y", "u = (1, 2, 3)", "x^2 + y^2 + z^2 = 4"],
    ];
    for sheet in sheets {
        let mut app = app(sheet);
        for size in [[1200.0, 760.0], [360.0, 240.0], [2560.0, 400.0]] {
            app.resize(size, 1.25);
            rest(&mut app);
            for open in [Key::Down, Key::space, Key::Escape, Key::question] {
                press(&mut app, open);
                app.motion(Some([size[0] * 0.6, size[1] * 0.4]));
                rest(&mut app);
                let image = cairo::ImageSurface::create(
                    cairo::Format::Rgb24,
                    size[0] as i32,
                    size[1] as i32,
                )
                .unwrap();
                let cr = cairo::Context::new(&image).unwrap();
                for layer in Layer::ALL {
                    if let Some(bounds) = app.bounds(layer) {
                        assert!(bounds.width.is_finite() && bounds.height > 0.0, "{layer:?}");
                        app.paint(layer, Brush::on(&cr));
                    }
                }
                assert_eq!(cr.status(), Ok(()));
            }
            press(&mut app, Key::Escape);
        }
    }
}

/// Numbers that look random and are the same every time.
struct Dice(u64);
impl Dice {
    fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % count
    }
    fn of<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.below(10_001) as f64 / 10_000.0
    }
}

fn random_formula(dice: &mut Dice) -> String {
    const WHOLE: [&str; 52] = [
        "f(x) = sin(x)/x",
        "f'(x)",
        "f(f)",
        "f(x) = g(x)",
        "g(x) = f(x)",
        "v = (3, 2)",
        "P = (1, 2)",
        "A = [1, 2; 3, 4]",
        "A v",
        "A^-1",
        "det(A)",
        "eigenvectors(A)",
        "a = 2",
        "a = 0..5",
        "a = 5..5",
        "a = -10^300..10^300",
        "b = nan..inf",
        "a x^2 + b",
        "x^2 + y^2 = a",
        "y > x^2 / a",
        "r = a cos(3θ)",
        "z = sin(x) cos(y)",
        "x^2 + y^2 + z^2 = 4",
        "(1, 2, 3)",
        "[-y, x]",
        "[y, -x, z]",
        "y' = x - y",
        "ode(x - y, P)",
        "x' = A x",
        "x' = y",
        "y' = -sin(x) - a y",
        "z' = x y - z",
        "(x', y') = (y - x^3, -x)",
        "θ' = 10^200 ω",
        "ω' = -θ/a",
        "ode(A, P)",
        "10^300 x",
        "10^80",
        "(10^200, -10^200)",
        "1/0",
        "0/0",
        "(cos(t), t)",
        "{(1, 1), (2, 3), (3, 4)}",
        "integral(f, 0, a)",
        "tangent(f, a)",
        "taylor(f, 0, 3)",
        "roots(f)",
        "sum(1/k^2, k, 1, x)",
        "z = 10^200 x y",
        "plane(P, v)",
        "surface((u, v, u v), u, 0, 1, v, 0, 1)",
        "\"note\"",
    ];
    const PIECES: [&str; 40] = [
        "x",
        "y",
        "z",
        "t",
        "a",
        "f",
        "f(x)",
        "A",
        "v",
        "P",
        "(",
        ")",
        "[",
        "]",
        "{",
        "}",
        ",",
        ";",
        "=",
        "<",
        ">=",
        "+",
        "-",
        "*",
        "/",
        "^",
        "'",
        "..",
        "2",
        "0.5",
        "10^9",
        "π",
        "θ",
        "√",
        "sin(",
        "integral(",
        "if",
        "else",
        "\"",
        "😀",
    ];
    if dice.below(3) > 0 {
        return dice.of(&WHOLE).into();
    }
    let count = 1 + dice.below(9);
    (0..count)
        .map(|_| dice.of(&PIECES))
        .collect::<Vec<_>>()
        .join(dice.of(&["", " "]))
}

/// Input of every kind, including formulas and window sizes that make no sense.
/// `PLOT_SEEDS=100..400` tries others than usual.
#[test]
fn random_input_never_stops_the_program() {
    const KEYS: [Key; 30] = [
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::Return,
        Key::Escape,
        Key::Tab,
        Key::space,
        Key::Delete,
        Key::BackSpace,
        Key::Home,
        Key::End,
        Key::question,
        Key::F1,
        Key::plus,
        Key::minus,
        Key::_0,
        Key::_1,
        Key::_2,
        Key::_3,
        Key::_5,
        Key::_8,
        Key::z,
        Key::y,
        Key::c,
        Key::d,
        Key::h,
        Key::n,
        Key::s,
        Key::l,
    ];
    let seeds = std::env::var("PLOT_SEEDS").unwrap_or("1..3".into());
    let (from, to) = seeds.split_once("..").unwrap();
    for seed in from.parse::<u64>().unwrap()..to.parse().unwrap() {
        println!("seed {seed}");
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut app = app(&[]);
        for step in 0..160 {
            let [width, height] = app.size;
            let at = [
                dice.between(-20.0, width + 20.0),
                dice.between(-20.0, height + 20.0),
            ];
            let to = [
                dice.between(-20.0, width + 20.0),
                dice.between(-20.0, height + 20.0),
            ];
            let state = dice.of(&[PLAIN, PLAIN, PLAIN, CONTROL, SHIFT]);
            let chosen = dice.below(15);
            println!("  {step} does {chosen} at {at:?} with {state:?}");
            match chosen {
                0..=2 => {
                    let text = random_formula(&mut dice);
                    println!("    types {text}");
                    if app.editing.is_none() {
                        app.key(Key::x, PLAIN);
                    }
                    if app.editing.is_some() {
                        app.typed(&text, text.len());
                        app.advance(app.now + 0.016);
                        app.key(
                            dice.of(&[Key::Return, Key::Escape, Key::Tab, Key::Down]),
                            PLAIN,
                        );
                    }
                }
                3 => app.paste(&format!(
                    "{}\n{}",
                    random_formula(&mut dice),
                    random_formula(&mut dice)
                )),
                4..=6 => {
                    let key = dice.of(&KEYS);
                    app.key(key, state);
                    app.repeat(key, state);
                }
                7 | 8 => {
                    app.motion(Some(at));
                    app.press(dice.of(&[1, 1, 1, 2, 3]), at, dice.of(&[1, 1, 2]), state);
                    app.release(at);
                }
                9 | 10 => {
                    app.motion(Some(at));
                    app.press(dice.of(&[1, 1, 3]), at, 1, state);
                    for share in [0.1, 0.5, 1.0] {
                        app.motion(Some([0, 1].map(|i| at[i] + share * (to[i] - at[i]))));
                        app.advance(app.now + 0.016);
                    }
                    app.release(to);
                }
                11 => {
                    app.motion(Some(at));
                    let by = [dice.between(-3.0, 3.0), dice.between(-30.0, 30.0)];
                    app.scroll(by, dice.below(2) == 0, state);
                }
                12 => app.pinch(dice.of(&[0.0, 0.001, 0.8, 1.3, 1e9])),
                13 => app.resize(
                    [
                        dice.between(1.0, 2000.0).round(),
                        dice.between(1.0, 1200.0).round(),
                    ],
                    dice.of(&[1.0, 1.2, 2.0]),
                ),
                _ => app.motion(None),
            }
            app.take_wishes();
            for _ in 0..dice.below(12) {
                app.advance(app.now + dice.of(&[0.0, 0.016, 0.2]));
            }
            app.arrange();
            let size = app.size.map(|v| v as i32);
            let image =
                cairo::ImageSurface::create(cairo::Format::Rgb24, size[0], size[1]).unwrap();
            let cr = cairo::Context::new(&image).unwrap();
            for layer in Layer::ALL {
                if let Some(bounds) = app.bounds(layer) {
                    let sides = [bounds.x, bounds.y, bounds.width, bounds.height];
                    assert!(
                        sides.iter().all(|v| v.is_finite()),
                        "{layer:?} is at {bounds:?}"
                    );
                    app.paint(layer, Brush::on(&cr));
                    assert_eq!(cr.status(), Ok(()), "{layer:?} in {:?}", app.size);
                }
            }
            let failed = app
                .message
                .as_ref()
                .is_some_and(|m| m.text == "This could not be drawn");
            assert!(!failed, "the drawing thread hit a bug");
        }
    }
}
