//! What an SVG costs to draw, worked out from the parsed tree before it is
//! drawn: it is untrusted, and a render cannot be stopped once it starts.

use resvg::tiny_skia::{self, PathSegment, Point};
use resvg::usvg::filtra_types::Primitive;
use resvg::usvg::{
    BaseGradient, BlendMode, ClipPath, ColorInterpolation, Group, LineCap, LineJoin, Mask, Node,
    NonZeroRect, Paint, Path, Pattern,
};
use resvg::usvg::{Size, Stop, Transform, Tree};
use std::f64::consts::PI;

/// What one SVG's layers and filters may cost, in kernel cells times pixels.
/// Sixty-four blurs at 362 pixels a side, about 185ms.
pub(super) const BUDGET: f64 = 2.0 * 1024.0 * 256.0 * 256.0;
/// What one render is made smaller to cost in all, its plain shapes included:
/// about a second.
const RENDER_BUDGET: f64 = 7.0 * BUDGET;
/// What the shortest render may cost before it is refused: about four seconds.
const REFUSED_BUDGET: f64 = 22.0 * BUDGET;
/// What a filter primitive costs, the layer it is drawn on included, in kernel
/// cells.
const PRIMITIVE_CELLS: f64 = 16.0;
/// What a layer without a filter costs, in kernel cells. Measured, about
/// twelve: priced lower so that 32 of the page's size still draw full size.
const LAYER_CELLS: f64 = 4.0;
/// What one blended by hue, saturation, colour or luminosity costs.
const HUE_CELLS: f64 = 12.0;
/// What one octave of turbulence adds, in kernel cells.
const OCTAVE_CELLS: f64 = 3.0;
/// What each input a merge takes adds, in kernel cells.
const MERGE_CELLS: f64 = 1.0;
/// The most octaves of turbulence `filtra` draws.
const MOST_OCTAVES: i32 = 24;
/// The least a filtered layer is priced at each way, and what an unfiltered
/// one gets past its content, in the page's long side: resvg adds four pixels,
/// which are most of a render at 64.
const LEAST: f32 = 4.0 / super::SHORTEST_SIDE;
/// The most cells a pixel, past which no render fits [`BUDGET`].
const MOST_CELLS: f64 = BUDGET / (super::SHORTEST_SIDE as f64 * super::SHORTEST_SIDE as f64);
/// The most nodes walked. usvg parses a shared mask once, and the walk meets
/// it once for each use, as the render does.
const MOST_NODES: u64 = 4_000_000;

/// The most one built before it is on screen may cost, its two sides together,
/// each drawn twice. Measured, a build within it took 127ms at most.
const EARLY_BUDGET: f64 = BUDGET / 2.0;
/// The most nodes the two sides of one may have.
const EARLY_NODES: u64 = 10_000;
/// What a pixel of a fill or a stroke costs in one colour, in one that is
/// blended with what is under it, and in a gradient. Like the ones below it is
/// in the cells a layer costs, not a filter, which is cheaper than its price.
const FLAT_CELLS: f64 = 0.25;
const BLENDED_CELLS: f64 = 1.5;
const SHADED_CELLS: f64 = 4.0;
/// What each stop of a gradient adds.
const STOP_CELLS: f64 = 0.03;
/// What a stop costs each time its gradient is used, and one `resvg` splits to
/// mix colours in linear light.
const READ_CELLS: f64 = 15.0;
const MIXED_CELLS: f64 = 1000.0;
/// What a pixel an embedded image is drawn over costs, and one a pattern is.
const STAMP_CELLS: f64 = 26.0;
const PATTERN_CELLS: f64 = 40.0;
/// What an edge costs for each pixel along it.
const EDGE_CELLS: f64 = 24.0;
/// What a line and a curve cost however short, once a drawing, filled and
/// stroked.
const LINE_CELLS: [f64; 2] = [50.0, 90.0];
const CURVE_CELLS: [f64; 2] = [250.0, 900.0];
/// What the two round ends of a line or a dash add.
const ROUND_CELLS: f64 = 300.0;
/// What a stroked curve longer than the page adds, times the square root of its
/// length in long sides of the page.
const FAR_CELLS: f64 = 2_500.0;
/// What two edges of one path that cross cost, once a drawing: its edges are
/// kept in order across each row. Counted by their boxes.
const CROSSED_CELLS: f64 = 1.8;
/// The least lines a path has for those to be counted, and the most cells the
/// count lays along each side of it.
const CROWDED: usize = 100;
const MOST_ALONG: f32 = 1024.0;
/// The most widths the point of a sharp join is priced to reach.
const MOST_MITER: f32 = 64.0;
/// The segments one dash is made of.
const DASH_SEGMENTS: f64 = 4.0;
/// What an embedded image's pixel costs to decode, once a drawing.
const DECODE_CELLS: f64 = 8.0;

/// What one node of a parsed SVG takes. Measured, 1.2 KB in a fan-out of
/// `<use>` and 0.7 KB in a plain list of paths.
const NODE_BYTES: u64 = 1200;

/// What drawing an SVG takes, every `<use>` copy counted.
#[derive(Default)]
pub(super) struct Price {
    /// For each pixel of the render, in kernel cells. Infinite for a document
    /// not to be drawn at any size.
    pub(super) cells: f64,
    /// The pixels its embedded images decode to.
    pub(super) decoded: u64,
    nodes: u64,
    /// What its fills, strokes and images cost for each pixel, in kernel cells.
    paint: f64,
    /// The length of its edges, in long sides of the page.
    edges: f64,
    /// What its paths' segments and dashes cost at any size, in kernel cells.
    segments: f64,
    /// The most layers open at once, in [`Walk::pages`].
    open: f64,
}

impl Price {
    pub(super) fn of(tree: &Tree) -> Self {
        let price = Self::at(tree, super::SHORTEST_SIDE);
        match super::long_side(price.cells) {
            // A pixel is less of a larger render, so less is lost to rounding.
            Some(side) if side < super::LONG_SIDE => Self::at(tree, side),
            _ => price,
        }
    }

    /// What it takes at any long side from `shortest` pixels up. A smaller
    /// render takes no more in all, though it can take more for each pixel.
    fn at(tree: &Tree, shortest: f32) -> Self {
        let mut walk = Walk {
            page: tree.size(),
            shortest,
            price: Price::default(),
        };
        let (width, height) = (walk.page.width(), walk.page.height());
        let (across, down) = (walk.whole(width), walk.whole(height));
        // resvg lets a filtered layer reach two pages past each edge.
        let most = NonZeroRect::from_xywh(-2.0 * across, -2.0 * down, 5.0 * across, 5.0 * down);
        if let Some(most) = most {
            let space = Space {
                to: Transform::identity(),
                most,
                pages: walk.pages(across, down),
                open: 0.0,
                placed: true,
            };
            walk.children(tree.root(), space);
        }
        if most.is_none() || walk.over() {
            walk.price.cells = f64::INFINITY;
        }
        walk.price
    }

    /// The side to draw at: the longest at which one render keeps within its
    /// budget, or the shortest. `None` when even that one takes far too long.
    pub(super) fn long_side(&self) -> Option<f32> {
        let long = super::long_side(self.cells)?;
        let (square, line) = (self.cells + self.paint, self.edges * EDGE_CELLS);
        if self.too_long() {
            return None;
        }
        let left = (RENDER_BUDGET - self.segments).max(1.0);
        // Where `square * side² + line * side` is what is left.
        let side = 2.0 * left / (line + (line * line + 4.0 * square * left).sqrt());
        Some(long.min(side.floor() as f32).max(super::SHORTEST_SIDE))
    }

    /// Whether even the shortest render is refused.
    fn too_long(&self) -> bool {
        let side = f64::from(super::SHORTEST_SIDE);
        let square = (self.cells + self.paint) * side * side;
        let cost = square + self.edges * EDGE_CELLS * side + self.segments;
        cost.is_nan() || cost > REFUSED_BUDGET
    }

    /// What this and `other` cost together.
    pub(super) fn with(&self, other: &Self) -> Self {
        Self {
            cells: self.cells + other.cells,
            decoded: self.decoded + other.decoded,
            nodes: self.nodes + other.nodes,
            paint: self.paint + other.paint,
            edges: self.edges + other.edges,
            segments: self.segments + other.segments,
            open: self.open.max(other.open),
        }
    }

    /// Whether it is cheap enough to build before it is on screen, drawn once at
    /// each of `sides` pixels on its long side.
    pub(super) fn early(&self, sides: [f32; 2]) -> bool {
        let sides = sides.map(f64::from);
        let squares: f64 = sides.iter().map(|side| side * side).sum();
        let cost = (self.cells + self.paint) * squares
            + self.edges * EDGE_CELLS * sides.iter().sum::<f64>()
            + self.segments * sides.len() as f64
            + self.decoded as f64 * DECODE_CELLS * sides.len() as f64;
        self.nodes <= EARLY_NODES && cost <= EARLY_BUDGET
    }

    /// What the parsed tree takes.
    pub(super) fn tree_bytes(&self) -> u64 {
        self.nodes * NODE_BYTES
    }

    /// What its layers take, drawn at `long` pixels on its long side.
    pub(super) fn layer_bytes(&self, long: f32) -> u64 {
        (self.open * 4.0 * f64::from(long).powi(2)) as u64
    }
}

/// Where resvg draws a group's content.
#[derive(Clone, Copy)]
struct Space {
    /// From the content's units to the page's, in the layer's own axes.
    to: Transform,
    /// The most a filtered layer may cover.
    most: NonZeroRect,
    /// The layer the content is drawn on, in pages.
    pages: f64,
    /// That layer and the ones under it.
    open: f64,
    /// Whether `to` says where the content is on the page, and not only its size.
    placed: bool,
}

/// The lines of a path where they are drawn.
struct Cut {
    /// How wide and high all of them are, cut at the page's edges.
    sides: (f32, f32),
    /// Those on the page.
    seen: Vec<[Point; 2]>,
    /// How long all of them are and those on the page, in the path's units.
    length: f64,
    shown: f64,
    /// The part of them on the page, by number.
    part: f64,
}

/// Follows resvg's own walk, so that each layer is priced at the size resvg
/// gives it. A layer off the page is priced as one on it, a path is not.
struct Walk {
    page: Size,
    /// The fewest pixels on the page's long side the price holds for.
    shortest: f32,
    price: Price,
}

impl Walk {
    /// Whether the document is already past what may be drawn, so that the
    /// walk can stop.
    fn over(&self) -> bool {
        let price = &self.price;
        price.cells > MOST_CELLS || price.nodes > MOST_NODES || price.too_long()
    }

    fn children(&mut self, group: &Group, space: Space) {
        self.price.nodes += group.children().len() as u64;
        for node in group.children() {
            if self.over() {
                return;
            }
            match node {
                Node::Group(child) => self.group(child, space),
                Node::Text(text) => self.group(text.flattened(), space),
                Node::Path(path) => self.path(path, space),
                Node::Image(image) if image.is_visible() => {
                    let size = image.size();
                    self.price.decoded += (size.width() * size.height()) as u64;
                    let (across, down) = scales(space.to);
                    let (width, height) = (size.width() * across, size.height() * down);
                    let pages = self.pages(width, height);
                    self.price.paint += pages.min(space.pages) * STAMP_CELLS;
                    // However thin, it is drawn over whole pixels.
                    let long = self.long();
                    self.price.edges += f64::from((width.min(long) + height.min(long)) / long);
                }
                Node::Image(_) => {}
            }
        }
    }

    fn group(&mut self, group: &Group, space: Space) {
        let to = space.to.pre_concat(group.transform());
        if !measured(to) {
            self.price.cells = f64::INFINITY;
            return;
        }
        if !group.should_isolate() {
            return self.children(group, Space { to, ..space });
        }
        let filtered = !group.filters().is_empty();
        let Some((to, most)) = (if filtered {
            upright(to, space.most, self.pixel())
        } else {
            Some((to, space.most))
        }) else {
            return;
        };
        let Some(layer) = group
            .layer_bounding_box()
            .and_then(|layer| layer.transform(to))
        else {
            return;
        };
        let pages = if filtered {
            self.pages(
                self.whole(layer.width())
                    .min(most.width())
                    .max(self.least()),
                self.whole(layer.height())
                    .min(most.height())
                    .max(self.least()),
            )
        } else {
            self.pages(
                self.whole(layer.width()) + self.least(),
                self.whole(layer.height()) + self.least(),
            )
            .min(space.pages)
        };
        let cells = match group.blend_mode() {
            BlendMode::Hue | BlendMode::Saturation | BlendMode::Color | BlendMode::Luminosity => {
                HUE_CELLS
            }
            // The price of its first primitive includes the layer.
            _ if filtered => 0.0,
            _ => LAYER_CELLS,
        };
        // A filter can move what is off the page onto it.
        let placed = space.placed && !filtered;
        let inside = Space {
            to,
            most,
            placed,
            ..space
        };
        let inside = self.layer(inside, pages, cells);
        self.children(group, inside);
        for node in group.filters().iter().flat_map(|filter| filter.nodes()) {
            self.price.cells += primitive_cells(&node.primitive, node.inputs.len()) * pages;
            if let Primitive::Image(root) = &node.primitive {
                self.children(root, inside);
            }
        }
        if let Some(clip) = group.clip_path() {
            self.clip(clip, inside);
        }
        if let Some(mask) = group.mask() {
            self.mask(mask, inside);
        }
    }

    /// A layer of `pages` opened over `space`, at `cells` a pixel.
    fn layer(&mut self, space: Space, pages: f64, cells: f64) -> Space {
        self.price.cells += cells * pages;
        let open = space.open + pages;
        self.price.open = self.price.open.max(open);
        Space {
            pages,
            open,
            ..space
        }
    }

    /// Each mask of a chain is drawn while the ones before it are held.
    fn mask(&mut self, mask: &Mask, mut space: Space) {
        let mut next = Some(mask);
        while let Some(mask) = next
            && !self.over()
        {
            space = self.layer(space, space.pages, LAYER_CELLS);
            self.price.nodes += 1;
            self.children(mask.root(), space);
            next = mask.mask();
        }
    }

    /// A clip draws shapes alone: usvg gives them no filter, mask or pattern.
    fn clip(&mut self, clip: &ClipPath, mut space: Space) {
        let mut next = Some(clip);
        while let Some(clip) = next
            && !self.over()
        {
            space = self.layer(space, space.pages, LAYER_CELLS);
            self.price.nodes += 1;
            let to = space.to.pre_concat(clip.transform());
            self.clipped(clip.root(), Space { to, ..space });
            next = clip.clip_path();
        }
    }

    fn clipped(&mut self, group: &Group, space: Space) {
        self.price.nodes += group.children().len() as u64;
        for node in group.children() {
            if self.over() {
                return;
            }
            match node {
                Node::Group(child) => {
                    let to = space.to.pre_concat(child.transform());
                    let mut inside = Space { to, ..space };
                    if let Some(clip) = child.clip_path() {
                        inside = self.layer(inside, space.pages, LAYER_CELLS);
                        self.clip(clip, inside);
                    }
                    self.clipped(child, inside);
                }
                Node::Text(text) => self.clipped(text.flattened(), space),
                Node::Path(path) => self.painted(path, space, true),
                Node::Image(_) => {}
            }
        }
    }

    fn path(&mut self, path: &Path, space: Space) {
        if !path.is_visible() {
            return;
        }
        self.painted(path, space, false);
        let fill = path.fill().map(|fill| fill.paint());
        let stroke = path.stroke().map(|stroke| stroke.paint());
        for paint in fill.into_iter().chain(stroke) {
            if let Paint::Pattern(pattern) = paint {
                self.pattern(pattern, space);
            }
        }
    }

    /// `lines` in the page's units, cut `reach` past its edges.
    fn cut(&self, lines: &[[Point; 2]], space: Space, reach: f32) -> Cut {
        let (width, height) = (self.page.width() + reach, self.page.height() + reach);
        let (mut length, mut shown) = (0.0, 0.0);
        let mut seen = Vec::with_capacity(lines.len());
        // Not a `Rect`, which cannot be a dot. A shape can cover the page with
        // no line on it, so these are of all the lines.
        let (mut x, mut y) = ((f32::MAX, f32::MIN), (f32::MAX, f32::MIN));
        for line in lines {
            length += taken(line);
            let mut ends = *line;
            space.to.map_points(&mut ends);
            let [from, end] = ends;
            // One left of the page still takes its height.
            let off = from.x.min(end.x) > width
                || from.y.min(end.y) > height
                || from.y.max(end.y) < -reach;
            for end in &mut ends {
                if space.placed {
                    end.x = end.x.clamp(-reach, width);
                    end.y = end.y.clamp(-reach, height);
                }
                x = (x.0.min(end.x), x.1.max(end.x));
                y = (y.0.min(end.y), y.1.max(end.y));
            }
            if !(space.placed && off) {
                shown += taken(line);
                seen.push(ends);
            }
        }
        Cut {
            sides: ((x.1 - x.0).max(0.0), (y.1 - y.0).max(0.0)),
            part: seen.len() as f64 / lines.len().max(1) as f64,
            seen,
            length,
            shown,
        }
    }

    /// Adds what a path costs beside its pattern's tile. One that `clips` is
    /// blended with the layer it cuts.
    fn painted(&mut self, path: &Path, space: Space, clips: bool) {
        let (across, down) = scales(space.to);
        let (data, stroke) = (path.data(), path.stroke());
        let wide = stroke.map_or(0.0, |stroke| stroke.width().get());
        let scale = across.max(down);
        let across = wide * scale;
        // How far the point of a sharp join reaches, in widths.
        let joint = stroke.map_or(1.0, |stroke| match stroke.linejoin() {
            LineJoin::Miter | LineJoin::MiterClip => stroke.miterlimit().get().min(MOST_MITER),
            LineJoin::Round | LineJoin::Bevel => 1.0,
        });
        let reach = across * joint;
        if !measured(space.to) || !reach.is_finite() {
            self.price.cells = f64::INFINITY;
            return;
        }
        let long = f64::from(self.long());
        let Cut {
            sides: (x, y),
            seen,
            length,
            shown,
            part,
        } = self.cut(&lines(data, path.fill().is_some()), space, reach);
        let drawn = seen.iter().map(taken).sum::<f64>() / long;
        let boxed = |more: f32| self.pages(x + more, y + more).min(space.pages);
        let (filled, widest) = (boxed(0.0), boxed(reach));
        let across = f64::from(across) / long;
        let fill = path.fill().map(|fill| (fill.paint(), fill.opacity()));
        let line = stroke.map(|stroke| (stroke.paint(), stroke.opacity()));
        let shaded = |stops: &[Stop]| SHADED_CELLS + STOP_CELLS * stops.len() as f64;
        // A stroke covers no more than its lines do.
        let ends = seen.len() as f64 * f64::from(joint) * across;
        let stroked = widest.min((drawn + ends) * across);
        let fill = fill.map(|fill| (fill, filled));
        for ((paint, opacity), pages) in fill.into_iter().chain(line.map(|line| (line, stroked))) {
            self.price.segments += stops(paint);
            self.price.paint += pages
                * match paint {
                    Paint::Color(_) if clips || opacity.get() < 1.0 => BLENDED_CELLS,
                    Paint::Color(_) => FLAT_CELLS,
                    Paint::LinearGradient(shade) => shaded(shade.stops()),
                    Paint::RadialGradient(shade) => shaded(shade.stops()),
                    Paint::Pattern(_) => PATTERN_CELLS,
                };
        }
        let dashes = stroke.and_then(|stroke| stroke.dasharray());
        let dashes = dashes.map_or(0.0, |dashes| {
            let round: f32 = dashes.iter().sum();
            dashes.len() as f64 / 2.0 / f64::from(round)
        });
        let curved =
            |verb: &PathSegment| matches!(verb, PathSegment::QuadTo(..) | PathSegment::CubicTo(..));
        let curves = data.segments().filter(curved).count() as f64;
        let straight = data.len() as f64 - curves;
        let thin = crossed(&seen, 0.0);
        let price = &mut self.price;
        if fill.is_some() {
            price.edges += drawn;
            price.segments += straight * LINE_CELLS[0] + curves * CURVE_CELLS[0];
            price.segments += thin * CROSSED_CELLS;
        }
        if let Some(stroke) = stroke {
            // An edge on each side, and some across it at each join and dash,
            // with half a circle on both when it is round. A curve is stroked
            // as many short ones.
            let turn = |round: bool| if round { PI } else { 0.0 };
            let join = f64::from(joint).max(4.0) + turn(stroke.linejoin() == LineJoin::Round);
            let dash = 2.0 + turn(stroke.linecap() == LineCap::Round);
            let joins = part * (straight * join + curves * 24.0) + shown * dashes * dash;
            price.edges += 2.0 * drawn + joins * across;
            let dashes = length * dashes;
            let straight = straight + dashes * DASH_SEGMENTS;
            price.segments += straight * LINE_CELLS[1] + curves * CURVE_CELLS[1];
            if stroke.linecap() == LineCap::Round {
                let starts = |verb: &PathSegment| matches!(verb, PathSegment::MoveTo(_));
                let starts = data.segments().filter(starts).count() as f64;
                price.segments += (starts + dashes) * ROUND_CELLS;
            }
            // Split by its length, on the page or not.
            let far = far(data).map(|far| far * f64::from(scale) / long);
            let far = far.filter(|&far| far > 1.0);
            price.segments += far.map(f64::sqrt).sum::<f64>() * FAR_CELLS;
            // Each has two edges, so a pair crosses four times. One that meets
            // only for its width costs less.
            let wide = (across * long) as f32;
            let met = (4.0 * thin).max(crossed(&seen, wide));
            price.segments += met * CROSSED_CELLS;
        }
    }

    /// resvg draws a pattern's whole tile, however little of it shows, and
    /// stretches it to whole pixels. That adds half a pixel at most, and no
    /// more than doubles it: a tile under half a pixel is not drawn.
    fn pattern(&mut self, pattern: &Pattern, space: Space) {
        let (across, down) = scales(space.to.pre_concat(pattern.transform()));
        let tile = pattern.rect();
        let half = 0.5 * self.pixel();
        let across = (across + half / tile.width()).min(2.0 * across);
        let down = (down + half / tile.height()).min(2.0 * down);
        let pages = self.pages(tile.width() * across, tile.height() * down);
        let to = Transform::from_scale(across, down);
        let placed = false;
        let inside = self.layer(
            Space {
                to,
                placed,
                ..space
            },
            pages,
            LAYER_CELLS,
        );
        self.children(pattern.root(), inside);
    }

    fn long(&self) -> f32 {
        self.page.width().max(self.page.height())
    }

    fn least(&self) -> f32 {
        LEAST * self.long()
    }

    /// The largest a pixel of a render is, in the page's units.
    fn pixel(&self) -> f32 {
        self.long() / self.shortest
    }

    /// The most `side` takes once it is rounded up to whole pixels, at any long
    /// side from [`Walk::shortest`] up. A whole number of long sides is whole pixels already.
    fn whole(&self, side: f32) -> f32 {
        let long = self.long();
        (side + self.pixel()).min((side / long).ceil() * long)
    }

    /// The part of a square on the page's long side, which is what a render's
    /// long side squared counts.
    fn pages(&self, width: f32, height: f32) -> f64 {
        let long = f64::from(self.long());
        f64::from(width) / long * (f64::from(height) / long)
    }
}

/// As `get_scale`, without squares that underflow and overflow.
fn scales(to: Transform) -> (f32, f32) {
    (to.sx.hypot(to.kx), to.ky.hypot(to.sy))
}

/// Whether `to` still says how large its content is. resvg scales the page
/// first, so it can draw at full size what is 0 here.
fn measured(to: Transform) -> bool {
    let (across, down) = scales(to);
    across.is_normal() && down.is_normal()
}

/// What the stops of a gradient cost each time it is used, at any size.
fn stops(paint: &Paint) -> f64 {
    let shade: &BaseGradient = match paint {
        Paint::LinearGradient(shade) => shade,
        Paint::RadialGradient(shade) => shade,
        _ => return 0.0,
    };
    let each = match shade.color_interpolation() {
        ColorInterpolation::SRGB => READ_CELLS,
        ColorInterpolation::LinearRGB => MIXED_CELLS,
    };
    shade.stops().len() as f64 * each
}

fn taken([from, end]: &[Point; 2]) -> f64 {
    let far = |from: f32, end: f32| (f64::from(end) - f64::from(from)).abs();
    far(from.x, end.x) + far(from.y, end.y)
}

/// How long each curve of `path` is at most.
fn far(path: &tiny_skia::Path) -> impl Iterator<Item = f64> {
    let mut last = Point::zero();
    path.segments().filter_map(move |segment| {
        let from = last;
        match segment {
            PathSegment::MoveTo(end) | PathSegment::LineTo(end) => {
                last = end;
                None
            }
            PathSegment::QuadTo(bend, end) => {
                last = end;
                Some(taken(&[from, bend]) + taken(&[bend, end]))
            }
            PathSegment::CubicTo(bend, back, end) => {
                last = end;
                Some(taken(&[from, bend]) + taken(&[bend, back]) + taken(&[back, end]))
            }
            PathSegment::Close => None,
        }
    })
}

/// The lines of `path`, a curve as those between its points. A fill closes what
/// is left open.
fn lines(path: &tiny_skia::Path, filled: bool) -> Vec<[Point; 2]> {
    let mut lines = Vec::with_capacity(path.points().len());
    let (mut start, mut last) = (Point::zero(), Point::zero());
    for segment in path.segments() {
        let ends = match segment {
            PathSegment::MoveTo(end) => {
                if filled && last != start {
                    lines.push([last, start]);
                }
                (start, last) = (end, end);
                continue;
            }
            PathSegment::LineTo(end) => [Some(end), None, None],
            PathSegment::QuadTo(bend, end) => [Some(bend), Some(end), None],
            PathSegment::CubicTo(bend, back, end) => [Some(bend), Some(back), Some(end)],
            PathSegment::Close => [Some(start), None, None],
        };
        for end in ends.into_iter().flatten() {
            lines.push([last, end]);
            last = end;
        }
    }
    if filled && last != start {
        lines.push([last, start]);
    }
    lines
}

/// About how many pairs of `lines`, each `wide`, cross, and never too few.
fn crossed(lines: &[[Point; 2]], wide: f32) -> f64 {
    if lines.len() < CROWDED {
        return 0.0;
    }
    let met = boxes_met(lines, wide);
    if met < 10.0 * lines.len() as f64 {
        return met;
    }
    // Lines side by side meet by their boxes and do not cross. Turned to where
    // most of them go, the boxes are thin.
    let (sin, cos) = lines.iter().fold((0.0, 0.0), |(sin, cos), [from, end]| {
        let (x, y) = (end.x - from.x, end.y - from.y);
        (
            sin + f64::from(x) * f64::from(y),
            cos + f64::from(x * x - y * y) / 2.0,
        )
    });
    let (sin, cos) = (sin.atan2(cos) / 2.0).sin_cos();
    let (sin, cos) = (sin as f32, cos as f32);
    let turn = |at: Point| Point::from_xy(at.x * cos + at.y * sin, at.y * cos - at.x * sin);
    let turned: Vec<_> = lines.iter().map(|ends| ends.map(turn)).collect();
    met.min(boxes_met(&turned, wide))
}

/// How many pairs of `lines`, each `wide`, have boxes that meet, not counting
/// each line and the next one it is joined to. The boxes are rounded out to a
/// grid, so it is never too few, and it takes as long as reading the lines a few
/// times.
fn boxes_met(lines: &[[Point; 2]], wide: f32) -> f64 {
    let side = (lines.len() as f32).sqrt().ceil().min(MOST_ALONG) as usize;
    let cells = |of: fn(&Point) -> f32| {
        let least = lines.iter().flatten().map(of).fold(f32::MAX, f32::min);
        let most = lines.iter().flatten().map(of).fold(f32::MIN, f32::max);
        let cell = ((most - least) / side as f32).max(f32::MIN_POSITIVE);
        // A cast stops at 0, and at the largest number.
        let at = move |place: f32| (((place - least) / cell) as usize).min(side - 1);
        move |[a, b]: &[Point; 2]| {
            let (a, b) = (of(a), of(b));
            (at(a.min(b) - wide / 2.0), at(a.max(b) + wide / 2.0))
        }
    };
    let (across, down) = (cells(|point| point.x), cells(|point| point.y));
    let boxes: Vec<_> = lines
        .iter()
        .map(|line| (across(line), down(line)))
        .collect();
    // What two boxes share is a box, which has one more cell and inner corner
    // than inner edges.
    let pairs = |right: usize, below: usize| {
        let row = side + 1;
        let mut held = vec![0_i32; row * row];
        for &((left, end), (top, bottom)) in &boxes {
            if left + right <= end && top + below <= bottom {
                let (end, bottom) = (end + 1 - right, bottom + 1 - below);
                held[top * row + left] += 1;
                held[top * row + end] -= 1;
                held[bottom * row + left] -= 1;
                held[bottom * row + end] += 1;
            }
        }
        let mut all = 0.0;
        for at in 0..held.len() {
            let before = if at % row > 0 { held[at - 1] } else { 0 };
            let above = if at >= row { held[at - row] } else { 0 };
            let both = if at % row > 0 && at >= row {
                held[at - row - 1]
            } else {
                0
            };
            held[at] += before + above - both;
            let held = f64::from(held[at]);
            all += held * (held - 1.0) / 2.0;
        }
        all
    };
    let met = pairs(0, 0) - pairs(1, 0) - pairs(0, 1) + pairs(1, 1);
    let joined = lines.windows(2).filter(|two| two[0][1] == two[1][0]);
    met - joined.count() as f64
}

/// `to` and `most` in the axes of a filtered group's layer. resvg draws that
/// layer without the group's rotation and skew, and a skew stretches `most` to
/// hundreds of pages. A turned `most` is rounded out to whole pixels on each
/// side.
fn upright(to: Transform, most: NonZeroRect, pixel: f32) -> Option<(Transform, NonZeroRect)> {
    let (across, down) = (to.sx.hypot(to.ky), to.kx.hypot(to.sy));
    let turn = Transform::from_row(
        to.sx / across,
        to.ky / across,
        to.kx / down,
        to.sy / down,
        0.0,
        0.0,
    );
    let back = turn.invert()?;
    let mut most = most.transform(back)?;
    if turn.has_skew() {
        most = NonZeroRect::from_ltrb(
            most.left() - pixel,
            most.top() - pixel,
            most.right() + pixel,
            most.bottom() + pixel,
        )?;
    }
    Some((back.pre_concat(to), most))
}

/// What one filter primitive over `inputs` costs per pixel, in kernel cells.
fn primitive_cells<I>(primitive: &Primitive<I>, inputs: usize) -> f64 {
    match primitive {
        // A kernel of the wrong length passes its input through.
        Primitive::ConvolveMatrix(convolve) => {
            let cells = f64::from(convolve.order_x) * f64::from(convolve.order_y);
            if convolve.kernel.len() as f64 == cells {
                cells.max(PRIMITIVE_CELLS)
            } else {
                PRIMITIVE_CELLS
            }
        }
        Primitive::Turbulence(turbulence) => {
            let octaves = turbulence.num_octaves.clamp(1, MOST_OCTAVES);
            PRIMITIVE_CELLS + OCTAVE_CELLS * f64::from(octaves)
        }
        Primitive::Merge(_) => PRIMITIVE_CELLS + MERGE_CELLS * inputs as f64,
        _ => PRIMITIVE_CELLS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price(body: &str) -> Price {
        paged(24, 24, body)
    }

    fn paged(width: u32, height: u32, body: &str) -> Price {
        Price::of(&tree(width, height, body))
    }

    fn tree(width: u32, height: u32, body: &str) -> Tree {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{width}" height="{height}">{body}</svg>"##
        );
        super::super::svg_tree(svg.as_bytes()).expect("a tree").0
    }

    /// The price of a drawing on a page of `side`, from a view box of `span`.
    fn boxed(side: &str, span: &str, body: &str) -> Price {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{side}" height="{side}" viewBox="0 0 {span} {span}">{body}</svg>"##
        );
        Price::of(&super::super::svg_tree(svg.as_bytes()).expect("a tree").0)
    }

    /// The price of what is refused before it has a tree.
    fn unchecked(width: u32, height: u32, body: &str) -> Price {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">{body}</svg>"##
        );
        let (options, resolvers) = (Default::default(), Default::default());
        Price::of(&Tree::from_str(&svg, &options, &resolvers).expect("a tree"))
    }

    fn cells(body: &str) -> f64 {
        price(body).cells.round()
    }

    /// A filter over its shape's box alone.
    const BLUR: &str = r#"<filter id="f" x="0" y="0" width="1" height="1"><feGaussianBlur stdDeviation=".01"/></filter>"#;
    /// A filter five pages wide and high, in a page of 24.
    const WIDE: &str = r#"<filter id="w" filterUnits="userSpaceOnUse" x="-999" y="-999" width="1999" height="1999"><feGaussianBlur stdDeviation="1"/></filter>"#;

    #[test]
    fn primitives_priced() {
        let one = |primitive: &str| {
            cells(&format!(
                r#"<filter id="f" x="0" y="0" width="1" height="1">{primitive}</filter><rect width="24" height="24" filter="url(#f)"/>"#
            ))
        };
        assert_eq!(one(r#"<feGaussianBlur stdDeviation="3"/>"#), 16.0);
        assert_eq!(one(r#"<feMorphology radius="9"/>"#), 16.0);
        assert_eq!(
            one(r#"<feConvolveMatrix order="1" kernelMatrix="1"/>"#),
            16.0,
            "a small kernel was priced under a layer"
        );
        let kernel = ["1"; 81].join(" ");
        assert_eq!(
            one(&format!(
                r#"<feConvolveMatrix order="9" kernelMatrix="{kernel}"/>"#
            )),
            81.0
        );
        assert_eq!(
            one(r#"<feConvolveMatrix order="200" kernelMatrix="1"/>"#),
            16.0,
            "a kernel that is never run was priced"
        );
        for (octaves, price) in [(1, 19.0), (5, 31.0), (24, 88.0), (100_000_000, 88.0)] {
            assert_eq!(
                one(&format!(r#"<feTurbulence numOctaves="{octaves}"/>"#)),
                price,
                "{octaves} octaves"
            );
        }
        let merge = format!("<feMerge>{}</feMerge>", "<feMergeNode/>".repeat(100));
        assert_eq!(one(&merge), 116.0, "a merge's inputs were not priced");
    }

    #[test]
    fn turned_layers_priced() {
        let turned = |transform: &str| {
            cells(&format!(
                r#"{BLUR}<g transform="{transform}"><rect width="24" height="24" filter="url(#f)"/></g>"#
            ))
        };
        assert_eq!(turned("rotate(45)"), 16.0, "a turned layer is no larger");
        assert_eq!(turned("scale(2 1)"), 32.0);
        assert_eq!(turned("scale(100)"), 16.0 * 25.0);
        // 1 / cos(89) pages tall.
        assert_eq!(turned("skewX(89)"), (16.0_f64 * 57.2987).round());
    }

    #[test]
    fn masks_priced() {
        let masked = |inner: &str, outer: &str| {
            cells(&format!(
                r#"{BLUR}{WIDE}<mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="99" height="99">{inner}</mask>{outer}"#
            ))
        };
        let scaled = masked(
            r#"<rect width="1" height="1" fill="white" filter="url(#f)"/>"#,
            r#"<g transform="scale(48)"><rect width="1" height="1" mask="url(#m)"/></g>"#,
        );
        assert_eq!(
            scaled,
            16.0 * 4.0 + 2.0 * LAYER_CELLS,
            "a mask was priced at its own scale"
        );
        // Turned back inside a skewed layer, whose limit the skew stretched.
        let back = masked(
            r#"<g transform="skewX(-85)"><rect width="24" height="24" fill="white" filter="url(#w)"/></g>"#,
            r#"<g transform="skewX(85)"><rect width="24" height="24" filter="url(#f)" mask="url(#m)"/></g>"#,
        );
        assert!(back > 16.0 * 2000.0, "a mask in a skewed layer cost {back}");
    }

    #[test]
    fn mask_chain_priced() {
        let chain = format!(
            r#"{BLUR}<mask id="c" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24"><rect width="24" height="24" fill="white" filter="url(#f)"/></mask><mask id="b" mask="url(#c)" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24"><rect width="24" height="24" fill="white"/></mask><mask id="a" mask="url(#b)" maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24"><rect width="24" height="24" fill="white"/></mask><rect width="24" height="24" mask="url(#a)"/>"#
        );
        assert_eq!(cells(&chain), 16.0 + 4.0 * LAYER_CELLS);
    }

    #[test]
    fn patterns_priced() {
        let filled = |pattern: &str, content: &str, shape: &str| {
            cells(&format!(
                r#"{BLUR}{WIDE}<pattern id="p" patternUnits="userSpaceOnUse" {pattern}>{content}</pattern>{shape}"#
            ))
        };
        let shape = r#"<rect width="24" height="24" fill="url(#p)"/>"#;
        let plain = r#"<rect width="1" height="1"/>"#;
        assert_eq!(
            filled(r#"width="240" height="240""#, plain, shape),
            LAYER_CELLS * 100.0,
            "a tile past the page was not priced whole"
        );
        let scaled = filled(
            r#"width=".24" height=".24" patternTransform="scale(100)""#,
            r#"<rect width=".24" height=".24" filter="url(#w)"/>"#,
            shape,
        );
        assert_eq!(
            scaled,
            16.0 * 25.0 + LAYER_CELLS,
            "a pattern's own scale was left out"
        );
        let boxed = cells(&format!(
            r#"{WIDE}<pattern id="p" width="1" height="1" viewBox="0 0 .24 .24"><rect width=".24" height=".24" filter="url(#w)"/></pattern>{shape}"#
        ));
        assert_eq!(boxed, scaled, "a view box's scale was left out");
        let stroked = filled(
            r#"width="24" height="24""#,
            plain,
            r#"<path d="M0 0H24" fill="none" stroke="url(#p)"/>"#,
        );
        assert_eq!(stroked, LAYER_CELLS, "a stroke's pattern was not priced");
    }

    #[test]
    fn filter_images_priced() {
        let image = format!(
            r##"{WIDE}<defs><rect id="i" width="24" height="24" filter="url(#w)"/></defs><filter id="o" filterUnits="userSpaceOnUse" x="2352" y="-48" width="120" height="120"><feImage x="2352" y="-48" width="120" height="120" xlink:href="#i"/></filter><g transform="translate(-2400 0)"><rect x="2400" width="24" height="24" filter="url(#o)"/></g>"##
        );
        assert_eq!(cells(&image), 2.0 * 16.0 * 25.0);
    }

    #[test]
    fn layers_priced() {
        let faded = |size: u32| {
            cells(&format!(
                r#"<g opacity=".5"><rect width="{size}" height="{size}"/><rect width="1" height="1"/></g>"#
            ))
        };
        assert_eq!(faded(24), LAYER_CELLS);
        assert_eq!(
            faded(12),
            (LAYER_CELLS * 0.5625 * 0.5625).round(),
            "a small layer cost a page"
        );
        assert_eq!(faded(999), LAYER_CELLS, "a layer is cut to the page");
        let hue = r#"<g style="mix-blend-mode:hue"><rect width="24" height="24"/></g>"#;
        assert_eq!(cells(hue), 3.0 * LAYER_CELLS);
        let clipped = r#"<clipPath id="c"><rect width="24" height="24"/></clipPath><rect width="24" height="24" clip-path="url(#c)"/>"#;
        assert_eq!(cells(clipped), 2.0 * LAYER_CELLS);
    }

    #[test]
    fn svg_weighed() {
        let path = r#"<path d="M0 0L24 24" stroke="red"/>"#;
        assert_eq!(price(path).nodes, 1);
        // Every copy counts, though the file names it once.
        let copies = format!(
            r##"<defs><g id="a">{}</g></defs>{}"##,
            path.repeat(10),
            r##"<use xlink:href="#a"/>"##.repeat(10)
        );
        assert!(price(&copies).nodes >= 100, "copies were not counted");
        // Layers one inside the other are held together; side by side, not.
        let faint = |body: &str| format!(r#"<g opacity="0.5">{body}{body}</g>"#);
        assert_eq!(price(&faint(&faint(&faint(path)))).open, 3.0);
        assert_eq!(price(&faint(path).repeat(5)).open, 1.0);
        assert_eq!(price(path).open, 0.0);
    }

    #[test]
    fn thin_layers_priced() {
        // resvg draws each at least four pixels wide.
        let line = r#"<path d="M0 0H24V.0001H0Z" opacity=".5"/>"#.repeat(1000);
        assert!(
            cells(&line) > 200.0,
            "a thousand thin layers cost {}",
            cells(&line)
        );
        let small = format!(
            r#"{BLUR}{}"#,
            r#"<rect width="2.4" height="2.4" filter="url(#f)"/>"#.repeat(100)
        );
        // Each is 7 pixels by 7 at 64, where a page is 64 by 64.
        let small = cells(&small);
        assert!(
            (19.0..22.0).contains(&small),
            "a hundred small filters cost {small}"
        );
        let thin = format!(
            r#"{BLUR}{}"#,
            r#"<rect width="24" height=".0001" filter="url(#f)"/>"#.repeat(1000)
        );
        assert_eq!(cells(&thin), 1000.0);
    }

    #[test]
    fn strips_priced() {
        let icons = (0..62)
            .map(|n| {
                format!(
                    r#"<rect x="{}" width="64" height="64" filter="url(#f)"/>"#,
                    n * 64
                )
            })
            .collect::<String>();
        let cells = paged(4000, 64, &format!("{BLUR}{icons}")).cells;
        assert!(cells < 8.0, "a strip of small filters cost {cells}");
    }

    #[test]
    fn thin_page_priced() {
        // One pixel of the 64 a square has, for the group's layer and the mask's.
        let faded = r#"<mask id="m"><rect width="100000" height="1"/></mask><g mask="url(#m)"><rect width="100000" height="1"/></g>"#;
        let thin = paged(100_000, 1, faded).cells;
        let least = 2.0 * LAYER_CELLS / 64.0;
        assert!(
            (least..least * 1.01).contains(&thin),
            "a page of 64 by 1 cost {thin}"
        );
    }

    /// The pixels the layers of a `width` by `height` page holding `body` are
    /// priced at, its long side at `long`.
    fn layered(width: u32, height: u32, body: &str, long: f64) -> f64 {
        let price = Price::at(&tree(width, height, body), super::super::SHORTEST_SIDE);
        price.open * long * long
    }

    #[test]
    fn page_sides_rounded() {
        let faded =
            r#"<g opacity=".5"><rect width="9999" height="100"/><rect width="1" height="1"/></g>"#;
        // 1.016 pixels high at 64, which resvg draws as two.
        let thin = layered(6300, 100, faded, 64.0);
        assert!(
            (128.0..130.0).contains(&thin),
            "a page of 64 by 2 cost {thin}"
        );
        // One pixel high at 64, and 1.016 at 65.
        let thin = layered(6400, 100, faded, 65.0);
        assert!(
            (130.0..134.0).contains(&thin),
            "a page of 65 by 2 cost {thin}"
        );
        let whole = layered(6400, 6400, &faded.replace("100", "6400"), 64.0);
        assert_eq!(whole, 4096.0, "a page of whole pixels was rounded up");
    }

    #[test]
    fn filtered_layers_rounded() {
        let blurred = |size: u32| {
            let body = format!(
                r#"{BLUR}<rect x="300" y="300" width="{size}" height="{size}" filter="url(#f)"/>"#
            );
            layered(640, 640, &body, 64.0)
        };
        let small = blurred(41);
        assert!(
            (25.0..27.0).contains(&small),
            "a layer of 5 by 5 cost {small}"
        );
        // 5 by 5 pages of 64 by 2, where the filter reaches past them.
        let wide = |turn: &str| {
            let body =
                format!(r#"{WIDE}<g {turn}><rect width="100" height="100" filter="url(#w)"/></g>"#)
                    .replace("999", "99999");
            layered(6300, 100, &body, 64.0)
        };
        let reach = wide("");
        assert!(
            (3200.0..3300.0).contains(&reach),
            "a filter of 320 by 10 cost {reach}"
        );
        // resvg draws it 235 by 234.
        let turned = wide(r#"transform="rotate(45)""#);
        assert!(
            (54_990.0..56_000.0).contains(&turned),
            "a turned filter cost {turned}"
        );
    }

    #[test]
    fn shapes_priced() {
        let long = |shape: &str, uses: usize| {
            let uses = r##"<use xlink:href="#s"/>"##.repeat(uses);
            price(&format!(r#"<defs><g id="s">{shape}</g></defs>{uses}"#)).long_side()
        };
        let page = |more: &str| format!(r#"<rect width="24" height="24" {more}/>"#);
        let blended = page(r#"fill-opacity=".5""#);
        assert_eq!(long(&blended, 100), Some(1024.0));
        // Drawn at 1024 these take two seconds, and ten times as many twenty.
        assert!(long(&blended, 1_000).is_some_and(|side| (600.0..900.0).contains(&side)));
        assert!(long(&blended, 10_000).is_some_and(|side| (150.0..300.0).contains(&side)));
        let least = Some(super::super::SHORTEST_SIDE);
        assert_eq!(long(&blended, 100_000), least, "within four seconds");
        assert_eq!(
            long(&blended.repeat(4), 100_000),
            None,
            "a render of minutes"
        );
        assert_eq!(
            long(&page(""), 1_000),
            Some(1024.0),
            "opaque ones are cheap"
        );
        let shades = |shade: &str| {
            format!(
                r##"<{shade} id="g"><stop/><stop offset="1" stop-color="red"/></{shade}>{}"##,
                page(r##"fill="url(#g)""##)
            )
        };
        for shade in ["linearGradient", "radialGradient"] {
            assert!(
                long(&shades(shade), 1_000).is_some_and(|side| side < 600.0),
                "{shade}"
            );
        }
        let tiled = format!(
            r##"<pattern id="p" patternUnits="userSpaceOnUse" width="1" height="1"><rect width="9" height="9"/></pattern>{}"##,
            page(r##"fill="url(#p)""##)
        );
        assert!(
            long(&tiled, 500).is_some_and(|side| side < 240.0),
            "a pattern"
        );
        let zigzag = format!(r#"<path d="M0 0{}"/>"#, "L24 24L0 0".repeat(500));
        assert!(long(&zigzag, 100).is_some_and(|side| side < 500.0), "edges");
        let clip = format!(
            r##"<clipPath id="c">{}</clipPath><rect width="24" height="24" clip-path="url(#c)"/>"##,
            page("").repeat(1_000)
        );
        assert!(
            long(&clip, 10).is_some_and(|side| side < 300.0),
            "a clip's shapes"
        );
        // As a chart or a map holds them.
        let dot = r#"<circle cx="3" cy="3" r=".1" fill-opacity=".4"/>"#;
        assert_eq!(long(dot, 20_000), Some(1024.0), "small shapes");
        let stroke = |body: &str| format!(r#"<g fill="none" stroke="red">{body}</g>"#);
        let short = "l.3 .2l-.3-.2".repeat(500);
        let wide = format!(r#"<path d="M12 12{short}" stroke-width="6"/>"#);
        assert!(
            long(&stroke(&wide), 100).is_some_and(|side| side < 500.0),
            "joins"
        );
        let round = stroke(&wide.replace("/>", r#" stroke-linejoin="round"/>"#));
        assert!(long(&round, 100) < long(&stroke(&wide), 100), "round joins");
        let bends = "c.1 .2 .2-.1 .3 0s-.1 .2-.3 0".repeat(500);
        let bends = format!(r#"<path d="M12 12{bends}" stroke-width="6"/>"#);
        assert!(
            long(&stroke(&bends), 10).is_some_and(|side| side < 700.0),
            "curves"
        );
        let dashed = r#"<path d="M0 0L24 24" stroke-width="9" stroke-dasharray=".05"/>"#;
        assert!(
            long(&stroke(dashed), 1_000).is_some_and(|side| side < 200.0),
            "dashes"
        );
    }

    #[test]
    fn small_shapes_priced() {
        let shape = r##"<path d="M1 1h.01v.01z" fill="url(#g)"/>"##;
        let shaded = |mix: &str, uses: usize| {
            // `usvg` drops one at the place of another.
            let stop = |at: usize| format!(r#"<stop offset="{}"/>"#, at as f64 / 2_000.0);
            let stops: String = (0..2_000).map(stop).collect();
            let shade = format!(r#"<linearGradient id="g" color-interpolation="{mix}">"#);
            price(&format!(
                "{shade}{stops}</linearGradient>{}",
                shape.repeat(uses)
            ))
        };
        let side = |mix: &str, uses: usize| shaded(mix, uses).long_side();
        let least = Some(super::super::SHORTEST_SIDE);
        assert_eq!(side("sRGB", 1_000), Some(1024.0));
        assert_eq!(side("linearRGB", 1_000), least, "a render of 2.6 s");
        assert_eq!(side("sRGB", 32_000), least, "stops read for each use");
        let mixed = shaded("linearRGB", 10_000);
        assert_eq!(mixed.long_side(), None, "stops mixed for each use");
        assert!(mixed.cells.is_infinite(), "refused at every size");
        let bends = "c.01 0 .01 .01 0 .01".repeat(500);
        let bends = format!(r#"<path d="M9 9{bends}"/>"#).repeat(8_000);
        assert_eq!(price(&bends).long_side(), least, "filled curves");
        let dashed = |cap: &str| {
            let line =
                r#"<path d="M0 0L24 24" stroke="red" stroke-width="9" stroke-dasharray=".05""#;
            price(&format!(r#"{line} stroke-linecap="{cap}"/>"#).repeat(300))
        };
        let (round, butt) = (dashed("round"), dashed("butt"));
        assert!(round.long_side() < butt.long_side(), "round dashes");
        assert!(round.edges > 2.0 * butt.edges, "the edges of round dashes");
    }

    #[test]
    fn stroke_ends_priced() {
        let stroked = |line: &str, more: &str, uses: usize| {
            let line = format!(r#"<path d="{line}" fill="none" stroke="red" {more}/>"#);
            price(&line.repeat(uses)).long_side()
        };
        let disc = r#"stroke-width="24" stroke-linecap="round" stroke-opacity=".5""#;
        let page = stroked("M12 12h0", disc, 2_000);
        assert!(
            page.is_some_and(|side| side < 700.0),
            "a dot as large as the page"
        );
        let dots = "M12 12h0".repeat(2_000);
        let shade = r#"stroke-width="24" stroke-linecap="round" stroke-linejoin="bevel""#;
        assert!(stroked(&dots, shade, 5) < Some(1024.0), "dots in one path");
        let away = "M-99-99h.001".repeat(1_000);
        let dashes = r#"stroke-width="9" stroke-dasharray=".05""#;
        let mixed = stroked(&format!("M0 0L24 24{away}"), dashes, 300);
        assert!(
            mixed.is_some_and(|side| side < 500.0),
            "dashes among lines not seen"
        );
        let sharp = "M0 12L9 12.1L0 12.2".repeat(100);
        let limit = |limit: &str| {
            let miter = format!(r#"stroke-width="1" stroke-miterlimit="{limit}""#);
            stroked(&sharp, &miter, 100)
        };
        assert!(limit("60") < limit("4"), "the points of sharp joins");
        assert_eq!(limit("64"), limit("1000000"), "no point reaches further");
        let dotted = |line: &str| price(&format!(r#"<path d="{line}" fill="none" stroke="red"/>"#));
        let many: String = (0..20).map(|at| format!("M{at} {at}h0")).collect();
        let (one, many) = (dotted("M9 9h0").paint, dotted(&many).paint);
        assert!(many > 10.0 * one, "20 dots cost {many}, one {one}");
        let wide = |fill: &str| {
            let stroke = r#"stroke="red" stroke-width="2" stroke-miterlimit="10""#;
            price(&format!(r#"<path d="M9 9h1v1z" fill="{fill}" {stroke}/>"#)).paint
        };
        let bare = price(r#"<path d="M9 9h1v1z"/>"#).paint;
        let fill = wide("red") - wide("none");
        assert!(fill < 2.0 * bare, "a fill as wide as its joins");
        let beside = dotted(&format!("M40 3{}", "l.1 .1-.1 0".repeat(100)));
        assert!(beside.edges < 1e-6, "joins beside the page");
        let moved = r##"<filter id="f"><feOffset dx="9"/></filter><g filter="url(#f)"><path d="M40 3l1 1" stroke="red"/></g>"##;
        assert!(price(moved).edges > 0.1, "a filter can bring them back");
        let ends =
            |more: &str| price(&format!(r#"<path d="M1 1h9" stroke="red" {more}/>"#)).segments;
        let (flat, dashed) = (ends(""), ends(r#"stroke-dasharray=".1""#));
        assert!(dashed > flat + 30_000.0 / 2.0, "90 dashes cost {dashed}");
        assert_eq!(ends(r#"stroke-linecap="round""#), flat + 300.0);
    }

    #[test]
    fn far_lines_priced() {
        let shapes = r#"<path d="M0 0h24v24H0z" fill-opacity=".5"/>"#.repeat(2_000);
        let far = |line: &str| {
            let far = format!(r#"<path d="{line}" fill="none" stroke="red" stroke-width=".1"/>"#);
            price(&format!("{far}{shapes}")).long_side()
        };
        assert!(
            far("M0 0L2e38 2e38") < Some(1024.0),
            "a length past a number"
        );
        let curve = r#"<path d="M99 0C90000 0 99 90000 90000 90000" fill="none" stroke="red"/>"#;
        assert_eq!(
            price(&curve.repeat(10_000)).long_side(),
            None,
            "curves off the page"
        );
        let huge = |scale: &str, more: &str| {
            let shape = format!(r#"<path transform="scale({scale})" d="M0 0h1v1z" {more}/>"#);
            price(&format!(r#"<g transform="scale({scale})">{shape}</g>"#)).long_side()
        };
        let stroke = r#"stroke="red" stroke-width="9""#;
        assert_eq!(huge("1e30", ""), None, "a scale past a number");
        assert_eq!(huge("1e19", stroke), None, "a stroke past a number");
        assert_eq!(huge("1e10", stroke), None, "a stroke far too wide");
        assert_eq!(huge("1e10", ""), Some(1024.0), "a fill is cut at the page");
        let near = r#"<path d="M9 0C9 0 9 9 9 9" fill="none" stroke="red"/>"#;
        assert_eq!(price(&near.repeat(10_000)).long_side(), Some(1024.0));
        let near = price(near).segments;
        assert!(
            (900.0..1_100.0).contains(&near),
            "a curve on the page: {near}"
        );
    }

    #[test]
    fn tiny_scales_priced() {
        let drawn = |side: &str, span: &str, body: &str| {
            let price = boxed(side, span, &body.replace("SPAN", span));
            [price.cells, price.paint, price.edges, price.segments]
        };
        let close = |one: [f64; 4], other: [f64; 4]| {
            let near = |(one, other): (f64, f64)| (one - other).abs() <= 1e-3 * other;
            one.into_iter().zip(other).all(near)
        };
        let stroke = r#"fill="none" stroke="red" stroke-width="SPAN""#;
        let tile = r##"<pattern id="p" patternUnits="userSpaceOnUse" width="SPAN" height="SPAN"><rect width="SPAN" height="SPAN"/></pattern><rect width="SPAN" height="SPAN" fill="url(#p)"/>"##;
        let image = r#"<image width="SPAN" height="SPAN" xlink:href="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="/>"#;
        let far =
            r#"<path d="M0 0C9000 0 0 9000 9000 9000" fill="none" stroke="red" stroke-width="9"/>"#;
        for (what, body) in [
            ("a line", format!(r#"<path d="M0 0LSPAN SPAN" {stroke}/>"#)),
            ("a tile", tile.to_owned()),
            ("an image", image.to_owned()),
            ("a far curve", far.to_owned()),
        ] {
            let same = drawn("1000", "1000", &body);
            assert!(same[1] > 0.0, "{what} is drawn");
            let small = drawn("1e-24", "1000", &body);
            assert!(
                close(small, same),
                "{what} on a tiny page: {small:?}, {same:?}"
            );
            if !body.contains("9000") {
                let wide = drawn("1000", "1e26", &body);
                assert!(
                    close(wide, same),
                    "{what} in a huge box: {wide:?}, {same:?}"
                );
            }
        }
    }

    #[test]
    fn lost_scales_refused() {
        // resvg fills the page with each of these.
        let shape = r#"<rect width="1e13" height="1e13"/>"#;
        let layer = format!(r#"<g opacity=".5">{shape}{shape}</g>"#);
        let clip = r##"<clipPath id="c"><path transform="scale(1e-5)" d="M0 0h1e13v1e13z"/></clipPath><rect width="1e8" height="1e8" clip-path="url(#c)"/>"##;
        let within =
            |scale: &str, body: &str| format!(r#"<g transform="scale({scale})">{body}</g>"#);
        for (what, body) in [
            ("both ways", within("1e-5", &within("1e-5", shape))),
            ("one way", within("1e-5 1", &within("1e-5 1", shape))),
            ("a layer", within("1e-5 1", &within("1e-5 1", &layer))),
            ("a clip", clip.to_owned()),
            (
                "too few digits",
                within("1e-5", &shape.replace("1e13", "1e8")),
            ),
        ] {
            assert_eq!(boxed("1e-33", "1000", &body).long_side(), None, "{what}");
            assert!(boxed("1000", "1000", &body).long_side().is_some(), "{what}");
        }
    }

    #[test]
    fn refused_walk_stops() {
        // What comes after a refused shape is counted and not gone into.
        let refused = r#"<path transform="scale(1e30)" d="M0 0h1v1z"/>"#;
        let shapes = r#"<path d="M0 0h1v1z"/>"#.repeat(4);
        let nodes = |body: &str| {
            let price = price(body);
            assert!(price.cells.is_infinite());
            price.nodes
        };
        let drawn = |after: &str| {
            nodes(&format!(
                r#"<g transform="scale(1e30)">{refused}</g>{after}"#
            ))
        };
        let groups = format!(r#"<g opacity=".5">{shapes}</g>"#).repeat(9);
        assert_eq!(drawn(&groups), drawn("") + 9, "a drawing's groups");
        let clip = |after: &str| {
            nodes(&format!(
                r##"<clipPath id="i">{shapes}</clipPath><clipPath id="c">{refused}{after}</clipPath><g transform="scale(1e30)"><rect width="9e-30" height="9e-30" clip-path="url(#c)"/></g>"##
            ))
        };
        let cut = r##"<path d="M0 0h1v1z" clip-path="url(#i)"/>"##.repeat(9);
        assert_eq!(clip(&cut), clip("") + 9, "a clip's shapes");
    }

    #[test]
    fn open_fills_closed() {
        let edges = |line: &str| price(&format!(r#"<path d="{line}"/>"#)).edges;
        let closed = edges("M0 0H24V24zM0 24H24V0z");
        assert_eq!(edges("M0 0H24V24M0 24H24V0"), closed);
    }

    #[test]
    fn sides_add_up() {
        let one = Price {
            cells: 1.0,
            paint: 2.0,
            edges: 3.0,
            segments: 4.0,
            ..Price::default()
        };
        let both = one.with(&one);
        let sums = [both.cells, both.paint, both.edges, both.segments];
        assert_eq!(sums, [2.0, 4.0, 6.0, 8.0]);
    }

    #[test]
    fn long_drawing_shortest() {
        let price = Price {
            cells: 1.0,
            segments: 8.0 * BUDGET,
            ..Price::default()
        };
        assert_eq!(price.long_side(), Some(super::super::SHORTEST_SIDE));
        let lost = Price {
            edges: f64::NAN,
            ..Price::default()
        };
        assert_eq!(lost.long_side(), None, "a price that is not a number");
    }

    #[test]
    fn thin_strokes_kept() {
        // As a graph or a chart holds them.
        let line = |at: usize| {
            let (from, to) = (at * 7919 % 2399, at * 104_729 % 2399);
            let (from, to) = (from as f64 / 100.0, to as f64 / 100.0);
            format!(r#"<path d="M0 {from:.2}L24 {to:.2}"/>"#)
        };
        let lines: String = (0..3_000).map(line).collect();
        let shade = r#"<linearGradient id="g"><stop/><stop offset="1"/></linearGradient>"#;
        for paint in [r#"red" stroke-opacity=".5"#, "url(#g)"] {
            let drawn = format!(r#"{shade}<g stroke-width=".02" stroke="{paint}">{lines}</g>"#);
            assert_eq!(price(&drawn).long_side(), Some(1024.0), "{paint}");
        }
    }

    #[test]
    fn unseen_lines_free() {
        // A map of which one hundredth shows.
        let line = "l.05 .02l-.02 .05l-.05-.02l.02-.05".repeat(25);
        let places = (0..5_000).map(|at| (at * 7919 % 2399, at * 104_729 % 2399));
        let line = |(x, y): (usize, usize)| {
            let (x, y) = (x as f64 / 100.0, y as f64 / 100.0);
            format!(r#"<path d="M{x} {y}{line}" fill="none" stroke="red" stroke-width=".002"/>"#)
        };
        let lines: String = places.map(line).collect();
        let around = r#"<path d="M-900-900H900V900H-900z" fill-opacity=".5"/>"#;
        let around = price(&around.repeat(2_000)).long_side();
        assert!(
            around < Some(1024.0),
            "no edge of it shows, and it covers the page"
        );
        let near = |more: &str| {
            let near = r#"transform="scale(100)translate(-12-12)""#;
            price(&format!("{more}<g {near}>{lines}</g></g>")).long_side()
        };
        assert_eq!(near("<g>"), Some(1024.0));
        assert_eq!(
            near(r#"<g opacity=".9">"#),
            Some(1024.0),
            "a layer ends at the page"
        );
        let moved = r##"<filter id="f"><feOffset dx="9"/></filter><g filter="url(#f)">"##;
        assert!(near(moved) < Some(1024.0), "a filter can bring them back");
    }

    /// `count` countries of `points` points each, outlined.
    fn map(count: usize, points: u16, within: &str) -> Price {
        let mut around = String::new();
        for point in 0..points {
            let (y, x) = (f64::from(point) / f64::from(points) * 2.0 * PI).sin_cos();
            let far = if point % 2 == 0 { 5.0 } else { 4.9 };
            around += &format!("{:.2} {:.2} ", x * far, y * far);
        }
        let place = |at: usize| {
            let (x, y) = (at * 7919 % 1000, at * 104_729 % 800);
            format!(r##"<use xlink:href="#c" x="{x}" y="{y}"/>"##)
        };
        let places: String = (0..count).map(place).collect();
        let country = format!(
            r##"<path id="c" d="M{around}z" fill="#8a4" stroke="#333" stroke-width=".3"/>"##
        );
        let page = r#"<clipPath id="p"><path d="M0 0H1000V800H0z"/></clipPath>"#;
        let body = format!("<defs>{country}{page}</defs><g {within}>{places}</g>");
        paged(1000, 800, &body)
    }

    #[test]
    fn large_maps_drawn() {
        let zoomed = r##"clip-path="url(#p)" transform="translate(-9e3-8e3)scale(20)""##;
        for (count, points, within) in [
            (20_000, 50, ""),
            (60_000, 50, ""),
            (1_000, 1_000, ""),
            (20_000, 50, zoomed),
        ] {
            let side = map(count, points, within).long_side();
            assert_eq!(side, Some(1024.0), "{count} of {points} points, {within}");
        }
    }

    #[test]
    fn crossings_counted() {
        let place = |at: usize, by: usize| (at * by % 2399) as f32;
        let counts = |far: usize, reach: f32, wide: f32| {
            let line = |at: usize| {
                // Every fourth is in one corner, where a sample could miss it.
                let scale = if at.is_multiple_of(4) { 0.01 } else { 1.0 };
                let from = [place(at, 7919), place(at, 104_729)].map(|to| to * scale);
                let end = [place(at, 31), place(at, 577)].map(|by| by / 2399.0 * reach * scale);
                [
                    Point::from_xy(from[0], from[1]),
                    Point::from_xy(from[0] + end[0], from[1] + end[1]),
                ]
            };
            let lines: Vec<_> = (0..far).map(line).collect();
            let meet = |a: &[Point; 2], b: &[Point; 2]| {
                a[0].x <= b[1].x + wide
                    && b[0].x <= a[1].x + wide
                    && a[0].y <= b[1].y + wide
                    && b[0].y <= a[1].y + wide
            };
            let pairs = lines.iter().enumerate();
            let met = pairs.map(|(at, a)| lines[at + 1..].iter().filter(|b| meet(a, b)).count());
            (boxes_met(&lines, wide), met.sum::<usize>() as f64)
        };
        for (far, reach, wide) in [
            (150, 900.0, 0.0),
            (2_000, 900.0, 0.0),
            (2_000, 90.0, 0.0),
            (2_000, 9.0, 300.0),
            (2_000, 0.0, 0.0),
        ] {
            let (counted, met) = counts(far, reach, wide);
            let next = far as f64;
            assert!(counted >= met, "{counted} of {met}, {reach} long");
            // Those that share a cell without meeting, most of them in the corner.
            let most = met * 1.3 + next * next / 16.0;
            assert!(counted <= most, "{counted} for {met}, {reach} long");
        }
    }

    #[test]
    fn apart_all_counted() {
        // Pairs that cross, each far from the others, and no two joined.
        let place = |at: u16| f32::from(at / 2 % 16) * 10.0;
        let line = |at: u16| {
            let (x, y) = (place(at), f32::from(at / 32) * 10.0);
            let lean = if at.is_multiple_of(2) { 0.0 } else { 1.0 };
            [
                Point::from_xy(x + lean, y),
                Point::from_xy(x + 1.0 - lean, y + 1.0),
            ]
        };
        let lines: Vec<_> = (0..512).map(line).collect();
        assert_eq!(boxes_met(&lines, 0.0), 256.0);
    }

    #[test]
    fn hatching_not_crossed() {
        let hatch = |lean: f32| -> Vec<_> {
            let line = |at: u16| {
                let x = f32::from(at) / 100.0;
                [Point::from_xy(x, 0.0), Point::from_xy(x + lean, 24.0)]
            };
            (0..2_000).map(line).collect()
        };
        for lean in [0.0, 3.0, 24.0, -9.0] {
            let met = crossed(&hatch(lean), 0.0);
            assert!(met < 200_000.0, "{met} of 2,000,000, leaning {lean}");
        }
        let mut both = hatch(24.0);
        both.extend(hatch(-24.0));
        assert!(crossed(&both, 0.0) > 1_000_000.0, "two that cross");
    }

    #[test]
    fn crossings_priced() {
        // Multiples of a number with no factor in common with the count.
        let point = |at: usize| (at * 7919 % 2399) as f64 / 100.0;
        let drawn = |line: &dyn Fn(usize) -> String, count: usize| {
            let lines: String = (0..count).map(line).collect();
            price(&format!(r#"<path d="M0 0{lines}"/>"#)).long_side()
        };
        let across = |at: usize| format!("L{:.2} {:.2}", point(at), point(at * at % 2399));
        assert_eq!(drawn(&across, 900), Some(1024.0));
        assert!(drawn(&across, 40_000).is_some_and(|side| side < 500.0));
        // As one path these take four seconds at 64 pixels, and four times as
        // many a minute.
        assert_eq!(drawn(&across, 100_000), None, "lines that all cross");
        let dots = |at: usize| format!("M{:.2} {:.2}h.1v.1z", point(at), point(at * at % 2399));
        assert_eq!(drawn(&dots, 100_000), Some(1024.0), "dots that do not");
        let fat: String = (0..100_000).map(dots).collect();
        let fat = format!(r#"<path d="{fat}" fill="none" stroke="red" stroke-width="10"/>"#);
        assert_eq!(
            price(&fat).long_side(),
            None,
            "dots that do for their width"
        );
        let long: String = (0..60_000).map(across).collect();
        let stroke = r#"fill="none" stroke="red" stroke-width=".01""#;
        let long = format!(r#"<path d="M0 0{long}" {stroke}/>"#);
        assert_eq!(price(&long).long_side(), None, "four edges at each");
    }

    #[test]
    fn drawn_size_kept() {
        // 126.7 cells of the 128 that draw at 1024, on a layer of 1.2 pages.
        let filter = r#"<filter id="t"><feTurbulence numOctaves="24"/></filter><rect width="24" height="24" filter="url(#t)"/>"#;
        let side = super::super::long_side(price(filter).cells);
        assert_eq!(side, Some(1024.0), "rounding made a full render smaller");
    }

    #[test]
    fn small_layers_rounded() {
        let faded = |size: u32| {
            let shape = format!(r#"<rect x="300" y="300" width="{size}" height="{size}"/>"#);
            let body = format!(r#"<g opacity=".5">{shape}{shape}</g>"#);
            layered(640, 640, &body, 64.0)
        };
        let dot = faded(1);
        assert!((25.0..27.0).contains(&dot), "a layer of 5 by 5 cost {dot}");
        let shape = faded(101);
        assert!(
            (225.0..230.0).contains(&shape),
            "a layer of 15 by 15 cost {shape}"
        );
    }

    #[test]
    fn thin_images_priced() {
        let image = r#"<image preserveAspectRatio="none" width="24" height=".0001" xlink:href="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="/>"#;
        assert!(price(image).early([1024.0; 2]));
        assert!(
            !price(&image.repeat(2000)).early([1024.0; 2]),
            "images under a pixel high were free"
        );
    }

    #[test]
    fn stretched_tiles_priced() {
        // Each tile is half a pixel at 1024 and is drawn at one, so what it
        // holds is drawn at twice the size.
        let mut body = String::new();
        for level in 1..=13 {
            let side = 0.5_f64.powi(level);
            body.push_str(&format!(
                r#"<pattern id="p{level}" patternUnits="userSpaceOnUse" width="{side}" height="{side}"><rect width="1" height="1" fill="url(#p{})"/></pattern>"#,
                level + 1
            ));
        }
        body.push_str(r#"<pattern id="p14" patternUnits="userSpaceOnUse" width="2" height="2"><rect width="2" height="2"/></pattern><rect width="1024" height="1024" fill="url(#p1)"/>"#);
        let price = paged(1024, 1024, &body);
        assert!(
            (250.0..270.0).contains(&price.open),
            "a tile of 256 pages counted {}",
            price.open
        );
    }

    #[test]
    fn huge_page_refused() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="1e38" height="1e38" viewBox="0 0 24 24"><rect width="9" height="9"/></svg>"#;
        let price = Price::of(&super::super::svg_tree(svg).expect("a tree").0);
        assert!(
            price.cells.is_infinite(),
            "a page too large to measure was free"
        );
    }

    /// `levels` shared chains of three, the last of each used twice by the next.
    fn chains(kind: &str, using: &str, levels: usize) -> String {
        let mut body = String::new();
        let shape = r#"<rect width="24" height="24" fill="white"/>"#;
        let units = format!(r#"{kind}Units="userSpaceOnUse" x="0" y="0" width="24" height="24""#);
        for n in 1..=levels {
            let last = if n == 1 {
                shape.to_owned()
            } else {
                format!(
                    r#"<rect width="24" height="24" fill="white" {using}="url(#a{})"/>"#,
                    n - 1
                )
                .repeat(2)
            };
            body.push_str(&format!(
                r#"<{kind} id="c{n}" {units}>{last}</{kind}><{kind} id="b{n}" {using}="url(#c{n})" {units}>{shape}</{kind}><{kind} id="a{n}" {using}="url(#b{n})" {units}>{shape}</{kind}>"#
            ));
        }
        format!(r#"{body}<rect width="24" height="24" {using}="url(#a{levels})"/>"#)
    }

    #[test]
    fn shared_chains_stopped() {
        for (kind, using) in [("mask", "mask"), ("clipPath", "clip-path")] {
            let began = std::time::Instant::now();
            let price = unchecked(24, 24, &chains(kind, using, 40));
            assert!(price.cells.is_infinite(), "{kind} chains were priced low");
            let took = began.elapsed();
            assert!(took.as_secs() < 10, "{kind} chains took {took:?}");
        }
        // Few layers, so that only the count of nodes can stop the walk.
        let shapes = r#"<path d="M0 0H9V9Z"/>"#.repeat(1000);
        let uses = r#"<rect width="24" height="24" mask="url(#m)"/>"#.repeat(5000);
        let many = unchecked(
            100_000,
            1,
            &format!(r#"<mask id="m">{shapes}</mask>{uses}"#),
        );
        assert!(many.cells.is_infinite(), "a walk went on past its nodes");
        // One chain is three layers over the masked one, all held at once.
        assert_eq!(price(&chains("mask", "mask", 1)).open, 4.0);
        assert_eq!(price(&chains("clipPath", "clip-path", 1)).open, 4.0);
    }

    #[test]
    fn open_layers_counted() {
        let nested = |filter: &str| {
            let groups = r#"<g opacity=".5"><rect width="1" height="1"/>"#.repeat(30);
            price(&format!(
                r#"{WIDE}<g {filter}>{groups}<rect x="-999" y="-999" width="1999" height="1999"/>{}</g>"#,
                "</g>".repeat(30)
            ))
            .open
        };
        assert_eq!(nested("").round(), 30.0);
        assert_eq!(
            nested(r#"filter="url(#w)""#).round(),
            31.0 * 25.0,
            "layers inside a wide filter were counted as a page"
        );
    }
}
