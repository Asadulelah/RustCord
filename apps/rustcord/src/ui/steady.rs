//! Holds a list still while rows come and go further up.
//!
//! In a big server somebody joins or leaves a voice channel every second. A list that stays at
//! its scroll position is pushed up or down by a row each time, away from under the mouse. Here
//! the first row in sight stays where it is instead, and the scroll position moves along, as in
//! Discord's lists. At the very top the list stays at the top.

use eframe::egui::{scroll_area::ScrollAreaOutput, Context, Id, Rangef, Rect, Ui};

/// A row, its place among the others, and how far down the list it starts.
#[derive(Clone, Copy)]
struct Row<K> {
    key: K,
    at: usize,
    of: usize,
    y: f32,
}

impl<K: PartialEq> Row<K> {
    /// How far the row has been pushed since. Not at all when the rows were only put in another
    /// order (as many as before, but this one has another place): the list doesn't run after a
    /// row that somebody moves.
    fn pushed(&self, now: &Self) -> f32 {
        let (by, sorted) = (now.y - self.y, self.of == now.of && self.at != now.at);
        if sorted || by.abs() < 0.5 {
            0.0
        } else {
            by
        }
    }
}

/// One pass over a list's rows: [`Self::row`] before each of them, [`Self::end`] after the last.
pub struct Steady<K> {
    memory: Id,
    /// Where the list starts, and the part in sight, on the screen.
    start: f32,
    sight: Rangef,
    at: usize,
    of: usize,
    held: Option<Row<K>>,
    first: Option<Row<K>>,
    pushed: f32,
}

impl<K: Copy + PartialEq + Send + Sync + 'static> Steady<K> {
    /// `of`: how many rows there are. `hold`: false while the list is on its way to a place of
    /// its own. (`viewport` is what `show_viewport` gives.)
    pub fn new(ui: &Ui, memory: Id, viewport: Rect, of: usize, hold: bool) -> Self {
        let start = ui.max_rect().top();
        let held = ui
            .data(|d| d.get_temp(memory))
            .filter(|_| hold && viewport.top() > 0.5);
        let sight = Rangef::new(start + viewport.top(), start + viewport.bottom());
        Self {
            memory,
            start,
            sight,
            at: 0,
            of,
            held,
            first: None,
            pushed: 0.0,
        }
    }

    /// The next row starts here (also one that is folded away to nothing: what comes out of it
    /// is below its start, so a category that opens doesn't push itself away).
    pub fn row(&mut self, ui: &mut Ui, key: K) {
        let at = self.at;
        self.at += 1;
        if self.held.is_none() && self.first.is_some() {
            return;
        }
        let row = Row {
            key,
            at,
            of: self.of,
            y: ui.cursor().top() - self.start + self.pushed,
        };
        if let Some(held) = self.held.take_if(|held| held.key == key) {
            // This pass isn't shown (see `hold`), but the mouse is looked for where its rows
            // are, so from here on they are put where they will be.
            self.pushed = held.pushed(&row);
            ui.add_space(-self.pushed);
        }
        if self.first.is_none() && self.sight.contains(ui.cursor().top()) {
            self.first = Some(row);
        }
    }

    /// After the last row: how far the list has been pushed, for [`hold`].
    pub fn end(self, ui: &mut Ui) -> f32 {
        ui.add_space(self.pushed);
        ui.data_mut(|d| match self.first {
            Some(row) => {
                d.insert_temp(self.memory, row);
            }
            None => d.remove::<Row<K>>(self.memory),
        });
        self.pushed
    }
}

/// Moves the scroll position along by what [`Steady::end`] gave, and has the frame laid out
/// again, so that it's never shown in between. Gives the position.
pub fn hold<R>(ctx: &Context, out: &ScrollAreaOutput<R>, pushed: f32) -> f32 {
    let mut state = out.state;
    if pushed != 0.0 {
        state.offset.y = (state.offset.y + pushed).max(0.0);
        state.store(ctx, out.id);
        ctx.request_discard("held the list still");
    }
    state.offset.y
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{pos2, vec2, CentralPanel, Event, Frame, Pos2, RawInput, Sense};

    /// What a frame shows: each row's top, the row under the mouse, the scroll position, and how
    /// many passes it took.
    struct Shown {
        tops: Vec<(u32, f32)>,
        under_mouse: Option<u32>,
        offset: f32,
        passes: usize,
    }

    impl Shown {
        fn top(&self, row: u32) -> f32 {
            self.tops.iter().find(|(r, _)| *r == row).expect("listed").1
        }
    }

    struct List {
        ctx: Context,
        frame: u32,
        /// (Each row's name and height.)
        rows: Vec<(u32, f32)>,
    }

    impl List {
        fn new(rows: impl IntoIterator<Item = (u32, f32)>) -> Self {
            Self {
                ctx: Context::default(),
                frame: 0,
                rows: rows.into_iter().collect(),
            }
        }

        fn show(&mut self, mouse: Option<Pos2>, to: Option<f32>) -> Shown {
            self.frame += 1;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 300.0))),
                time: Some(f64::from(self.frame) / 60.0),
                events: mouse.map(Event::PointerMoved).into_iter().collect(),
                ..Default::default()
            };
            let mut shown = Shown {
                tops: Vec::new(),
                under_mouse: None,
                offset: 0.0,
                passes: 0,
            };
            let _ = self.ctx.run(input, |ctx| {
                (shown.passes, shown.under_mouse) = (shown.passes + 1, None);
                shown.tops.clear();
                CentralPanel::default()
                    .frame(Frame::none())
                    .show(ctx, |ui| {
                        let mut area = crate::ui::scroll::vertical().auto_shrink([false, false]);
                        if let Some(y) = to {
                            area = area.vertical_scroll_offset(y);
                        }
                        let out = area.show_viewport(ui, |ui, viewport| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            // (As the server's banner above its channels.)
                            ui.add_space(50.0);
                            let mut steady = Steady::new(
                                ui,
                                Id::new("rows"),
                                viewport,
                                self.rows.len(),
                                to.is_none(),
                            );
                            for &(row, height) in &self.rows {
                                steady.row(ui, row);
                                shown.tops.push((row, ui.cursor().top()));
                                if height > 0.0 {
                                    let (rect, _) =
                                        ui.allocate_exact_size(vec2(180.0, height), Sense::hover());
                                    if ui.interact(rect, Id::new(row), Sense::click()).hovered() {
                                        shown.under_mouse = Some(row);
                                    }
                                }
                            }
                            steady.end(ui)
                        });
                        shown.offset = hold(ui.ctx(), &out, out.inner);
                    });
            });
            shown
        }
    }

    /// A hundred rows of 30, scrolled so that row 9 (at 320) is the first whole one in sight.
    fn scrolled() -> (List, Shown) {
        let mut list = List::new((0..100).map(|row| (row, 30.0)));
        let mouse = pos2(50.0, 125.0);
        list.show(Some(mouse), None);
        list.show(None, Some(300.0));
        list.show(None, None);
        let shown = list.show(None, None);
        assert_eq!(
            (shown.offset, shown.top(9), shown.under_mouse, shown.passes),
            (300.0, 20.0, Some(12), 1)
        );
        (list, shown)
    }

    #[test]
    fn what_comes_and_goes_further_up_moves_nothing_in_sight() {
        let (mut list, before) = scrolled();
        // Somebody joins the call in row 3, two leave the one in row 5, and a channel is gone.
        for (change, offset) in [((3, 62.0), 332.0), ((5, 10.0), 312.0), ((0, 0.0), 282.0)] {
            list.rows
                .iter_mut()
                .filter(|(row, _)| *row == change.0)
                .for_each(|row| row.1 = change.1);
            let shown = list.show(None, None);
            // The mouse is on the same row in the very frame that shows it.
            assert_eq!(
                (shown.offset, shown.top(9), shown.under_mouse, shown.passes),
                (offset, before.top(9), Some(12), 2),
                "{change:?}"
            );
            let shown = list.show(None, None);
            assert_eq!(
                (shown.offset, shown.top(9), shown.under_mouse, shown.passes),
                (offset, before.top(9), Some(12), 1),
                "{change:?}"
            );
        }
        list.rows.remove(0);
        list.rows.insert(2, (500, 30.0));
        let shown = list.show(None, None);
        assert_eq!(
            (shown.offset, shown.top(9), shown.under_mouse),
            (312.0, before.top(9), Some(12))
        );
    }

    #[test]
    fn what_changes_in_sight_and_below_stays_where_it_is() {
        let (mut list, before) = scrolled();
        for (row, height) in [(9, 0.0), (11, 200.0), (9, 30.0), (40, 90.0)] {
            list.rows[row].1 = height;
            let shown = list.show(None, None);
            assert_eq!(
                (shown.offset, shown.top(9), shown.passes),
                (300.0, before.top(9), 1),
                "{row}"
            );
        }
    }

    /// The category's name is cut off at the top, and its channels are folded away.
    #[test]
    fn a_category_that_opens_stays_under_the_mouse() {
        let mut list =
            List::new((0..100).map(|row| (row, if (9..12).contains(&row) { 0.0 } else { 30.0 })));
        list.show(None, Some(300.0));
        let before = list.show(None, None);
        assert_eq!((before.top(8), before.top(12)), (-10.0, 20.0));
        list.rows[9..12].iter_mut().for_each(|row| row.1 = 30.0);
        let open = list.show(None, None);
        assert_eq!(
            (open.top(8), open.top(9), open.top(12), open.offset),
            (-10.0, 20.0, 110.0, 300.0)
        );
        list.rows[9..12].iter_mut().for_each(|row| row.1 = 0.0);
        let shut = list.show(None, None);
        assert_eq!(
            (shut.top(8), shut.top(12), shut.offset),
            (-10.0, 20.0, 300.0)
        );
    }

    #[test]
    fn a_row_put_elsewhere_is_not_followed() {
        let (mut list, before) = scrolled();
        let row = list.rows.remove(9);
        list.rows.insert(60, row);
        let shown = list.show(None, None);
        assert_eq!(
            (shown.offset, shown.top(10), shown.passes),
            (300.0, before.top(9), 1)
        );
        // Somebody going from a call further up to one further down isn't that.
        list.rows[2].1 = 0.0;
        list.rows[70].1 = 60.0;
        let moved = list.show(None, None);
        assert_eq!(
            (moved.offset, moved.top(10), moved.passes),
            (270.0, shown.top(10), 2)
        );
    }

    #[test]
    fn at_the_top_new_rows_show() {
        let mut list = List::new((0..100).map(|row| (row, 30.0)));
        list.show(None, None);
        list.rows[0].1 = 62.0;
        let shown = list.show(None, None);
        assert_eq!((shown.offset, shown.top(1), shown.passes), (0.0, 112.0, 1));
    }

    #[test]
    fn at_the_bottom_it_holds_too() {
        let mut list = List::new((0..100).map(|row| (row, 30.0)));
        list.show(None, Some(5000.0));
        let before = list.show(None, None);
        assert_eq!((before.offset, before.top(99)), (2750.0, 270.0));
        for (height, offset) in [(62.0, 2782.0), (30.0, 2750.0), (0.0, 2720.0)] {
            list.rows[4].1 = height;
            let shown = list.show(None, None);
            assert_eq!(
                (shown.offset, shown.top(99), shown.passes),
                (offset, 270.0, 2),
                "{height}"
            );
            assert_eq!(list.show(None, None).offset, offset);
        }
    }
}
