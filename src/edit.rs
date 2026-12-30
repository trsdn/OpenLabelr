//! Editor logic without any window: millimetres, snapping, corner resizing, hit testing
//! and the undo stack. Everything is in label points (1/72 inch) unless noted.

use crate::model::{Kind, Label, Media, Object, Orientation, Shape};
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};
use std::collections::BTreeMap;

const MM_PER_PT: f32 = 25.4 / 72.0;
/// Smallest box a resize can make.
pub const MIN_SIZE: f32 = 4.0;

pub fn to_mm(pt: f32) -> f32 {
    pt * MM_PER_PT
}

pub fn to_pt(mm: f32) -> f32 {
    mm / MM_PER_PT
}

/// "25,9" – one decimal, German comma.
pub fn fmt_mm(mm: f64) -> String {
    format!("{mm:.1}").replace('.', ",")
}

/// A dimension for drawings: "15" or "58,9".
pub fn fmt_dim(mm: f32) -> String {
    if (mm - mm.round()).abs() < 0.05 { format!("{}", mm.round() as i32) } else { fmt_mm(mm as f64) }
}

/// Plain words for the size of a label: "62 × 15 mm · verbraucht 21 mm von der Rolle" on endless tape.
/// `canvas` is the printable area as read, `long` its length along the tape.
pub fn size_line(media: &Media, canvas: (f32, f32), long: f32) -> String {
    let (w, h) = (fmt_mm(to_mm(canvas.0) as f64), fmt_mm(to_mm(canvas.1) as f64));
    if media.endless() { format!("{w} × {h} mm bedruckt · verbraucht {} mm von der Rolle", fmt_mm(crate::print::tape_mm(long) as f64)) } else { format!("{} · bedruckbar {w} × {h} mm", media.title) }
}

/// The paper of the cut label as one reads it: the full tape width and, on endless tape,
/// the piece used (print plus blank ends); die-cut labels are their own size.
pub fn paper_mm(media: &Media, orientation: Orientation, long: f32) -> (f32, f32) {
    // Die-cut labels are named by their nominal size.
    let (across, along) = match media.page_length {
        Some(l) => (to_mm(media.page_width).round(), to_mm(l).round()),
        None => (to_mm(media.page_width).round(), crate::print::tape_mm(long)),
    };
    match orientation {
        Orientation::Landscape => (along, across),
        Orientation::Portrait => (across, along),
    }
}

/// Scale all objects from a canvas to another one. A single object keeps filling the label;
/// several keep their relative place and size, and pictures, codes and symbols their proportions.
pub fn resize_objects(objects: &mut [Object], from: (f32, f32), to: (f32, f32)) {
    if let [only] = objects {
        set_visual(only, Rect::from_min_size(pos2(0.0, 0.0), vec2(to.0, to.1)));
        return;
    }
    if from.0 <= 0.0 || from.1 <= 0.0 {
        return;
    }
    let (sx, sy) = (to.0 / from.0, to.1 / from.1);
    for o in objects {
        let r = visual(o);
        let scaled = Rect::from_min_size(pos2(r.min.x * sx, r.min.y * sy), vec2(r.width() * sx, r.height() * sy));
        let fixed_shape = matches!(o.kind, Kind::Symbol { .. } | Kind::Code { .. } | Kind::Image { .. });
        let rect = if fixed_shape {
            let side = vec2(r.width() * sx.min(sy), r.height() * sx.min(sy));
            Rect::from_center_size(scaled.center(), side)
        } else {
            scaled
        };
        set_visual(o, rect);
    }
}

/// The box an object covers on the label: 90° and 270° turn it around its centre.
/// Other angles are not handled by the editor and count as unrotated.
pub fn visual(o: &Object) -> Rect {
    let c = pos2(o.x + o.w / 2.0, o.y + o.h / 2.0);
    let size = if sideways(o) { vec2(o.h, o.w) } else { vec2(o.w, o.h) };
    Rect::from_center_size(c, size)
}

/// Put an object so that it covers `r` (the inverse of [`visual`]).
pub fn set_visual(o: &mut Object, r: Rect) {
    let (w, h) = if sideways(o) { (r.height(), r.width()) } else { (r.width(), r.height()) };
    (o.w, o.h) = (w, h);
    (o.x, o.y) = (r.center().x - w / 2.0, r.center().y - h / 2.0);
}

fn sideways(o: &Object) -> bool {
    let r = o.rotation.rem_euclid(360.0);
    (r - 90.0).abs() < 0.5 || (r - 270.0).abs() < 0.5
}

/// Rotations the corner handles can follow: the multiples of 90°.
pub fn turns_squarely(o: &Object) -> bool {
    let r = o.rotation.rem_euclid(90.0);
    r < 0.5 || r > 89.5
}

/// Which object a click at `p` means: the smallest one under it. An outline frame only
/// counts near its border, or it would cover everything inside it; a filled frame counts
/// everywhere. A line counts within `slop` (at least half its stroke) of its centre line.
pub fn pick(objects: &[Object], p: Pos2, slop: f32) -> Option<usize> {
    let hit = |o: &Object| {
        let r = visual(o);
        match o.kind {
            Kind::Rect { fill: false, stroke, shape: Shape::Rect, .. } => r.expand(slop).contains(p) && !r.shrink(stroke + slop).contains(p),
            Kind::Rect { fill: false, stroke, shape: Shape::Ellipse, .. } => in_ellipse(r.expand(slop), p) && !in_ellipse(r.shrink(stroke + slop), p),
            Kind::Rect { fill: true, shape: Shape::Ellipse, .. } => in_ellipse(r.expand(slop), p),
            Kind::Line { stroke, .. } => line_box(r, stroke + 2.0 * slop).contains(p),
            _ => r.expand(slop).contains(p),
        }
    };
    let area = |o: &Object| match o.kind {
        Kind::Line { stroke, .. } => line_box(visual(o), stroke).area(),
        _ => visual(o).area(),
    };
    objects.iter().enumerate().filter(|(_, o)| hit(o)).min_by(|(_, a), (_, b)| area(a).total_cmp(&area(b))).map(|(i, _)| i)
}

/// Move object `i` to the very front (drawn last, on top) or the very back; returns its new index.
pub fn reorder(objects: &mut Vec<Object>, i: usize, to_front: bool) -> usize {
    if i >= objects.len() {
        return i;
    }
    let o = objects.remove(i);
    if to_front {
        objects.push(o);
        objects.len() - 1
    } else {
        objects.insert(0, o);
        0
    }
}

/// True when `p` lies inside the ellipse that fills `r`.
fn in_ellipse(r: Rect, p: Pos2) -> bool {
    let (a, b) = (r.width() / 2.0, r.height() / 2.0);
    a > 0.0 && b > 0.0 && ((p.x - r.center().x) / a).powi(2) + ((p.y - r.center().y) / b).powi(2) <= 1.0
}

/// The strip `thickness` wide that a line covers: along the longer side of `r`, centred.
fn line_box(r: Rect, thickness: f32) -> Rect {
    let half = thickness / 2.0;
    if r.width() >= r.height() {
        Rect::from_min_max(pos2(r.min.x - half, r.center().y - half), pos2(r.max.x + half, r.center().y + half))
    } else {
        Rect::from_min_max(pos2(r.center().x - half, r.min.y - half), pos2(r.center().x + half, r.max.y + half))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Corner {
    NorthWest,
    NorthEast,
    SouthWest,
    SouthEast,
}

impl Corner {
    pub const ALL: [Corner; 4] = [Corner::NorthWest, Corner::NorthEast, Corner::SouthWest, Corner::SouthEast];

    pub fn of(self, r: Rect) -> Pos2 {
        match self {
            Corner::NorthWest => r.left_top(),
            Corner::NorthEast => r.right_top(),
            Corner::SouthWest => r.left_bottom(),
            Corner::SouthEast => r.right_bottom(),
        }
    }

    fn opposite(self) -> Corner {
        match self {
            Corner::NorthWest => Corner::SouthEast,
            Corner::NorthEast => Corner::SouthWest,
            Corner::SouthWest => Corner::NorthEast,
            Corner::SouthEast => Corner::NorthWest,
        }
    }

    fn west(self) -> bool {
        matches!(self, Corner::NorthWest | Corner::SouthWest)
    }

    fn north(self) -> bool {
        matches!(self, Corner::NorthWest | Corner::NorthEast)
    }
}

/// `r` with `corner` moved to `to`; the opposite corner stays, and the box never gets
/// smaller than [`MIN_SIZE`] (it stops at the fixed corner instead of flipping).
pub fn drag_corner(r: Rect, corner: Corner, to: Pos2) -> Rect {
    let fixed = corner.opposite().of(r);
    let x = if corner.west() { to.x.min(fixed.x - MIN_SIZE) } else { to.x.max(fixed.x + MIN_SIZE) };
    let y = if corner.north() { to.y.min(fixed.y - MIN_SIZE) } else { to.y.max(fixed.y + MIN_SIZE) };
    Rect::from_two_pos(fixed, pos2(x, y))
}

/// A thin line shown while an edge sits on a snap target.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Guide {
    pub vertical: bool,
    pub at: f32,
}

/// Where edges and centres may snap to: x and y positions. The label contributes its
/// edges and centre, every other object its edges and centre.
pub struct Targets {
    pub x: Vec<f32>,
    pub y: Vec<f32>,
}

impl Targets {
    pub fn new(canvas: (f32, f32), others: impl Iterator<Item = Rect>) -> Self {
        let mut t = Targets { x: vec![0.0, canvas.0 / 2.0, canvas.0], y: vec![0.0, canvas.1 / 2.0, canvas.1] };
        for r in others {
            t.x.extend([r.min.x, r.center().x, r.max.x]);
            t.y.extend([r.min.y, r.center().y, r.max.y]);
        }
        t
    }

    pub fn none() -> Self {
        Targets { x: Vec::new(), y: Vec::new() }
    }
}

/// The smallest shift that puts one of `edges` on a target within `tol`, and the target.
fn nearest(edges: &[f32], targets: &[f32], tol: f32) -> Option<(f32, f32)> {
    edges
        .iter()
        .flat_map(|e| targets.iter().map(move |t| (t - e, *t)))
        .filter(|(shift, _)| shift.abs() <= tol)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
}

/// Shift a moved box so left, centre or right (and top, centre, bottom) meet a target.
pub fn snap_move(r: Rect, targets: &Targets, tol: f32) -> (Rect, Vec<Guide>) {
    let sx = nearest(&[r.min.x, r.center().x, r.max.x], &targets.x, tol);
    let sy = nearest(&[r.min.y, r.center().y, r.max.y], &targets.y, tol);
    let guides = sx.iter().map(|(_, at)| Guide { vertical: true, at: *at }).chain(sy.iter().map(|(_, at)| Guide { vertical: false, at: *at })).collect();
    (r.translate(vec2(sx.map_or(0.0, |s| s.0), sy.map_or(0.0, |s| s.0))), guides)
}

/// Snap the two edges that meet at the dragged `corner`; the others stay.
pub fn snap_corner(r: Rect, corner: Corner, targets: &Targets, tol: f32) -> (Rect, Vec<Guide>) {
    let moving = corner.of(r);
    let sx = nearest(&[moving.x], &targets.x, tol);
    let sy = nearest(&[moving.y], &targets.y, tol);
    let to = pos2(moving.x + sx.map_or(0.0, |s| s.0), moving.y + sy.map_or(0.0, |s| s.0));
    let guides = sx.iter().map(|(_, at)| Guide { vertical: true, at: *at }).chain(sy.iter().map(|(_, at)| Guide { vertical: false, at: *at })).collect();
    (drag_corner(r, corner, to), guides)
}

/// Shift that centres `r` on the label along one axis.
pub fn center_shift(r: Rect, canvas: (f32, f32), horizontal: bool) -> f32 {
    if horizontal { canvas.0 / 2.0 - r.center().x } else { canvas.1 / 2.0 - r.center().y }
}

/// A keyboard action on the canvas.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum KeyAction {
    /// Move by this many millimetres.
    Nudge(Vec2),
    Delete,
    Duplicate,
    Next(bool),
}

/// What kind of change a label edit was, when it is the kind that is repeated quickly.
#[derive(Clone, PartialEq, Debug)]
pub enum EditKey {
    Text(usize),
    Value(String),
    Move(usize),
}

/// Classify a change: typing into one text, typing into one placeholder, or moving one object.
pub fn classify(before: (&Label, &BTreeMap<String, String>), after: (&Label, &BTreeMap<String, String>)) -> Option<EditKey> {
    let ((old, old_values), (new, new_values)) = (before, after);
    if old == new {
        let mut changed = new_values.iter().filter(|(k, v)| old_values.get(*k) != Some(v)).map(|(k, _)| k);
        return match (changed.next(), changed.next()) {
            (Some(k), None) if old_values.len() <= new_values.len() => Some(EditKey::Value(k.clone())),
            _ => None,
        };
    }
    if old.objects.len() != new.objects.len() || old_values != new_values || (old.media.as_str(), old.orientation, old.length, old.flag, old.fold) != (new.media.as_str(), new.orientation, new.length, new.flag, new.fold) {
        return None;
    }
    let mut differing = old.objects.iter().zip(&new.objects).enumerate().filter(|(_, (a, b))| a != b);
    let (i, (a, b)) = differing.next()?;
    if differing.next().is_some() {
        return None;
    }
    let mut same_text = a.clone();
    if let (Kind::Text { text: t, .. } | Kind::Code { data: t, .. }, Kind::Text { text: n, .. } | Kind::Code { data: n, .. }) = (&mut same_text.kind, &b.kind) {
        t.clone_from(n);
        if same_text == *b {
            return Some(EditKey::Text(i));
        }
    }
    let mut same_place = a.clone();
    (same_place.x, same_place.y) = (b.x, b.y);
    (same_place == *b).then_some(EditKey::Move(i))
}

/// Past states for undo and redo, oldest dropped beyond `cap`.
pub struct History<T> {
    undo: Vec<T>,
    redo: Vec<T>,
    cap: usize,
}

impl<T> History<T> {
    pub fn new(cap: usize) -> Self {
        History { undo: Vec::new(), redo: Vec::new(), cap }
    }

    /// A new edit starts from `before`; whatever could be redone is gone.
    pub fn push(&mut self, before: T) {
        self.redo.clear();
        self.undo.push(before);
        if self.undo.len() > self.cap {
            self.undo.remove(0);
        }
    }

    /// The state to go back to, given the current one.
    pub fn undo(&mut self, current: T) -> Option<T> {
        let previous = self.undo.pop()?;
        self.redo.push(current);
        Some(previous)
    }

    pub fn redo(&mut self, current: T) -> Option<T> {
        let next = self.redo.pop()?;
        self.undo.push(current);
        Some(next)
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.undo.len()
    }
}

/// Printable length along the tape of a label shown with this orientation and canvas.
pub fn long_side(orientation: Orientation, canvas: (f32, f32)) -> f32 {
    match orientation {
        Orientation::Landscape => canvas.0,
        Orientation::Portrait => canvas.1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{media, Align, LineStyle};

    fn obj(x: f32, y: f32, w: f32, h: f32) -> Object {
        Object { x, y, w, h, rotation: 0.0, kind: Kind::rect(1.0, 0.0) }
    }

    fn text(x: f32, w: f32, t: &str) -> Object {
        Object { x, y: 0.0, w, h: 10.0, rotation: 0.0, kind: Kind::Text { text: t.into(), font: "Helvetica".into(), bold: false, italic: false, size: 12.0, auto_fit: false, align: Align::Left, invert: false, underline: false, valign: Default::default(), line_spacing: 1.0, spacing: 0.0 } }
    }

    fn label(objects: Vec<Object>) -> Label {
        Label { media: "29x90".into(), orientation: Orientation::Landscape, length: None, flag: None, fold: Default::default(), numbering: Default::default(), objects }
    }

    #[test]
    fn ellipses_are_hit_on_their_outline_or_inside_when_filled() {
        let ellipse = |fill| Object { x: 0.0, y: 0.0, w: 100.0, h: 60.0, rotation: 0.0, kind: Kind::Rect { stroke: 2.0, radius: 0.0, style: LineStyle::Solid, fill, shape: Shape::Ellipse } };
        let outline = [ellipse(false)];
        assert_eq!(pick(&outline, pos2(0.5, 30.0), 2.0), Some(0), "left edge");
        assert_eq!(pick(&outline, pos2(50.0, 0.5), 2.0), Some(0), "top edge");
        assert_eq!(pick(&outline, pos2(50.0, 30.0), 2.0), None, "inside misses");
        assert_eq!(pick(&outline, pos2(2.0, 2.0), 2.0), None, "bounding-box corner is outside the ellipse");
        let filled = [ellipse(true)];
        assert_eq!(pick(&filled, pos2(50.0, 30.0), 2.0), Some(0));
        assert_eq!(pick(&filled, pos2(2.0, 2.0), 2.0), None);
        // An object inside an outline ellipse is the one that gets picked there.
        let both = [ellipse(false), obj(30.0, 20.0, 40.0, 20.0)];
        assert_eq!(pick(&both, pos2(50.0, 30.0), 2.0), None, "inside the outline frame object: only its border counts");
        assert_eq!(pick(&both, pos2(30.5, 30.0), 2.0), Some(1));
    }

    #[test]
    fn reorder_moves_to_the_ends_and_reports_the_new_place() {
        let mut v = vec![obj(0.0, 0.0, 1.0, 1.0), obj(1.0, 0.0, 1.0, 1.0), obj(2.0, 0.0, 1.0, 1.0)];
        let xs = |v: &[Object]| v.iter().map(|o| o.x as i32).collect::<Vec<_>>();
        assert_eq!(reorder(&mut v, 0, true), 2);
        assert_eq!(xs(&v), [1, 2, 0]);
        assert_eq!(reorder(&mut v, 2, false), 0);
        assert_eq!(xs(&v), [0, 1, 2]);
        assert_eq!(reorder(&mut v, 1, false), 0);
        assert_eq!(xs(&v), [1, 0, 2]);
        assert_eq!(reorder(&mut v, 9, true), 9, "out of range changes nothing");
        assert_eq!(xs(&v), [1, 0, 2]);
    }

    #[test]
    fn millimetres_round_trip_and_format() {
        assert!((to_mm(72.0) - 25.4).abs() < 1e-4 && (to_pt(25.4) - 72.0).abs() < 1e-3);
        assert_eq!(fmt_mm(25.94), "25,9");
        let m = media("29x90").unwrap();
        let long = m.long().unwrap();
        assert_eq!(size_line(m, (long, m.cross()), long), "29 × 90 mm · bedruckbar 83,9 × 25,9 mm");
        let strip = media("62").unwrap();
        let h = to_pt(15.0);
        assert_eq!(size_line(strip, (strip.cross(), h), h), "58,9 × 15,0 mm bedruckt · verbraucht 20,9 mm von der Rolle");
        assert_eq!(fmt_dim(15.0), "15");
        assert_eq!(fmt_dim(58.93), "58,9");
    }

    #[test]
    fn resizing_a_draft_keeps_one_object_full_and_scales_several() {
        let mut one = [obj(3.0, 3.0, 50.0, 20.0)];
        resize_objects(&mut one, (100.0, 40.0), (160.0, 42.0));
        assert_eq!((one[0].x, one[0].y, one[0].w, one[0].h), (0.0, 0.0, 160.0, 42.0));
        let symbol = Object { x: 10.0, y: 10.0, w: 20.0, h: 20.0, rotation: 0.0, kind: Kind::Symbol { font: "f".into(), code: 1 } };
        let mut many = [obj(0.0, 0.0, 100.0, 40.0), symbol];
        resize_objects(&mut many, (100.0, 40.0), (200.0, 20.0));
        assert_eq!((many[0].w, many[0].h), (200.0, 20.0));
        // The symbol keeps its square and its centre moves with the label.
        assert_eq!((many[1].w, many[1].h), (10.0, 10.0));
        assert!((many[1].x + 5.0 - 40.0).abs() < 0.01 && (many[1].y + 5.0 - 10.0).abs() < 0.01);
        assert!((crate::print::tape_mm(to_pt(15.0)) - 20.9).abs() < 0.1);
        assert_eq!(paper_mm(media("62").unwrap(), Orientation::Portrait, to_pt(15.0)).0.round(), 62.0);
    }

    #[test]
    fn sideways_objects_cover_a_turned_box_and_set_it_back() {
        let mut o = obj(10.0, 10.0, 40.0, 20.0);
        o.rotation = 90.0;
        let v = visual(&o);
        assert_eq!((v.width(), v.height(), v.center()), (20.0, 40.0, pos2(30.0, 20.0)));
        set_visual(&mut o, Rect::from_min_size(pos2(0.0, 0.0), vec2(30.0, 60.0)));
        assert_eq!((o.w, o.h), (60.0, 30.0));
        assert_eq!(visual(&o), Rect::from_min_size(pos2(0.0, 0.0), vec2(30.0, 60.0)));
        assert!(turns_squarely(&o));
        o.rotation = 45.0;
        assert!(!turns_squarely(&o));
    }

    #[test]
    fn corner_resize_keeps_the_opposite_corner() {
        let r = Rect::from_min_size(pos2(10.0, 20.0), vec2(40.0, 30.0));
        for c in Corner::ALL {
            let grown = drag_corner(r, c, c.of(r) + vec2(if c.west() { -7.0 } else { 7.0 }, if c.north() { -5.0 } else { 5.0 }));
            assert_eq!(c.opposite().of(grown), c.opposite().of(r), "{c:?}");
            assert_eq!((grown.width(), grown.height()), (47.0, 35.0));
        }
        // Dragging past the fixed corner stops at the minimum instead of flipping.
        let tiny = drag_corner(r, Corner::SouthEast, pos2(0.0, 0.0));
        assert_eq!((tiny.min, tiny.size()), (r.min, vec2(MIN_SIZE, MIN_SIZE)));
        let tiny = drag_corner(r, Corner::NorthWest, pos2(500.0, 500.0));
        assert_eq!((tiny.max, tiny.size()), (r.max, vec2(MIN_SIZE, MIN_SIZE)));
    }

    #[test]
    fn moves_snap_to_the_label_centre_and_to_other_objects() {
        let others = [Rect::from_min_size(pos2(100.0, 5.0), vec2(30.0, 20.0))];
        let targets = Targets::new((200.0, 70.0), others.into_iter());
        // Centre 2 pt left of the label centre.
        let (r, guides) = snap_move(Rect::from_center_size(pos2(98.0, 50.0), vec2(20.0, 10.0)), &targets, 3.0);
        assert_eq!(r.center().x, 100.0);
        assert!(guides.contains(&Guide { vertical: true, at: 100.0 }));
        // Left edge 2 pt right of another object's right edge (130), top far from anything.
        let (r, guides) = snap_move(Rect::from_min_size(pos2(132.0, 40.0), vec2(20.0, 10.0)), &targets, 3.0);
        assert_eq!((r.min.x, r.min.y), (130.0, 40.0));
        assert_eq!(guides, [Guide { vertical: true, at: 130.0 }]);
        // Out of reach, or snapping switched off.
        let far = Rect::from_min_size(pos2(60.0, 45.0), vec2(20.0, 10.0));
        assert_eq!(snap_move(far, &targets, 3.0), (far, vec![]));
        let (r, g) = snap_move(far, &Targets::none(), 3.0);
        assert!(r == far && g.is_empty());
    }

    #[test]
    fn corner_snapping_moves_only_the_dragged_edges() {
        let targets = Targets::new((200.0, 70.0), std::iter::empty());
        let r = Rect::from_min_size(pos2(10.0, 10.0), vec2(188.0, 58.0));
        let (snapped, guides) = snap_corner(r, Corner::SouthEast, &targets, 3.0);
        assert_eq!((snapped.min, snapped.max), (r.min, pos2(200.0, 70.0)));
        assert_eq!(guides.len(), 2);
    }

    #[test]
    fn centring_shifts_by_the_distance_to_the_middle() {
        let r = Rect::from_min_size(pos2(10.0, 10.0), vec2(20.0, 10.0));
        assert_eq!(center_shift(r, (200.0, 70.0), true), 80.0);
        assert_eq!(center_shift(r, (200.0, 70.0), false), 20.0);
    }

    #[test]
    fn clicks_pick_the_smallest_object_and_frames_only_at_the_border() {
        let objects = [obj(0.0, 0.0, 200.0, 70.0), text(20.0, 60.0, "x")];
        assert_eq!(pick(&objects, pos2(30.0, 5.0), 2.0), Some(1));
        assert_eq!(pick(&objects, pos2(150.0, 35.0), 2.0), None, "inside the frame is empty label");
        assert_eq!(pick(&objects, pos2(100.5, 0.5), 2.0), Some(0), "the border");
    }

    #[test]
    fn filled_frames_inverted_text_and_lines_are_hit_as_intended() {
        let mut filled = obj(0.0, 0.0, 200.0, 70.0);
        filled.kind = Kind::Rect { stroke: 1.5, radius: 0.0, style: LineStyle::Solid, fill: true, shape: Default::default() };
        assert_eq!(pick(&[filled], pos2(150.0, 35.0), 2.0), Some(0), "a filled frame is hit inside");
        let mut inverted = text(20.0, 60.0, "x");
        if let Kind::Text { invert, .. } = &mut inverted.kind {
            *invert = true;
        }
        assert_eq!(pick(&[obj(0.0, 0.0, 200.0, 70.0), inverted], pos2(50.0, 9.0), 2.0), Some(1), "inverted text is hit anywhere in its box");
        let line = Object { x: 10.0, y: 30.0, w: 100.0, h: 20.0, rotation: 0.0, kind: Kind::Line { stroke: 1.0, style: LineStyle::Solid } };
        let objects = [obj(0.0, 0.0, 200.0, 70.0), line];
        assert_eq!(pick(&objects, pos2(60.0, 45.0), 6.0), Some(1), "a few points beside the line");
        assert_eq!(pick(&objects, pos2(60.0, 35.0), 6.0), Some(1));
        assert_eq!(pick(&objects, pos2(60.0, 60.0), 6.0), None, "far from the line");
    }

    #[test]
    fn typing_moving_and_other_edits_are_told_apart() {
        let none = BTreeMap::new();
        let a = label(vec![text(0.0, 50.0, "A"), obj(0.0, 0.0, 5.0, 5.0)]);
        let mut b = a.clone();
        if let Kind::Text { text, .. } = &mut b.objects[0].kind {
            text.push('b');
        }
        assert_eq!(classify((&a, &none), (&b, &none)), Some(EditKey::Text(0)));
        let mut moved = a.clone();
        moved.objects[1].x += 3.0;
        assert_eq!(classify((&a, &none), (&moved, &none)), Some(EditKey::Move(1)));
        let mut resized = a.clone();
        resized.objects[1].w += 3.0;
        assert_eq!(classify((&a, &none), (&resized, &none)), None);
        let mut both = moved.clone();
        both.objects[0].x = 1.0;
        assert_eq!(classify((&a, &none), (&both, &none)), None);
        let typed = BTreeMap::from([("inhalt".to_string(), "x".to_string())]);
        assert_eq!(classify((&a, &none), (&a, &typed)), Some(EditKey::Value("inhalt".into())));
    }

    #[test]
    fn history_undoes_redoes_and_caps() {
        let mut h = History::new(3);
        for i in 0..5 {
            h.push(i);
        }
        assert_eq!(h.len(), 3);
        assert_eq!(h.undo(5), Some(4));
        assert_eq!(h.undo(4), Some(3));
        assert_eq!(h.redo(3), Some(4));
        h.push(9);
        assert_eq!(h.redo(0), None, "a new edit ends the redo line");
        assert_eq!(h.undo(10), Some(9));
        h.clear();
        assert_eq!(h.undo(0), None);
    }
}
