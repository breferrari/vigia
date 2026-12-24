//! What an SVG costs to draw, worked out from the parsed tree before it is
//! drawn: it is untrusted, and a render cannot be stopped once it starts.

use resvg::usvg::filtra_types::Primitive;
use resvg::usvg::{BlendMode, ClipPath, Group, Mask, Node, NonZeroRect, Paint, Path, Pattern};
use resvg::usvg::{Size, Stop, Transform, Tree};

/// What one SVG's layers and filters may cost, in kernel cells times pixels.
/// Sixty-four blurs at 362 pixels a side, about 185ms.
pub(super) const BUDGET: f64 = 2.0 * 1024.0 * 256.0 * 256.0;
/// What one render may cost in all, its plain shapes included. Measured, the
/// slowest one within it took about two seconds, and most about one.
const RENDER_BUDGET: f64 = 7.0 * BUDGET;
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
/// blended with what is under it, and in a gradient. Like the ones below it is in the cells a layer costs, not a filter,
/// which is cheaper than its price.
const FLAT_CELLS: f64 = 0.25;
const BLENDED_CELLS: f64 = 1.5;
const SHADED_CELLS: f64 = 4.0;
/// What each stop of a gradient adds.
const STOP_CELLS: f64 = 0.03;
/// What a pixel an embedded image is drawn over costs, and one a pattern is.
const STAMP_CELLS: f64 = 26.0;
const PATTERN_CELLS: f64 = 40.0;
/// What an edge costs for each pixel along it, and what a segment or a dash
/// costs however short, once a drawing.
const EDGE_CELLS: f64 = 24.0;
const SEGMENT_CELLS: f64 = 450.0;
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
    /// Its paths' segments, those of their dashes included.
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
            };
            walk.children(tree.root(), space);
        }
        if most.is_none() || walk.over() {
            walk.price.cells = f64::INFINITY;
        }
        walk.price
    }

    /// The longest side, up to the longest drawn, at which one render costs no
    /// more than it may, or `None` when even the shortest costs more.
    pub(super) fn long_side(&self) -> Option<f32> {
        let long = super::long_side(self.cells)?;
        let (square, line) = (self.cells + self.paint, self.edges * EDGE_CELLS);
        let left = RENDER_BUDGET - self.segments * SEGMENT_CELLS;
        if left <= 0.0 {
            return None;
        }
        // Where `square * side² + line * side` is what is left.
        let side = 2.0 * left / (line + (line * line + 4.0 * square * left).sqrt());
        let long = long.min(side.floor() as f32);
        (long >= super::SHORTEST_SIDE).then_some(long)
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
            + self.segments * SEGMENT_CELLS * sides.len() as f64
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
}

/// Follows resvg's own walk, so that each layer is priced at the size resvg
/// gives it. Only sizes are compared, never places: a layer off the page is
/// priced as one on it.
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
        self.price.cells > MOST_CELLS || self.price.nodes > MOST_NODES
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
                    let (across, down) = space.to.get_scale();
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
        let inside = self.layer(Space { to, most, ..space }, pages, cells);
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

    /// Adds what a path costs beside its pattern's tile. One that `clips` is
    /// blended with the layer it cuts.
    fn painted(&mut self, path: &Path, space: Space, clips: bool) {
        let (across, down) = space.to.get_scale();
        let (data, stroke) = (path.data(), path.stroke());
        let wide = stroke.map_or(0.0, |stroke| stroke.width().get());
        let bounds = data.bounds();
        let pages = self
            .pages(
                (bounds.width() + wide) * across,
                (bounds.height() + wide) * down,
            )
            .min(space.pages);
        let fill = path.fill().map(|fill| (fill.paint(), fill.opacity()));
        let line = stroke.map(|stroke| (stroke.paint(), stroke.opacity()));
        let shaded = |stops: &[Stop]| SHADED_CELLS + STOP_CELLS * stops.len() as f64;
        for (paint, opacity) in fill.into_iter().chain(line) {
            self.price.paint += pages
                * match paint {
                    Paint::Color(_) if clips || opacity.get() < 1.0 => BLENDED_CELLS,
                    Paint::Color(_) => FLAT_CELLS,
                    Paint::LinearGradient(shade) => shaded(shade.stops()),
                    Paint::RadialGradient(shade) => shaded(shade.stops()),
                    Paint::Pattern(_) => PATTERN_CELLS,
                };
        }
        let (mut length, mut drawn) = (0.0, 0.0);
        for ends in data.points().windows(2) {
            let (x, y) = (ends[1].x - ends[0].x, ends[1].y - ends[0].y);
            length += f64::from(x.abs() + y.abs());
            let to = space.to;
            drawn += f64::from((to.sx * x + to.kx * y).abs() + (to.ky * x + to.sy * y).abs());
        }
        let dashes = stroke.and_then(|stroke| stroke.dasharray());
        let dashes = dashes.map_or(0.0, |dashes| {
            let round: f32 = dashes.iter().sum();
            length / f64::from(round) * dashes.len() as f64 / 2.0
        });
        // A stroke has an edge on each side.
        let edges = f64::from(u8::from(fill.is_some()) + 2 * u8::from(stroke.is_some()));
        self.price.edges += edges * drawn / f64::from(self.long());
        self.price.segments += data.len() as f64 + dashes * DASH_SEGMENTS;
    }

    /// resvg draws a pattern's whole tile, however little of it shows, and
    /// stretches it to whole pixels. That adds half a pixel at most, and no
    /// more than doubles it: a tile under half a pixel is not drawn.
    fn pattern(&mut self, pattern: &Pattern, space: Space) {
        let (across, down) = space.to.pre_concat(pattern.transform()).get_scale();
        let tile = pattern.rect();
        let half = 0.5 * self.pixel();
        let across = (across + half / tile.width()).min(2.0 * across);
        let down = (down + half / tile.height()).min(2.0 * down);
        let pages = self.pages(tile.width() * across, tile.height() * down);
        let to = Transform::from_scale(across, down);
        let inside = self.layer(Space { to, ..space }, pages, LAYER_CELLS);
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
        assert_eq!(long(&blended, 200_000), None, "a render of minutes");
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
            long(&tiled, 500).is_some_and(|side| side < 300.0),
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
