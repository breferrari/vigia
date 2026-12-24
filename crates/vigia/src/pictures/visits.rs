//! How often `usvg` meets the elements of an SVG, known before it converts it.
//! A mask used twice by the next one is met twice, and that doubles at each
//! step, inside a conversion that cannot be stopped.

use std::collections::{HashMap, HashSet};

use resvg::usvg::roxmltree::{Document, Node, NodeId};

use super::nesting::{fragment, plain, urls};

/// The most times elements may be met again, past once each: as many as the
/// elements `usvg` lets in, about half a second of masks.
const AGAIN: usize = 1_000_000;
/// The most markers and filter images that may be made, one for each use.
/// `usvg` compares each with all the ones before it.
const MADE: usize = 30_000;

/// Whether `usvg` meets the elements of `document` often enough to hold a
/// builder.
pub(super) fn multiplied(document: &Document<'_>) -> bool {
    let mut ids = HashMap::new();
    let mut sheets = Vec::new();
    for node in document.descendants().filter(Node::is_element) {
        if let Some(id) = node.attribute("id") {
            ids.entry(id).or_insert((node.id(), node.id())).1 = node.id();
        }
        if node.tag_name().name() == "style" {
            let texts = node.children().filter(Node::is_text);
            sheets.push(texts.filter_map(|text| text.text()).collect::<String>());
        }
    }
    let ids = Ids { document, ids };
    let mut rules = Rules::new();
    for sheet in &sheets {
        if ids.leads(sheet) {
            for (key, body) in read(sheet).unwrap_or_else(|| vec![(Key::Any, sheet)]) {
                let named = declarations(body).into_iter();
                let named = named.filter(|(_, value)| ids.leads(value));
                rules.entry(key).or_default().extend(named);
            }
        }
    }
    let given = document.descendants().map(|node| ids.given(node, &rules));
    let walk = Walk {
        given: given.collect(),
        ids: &ids,
        sources: Vec::new(),
        lists: vec![Vec::new()],
        homes: HashMap::new(),
        way: Vec::new(),
    };
    walk.over()
}

/// What an element gives to all that is inside it.
const INHERITED: [&str; 5] = ["fill", "stroke", "marker-start", "marker-mid", "marker-end"];
const PAINTS: [usize; 2] = [0, 1];
const MARKERS: [usize; 3] = [2, 3, 4];
const MIDDLE: usize = 3;

/// The elements one property names.
#[derive(Default)]
struct Named {
    targets: Vec<NodeId>,
    /// Whether it may be the paint of the shape a marker or a `<use>` is for.
    context: bool,
    /// Whether what is around the element does not matter to it.
    set: bool,
}

/// The elements one element names.
#[derive(Default)]
struct Given {
    /// By each of [`INHERITED`].
    inherited: [Named; 5],
    /// By its clip path, mask, filter and template.
    own: Vec<NodeId>,
    /// Whether one of those may be the one of its parent.
    parent: bool,
}

/// The first and the last element of each id: a `<use>` takes the first, and
/// everything else the last.
struct Ids<'a, 'input> {
    document: &'a Document<'input>,
    ids: HashMap<&'a str, (NodeId, NodeId)>,
}

impl Ids<'_, '_> {
    fn node(&self, id: NodeId) -> Node<'_, '_> {
        self.document.get_node(id).expect("a node of this document")
    }

    /// The elements `text` names, but for gradients, which lead nowhere.
    fn named<'t>(&'t self, text: &'t str) -> impl Iterator<Item = NodeId> + 't {
        let last = |id| self.ids.get(id).map(|&(_, last)| last);
        urls(text).filter_map(last).filter(|&id| {
            let tag = self.node(id).tag_name().name();
            !matches!(tag, "linearGradient" | "radialGradient")
        })
    }

    /// Whether `value` can lead from an element to another.
    fn leads(&self, value: &str) -> bool {
        value.contains("context-")
            || value.contains("inherit")
            || self.named(value).next().is_some()
    }

    /// What `node` names, itself and by `rules`.
    fn given(&self, node: Node<'_, '_>, rules: &Rules<'_>) -> Option<Box<Given>> {
        let mut given = Given::default();
        let mut any = false;
        let mut add = |name: Option<&str>, value: &str, sure: bool| {
            if !self.leads(value) {
                return;
            }
            any = true;
            for (named, property) in given.inherited.iter_mut().zip(INHERITED) {
                let all = name == Some("marker") && property.starts_with("marker");
                if name.is_none_or(|name| name == property) || all {
                    let had = named.targets.len();
                    named.targets.extend(self.named(value));
                    named.context |= value.contains("context-");
                    named.set |= sure && named.targets.len() > had && value.starts_with("url(");
                }
            }
            if name.is_none_or(|name| matches!(name, "clip-path" | "mask" | "filter")) {
                given.own.extend(self.named(value));
                given.parent |= value.contains("inherit");
            }
        };
        let tag = node.tag_name().name();
        let classes = node.attribute("class").unwrap_or_default();
        let classes = classes.split_whitespace().map(Key::Class);
        let id = node.attribute("id").map(Key::Id);
        for key in classes.chain(id).chain([Key::Tag(tag), Key::Any]) {
            for &(name, value) in rules.get(&key).into_iter().flatten() {
                add(name, value, false);
            }
        }
        for held in node.attributes() {
            if held.name() == "style" {
                for (name, value) in declarations(held.value()) {
                    add(name, value, name.is_some());
                }
            } else {
                add(Some(held.name()), held.value(), true);
            }
        }
        if matches!(tag, "feImage" | "pattern" | "filter") {
            for href in hrefs(node) {
                if let Some(&(_, last)) = self.ids.get(href) {
                    given.own.push(last);
                    any = true;
                }
            }
        }
        any.then(|| Box::new(given))
    }
}

/// The nearest element that gives a property, and where the next one out is.
struct Source {
    node: NodeId,
    next: Option<usize>,
    /// Whether the next one out does not matter.
    last: bool,
}

/// The nearest source of each of [`INHERITED`], in [`Walk::sources`].
type Inherits = [Option<usize>; 5];

/// An element to be met.
#[derive(Clone, Copy)]
struct Place {
    node: NodeId,
    inherits: Inherits,
    /// What its parent names for itself, in [`Walk::lists`].
    parent: usize,
    /// The paints of the shape or `<use>` it is drawn for, there too.
    context: usize,
    /// How many times at once.
    times: usize,
    /// How it was named, and `None` for one found inside another.
    named: Option<Entry>,
    /// The element last named by anything but a `<use>`.
    within: NodeId,
}

/// A named element, with [`Place::within`] when a `<use>` names it. `usvg` copies what a
/// `<use>` stands for before it follows anything else, so each named element
/// can hold the same copy.
type Entry = (NodeId, Option<NodeId>);

enum Step {
    Meet(Place),
    /// The way leaves a named element.
    Leave(Entry),
}

struct Walk<'a, 'input> {
    ids: &'a Ids<'a, 'input>,
    /// What each node gives, by its place in the document.
    given: Vec<Option<Box<Given>>>,
    sources: Vec<Source>,
    /// Lists of elements. The first is empty.
    lists: Vec<Vec<NodeId>>,
    /// What each named element inherits where it stands, and the list of its
    /// parent.
    homes: HashMap<NodeId, (Inherits, usize)>,
    way: Vec<Step>,
}

impl Walk<'_, '_> {
    /// Follows every way `usvg` goes, until it is over what may be met. It
    /// drops a reference to an element the way is already in.
    fn over(mut self) -> bool {
        let (mut again, mut made) = (0_usize, 0_usize);
        let mut met = vec![false; self.given.len()];
        let mut inside = HashSet::new();
        let root = self.ids.document.root_element().id();
        self.way.push(Step::Meet(Place {
            node: root,
            inherits: [None; 5],
            parent: 0,
            context: 0,
            times: 1,
            named: None,
            within: root,
        }));
        while let Some(step) = self.way.pop() {
            let place = match step {
                Step::Leave(entry) => {
                    inside.remove(&entry);
                    continue;
                }
                Step::Meet(place) => place,
            };
            if let Some(entry) = place.named {
                if !inside.insert(entry) {
                    continue;
                }
                self.way.push(Step::Leave(entry));
            }
            let first = !std::mem::replace(&mut met[place.node.get_usize()], true);
            again = again.saturating_add(place.times - usize::from(first));
            if matches!(self.tag(place.node), "marker" | "feImage") {
                made = made.saturating_add(place.times);
            }
            if again > AGAIN || made > MADE {
                return true;
            }
            self.meet(place);
        }
        false
    }

    fn tag(&self, node: NodeId) -> &str {
        self.ids.node(node).tag_name().name()
    }

    /// Adds all that is met from `place` to the way.
    fn meet(&mut self, mut place: Place) {
        let ids = self.ids;
        let node = ids.node(place.node);
        let tag = node.tag_name().name();
        place.named = None;
        self.inherit(place.node, &mut place.inherits);
        let own = self.own(place.node, place.parent);
        for &target in &own {
            self.name(target, place);
        }
        place.parent = self.list(own);

        let text = matches!(tag, "text" | "tspan" | "textPath" | "tref" | "a");
        let shape = matches!(
            tag,
            "path" | "line" | "polyline" | "polygon" | "rect" | "circle" | "ellipse"
        );
        if text || shape || tag == "use" {
            let paints = PAINTS
                .map(|property| self.resolve(property, &place, text))
                .concat();
            if tag != "use" {
                let mut painted = place;
                if text {
                    // Each letter can be a text of its own, kept as text and
                    // as shapes, with lines in the paint of what is around it.
                    let texts = node.children().filter_map(|child| child.text());
                    let letters: usize = texts.map(str::len).sum();
                    painted.times = place.times.saturating_mul(4 * letters);
                }
                for &paint in &paints {
                    self.name(paint, painted);
                }
            }
            // What a marker or a `<use>` holds can ask for these.
            if shape || tag == "use" {
                place.context = self.list(paints);
            }
        }
        if shape {
            for property in MARKERS {
                let mut made = place;
                if property == MIDDLE {
                    made.times = place.times.saturating_mul(points(node));
                }
                for marker in self.resolve(property, &place, false) {
                    self.name(marker, made);
                }
            }
        }
        if tag == "use" {
            for href in hrefs(node) {
                if let Some(&(first, _)) = ids.ids.get(href) {
                    let node = first;
                    let named = Some((first, Some(place.within)));
                    self.way.push(Step::Meet(Place {
                        node,
                        named,
                        ..place
                    }));
                }
            }
            return;
        }
        for child in node.children().filter(Node::is_element) {
            // These are met only where they are named.
            if !matches!(
                child.tag_name().name(),
                "defs" | "clipPath" | "mask" | "pattern" | "marker" | "filter" | "symbol" | "style"
            ) {
                let node = child.id();
                self.way.push(Step::Meet(Place { node, ..place }));
            }
        }
    }

    /// Adds `node`, named at `place`, to the way.
    fn name(&mut self, node: NodeId, place: Place) {
        if place.times == 0 {
            return;
        }
        let (inherits, parent) = self.home(node);
        self.way.push(Step::Meet(Place {
            node,
            inherits,
            parent,
            named: Some((node, None)),
            within: node,
            ..place
        }));
    }

    /// What `node` inherits where it stands in the document.
    fn home(&mut self, node: NodeId) -> (Inherits, usize) {
        if let Some(&home) = self.homes.get(&node) {
            return home;
        }
        let around: Vec<_> = self.ids.node(node).ancestors().skip(1).collect();
        let (mut inherits, mut parent) = ([None; 5], 0);
        for node in around.into_iter().rev().map(|node| node.id()) {
            if self.given[node.get_usize()].is_some() {
                self.inherit(node, &mut inherits);
            }
            let own = self.own(node, parent);
            parent = self.list(own);
        }
        self.homes.insert(node, (inherits, parent));
        (inherits, parent)
    }

    /// `inherits` for what is inside `node`.
    fn inherit(&mut self, node: NodeId, inherits: &mut Inherits) {
        let Some(given) = &self.given[node.get_usize()] else {
            return;
        };
        for (named, nearest) in given.inherited.iter().zip(inherits) {
            if named.context || !named.targets.is_empty() {
                let (next, last) = (*nearest, named.set);
                *nearest = Some(self.sources.len());
                self.sources.push(Source { node, next, last });
            }
        }
    }

    /// What `node` names for itself, in a parent that names `parent`.
    fn own(&self, node: NodeId, parent: usize) -> Vec<NodeId> {
        let Some(given) = &self.given[node.get_usize()] else {
            return Vec::new();
        };
        let mut own = given.own.clone();
        if given.parent {
            own.extend(&self.lists[parent]);
        }
        own
    }

    /// The elements one of [`INHERITED`] can be at `place`, or `all` around it.
    fn resolve(&self, property: usize, place: &Place, all: bool) -> Vec<NodeId> {
        let mut found = Vec::new();
        let mut next = place.inherits[property];
        while let Some(source) = next {
            let source = &self.sources[source];
            let given = self.given[source.node.get_usize()].as_ref();
            let named = &given.expect("a source gives").inherited[property];
            found.extend(&named.targets);
            if named.context {
                found.extend(&self.lists[place.context]);
            }
            next = source.next.filter(|_| all || !source.last);
        }
        found
    }

    fn list(&mut self, list: Vec<NodeId>) -> usize {
        if list.is_empty() {
            return 0;
        }
        self.lists.push(list);
        self.lists.len() - 1
    }
}

/// The ids in the `href`s of `node`.
fn hrefs<'a>(node: Node<'a, '_>) -> impl Iterator<Item = &'a str> {
    let hrefs = node.attributes().filter(|held| held.name() == "href");
    hrefs.filter_map(|href| fragment(href.value()))
}

/// The points the line of a shape goes through, or a number above it.
fn points(shape: Node<'_, '_>) -> usize {
    let Some(line) = shape.attribute("d").or(shape.attribute("points")) else {
        // A rectangle with round corners has the most.
        return 16;
    };
    // The numbers a point takes. An arc is drawn as up to four curves.
    let (mut each, mut points) = (2.0, 2.0);
    let (mut number, mut dot) = (false, false);
    for byte in line.bytes() {
        let starts = match byte {
            b'0'..=b'9' => !number,
            b'.' => !number || dot,
            _ => false,
        };
        dot = byte == b'.' || (dot && number && !starts);
        number = byte.is_ascii_digit() || byte == b'.';
        if starts {
            points += 1.0 / each;
        }
        match byte.to_ascii_lowercase() {
            b'm' | b'l' | b't' => each = 2.0,
            b'h' | b'v' | b'a' => each = 1.0,
            b'c' => each = 6.0,
            b's' | b'q' => each = 4.0,
            b'z' => points += 1.0,
            _ => {}
        }
    }
    points as usize
}

/// What an element must have for a rule of a style sheet to reach it.
#[derive(PartialEq, Eq, Hash)]
enum Key<'a> {
    Any,
    Class(&'a str),
    Id(&'a str),
    Tag(&'a str),
}

/// A property and its value, or all of a text that is not read, for any property.
type Declaration<'a> = (Option<&'a str>, &'a str);
type Rules<'a> = HashMap<Key<'a>, Vec<Declaration<'a>>>;

/// The rules of `sheet`, or `None` when it is written in a way not known here.
fn read(sheet: &str) -> Option<Vec<(Key<'_>, &str)>> {
    let mut rules = Vec::new();
    let mut rest = sheet;
    loop {
        rest = uncommented(rest)?;
        if rest.is_empty() {
            return Some(rules);
        }
        if rest.starts_with('@') {
            let end = rest.find([';', '{'])?;
            rest = match rest[end..].starts_with(';') {
                true => &rest[end + 1..],
                false => past_block(&rest[end..]),
            };
            continue;
        }
        let (selectors, after) = rest.split_once('{')?;
        let (body, after) = after.split_once('}')?;
        if !settled(body) {
            return None;
        }
        for selector in selectors.split(',') {
            rules.push((key(selector)?, body));
        }
        rest = after;
    }
}

/// `text` past the spaces and comments it starts with.
fn uncommented(text: &str) -> Option<&str> {
    let mut text = text.trim_start();
    while let Some(comment) = text.strip_prefix("/*") {
        text = comment.split_once("*/")?.1.trim_start();
    }
    Some(text)
}

/// `text` past the block it starts with.
fn past_block(text: &str) -> &str {
    let mut open = 0_usize;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'{' => open += 1,
            b'}' if open == 1 => return &text[at + 1..],
            b'}' => open -= 1,
            _ => {}
        }
    }
    ""
}

/// What the last element of `selector` must have.
fn key(selector: &str) -> Option<Key<'_>> {
    let known =
        |c: char| c.is_ascii_alphanumeric() || c.is_ascii_whitespace() || "-_.#*>+:".contains(c);
    let asked = |c: char| known(c) || "=~|^$'\"".contains(c);
    // What is asked of an attribute last is left out.
    let selector = selector.trim_end();
    let selector = match selector.split_once('[') {
        Some((selector, rest)) if rest.strip_suffix(']')?.chars().all(asked) => selector,
        _ => selector,
    };
    if !selector.chars().all(known) {
        return None;
    }
    let last = selector
        .trim_end()
        .rsplit(|c: char| c.is_ascii_whitespace() || ">+".contains(c));
    let last = last.into_iter().next()?;
    let last = last.split(':').next()?;
    // A class or an id says more than the tag before it.
    let mut parts = last.split_inclusive(['.', '#']);
    let tag = parts.next().unwrap_or_default();
    let Some(name) = parts.next() else {
        return Some(match tag {
            "" | "*" => Key::Any,
            tag => Key::Tag(tag),
        });
    };
    let name = name.trim_end_matches(['.', '#']);
    Some(match tag.ends_with('.') {
        true => Key::Class(name),
        false => Key::Id(name),
    })
}

/// Whether the declarations of `body` end at its semicolons.
fn settled(body: &str) -> bool {
    body.split(';').all(|declaration| {
        let declaration = uncommented(declaration).map(str::trim_end);
        declaration.is_some_and(|text| plain(text.strip_suffix("!important").unwrap_or(text)))
    })
}

/// The declarations of `body`.
fn declarations(body: &str) -> Vec<Declaration<'_>> {
    if !settled(body) {
        return vec![(None, body)];
    }
    let each = body.split(';').filter_map(uncommented);
    each.filter_map(|text| text.split_once(':'))
        .map(|(name, value)| (Some(name.trim()), value.trim()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: &str = r#"x="0" y="0" width="24" height="24""#;

    /// Ways to meet the next element twice: what each step adds, `#` its number
    /// and `~` the next one's, and what draws the first.
    const DOUBLED: [(&str, &str, &str); 11] = [
        (
            "patterns",
            r##"<pattern id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX fill="url(#p~)"/><rect BOX stroke="url(#p~)"/></pattern>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            "masks",
            r##"<mask id="p#" BOX><rect BOX mask="url(#p~)"/><rect BOX mask="url(#p~)"/></mask>"##,
            r##"<rect BOX mask="url(#p0)"/>"##,
        ),
        (
            "clip paths",
            r##"<clipPath id="p#"><rect BOX clip-path="url(#p~)"/><rect BOX clip-path="url(#p~)"/></clipPath>"##,
            r##"<rect BOX clip-path="url(#p0)"/>"##,
        ),
        (
            "markers",
            r##"<marker id="p#" markerWidth="9" markerHeight="9"><path d="M0 0H9" stroke="red" marker-start="url(#p~)" marker-end="url(#p~)"/></marker>"##,
            r##"<path d="M0 0H9" stroke="red" marker-start="url(#p0)"/>"##,
        ),
        (
            "filter images",
            r##"<filter id="f#"><feImage xlink:href="#p~"/></filter><g id="p#"><rect BOX filter="url(#f#)"/><rect BOX filter="url(#f#)"/></g>"##,
            "",
        ),
        (
            "uses",
            r##"<defs><g id="p#"><use href="#p~"/><use href="#p~"/></g></defs>"##,
            r##"<use href="#p0"/>"##,
        ),
        (
            "inherited patterns",
            r##"<g fill="url(#p~)"><pattern id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX/><rect BOX/></pattern></g>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            "inherited masks",
            r##"<g mask="url(#p~)"><mask id="p#" mask="inherit" BOX><rect BOX mask="url(#p~)"/></mask></g>"##,
            r##"<rect BOX mask="url(#p0)"/>"##,
        ),
        (
            "styled patterns",
            r##"<style>/* two */ g > rect.c#:hover, .c# { fill: url('#p~') !important; }</style><pattern id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX class="c#"/><rect BOX class="c#"/></pattern>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            "templates",
            r##"<pattern id="t#" patternUnits="userSpaceOnUse" BOX><rect BOX fill="url(#p~)"/><rect BOX fill="url(#p~)"/></pattern><pattern id="p#" href="#t#"/>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            "context paints",
            r##"<marker id="m#" markerWidth="9" markerHeight="9"><path d="M0 0H9V9" fill="context-fill"/></marker><pattern id="p#" patternUnits="userSpaceOnUse" BOX><path d="M0 0H9V9" fill="url(#p~)" marker-start="url(#m#)"/></pattern>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
    ];

    fn drawn(body: &str) -> bool {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="24" height="24">{body}</svg>"#
        );
        super::super::svg_tree(svg.as_bytes()).is_some()
    }

    fn doubled(steps: usize, step: &str, first: &str) -> String {
        let mut body = String::new();
        for n in 0..steps {
            let mut step = step.replace('~', &(n + 1).to_string());
            for own in ["p", "f", "c", "t", "m"] {
                step = step.replace(&format!("{own}#"), &format!("{own}{n}"));
            }
            body.push_str(&step);
        }
        body.push_str(&format!(r#"<rect id="p{steps}" BOX/>{first}"#));
        body.replace("BOX", BOX)
    }

    #[test]
    fn doubling_refused() {
        for (name, step, first) in DOUBLED {
            assert!(drawn(&doubled(6, step, first)), "{name}, 6 deep");
            let began = std::time::Instant::now();
            assert!(!drawn(&doubled(40, step, first)), "{name}, 40 deep");
            let took = began.elapsed();
            assert!(took.as_secs() < 10, "{name} took {took:?}");
        }
    }

    #[test]
    fn odd_sheets_reach_all() {
        let step = r##"<style>.c#{x:f(}.z{);fill:url(#p~)}</style><pattern id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX class="c#"/><rect BOX class="c#"/></pattern>"##;
        let first = r##"<rect BOX fill="url(#p0)"/>"##;
        assert!(drawn(&doubled(2, step, first)));
        assert!(!drawn(&doubled(40, step, first)));
    }

    #[test]
    fn used_again_inside() {
        // The copy a `<use>` makes has a marker that holds the same copy.
        let body = |shapes: usize| {
            let shapes = format!("<rect {BOX}/>").repeat(shapes);
            format!(
                r##"<marker id="m" markerWidth="9" markerHeight="9"><use href="#g"/></marker><g id="g"><path d="M0 0{}" marker-mid="url(#m)"/>{shapes}</g><use href="#g"/>"##,
                "h1".repeat(1_000)
            )
        };
        assert!(drawn(&body(10)));
        assert!(!drawn(&body(1_000)));
        assert!(
            drawn(r##"<g id="g"><use href="#g"/></g><use href="#g"/>"##),
            "a loop"
        );
    }

    #[test]
    fn selectors_read() {
        for (selector, read) in [
            ("*", Key::Any),
            ("g > *", Key::Any),
            (" path ", Key::Tag("path")),
            (".a rect:first-child", Key::Tag("rect")),
            (".a", Key::Class("a")),
            ("g>rect.a.b:hover", Key::Class("a")),
            ("rect#a.b", Key::Id("a")),
            ("*.a", Key::Class("a")),
        ] {
            assert!(key(selector) == Some(read), "{selector}");
        }
        assert!(key("a[b='c d']") == Some(Key::Tag("a")));
        assert!(key("[b]") == Some(Key::Any));
        assert!(key("a[b] c").is_none());
        assert!(key("a[b='\\'']").is_none());
    }

    #[test]
    fn long_lines_marked() {
        let marked = |points: usize, line: &str| {
            let line = line.repeat(points);
            drawn(&format!(
                r##"<marker id="m" markerWidth="9" markerHeight="9"><path d="M0 0H9"/></marker><path d="M0 0{line}" marker-mid="url(#m)"/>"##
            ))
        };
        assert!(marked(5_000, "L10.5-3.25"));
        for line in ["h1", "l.5.5", "zl1 1", "c1 1 1 1 1 1", "a9 9 0 0119 9"] {
            assert!(!marked(MADE + 1, line), "a marker at each {line}");
        }
    }

    #[test]
    fn letters_painted() {
        let painted = |letters: usize, shapes: usize| {
            let (text, shapes) = ("a".repeat(letters), format!("<rect {BOX}/>").repeat(shapes));
            drawn(&format!(
                r##"<pattern id="p" patternUnits="userSpaceOnUse" {BOX}>{shapes}</pattern><text fill="url(#p)">{text}</text>"##
            ))
        };
        assert!(painted(200, 100));
        assert!(!painted(2_000, 1_000));
    }

    #[test]
    fn plain_uses_drawn() {
        let shapes = format!("<rect {BOX}/>").repeat(100);
        let uses = r##"<use href="#s"/><rect width="9" height="9" mask="url(#m)"/>"##.repeat(1_000);
        assert!(drawn(&format!(
            r#"<defs><g id="s">{shapes}</g></defs><mask id="m">{shapes}</mask>{uses}"#
        )));
        // A document of many elements meets none of them again.
        assert!(drawn(&format!("<rect {BOX}/>").repeat(200_000)));
    }
}
