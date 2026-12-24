//! How often `usvg` meets the elements of an SVG, known before it converts it.
//! A mask used twice by the next one is met twice, and that doubles at each
//! step, inside a conversion that cannot be stopped.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use resvg::usvg::roxmltree::{Document, Node, NodeId};

use super::nesting::{fragment, ids, plain, urls};

/// The most work past one meeting of each element: as many elements as `usvg`
/// lets in, about half a second of masks.
const MOST_WORK: usize = 1_000_000;
/// The most markers and filter images that may be made, one for each use.
/// `usvg` compares each with all the ones before it.
const MOST_MADE: usize = 30_000;

/// Whether `usvg` meets the elements of `document` often enough to hold a
/// builder.
pub(super) fn multiplied(document: &Document<'_>) -> bool {
    let names = Names::of(document);
    let mut sheets = Vec::new();
    for node in document.descendants() {
        if node.tag_name().name() == "style" {
            let texts = node.children().filter(Node::is_text);
            sheets.push(texts.filter_map(|text| text.text()).collect::<String>());
        }
    }
    let mut rules = Rules::new();
    for sheet in &sheets {
        // Most sheets name nothing that is followed.
        if names.value((None, sheet)).is_some() {
            let all = || vec![(HashSet::from([Key::Any]), sheet.as_str())];
            for (keys, body) in read(sheet).unwrap_or_else(all) {
                let values = declarations(body).into_iter();
                let values = values.filter_map(|held| names.value(held));
                let values: Rc<[_]> = values.collect();
                // Not counted where it is used, so not kept.
                if values.is_empty() {
                    continue;
                }
                for key in keys {
                    rules.entry(key).or_default().push(Rc::clone(&values));
                }
            }
        }
    }
    let mut walk = Walk {
        elements: Vec::new(),
        lists: names.lists.clone(),
        sources: Vec::new(),
        insides: HashMap::new(),
        way: Vec::new(),
        met: Vec::new(),
        inside: HashSet::new(),
        work: 0,
        made: 0,
    };
    let letters = letters(document);
    for node in document.descendants() {
        walk.read(node, &names, &rules, &letters);
        if walk.passed() {
            return true;
        }
    }
    walk.met = vec![false; walk.elements.len()];
    walk.follow(document.root_element().id());
    walk.passed()
}

/// The letters inside each node, by its place in the document.
fn letters(document: &Document<'_>) -> Vec<usize> {
    let nodes: Vec<_> = document.descendants().collect();
    let mut letters = vec![0; nodes.len()];
    for node in nodes.into_iter().rev() {
        let at = node.id().get_usize();
        if node.is_text() {
            letters[at] = node.text().map_or(0, str::len);
        }
        if let Some(parent) = node.parent() {
            letters[parent.id().get_usize()] += letters[at];
        }
    }
    letters
}

/// The kinds of element followed only from a property of their own.
const KINDS: [&str; 5] = ["pattern", "marker", "clipPath", "mask", "filter"];

/// What the ids of a document stand for.
struct Names<'a> {
    /// The first element of each id, which `<use>` takes.
    first: HashMap<&'a str, NodeId>,
    /// The elements of each id and kind, or of any kind under `""`, in
    /// [`Self::lists`]. `usvg` takes the last one it knows, so all are kept.
    all: HashMap<(&'a str, &'a str), usize>,
    /// The first is empty, for what leads nowhere.
    lists: Vec<Vec<NodeId>>,
}

impl<'a> Names<'a> {
    fn of(document: &'a Document<'_>) -> Self {
        let mut names = Self {
            first: HashMap::new(),
            all: HashMap::new(),
            lists: vec![Vec::new()],
        };
        // Only the image of a filter can be any element.
        let mut nodes = document.descendants();
        let images = nodes.any(|node| node.tag_name().name() == "feImage");
        for node in document.descendants().filter(Node::is_element) {
            let tag = node.tag_name().name();
            let kind = Some(tag).filter(|tag| KINDS.contains(tag));
            // As `usvg` looks one up.
            if let Some(id) = node.attribute("id") {
                names.first.entry(id).or_insert(node.id());
            }
            for id in ids(node) {
                for kind in kind.into_iter().chain(images.then_some("")) {
                    let list = *names.all.entry((id, kind)).or_insert_with(|| {
                        names.lists.push(Vec::new());
                        names.lists.len() - 1
                    });
                    names.lists[list].push(node.id());
                }
            }
        }
        names
    }

    /// What `value` leads to, or `None` when that is nothing.
    fn value<'v>(&self, (name, value): Declaration<'v>) -> Option<Value<'v>> {
        let mut lists = BTreeSet::new();
        for id in urls(value) {
            for kind in KINDS {
                lists.extend(self.all.get(&(id, kind)).map(|&list| (kind, list)));
            }
        }
        let context = value.contains("context-");
        let inherit = value.contains("inherit");
        let leads = context || inherit || !lists.is_empty();
        leads.then(|| Value {
            name,
            lists,
            context,
            inherit,
            // Not one a fallback follows or a sheet can replace.
            sure: name.is_some() && value.starts_with("url("),
        })
    }
}

/// What a declaration leads to.
struct Value<'a> {
    /// `None` for a text that is not read, which can be any property.
    name: Option<&'a str>,
    /// In [`Names::lists`], with the kind of each.
    lists: BTreeSet<(&'static str, usize)>,
    context: bool,
    inherit: bool,
    sure: bool,
}

/// What an element gives to all that is inside it, and the kind each leads to.
const INHERITED: [(&str, &str); 5] = [
    ("fill", "pattern"),
    ("stroke", "pattern"),
    ("marker-start", "marker"),
    ("marker-mid", "marker"),
    ("marker-end", "marker"),
];
const PAINTS: [usize; 2] = [0, 1];
const MARKERS: [usize; 3] = [2, 3, 4];
const MIDDLE: usize = 3;
/// What it names for itself alone.
const OWN: [(&str, &str); 3] = [
    ("clip-path", "clipPath"),
    ("mask", "mask"),
    ("filter", "filter"),
];

/// What one property names.
#[derive(Default)]
struct Named {
    /// In [`Walk::lists`], at most one once the element is read.
    lists: Vec<usize>,
    /// Whether it may be the paint of the shape a marker or a `<use>` is for.
    context: bool,
    /// Whether an attribute names one, so that only `inherit` can still take
    /// what is around the element.
    set: bool,
    inherit: bool,
}

impl Named {
    fn gives(&self) -> bool {
        self.context || !self.lists.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Shape,
    Text,
    Use,
    /// A marker or a filter's image, which is made again for each use.
    Made,
    Other,
}

/// All that is met from one element, read once.
struct Element {
    kind: Kind,
    parent: Option<NodeId>,
    /// The elements in it that are drawn where they stand.
    children: Vec<NodeId>,
    /// What a `<use>` stands for.
    used: Vec<NodeId>,
    /// By each of [`INHERITED`], or `None` when none gives anything.
    inherited: Option<Box<[Named; 5]>>,
    /// By its clip path, mask, filter and template.
    own: Named,
    /// How many times it draws a paint, and how many points a marker can be at.
    paints: usize,
    points: usize,
}

/// The nearest element that gives a property, and where the next one out is.
struct Source {
    node: NodeId,
    next: Option<usize>,
    /// Whether the next one out does not matter.
    last: bool,
}

/// What is around an element.
#[derive(Clone, Copy, Default)]
struct Around {
    /// The nearest source of each of [`INHERITED`], in [`Walk::sources`].
    inherits: [Option<usize>; 5],
    /// What the parent names for itself, in [`Walk::lists`].
    own: usize,
}

/// An element to be met.
#[derive(Clone, Copy)]
struct Place {
    node: NodeId,
    around: Around,
    /// The paints of the shape or `<use>` it is drawn for, in [`Walk::lists`].
    context: usize,
    /// How many times at once.
    times: usize,
    /// How it was named, and `None` for one found inside another.
    named: Option<Entry>,
    /// The element last named by anything but a `<use>`.
    within: NodeId,
}

/// A named element, with [`Place::within`] when a `<use>` names it. `usvg`
/// copies what a `<use>` stands for before it follows anything else, so each
/// named element can hold the same copy.
type Entry = (NodeId, Option<NodeId>);

enum Step {
    Meet(Place),
    /// The way leaves a named element.
    Leave(Entry),
}

struct Walk {
    /// By their place in the document, texts included.
    elements: Vec<Element>,
    lists: Vec<Vec<NodeId>>,
    sources: Vec<Source>,
    /// What is around the children of an element where it stands.
    insides: HashMap<NodeId, Around>,
    way: Vec<Step>,
    met: Vec<bool>,
    /// The named elements the way is in.
    inside: HashSet<Entry>,
    work: usize,
    made: usize,
}

impl Walk {
    fn passed(&self) -> bool {
        self.work > MOST_WORK || self.made > MOST_MADE
    }

    /// Reads `node`, itself and by `rules`.
    fn read(
        &mut self,
        node: Node<'_, '_>,
        names: &Names<'_>,
        rules: &Rules<'_>,
        letters: &[usize],
    ) {
        let tag = node.tag_name().name();
        let kind = match tag {
            "path" | "line" | "polyline" | "polygon" | "rect" | "circle" | "ellipse" => Kind::Shape,
            "text" | "tspan" | "textPath" | "tref" | "a" => Kind::Text,
            "use" => Kind::Use,
            "marker" | "feImage" => Kind::Made,
            _ => Kind::Other,
        };
        let mut inherited = <[Named; 5]>::default();
        let mut own = Named::default();
        let mut add = |held: &Value<'_>, sure: bool| {
            let give = |named: &mut Named, kind: &str| {
                let lists = held.lists.iter().filter(|(of, _)| *of == kind);
                let had = named.lists.len();
                named.lists.extend(lists.map(|&(_, list)| list));
                named.set |= sure && held.sure && named.lists.len() > had;
                named.context |= held.context;
                named.inherit |= held.inherit;
            };
            for (named, (property, kind)) in inherited.iter_mut().zip(INHERITED) {
                let all = held.name == Some("marker") && kind == "marker";
                if all || held.name.is_none_or(|name| name == property) {
                    give(named, kind);
                }
            }
            for (property, kind) in OWN {
                if held.name.is_none_or(|name| name == property) {
                    give(&mut own, kind);
                }
            }
        };
        let classes = node.attribute("class").unwrap_or_default();
        let classes: HashSet<_> = classes.split_whitespace().map(Key::Class).collect();
        for key in classes
            .into_iter()
            .chain(ids(node).map(Key::Id))
            .chain([Key::Tag(tag), Key::Any])
        {
            let bodies = rules.get(&key).into_iter().flatten();
            for held in bodies.flat_map(|body| body.iter()) {
                self.work += held.lists.len().max(1);
                if self.passed() {
                    return;
                }
                add(held, false);
            }
        }
        for held in node.attributes() {
            if held.name() == "style" {
                for held in declarations(held.value()) {
                    // `usvg` stops at the first it cannot read, so none is sure.
                    names.value(held).iter().for_each(|held| add(held, false));
                }
            } else {
                let held = names.value((Some(held.name()), held.value()));
                held.iter().for_each(|held| add(held, true));
            }
        }
        let hrefs = node.attributes().filter(|held| held.name() == "href");
        let hrefs = hrefs.filter_map(|href| fragment(href.value()));
        let hrefs: Vec<_> = hrefs.collect();
        let template = match tag {
            "feImage" => Some(""),
            "pattern" | "filter" => Some(tag),
            _ => None,
        };
        if let Some(kind) = template {
            let lists = hrefs.iter().filter_map(|&id| names.all.get(&(id, kind)));
            own.lists.extend(lists);
        }
        let first = hrefs.iter().filter_map(|id| names.first.get(id).copied());
        let first: Vec<_> = first.collect();
        for named in inherited.iter_mut().chain([&mut own]) {
            let list = self.join(&named.lists);
            named.lists = Some(list).filter(|&list| list > 0).into_iter().collect();
        }
        let mut drawn = letters.get(node.id().get_usize()).copied().unwrap_or(0);
        if tag == "tref" {
            for first in &first {
                drawn += letters[first.get_usize()];
            }
            // `usvg` looks through the document for it and copies its text.
            self.work += (letters.len() + drawn) / 100;
        }
        let used = first.into_iter().filter(|_| kind == Kind::Use).collect();
        // The others are met only where they are named.
        let children = node.children().filter(|child| {
            child.is_element()
                && !matches!(
                    child.tag_name().name(),
                    "defs"
                        | "clipPath"
                        | "mask"
                        | "pattern"
                        | "marker"
                        | "filter"
                        | "symbol"
                        | "style"
                )
        });
        self.elements.push(Element {
            kind,
            parent: node.parent().map(|parent| parent.id()),
            children: children.map(|child| child.id()).collect(),
            used,
            inherited: inherited.iter().any(Named::gives).then(|| inherited.into()),
            own,
            paints: match kind {
                Kind::Shape => 1,
                // Each letter can be a text of its own, kept as text and as
                // shapes, with lines in the paint of what is around it.
                Kind::Text => 4 * drawn,
                _ => 0,
            },
            points: if kind == Kind::Shape { points(node) } else { 0 },
        });
    }

    /// Follows every way `usvg` goes, until it is past what may be met. It
    /// drops a reference to an element the way is already in.
    fn follow(&mut self, root: NodeId) {
        self.push(Place {
            node: root,
            around: Around::default(),
            context: 0,
            times: 1,
            named: None,
            within: root,
        });
        while let Some(step) = self.way.pop() {
            match step {
                Step::Leave(entry) => {
                    self.inside.remove(&entry);
                }
                Step::Meet(place) => {
                    if let Some(entry) = place.named {
                        self.inside.insert(entry);
                        self.way.push(Step::Leave(entry));
                    }
                    self.meet(place);
                }
            }
            if self.passed() {
                return;
            }
        }
    }

    /// Adds `place` to the way, counted there so that the way stays short.
    fn push(&mut self, place: Place) {
        if place
            .named
            .is_some_and(|entry| self.inside.contains(&entry))
        {
            self.work += 1;
            return;
        }
        let at = place.node.get_usize();
        let first = !std::mem::replace(&mut self.met[at], true);
        self.work = self.work.saturating_add(place.times - usize::from(first));
        if self.elements[at].kind == Kind::Made {
            self.made = self.made.saturating_add(place.times);
        }
        if !self.passed() {
            self.way.push(Step::Meet(place));
        }
    }

    /// Adds all that is met from `place` to the way.
    fn meet(&mut self, mut place: Place) {
        place.named = None;
        place.around = self.inside(place.node, place.around);
        self.name(place.around.own, place, place.times);
        let element = &self.elements[place.node.get_usize()];
        let (kind, paints, points) = (element.kind, element.paints, element.points);
        if matches!(kind, Kind::Shape | Kind::Text | Kind::Use) {
            let painted = PAINTS.map(|property| self.resolve(property, &place, kind == Kind::Text));
            let painted = painted.concat();
            for &list in &painted {
                self.name(list, place, place.times.saturating_mul(paints));
            }
            // What a marker or a `<use>` holds can ask for these.
            if kind != Kind::Text {
                place.context = self.join(&painted);
            }
        }
        if kind == Kind::Shape {
            for property in MARKERS {
                let points = if property == MIDDLE { points } else { 1 };
                for list in self.resolve(property, &place, false) {
                    self.name(list, place, place.times.saturating_mul(points));
                }
            }
        }
        for at in 0..self.elements[place.node.get_usize()].used.len() {
            let node = self.elements[place.node.get_usize()].used[at];
            let named = Some((node, Some(place.within)));
            self.push(Place {
                node,
                named,
                ..place
            });
        }
        if kind == Kind::Use {
            return;
        }
        for at in 0..self.elements[place.node.get_usize()].children.len() {
            let node = self.elements[place.node.get_usize()].children[at];
            self.push(Place { node, ..place });
            if self.passed() {
                return;
            }
        }
    }

    /// Adds the elements of `list`, named at `place`, to the way.
    fn name(&mut self, list: usize, place: Place, times: usize) {
        if times == 0 {
            return;
        }
        for at in 0..self.lists[list].len() {
            let node = self.lists[list][at];
            let around = self.home(node);
            self.push(Place {
                node,
                around,
                times,
                named: Some((node, None)),
                within: node,
                ..place
            });
            if self.passed() {
                return;
            }
        }
    }

    /// What is around `node` where it stands in the document.
    fn home(&mut self, node: NodeId) -> Around {
        let mut out = Vec::new();
        let mut around = Around::default();
        let mut next = self.elements[node.get_usize()].parent;
        while let Some(node) = next {
            if let Some(&known) = self.insides.get(&node) {
                around = known;
                break;
            }
            out.push(node);
            next = self.elements[node.get_usize()].parent;
        }
        for node in out.into_iter().rev() {
            around = self.inside(node, around);
            self.insides.insert(node, around);
        }
        around
    }

    /// What is around the children of `node`.
    fn inside(&mut self, node: NodeId, mut around: Around) -> Around {
        let element = &self.elements[node.get_usize()];
        for (named, nearest) in element
            .inherited
            .iter()
            .flat_map(|all| all.iter())
            .zip(&mut around.inherits)
        {
            if named.gives() {
                let last = named.set && !named.inherit;
                let next = nearest.replace(self.sources.len());
                self.sources.push(Source { node, next, last });
            }
        }
        let mut own = element.own.lists.clone();
        if element.own.inherit {
            own.push(around.own);
        }
        around.own = self.join(&own);
        around
    }

    /// The lists of what one of [`INHERITED`] can be at `place`, or of `all`
    /// that is around it.
    fn resolve(&mut self, property: usize, place: &Place, all: bool) -> Vec<usize> {
        let mut found = Vec::new();
        let mut next = place.around.inherits[property];
        while let Some(source) = next {
            let source = &self.sources[source];
            let given = self.elements[source.node.get_usize()].inherited.as_ref();
            let named = &given.expect("a source gives")[property];
            found.extend(&named.lists);
            if named.context {
                found.push(place.context);
            }
            next = source.next.filter(|_| all || !source.last);
            self.work += usize::from(next.is_some());
        }
        found
    }

    /// One list of all in `lists`.
    fn join(&mut self, lists: &[usize]) -> usize {
        let lists: BTreeSet<_> = lists.iter().copied().filter(|&list| list > 0).collect();
        if lists.len() < 2 {
            return lists.first().copied().unwrap_or(0);
        }
        let all: usize = lists.iter().map(|&list| self.lists[list].len()).sum();
        self.work += all;
        if self.passed() {
            return 0;
        }
        let joined = lists.iter().flat_map(|&list| &self.lists[list]);
        let joined: BTreeSet<_> = joined.map(|node| node.get_usize()).collect();
        let joined = joined.into_iter().map(NodeId::from).collect();
        self.lists.push(joined);
        self.lists.len() - 1
    }
}

/// The points the line of a shape goes through, or a number above it.
fn points(shape: Node<'_, '_>) -> usize {
    let line = match shape.tag_name().name() {
        "path" => "d",
        "polyline" | "polygon" => "points",
        // A rectangle with round corners has the most.
        _ => return 16,
    };
    let lines = shape.attributes().filter(|held| held.name() == line);
    lines.map(|line| ends(line.value())).max().unwrap_or(0)
}

/// The points `line` goes through, or a number above it.
fn ends(line: &str) -> usize {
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
type Rules<'a> = HashMap<Key<'a>, Vec<Rc<[Value<'a>]>>>;

/// The rules of `sheet`, or `None` when it is written in a way not known here.
fn read(sheet: &str) -> Option<Vec<(HashSet<Key<'_>>, &str)>> {
    let mut rules = Vec::new();
    let mut rest = sheet;
    loop {
        rest = uncommented(rest)?;
        if rest.is_empty() {
            return Some(rules);
        }
        if let Some(rule) = rest.strip_prefix('@') {
            // Without a name, what follows is read as a rule for elements.
            if !rule.starts_with(|c: char| c.is_ascii_alphabetic()) {
                return None;
            }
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
        let keys = selectors.split(',').map(key).collect::<Option<_>>()?;
        rules.push((keys, body));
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
        |c: char| c.is_ascii_alphanumeric() || c.is_ascii_whitespace() || "-_.#*>+~:".contains(c);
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
        .rsplit(|c: char| c.is_ascii_whitespace() || ">+~".contains(c));
    let last = last.into_iter().next()?.split(':').next()?;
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
    const DOUBLED: [(&str, &str, &str); 21] = [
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
            // `usvg` does not know the last of each id.
            "ids of others",
            r##"<g id="x" xmlns:x="x" x:id="p#"/><pattern xmlns:x="x" x:id="x" id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX fill="url(#p~)"/><rect BOX fill="url(#p~)"/></pattern><other id="p#"/>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            // Not an at-rule, since it has no name.
            "at signs",
            r##"<style>@.c#{fill:url(#p~)}</style><pattern id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX class="c#"/><rect BOX class="c#"/></pattern>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            "inherited over a paint",
            r##"<g fill="url(#p~)"><pattern id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX fill="url(#x)" style="fill:inherit"/><rect BOX fill="url(#x)" style="fill:inherit"/></pattern></g>"##,
            r##"<pattern id="x"/><rect BOX fill="url(#p0)"/>"##,
        ),
        (
            // The line is in the paint of the text, and not of the letter.
            "underlined text",
            r##"<pattern id="p#" patternUnits="userSpaceOnUse" BOX><text text-decoration="underline" fill="url(#p~)"><tspan fill="red">a</tspan></text></pattern>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            "referenced text",
            r##"<desc id="t#">a</desc><pattern id="p#" patternUnits="userSpaceOnUse" BOX><text><tref xlink:href="#t#" fill="url(#p~)"/></text></pattern>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            // An underline takes the paint of what is around the text.
            "underlined letters",
            r##"<pattern id="p#" patternUnits="userSpaceOnUse" BOX><g fill="url(#p~)" text-decoration="underline"><text fill="url(#c#)">ab</text></g></pattern><pattern id="c#"/>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            // The value left out ends the style, so the paint around it holds.
            "broken styles",
            r##"<pattern id="p#" patternUnits="userSpaceOnUse" BOX><g fill="url(#p~)"><rect BOX style="x:;fill:url(#c#)"/><rect BOX style="x:;fill:url(#c#)"/></g></pattern><pattern id="c#"/>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            // `usvg` reads only the elements of SVG, so not the last one here.
            "decoy patterns",
            r##"<pattern id="p#" BOX><rect BOX fill="url(#p~)"/><rect BOX stroke="url(#p~)"/></pattern><x:pattern xmlns:x="x" id="p#"/>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
        (
            // The first element that has the id is not the one with `x:id`.
            "decoy uses",
            r##"<defs><g id="x" xmlns:x="x" x:id="p#"/><g id="p#"><use href="#p~"/><use href="#p~"/></g></defs>"##,
            r##"<use href="#p0"/>"##,
        ),
        (
            "marked rectangles",
            r##"<marker id="p#" markerWidth="9" markerHeight="9"><rect BOX d="" marker-mid="url(#p~)"/></marker>"##,
            r##"<rect BOX marker-mid="url(#p0)"/>"##,
        ),
        (
            "context paints",
            r##"<marker id="m#" markerWidth="9" markerHeight="9"><path d="M0 0H9V9" fill="context-fill"/></marker><pattern id="p#" patternUnits="userSpaceOnUse" BOX><path d="M0 0H9V9" fill="url(#p~)" marker-start="url(#m#)"/></pattern>"##,
            r##"<rect BOX fill="url(#p0)"/>"##,
        ),
    ];

    fn page(body: &str) -> String {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="24" height="24">{body}</svg>"#
        )
    }

    fn drawn(body: &str) -> bool {
        super::super::svg_tree(page(body).as_bytes()).is_some()
    }

    /// Asks the count alone: a conversion it wrongly lets through never ends.
    fn refused(body: &str) -> bool {
        multiplied(&Document::parse(&page(body)).expect("a document"))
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
            assert!(drawn(&doubled(3, step, first)), "{name}, 3 deep");
            let began = std::time::Instant::now();
            assert!(refused(&doubled(40, step, first)), "{name}, 40 deep");
            let took = began.elapsed();
            assert!(took.as_secs() < 10, "{name} took {took:?}");
        }
        // Converted, these end after some seconds.
        let mask =
            r##"<mask id="p#" BOX><rect BOX mask="url(#p~)"/><rect BOX mask="url(#p~)"/></mask>"##;
        let masks = doubled(20, mask, r##"<rect BOX mask="url(#p0)"/>"##);
        assert!(!drawn(&masks), "the count is not asked");
    }

    #[test]
    fn odd_sheets_reach_all() {
        let step = r##"<style>.c#{x:f(}.z{);fill:url(#p~)}</style><pattern id="p#" patternUnits="userSpaceOnUse" BOX><rect BOX class="c#"/><rect BOX class="c#"/></pattern>"##;
        let first = r##"<rect BOX fill="url(#p0)"/>"##;
        assert!(drawn(&doubled(2, step, first)));
        assert!(refused(&doubled(40, step, first)));
    }

    #[test]
    fn used_again_inside() {
        // The copy a `<use>` makes has a marker that holds the same copy.
        let body = |shapes: usize| {
            let shapes = format!("<rect {BOX}/>").repeat(shapes);
            format!(
                r##"<marker id="m" markerWidth="9" markerHeight="9"><use href="#g"/></marker><defs><g id="g"><path d="M0 0{}" marker-mid="url(#m)"/>{shapes}</g></defs><use href="#g"/>"##,
                "h1".repeat(1_000)
            )
        };
        assert!(drawn(&body(10)));
        assert!(refused(&body(1_000)));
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
            assert!(!marked(MOST_MADE + 1, line), "a marker at each {line}");
        }
        let points = "1 1 ".repeat(MOST_MADE);
        assert!(refused(&format!(
            r##"<marker id="m"><path d="M0 0H9"/></marker><polyline d="M0 0" points="{points}" marker-mid="url(#m)"/>"##
        )));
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
    fn counted_at_once() {
        let pattern = format!(r#"<pattern id="p" patternUnits="userSpaceOnUse" {BOX}>"#);
        let line = "h1".repeat(1_000_000);
        let masked = r##"<rect mask="url(#m)"/>"##.repeat(50_000);
        let ruled = r#"<rect class="c"/>"#.repeat(20_000);
        let nested = (
            r##"<g fill="url(#x)" clip-path="url(#x)">"##.repeat(900),
            "</g>".repeat(900),
        );
        let own = |n: usize| format!(r##"<mask id="m{n}"/><rect mask="url(#m{n})"/>"##);
        let filled = "fill:url(#p);".repeat(20_000);
        for (name, body) in [
            (
                "one long line",
                format!(r#"<mask id="m"><path d="M0 0{line}"/></mask>{masked}"#),
            ),
            (
                "one long rule",
                format!("<style>.c{{{filled}}}</style>{pattern}{ruled}</pattern><rect class='c'/>"),
            ),
            (
                "many named deep inside",
                format!(
                    r#"<clipPath id="x"/>{}{}{}"#,
                    nested.0,
                    (0..20_000).map(own).collect::<String>(),
                    nested.1
                ),
            ),
            (
                "many empty bodies",
                format!(
                    r#"<mask id="m"/><style>.x{{mask:url(#m)}}{}</style>{}"#,
                    "g{}".repeat(60_000),
                    "<g/>".repeat(60_000)
                ),
            ),
            (
                "one body for many selectors",
                format!(
                    "<style>{}a{{{}}}</style>{pattern}</pattern>{masked}",
                    "a,".repeat(100_000),
                    "fill:url(#p);".repeat(100_000)
                ),
            ),
            (
                "one class many times",
                format!(
                    r#"<style>{}</style>{pattern}<rect class="{}"/></pattern>"#,
                    ".a{fill:url(#p)}".repeat(20_000),
                    "a ".repeat(100_000)
                ),
            ),
            (
                "one id many times",
                format!(
                    r#"{}<mask id="b"/><rect mask="url(#a){}"/>"#,
                    r#"<mask id="a"/>"#.repeat(20_000),
                    " url(#b)".repeat(20_000)
                ),
            ),
            (
                "a long sheet not read",
                format!("<style>\\ {filled}</style>{pattern}</pattern>{masked}"),
            ),
            (
                "one paint for many texts",
                format!(
                    r#"{pattern}</pattern><g fill="{filled}">{}</g>"#,
                    "<text/>".repeat(100_000)
                ),
            ),
            (
                "many never drawn",
                format!(
                    r#"<mask id="m">{}</mask>{masked}"#,
                    "<defs/>".repeat(100_000)
                ),
            ),
        ] {
            let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{body}</svg>"#);
            let document = Document::parse(&svg).expect(name);
            let began = std::time::Instant::now();
            multiplied(&document);
            let took = began.elapsed();
            assert!(took.as_secs() < 10, "{name} took {took:?}");
        }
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
