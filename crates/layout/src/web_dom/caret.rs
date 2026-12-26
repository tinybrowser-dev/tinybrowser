use crate::LayoutNodeExt;
// https://w3c.github.io/selection-api/#dom-selection-modify

use std::ops::Range;

use crate::node::TextLayout;
use crate::{BaseDocument, CopyStyleGetters, Node, NodeData};
use parley::{Affinity, BreakReason, Cluster, Cursor};
use servo_style::computed_values::direction::T as Direction;
use servo_style::values::computed::UserSelect;

use crate::web_dom::grapheme::cluster_at;
use crate::web_dom::range::BoundaryPoint;
use crate::web_dom::tree::{BlitzId, NodeId, attr, root_of};
use dom::number::f64_to_f32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alteration {
    Move,
    Extend,
}

impl Alteration {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "move" => Some(Self::Move),
            "extend" => Some(Self::Extend),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveDirection {
    Forward,
    Backward,
    Left,
    Right,
}

impl MoveDirection {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "forward" => Some(Self::Forward),
            "backward" => Some(Self::Backward),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Granularity {
    Character,
    Word,
    Sentence,
    Line,
    Paragraph,
    LineBoundary,
    SentenceBoundary,
    ParagraphBoundary,
    DocumentBoundary,
}

impl Granularity {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "character" => Some(Self::Character),
            "word" => Some(Self::Word),
            "sentence" => Some(Self::Sentence),
            "line" => Some(Self::Line),
            "paragraph" => Some(Self::Paragraph),
            "lineboundary" => Some(Self::LineBoundary),
            "sentenceboundary" => Some(Self::SentenceBoundary),
            "paragraphboundary" => Some(Self::ParagraphBoundary),
            "documentboundary" => Some(Self::DocumentBoundary),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionUnit {
    Caret,
    Word,
    Block,
}

impl SelectionUnit {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "caret" => Some(Self::Caret),
            "word" => Some(Self::Word),
            "block" => Some(Self::Block),
            _ => None,
        }
    }
}

pub struct PointRequest {
    pub target: NodeId,
    pub within: Option<BlitzId>,
    pub x: f32,
    pub y: f32,
    pub unit: SelectionUnit,
}

// https://drafts.csswg.org/css-ui-4/#content-selection — Chromium starts no selection on a button
#[must_use]
pub fn is_selectable(base: &BaseDocument, id: BlitzId) -> bool {
    let mut current = base.get_node(id);
    while let Some(node) = current {
        if let Some(element) = node.element_data() {
            if *element.name.local == *"button" {
                return false;
            }
            match base
                .primary_styles(node.id)
                .map(|style| style.clone_user_select())
            {
                Some(UserSelect::Auto) | None => {}
                Some(value) => return value != UserSelect::None,
            }
        }
        current = node
            .flat_parent(base.tree())
            .and_then(|parent| base.get_node(parent));
    }
    true
}

// https://w3c.github.io/selection-api/#user-interactions
#[must_use]
pub fn unit_at_point(
    base: &BaseDocument,
    request: &PointRequest,
) -> Option<(BoundaryPoint, BoundaryPoint)> {
    let target = request.target.node;
    if !is_selectable(base, target) {
        return None;
    }
    let start = BoundaryPoint {
        node: NodeId {
            document: request.target.document,
            node: request.within.unwrap_or(target),
        },
        offset: 0,
    };
    let scope = Scope::of(base, start);
    let scroll = base.viewport_scroll();
    let (x, y) = (
        request.x + f64_to_f32(scroll.x),
        request.y + f64_to_f32(scroll.y),
    );
    let mut container = start.node.node;
    let nearest = loop {
        if let Some(found) = scope.nearest(container, x, y) {
            break found;
        }
        let parent = scope
            .node(container)
            .and_then(|node| node.flat_parent(scope.base.tree()));
        match parent {
            Some(parent) if request.within.is_none() && Some(container) != scope.host => {
                container = parent;
            }
            _ => return Some((start, start)),
        }
    };
    let caret = scope.caret_on(&nearest, x, request.unit == SelectionUnit::Word)?;
    let (from, to) = match request.unit {
        SelectionUnit::Caret => (caret.clone(), caret),
        SelectionUnit::Word => {
            let end = scope.word(&caret, true).unwrap_or_else(|| caret.clone());
            let begin = scope.word(&end, false).unwrap_or_else(|| caret.clone());
            if begin.index > caret.index && begin.leaf.root == caret.leaf.root {
                (caret, begin)
            } else {
                (begin, end)
            }
        }
        SelectionUnit::Block => (
            scope.paragraph_boundary(&caret, false),
            scope.paragraph_boundary(&caret, true),
        ),
    };
    Some((scope.boundary_point(&from)?, scope.boundary_point(&to)?))
}

struct Nearest {
    leaf: Leaf,
    line: usize,
    distance: (f32, f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaretMemory {
    pub point: BoundaryPoint,
    after_preceding: bool,
    line_x: Option<f32>,
}

pub type SentenceBreaks<'a> = &'a dyn Fn(&str) -> Vec<usize>;

pub struct FocusMove<'a> {
    pub focus: BoundaryPoint,
    pub memory: Option<CaretMemory>,
    pub direction: MoveDirection,
    pub granularity: Granularity,
    pub sentence_breaks: SentenceBreaks<'a>,
}

// https://w3c.github.io/selection-api/#dom-selection-modify
#[must_use]
pub fn move_focus(base: &BaseDocument, request: &FocusMove<'_>) -> Option<CaretMemory> {
    let scope = Scope::of(base, request.focus);
    let memory = request
        .memory
        .filter(|memory| memory.point == request.focus);
    let mut caret = scope.locate(request.focus)?;
    if let Some(memory) = memory {
        caret.affinity = if memory.after_preceding {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        };
    }
    let forward = scope.is_forward(&caret, request.direction, request.granularity);
    let mut line_x = None;
    let moved = match request.granularity {
        Granularity::Character => match request.direction {
            MoveDirection::Left | MoveDirection::Right => scope
                .visual_character(&caret, request.direction == MoveDirection::Right)
                .or_else(|| scope.character(&caret, forward)),
            MoveDirection::Forward | MoveDirection::Backward => scope.character(&caret, forward),
        },
        Granularity::Word => scope.word(&caret, forward),
        Granularity::Line | Granularity::Paragraph => {
            let x = memory
                .and_then(|memory| memory.line_x)
                .or_else(|| scope.placement(&caret).map(|placement| placement.x))?;
            line_x = Some(x);
            let target = if request.granularity == Granularity::Line {
                scope.line(&caret, forward, x)
            } else {
                scope.paragraph(&caret, forward, x)
            };
            target.or_else(|| scope.edge(forward))
        }
        Granularity::LineBoundary => scope.line_boundary(&caret, forward),
        Granularity::ParagraphBoundary => Some(scope.paragraph_boundary(&caret, forward)),
        Granularity::Sentence => scope.sentence(&caret, forward, request.sentence_breaks),
        Granularity::SentenceBoundary => {
            scope.sentence_boundary(&caret, forward, request.sentence_breaks)
        }
        Granularity::DocumentBoundary => scope.edge(forward),
    }?;
    Some(CaretMemory {
        point: scope.boundary_point(&moved)?,
        after_preceding: moved.affinity == Affinity::Upstream,
        line_x,
    })
}

// https://w3c.github.io/selection-api/#dom-selection-modify
#[must_use]
pub fn moves_forward(
    base: &BaseDocument,
    focus: BoundaryPoint,
    direction: MoveDirection,
    granularity: Granularity,
) -> bool {
    let scope = Scope::of(base, focus);
    match scope.locate(focus) {
        Some(caret) => scope.is_forward(&caret, direction, granularity),
        None => matches!(direction, MoveDirection::Forward | MoveDirection::Right),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeafKind {
    Text,
    LineBreak,
    Object,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Leaf {
    node: BlitzId,
    kind: LeafKind,
    root: Option<BlitzId>,
    range: Range<usize>,
}

#[derive(Clone, Debug)]
struct Caret {
    leaf: Leaf,
    index: usize,
    affinity: Affinity,
}

impl Caret {
    const fn text(leaf: Leaf, index: usize, affinity: Affinity) -> Self {
        Self {
            leaf,
            index,
            affinity,
        }
    }

    const fn before(leaf: Leaf) -> Self {
        let index = leaf.range.start;
        Self {
            leaf,
            index,
            affinity: Affinity::Downstream,
        }
    }

    const fn after(leaf: Leaf) -> Self {
        let index = leaf.range.end;
        Self {
            leaf,
            index,
            affinity: Affinity::Upstream,
        }
    }

    fn is_past_object(&self) -> bool {
        self.leaf.kind == LeafKind::Object && self.affinity == Affinity::Upstream
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Glyphs {
    Space,
    Symbol,
    Hangul,
    Word,
}

impl Glyphs {
    fn of(text: &str) -> Self {
        match text.chars().find(|character| !is_joiner(*character)) {
            Some(character) if character.is_whitespace() => Self::Space,
            Some(
                '\u{1100}'..='\u{11FF}'
                | '\u{3130}'..='\u{318F}'
                | '\u{A960}'..='\u{A97F}'
                | '\u{AC00}'..='\u{D7FF}',
            ) => Self::Hangul,
            Some(character) if character.is_alphanumeric() || character == '_' => Self::Word,
            Some(_) | None => Self::Symbol,
        }
    }
}

const fn is_joiner(character: char) -> bool {
    matches!(character, '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}')
}

enum Passed {
    Cluster { glyphs: Glyphs, begins_word: bool },
    Object,
    Gap,
}

struct Step {
    caret: Caret,
    passed: Passed,
}

struct Placement {
    x: f32,
    top: f32,
    bottom: f32,
    line: Option<(BlitzId, usize)>,
}

pub(crate) fn containing_root(base: &BaseDocument, node: BlitzId) -> Option<BlitzId> {
    let parent = base.layout().layout_parent(node)?;
    Some(
        base.get_node(parent)?
            .inline_root_ancestor(base.tree(), base.layout())?
            .id,
    )
}

struct Scope<'a> {
    base: &'a BaseDocument,
    document: u32,
    tree_root: BlitzId,
    host: Option<BlitzId>,
}

impl<'a> Scope<'a> {
    fn of(base: &'a BaseDocument, focus: BoundaryPoint) -> Self {
        Self {
            base,
            document: focus.node.document,
            tree_root: root_of(base, focus.node.node),
            host: editing_host(base, focus.node.node),
        }
    }

    fn node(&self, id: BlitzId) -> Option<&'a Node> {
        self.base.get_node(id)
    }

    fn text_layout(&self, root: BlitzId) -> Option<&'a TextLayout> {
        self.base.layout().inline_layout_data(root)
    }

    fn layout_range(&self, root: BlitzId, node: BlitzId) -> Option<Range<usize>> {
        let range = self
            .text_layout(root)?
            .offset_map
            .layout_range(node.as_u64())?;
        Some(range.start..range.end)
    }

    fn leaf(&self, id: BlitzId) -> Option<Leaf> {
        let node = self.node(id)?;
        match &node.data {
            NodeData::Text(_) | NodeData::CDataSection { .. } => {
                if root_of(self.base, id) != self.tree_root {
                    return None;
                }
                let root = containing_root(self.base, id)?;
                let range = self.layout_range(root, id)?;
                (!range.is_empty()).then_some(Leaf {
                    node: id,
                    kind: LeafKind::Text,
                    root: Some(root),
                    range,
                })
            }
            NodeData::Element(element) => {
                let is_break = *element.name.local == *"br";
                if !is_break && !self.is_object(node) {
                    return None;
                }
                if root_of(self.base, id) != self.tree_root {
                    return None;
                }
                let root = containing_root(self.base, id);
                let range = root.and_then(|root| self.object_range(root, id));
                if is_break {
                    return Some(Leaf {
                        node: id,
                        kind: LeafKind::LineBreak,
                        root,
                        range: range?,
                    });
                }
                if range.is_none() && !node.has_boxes(self.base.tree(), self.base.styles()) {
                    return None;
                }
                Some(Leaf {
                    node: id,
                    kind: LeafKind::Object,
                    root: root.filter(|_| range.is_some()),
                    range: range.unwrap_or_default(),
                })
            }
            _ => None,
        }
    }

    fn object_range(&self, root: BlitzId, id: BlitzId) -> Option<Range<usize>> {
        if let Some(range) = self.layout_range(root, id) {
            return Some(range);
        }
        self.node(id)?
            .flat_children(self.base.tree())
            .filter_map(|child| self.object_range(root, child))
            .reduce(|first, next| first.start.min(next.start)..first.end.max(next.end))
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#editing-host
    fn is_object(&self, node: &Node) -> bool {
        let Some(element) = node.element_data() else {
            return false;
        };
        if self.host.is_some()
            && attr(self.base, node.id, "contenteditable")
                .is_some_and(|value| value.trim().eq_ignore_ascii_case("false"))
        {
            return true;
        }
        matches!(
            &*element.name.local,
            "img"
                | "svg"
                | "canvas"
                | "video"
                | "audio"
                | "embed"
                | "object"
                | "iframe"
                | "input"
                | "textarea"
                | "select"
                | "meter"
                | "progress"
        )
    }

    fn is_opaque(&self, id: BlitzId) -> bool {
        self.node(id).is_none_or(|node| self.is_object(node))
    }

    fn leaves_from(&self, id: BlitzId, forward: bool) -> Leaves<'_, 'a> {
        let mut path = Vec::new();
        let mut current = id;
        while Some(current) != self.host
            && let Some(parent) = self
                .node(current)
                .and_then(|node| node.flat_parent(self.base.tree()))
        {
            let index = self
                .children(parent)
                .position(|child| child == current)
                .unwrap_or_default();
            path.push((parent, index));
            current = parent;
        }
        path.reverse();
        Leaves {
            scope: self,
            path,
            current: id,
            forward,
            descend: false,
        }
    }

    fn leaves_within(&self, id: BlitzId, forward: bool) -> Leaves<'_, 'a> {
        Leaves {
            descend: true,
            ..self.leaves_from(id, forward)
        }
    }

    fn children(&self, id: BlitzId) -> crate::FlatChildren<'a> {
        self.node(id).map_or_else(
            || crate::FlatChildren::Owned(Vec::new().into_iter()),
            |node| node.flat_children(self.base.tree()),
        )
    }

    fn edge(&self, forward: bool) -> Option<Caret> {
        let mut bound = self.host.unwrap_or(self.tree_root);
        if self.host.is_none() {
            while let Some(parent) = self
                .node(bound)
                .and_then(|node| node.flat_parent(self.base.tree()))
            {
                bound = parent;
            }
        }
        let leaf = self.leaves_within(bound, !forward).next()?;
        Some(if forward {
            self.end_of(leaf)
        } else {
            Caret::before(leaf)
        })
    }

    // https://dom.spec.whatwg.org/#concept-range-bp
    fn locate(&self, point: BoundaryPoint) -> Option<Caret> {
        let id = point.node.node;
        let node = self.node(id)?;
        if let Some(leaf) = self.leaf(id)
            && leaf.kind == LeafKind::Text
            && let Some(content) = character_data(node)
        {
            let source = byte_offset(content, point.offset);
            let index = self
                .text_layout(leaf.root?)?
                .offset_map
                .layout_offset(id.as_u64(), source)?;
            let affinity = if index == leaf.range.end {
                Affinity::Upstream
            } else {
                Affinity::Downstream
            };
            return Some(Caret::text(leaf, index, affinity));
        }
        let (container, offset) = if character_data(node).is_some() {
            let parent = node.parent?;
            (parent, self.child_index(id)?)
        } else {
            (id, point.offset as usize)
        };
        let container_node = self.node(container)?;
        let next = match container_node.child_at(self.base.tree(), offset) {
            Some(child) => self
                .leaf(child)
                .or_else(|| self.leaves_within(child, true).next()),
            None => self.leaves_from(container, true).next(),
        };
        let previous = match offset
            .checked_sub(1)
            .and_then(|index| container_node.child_at(self.base.tree(), index))
        {
            Some(child) => self
                .leaf(child)
                .or_else(|| self.leaves_within(child, false).next()),
            None => self.leaves_from(container, false).next(),
        };
        let is_inside = |leaf: &Leaf| {
            let mut current = leaf.node;
            while let Some(parent) = self.node(current).and_then(|node| node.parent) {
                if parent == container {
                    return true;
                }
                current = parent;
            }
            false
        };
        let (next_inside, previous_inside) = (
            next.as_ref().is_some_and(is_inside),
            previous.as_ref().is_some_and(is_inside),
        );
        match (next, previous) {
            (Some(next), _) if next_inside => Some(Caret::before(next)),
            (_, Some(previous)) if previous_inside => Some(self.end_of(previous)),
            (Some(next), _) => Some(Caret::before(next)),
            (None, Some(previous)) => Some(self.end_of(previous)),
            (None, None) => None,
        }
    }

    fn child_index(&self, id: BlitzId) -> Option<usize> {
        let parent = self.node(id)?.parent?;
        self.node(parent)?.index_of_child(self.base.tree(), id)
    }

    // https://dom.spec.whatwg.org/#concept-range-bp
    fn boundary_point(&self, caret: &Caret) -> Option<BoundaryPoint> {
        let id = caret.leaf.node;
        let node = self.node(id)?;
        if caret.leaf.kind != LeafKind::Text {
            let index = self.child_index(id)? + usize::from(caret.is_past_object());
            return Some(BoundaryPoint {
                node: NodeId {
                    document: self.document,
                    node: node.parent?,
                },
                offset: u32::try_from(index).ok()?,
            });
        }
        let content = character_data(node)?;
        let map = &self.text_layout(caret.leaf.root?)?.offset_map;
        let layout_offset = |source: usize| {
            map.layout_offset(id.as_u64(), source)
                .unwrap_or(caret.index)
        };
        let affinity = if caret.index <= caret.leaf.range.start {
            Affinity::Downstream
        } else if caret.index >= caret.leaf.range.end {
            Affinity::Upstream
        } else {
            caret.affinity
        };
        let mut low = 0;
        let mut high = content.len() + 1;
        while low < high {
            let middle = usize::midpoint(low, high);
            let is_before = middle <= content.len()
                && match affinity {
                    Affinity::Upstream => layout_offset(middle) < caret.index,
                    Affinity::Downstream => layout_offset(middle) <= caret.index,
                };
            if is_before {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let source = match affinity {
            Affinity::Upstream => content.ceil_char_boundary(low.min(content.len())),
            Affinity::Downstream => content.floor_char_boundary(low.saturating_sub(1)),
        };
        Some(BoundaryPoint {
            node: NodeId {
                document: self.document,
                node: id,
            },
            offset: u32::try_from(content[..source].encode_utf16().count()).ok()?,
        })
    }

    fn is_forward(
        &self,
        caret: &Caret,
        direction: MoveDirection,
        granularity: Granularity,
    ) -> bool {
        let rightwards = match direction {
            MoveDirection::Forward => return true,
            MoveDirection::Backward => return false,
            MoveDirection::Right => true,
            MoveDirection::Left => false,
        };
        // https://github.com/w3c/selection-api/pull/357 — characters and words follow the resolved text direction at the focus, matching shipped browsers
        let is_rtl = match granularity {
            Granularity::Character | Granularity::Word => self.text_is_rtl(caret),
            _ => None,
        }
        .unwrap_or_else(|| self.base_is_rtl(caret));
        rightwards != is_rtl
    }

    fn text_is_rtl(&self, caret: &Caret) -> Option<bool> {
        let layout = self.text_layout(caret.leaf.root?)?;
        let index = match caret.affinity {
            Affinity::Upstream => caret.index.checked_sub(1)?,
            Affinity::Downstream => caret.index,
        };
        Cluster::from_byte_index(&layout.layout, index).map(|cluster| cluster.is_rtl())
    }

    fn base_is_rtl(&self, caret: &Caret) -> bool {
        let mut current = Some(caret.leaf.root.unwrap_or(caret.leaf.node));
        while let Some(node) = current.and_then(|id| self.node(id)) {
            if let Some(style) = self.base.primary_styles(node.id) {
                return style.clone_direction() == Direction::Rtl;
            }
            current = self.base.layout().layout_parent(node.id).or(node.parent);
        }
        false
    }

    fn end_of(&self, leaf: Leaf) -> Caret {
        if leaf.kind == LeafKind::Object {
            return Caret::after(leaf);
        }
        let index = leaf.range.end;
        self.settle_backward(leaf, index)
    }

    fn settle_backward(&self, leaf: Leaf, index: usize) -> Caret {
        let mut leaves = self.leaves_from(leaf.node, false);
        let mut leaf = leaf;
        let mut index = index;
        let mut is_past_break = false;
        loop {
            if leaf.kind == LeafKind::LineBreak {
                is_past_break = true;
                index = leaf.range.start;
            } else if let Some(layout) = leaf.root.and_then(|root| self.text_layout(root)) {
                while index > leaf.range.start {
                    let Some(cluster) = Cluster::from_byte_index(&layout.layout, index - 1) else {
                        break;
                    };
                    let is_break = cluster.is_hard_line_break() && !is_past_break;
                    if !is_break && !is_hidden(layout, cluster.text_range().start) {
                        return Caret::text(leaf, index, Affinity::Upstream);
                    }
                    is_past_break |= is_break;
                    index = cluster.text_range().start.max(leaf.range.start);
                }
            }
            match leaves.next() {
                Some(previous) if previous.kind == LeafKind::Text && adjoins(&previous, &leaf) => {
                    index = previous.range.end;
                    leaf = previous;
                }
                Some(previous)
                    if previous.kind == LeafKind::LineBreak
                        && !is_past_break
                        && adjoins(&previous, &leaf) =>
                {
                    leaf = previous;
                }
                _ => return Caret::text(leaf, index, Affinity::Downstream),
            }
        }
    }

    fn step(&self, caret: &Caret, forward: bool) -> Option<Step> {
        if forward {
            self.step_forward(caret)
        } else {
            self.step_backward(caret)
        }
    }

    fn step_forward(&self, caret: &Caret) -> Option<Step> {
        let mut leaf = caret.leaf.clone();
        let mut index = caret.index;
        if leaf.kind == LeafKind::Object && !caret.is_past_object() {
            return Some(Step {
                caret: Caret::after(leaf),
                passed: Passed::Object,
            });
        }
        let mut leaves = self.leaves_from(leaf.node, true);
        let mut is_past_break = false;
        loop {
            if leaf.kind == LeafKind::LineBreak {
                is_past_break = true;
                index = leaf.range.end;
            }
            if leaf.kind == LeafKind::Text {
                let layout = self.text_layout(leaf.root?)?;
                while index < leaf.range.end {
                    if is_past_break {
                        return Some(Step {
                            caret: Caret::text(leaf, index, Affinity::Downstream),
                            passed: Passed::Gap,
                        });
                    }
                    let cluster = Cluster::from_byte_index(&layout.layout, index)?;
                    let range = cluster_at(&layout.text, index);
                    if cluster.is_hard_line_break() {
                        is_past_break = true;
                    } else if !is_hidden(layout, range.start) {
                        while range.end > leaf.range.end
                            && let Some(next) = leaves.next()
                            && adjoins(&leaf, &next)
                        {
                            leaf = next;
                        }
                        let end = range.end.min(leaf.range.end);
                        return Some(Step {
                            caret: Caret::text(leaf, end, Affinity::Upstream),
                            passed: Passed::Cluster {
                                glyphs: Glyphs::of(&layout.text[range]),
                                begins_word: cluster.is_word_boundary(),
                            },
                        });
                    }
                    index = range.end;
                }
            }
            let next = leaves.next()?;
            let is_adjoining = adjoins(&leaf, &next);
            if is_adjoining && next.kind == LeafKind::Object && !is_past_break {
                return Some(Step {
                    caret: Caret::after(next),
                    passed: Passed::Object,
                });
            }
            if !is_adjoining
                || next.kind == LeafKind::Object
                || (next.kind == LeafKind::LineBreak && is_past_break)
            {
                return Some(Step {
                    caret: Caret::before(next),
                    passed: Passed::Gap,
                });
            }
            index = next.range.start;
            leaf = next;
        }
    }

    fn step_backward(&self, caret: &Caret) -> Option<Step> {
        let mut leaf = caret.leaf.clone();
        let mut index = caret.index;
        if caret.is_past_object() {
            return Some(Step {
                caret: Caret::before(leaf),
                passed: Passed::Object,
            });
        }
        let mut leaves = self.leaves_from(leaf.node, false);
        loop {
            if leaf.kind == LeafKind::Text {
                let layout = self.text_layout(leaf.root?)?;
                while index > leaf.range.start {
                    let range = cluster_at(&layout.text, index - 1);
                    let cluster = Cluster::from_byte_index(&layout.layout, range.start)?;
                    if cluster.is_hard_line_break() {
                        return Some(Step {
                            caret: self.settle_backward(leaf, index),
                            passed: Passed::Gap,
                        });
                    }
                    if !is_hidden(layout, range.start) {
                        while range.start < leaf.range.start
                            && let Some(previous) = leaves.next()
                            && adjoins(&previous, &leaf)
                        {
                            leaf = previous;
                        }
                        let start = range.start.max(leaf.range.start);
                        return Some(Step {
                            caret: Caret::text(leaf, start, Affinity::Downstream),
                            passed: Passed::Cluster {
                                glyphs: Glyphs::of(&layout.text[range]),
                                begins_word: cluster.is_word_boundary(),
                            },
                        });
                    }
                    index = range.start;
                }
            }
            let previous = leaves.next()?;
            if !adjoins(&previous, &leaf) || previous.kind == LeafKind::LineBreak {
                return Some(Step {
                    caret: self.end_of(previous),
                    passed: Passed::Gap,
                });
            }
            if previous.kind == LeafKind::Object {
                return Some(Step {
                    caret: Caret::before(previous),
                    passed: Passed::Object,
                });
            }
            index = previous.range.end;
            leaf = previous;
        }
    }

    fn character(&self, caret: &Caret, forward: bool) -> Option<Caret> {
        self.step(caret, forward).map(|step| step.caret)
    }

    fn visual_character(&self, caret: &Caret, rightwards: bool) -> Option<Caret> {
        let root = caret.leaf.root?;
        let layout = self.text_layout(root)?;
        let line = layout.layout.get(line_of(layout, caret))?;
        let mut directions = line.runs().map(|run| run.is_rtl());
        let first = directions.next()?;
        if directions.all(|direction| direction == first) {
            return None;
        }
        let cursor = Cursor::from_byte_index(&layout.layout, caret.index, caret.affinity);
        let [left, right] = cursor.visual_clusters(&layout.layout);
        let cluster = if rightwards { right } else { left }?;
        let range = cluster_at(&layout.text, cluster.text_range().start);
        if !line.text_range().contains(&range.start)
            || cluster.is_hard_line_break()
            || is_hidden(layout, range.start)
        {
            return None;
        }
        let forward = rightwards != cluster.is_rtl();
        let leaf = self
            .leaves_on(&caret.leaf, root, &line.text_range())
            .into_iter()
            .find(|leaf| leaf.kind == LeafKind::Text && leaf.range.contains(&range.start))?;
        Some(if forward {
            Caret::text(leaf, range.end, Affinity::Upstream)
        } else {
            Caret::text(leaf, range.start, Affinity::Downstream)
        })
    }

    fn word(&self, caret: &Caret, forward: bool) -> Option<Caret> {
        let mut current: Option<Caret> = None;
        let mut previous: Option<(Glyphs, bool)> = None;
        while let Some(step) = self.step(current.as_ref().unwrap_or(caret), forward) {
            match step.passed {
                Passed::Object if previous.is_none() => return Some(step.caret),
                Passed::Object | Passed::Gap => {
                    if previous.is_some() {
                        break;
                    }
                }
                Passed::Cluster {
                    glyphs,
                    begins_word,
                } => {
                    let ends_word = previous.is_some_and(|(last, last_begins_word)| {
                        let is_boundary = if forward {
                            begins_word
                        } else {
                            last_begins_word
                        };
                        glyphs == Glyphs::Space
                            || (glyphs != Glyphs::Symbol || last != Glyphs::Symbol)
                                && (is_boundary
                                    || matches!(
                                        (glyphs, last),
                                        (Glyphs::Hangul, Glyphs::Word)
                                            | (Glyphs::Word, Glyphs::Hangul)
                                    ))
                    });
                    if ends_word {
                        break;
                    }
                    if glyphs != Glyphs::Space {
                        previous = Some((glyphs, begins_word));
                    }
                }
            }
            current = Some(step.caret);
        }
        current
    }

    fn origin(&self, root: BlitzId) -> Option<(f32, f32)> {
        let node = self.node(root)?;
        let layout = self.base.layout().final_layout(root);
        let position = node.absolute_position(self.base.tree(), self.base.layout(), 0.0, 0.0);
        Some((
            position.x + layout.border.left + layout.padding.left,
            position.y
                + layout.border.top
                + layout.padding.top
                + self.text_layout(root)?.block_offset,
        ))
    }

    fn line_extent(&self, root: BlitzId, line: usize) -> Option<(f32, f32)> {
        let layout = self.text_layout(root)?;
        let (_, y) = self.origin(root)?;
        let scale = layout.layout.scale();
        let metrics = *layout.layout.get(line)?.metrics();
        Some((
            y + metrics.block_min_coord / scale,
            y + metrics.block_max_coord / scale,
        ))
    }

    fn placement(&self, caret: &Caret) -> Option<Placement> {
        let Some(root) = caret.leaf.root else {
            let node = self.node(caret.leaf.node)?;
            let position = node.absolute_position(self.base.tree(), self.base.layout(), 0.0, 0.0);
            let size = self.base.layout().final_layout(caret.leaf.node).size;
            return Some(Placement {
                x: if caret.is_past_object() {
                    position.x + size.width
                } else {
                    position.x
                },
                top: position.y,
                bottom: position.y + size.height,
                line: None,
            });
        };
        let layout = self.text_layout(root)?;
        let (x, _) = self.origin(root)?;
        let line = line_of(layout, caret);
        let (top, bottom) = self.line_extent(root, line)?;
        let inline = inline_offset(layout, caret, line)?;
        Some(Placement {
            x: x + inline / layout.layout.scale(),
            top,
            bottom,
            line: Some((root, line)),
        })
    }

    fn line(&self, caret: &Caret, forward: bool, x: f32) -> Option<Caret> {
        let placement = self.placement(caret)?;
        if let Some((root, line)) = placement.line {
            let count = self.text_layout(root)?.layout.len();
            let mut target = line;
            loop {
                target = if forward {
                    target + 1
                } else if let Some(previous) = target.checked_sub(1) {
                    previous
                } else {
                    break;
                };
                if target >= count {
                    break;
                }
                if let Some(found) = self.place_on_line(&caret.leaf, root, target, x) {
                    return Some(found);
                }
            }
        }
        let mut visited = caret.leaf.root;
        for leaf in self.leaves_from(caret.leaf.node, forward) {
            let Some(root) = leaf.root else {
                continue;
            };
            if visited == Some(root) {
                continue;
            }
            visited = Some(root);
            let count = self.text_layout(root)?.layout.len();
            for step in 0..count {
                let line = if forward { step } else { count - 1 - step };
                let Some((top, bottom)) = self.line_extent(root, line) else {
                    continue;
                };
                let is_beyond = if forward {
                    top + LINE_OVERLAP >= placement.bottom
                } else {
                    bottom <= placement.top + LINE_OVERLAP
                };
                if is_beyond && let Some(found) = self.place_on_line(&leaf, root, line, x) {
                    return Some(found);
                }
            }
        }
        None
    }

    fn leaves_on(&self, near: &Leaf, root: BlitzId, line: &Range<usize>) -> Vec<Leaf> {
        let on_line = |leaf: &Leaf| {
            leaf.root == Some(root) && leaf.range.start <= line.end && leaf.range.end >= line.start
        };
        let in_root =
            |leaf: &Leaf| leaf.root == Some(root) || self.is_laid_out_within(leaf.node, root);
        let mut found: Vec<Leaf> = self
            .leaves_from(near.node, false)
            .take_while(|leaf| {
                in_root(leaf) && (leaf.root != Some(root) || leaf.range.end >= line.start)
            })
            .filter(on_line)
            .collect();
        found.reverse();
        found.extend(Some(near.clone()).filter(on_line));
        found.extend(
            self.leaves_from(near.node, true)
                .take_while(|leaf| {
                    in_root(leaf) && (leaf.root != Some(root) || leaf.range.start <= line.end)
                })
                .filter(on_line),
        );
        found
    }

    fn is_laid_out_within(&self, id: BlitzId, root: BlitzId) -> bool {
        let mut current = self.base.layout().layout_parent(id);
        while let Some(ancestor) = current {
            if ancestor == root {
                return true;
            }
            current = self.base.layout().layout_parent(ancestor);
        }
        false
    }

    fn nearest(&self, container: BlitzId, x: f32, y: f32) -> Option<Nearest> {
        let gap = |at: f32, low: f32, high: f32| (low - at).max(at - high).max(0.0);
        let mut best: Option<Nearest> = None;
        let mut offer = |leaf: &Leaf, line: usize, distance: (f32, f32)| {
            if best.as_ref().is_none_or(|best| distance < best.distance) {
                best = Some(Nearest {
                    leaf: leaf.clone(),
                    line,
                    distance,
                });
            }
        };
        let leaves = self
            .leaf(container)
            .into_iter()
            .chain(self.leaves_within(container, true));
        for leaf in leaves {
            if !is_selectable(self.base, leaf.node) {
                continue;
            }
            let Some(root) = leaf.root else {
                let node = self.node(leaf.node)?;
                let position =
                    node.absolute_position(self.base.tree(), self.base.layout(), 0.0, 0.0);
                let size = self.base.layout().final_layout(leaf.node).size;
                let distance = (
                    gap(y, position.y, position.y + size.height),
                    gap(x, position.x, position.x + size.width),
                );
                offer(&leaf, 0, distance);
                continue;
            };
            let layout = self.text_layout(root)?;
            let scale = layout.layout.scale();
            let (left, _) = self.origin(root)?;
            for line in line_at(layout, leaf.range.start)..=line_at(layout, leaf.range.end) {
                let Some((top, bottom)) = self.line_extent(root, line) else {
                    continue;
                };
                let metrics = *layout.layout.get(line)?.metrics();
                let start = left + (metrics.offset + metrics.inline_min_coord) / scale;
                let distance = (
                    gap(y, top, bottom),
                    gap(x, start, start + metrics.advance / scale),
                );
                offer(&leaf, line, distance);
            }
        }
        best
    }

    fn caret_on(&self, nearest: &Nearest, x: f32, under: bool) -> Option<Caret> {
        let leaf = &nearest.leaf;
        let Some(root) = leaf.root else {
            let node = self.node(leaf.node)?;
            let middle = node
                .absolute_position(self.base.tree(), self.base.layout(), 0.0, 0.0)
                .x
                + self.base.layout().final_layout(leaf.node).size.width / 2.0;
            return Some(if x > middle {
                Caret::after(leaf.clone())
            } else {
                Caret::before(leaf.clone())
            });
        };
        let caret = self.place_on_line(leaf, root, nearest.line, x)?;
        if !under || caret.leaf.kind != LeafKind::Text {
            return Some(caret);
        }
        let layout = self.text_layout(root)?;
        let scale = layout.layout.scale();
        let metrics = *layout.layout.get(nearest.line)?.metrics();
        let (left, _) = self.origin(root)?;
        let Some((cluster, _)) = Cluster::from_point(
            &layout.layout,
            (x - left) * scale,
            f32::midpoint(metrics.block_min_coord, metrics.block_max_coord),
        ) else {
            return Some(caret);
        };
        let index = cluster.text_range().start;
        let visible = visible_line(layout, nearest.line)?;
        let leaf = self
            .leaves_on(&caret.leaf, root, &visible)
            .into_iter()
            .find(|leaf| leaf.kind == LeafKind::Text && leaf.range.contains(&index));
        Some(leaf.map_or(caret, |leaf| Caret::text(leaf, index, Affinity::Downstream)))
    }

    fn place_on_line(&self, near: &Leaf, root: BlitzId, line: usize, x: f32) -> Option<Caret> {
        let layout = self.text_layout(root)?;
        let scale = layout.layout.scale();
        let metrics = *layout.layout.get(line)?.metrics();
        let visible = visible_line(layout, line)?;
        let (left, _) = self.origin(root)?;
        let cursor = Cursor::from_point(
            &layout.layout,
            (x - left) * scale,
            f32::midpoint(metrics.block_min_coord, metrics.block_max_coord),
        );
        let index = cursor.index().clamp(visible.start, visible.end);
        let affinity = if index == visible.end {
            Affinity::Upstream
        } else if index == visible.start {
            Affinity::Downstream
        } else {
            cursor.affinity()
        };
        let distance = |leaf: &Leaf| {
            leaf.range.start.saturating_sub(index) + index.saturating_sub(leaf.range.end)
        };
        let leaves = self.leaves_on(near, root, &visible);
        let ranked = |leaf: &&Leaf| (distance(leaf), leaf.kind != LeafKind::Text);
        let leaf = match affinity {
            Affinity::Upstream => leaves.iter().min_by_key(ranked),
            Affinity::Downstream => leaves.iter().rev().min_by_key(ranked),
        }?
        .clone();
        Some(match leaf.kind {
            LeafKind::Text => {
                let start = leaf.range.start.max(visible.start);
                let end = leaf.range.end.min(visible.end).max(start);
                Caret::text(leaf, index.clamp(start, end), affinity)
            }
            LeafKind::Object if index >= leaf.range.end => Caret::after(leaf),
            LeafKind::Object | LeafKind::LineBreak => Caret::before(leaf),
        })
    }

    fn hard_line(&self, caret: &Caret) -> Option<(BlitzId, Range<usize>)> {
        let root = caret.leaf.root?;
        let layout = self.text_layout(root)?;
        let mut first = line_of(layout, caret);
        let mut last = first;
        while first > 0 && is_soft_wrapped(layout, first - 1) {
            first -= 1;
        }
        while last + 1 < layout.layout.len() && is_soft_wrapped(layout, last) {
            last += 1;
        }
        Some((
            root,
            visible_line(layout, first)?.start..visible_line(layout, last)?.end,
        ))
    }

    fn paragraph(&self, caret: &Caret, forward: bool, x: f32) -> Option<Caret> {
        let origin = self.hard_line(caret);
        let mut current = self.line(caret, forward, x)?;
        while origin.is_some() && self.hard_line(&current) == origin {
            current = self.line(&current, forward, x)?;
        }
        Some(current)
    }

    fn clamp_to(&self, caret: &Caret, range: &Range<usize>, forward: bool) -> Caret {
        let Some(root) = caret.leaf.root else {
            return caret.clone();
        };
        let mut leaves: Vec<Leaf> = self
            .leaves_on(&caret.leaf, root, range)
            .into_iter()
            .filter(|leaf| leaf.kind != LeafKind::LineBreak)
            .collect();
        if !forward {
            leaves.reverse();
        }
        let is_reached = |leaf: &Leaf| {
            if forward {
                leaf.range.start < range.end
            } else {
                leaf.range.end > range.start
            }
        };
        let Some(leaf) = leaves.into_iter().rfind(is_reached) else {
            return caret.clone();
        };
        match (leaf.kind, forward) {
            (LeafKind::Text, true) => {
                let end = leaf.range.end.min(range.end);
                Caret::text(leaf, end, Affinity::Upstream)
            }
            (LeafKind::Text, false) => {
                let start = leaf.range.start.max(range.start);
                Caret::text(leaf, start, Affinity::Downstream)
            }
            (_, true) => Caret::after(leaf),
            (_, false) => Caret::before(leaf),
        }
    }

    fn line_boundary(&self, caret: &Caret, forward: bool) -> Option<Caret> {
        let Some(root) = caret.leaf.root else {
            return Some(caret.clone());
        };
        let layout = self.text_layout(root)?;
        let range = visible_line(layout, line_of(layout, caret))?;
        Some(self.clamp_to(caret, &range, forward))
    }

    fn paragraph_boundary(&self, caret: &Caret, forward: bool) -> Caret {
        self.hard_line(caret).map_or_else(
            || caret.clone(),
            |(_, range)| self.clamp_to(caret, &range, forward),
        )
    }

    fn sentence_at(
        &self,
        caret: &Caret,
        forward: bool,
        breaks: SentenceBreaks<'_>,
    ) -> Option<Range<usize>> {
        let (root, paragraph) = self.hard_line(caret)?;
        let text = &self.text_layout(root)?.text[paragraph.clone()];
        let mut start = paragraph.start;
        for offset in breaks(text) {
            let end = paragraph.start + offset;
            let contains = if forward {
                caret.index < end
            } else {
                caret.index <= end
            };
            if end > start && contains {
                return Some(start..end);
            }
            start = end;
        }
        None
    }

    fn sentence(&self, caret: &Caret, forward: bool, breaks: SentenceBreaks<'_>) -> Option<Caret> {
        let mut current = caret.clone();
        loop {
            if let Some(range) = self.sentence_at(&current, forward, breaks) {
                let moved = self.clamp_to(&current, &range, forward);
                if moved.leaf != caret.leaf || moved.index != caret.index {
                    return Some(moved);
                }
            }
            current = self.step(&current, forward)?.caret;
        }
    }

    fn sentence_boundary(
        &self,
        caret: &Caret,
        forward: bool,
        breaks: SentenceBreaks<'_>,
    ) -> Option<Caret> {
        let range = self
            .sentence_at(caret, forward, breaks)
            .or_else(|| self.sentence_at(caret, !forward, breaks))?;
        Some(self.clamp_to(caret, &range, forward))
    }
}

const LINE_OVERLAP: f32 = 1.0;

fn line_of(layout: &TextLayout, caret: &Caret) -> usize {
    let index = caret.index;
    let line = line_at(layout, index);
    let wraps_after_character = line > 0
        && caret.affinity == Affinity::Upstream
        && layout
            .layout
            .get(line)
            .is_some_and(|current| current.text_range().start == index)
        && is_soft_wrapped(layout, line - 1)
        && !layout.text[..index].ends_with(' ');
    if wraps_after_character {
        line - 1
    } else {
        line
    }
}

fn inline_offset(layout: &TextLayout, caret: &Caret, line: usize) -> Option<f32> {
    let line = layout.layout.get(line)?;
    let on_line =
        |cluster: &Cluster<'_, _>| line.text_range().contains(&cluster.text_range().start);
    let cursor = Cursor::from_byte_index(&layout.layout, caret.index, caret.affinity);
    let [left, right] = cursor.visual_clusters(&layout.layout);
    if let Some(right) = right.filter(on_line) {
        return right.visual_offset();
    }
    if let Some(left) = left.filter(on_line) {
        return Some(left.visual_offset()? + left.advance());
    }
    let metrics = line.metrics();
    Some(metrics.offset + metrics.inline_min_coord)
}

struct Leaves<'s, 'a> {
    scope: &'s Scope<'a>,
    path: Vec<(BlitzId, usize)>,
    current: BlitzId,
    forward: bool,
    descend: bool,
}

impl Leaves<'_, '_> {
    fn advance(&mut self) -> Option<()> {
        if self.descend {
            let children = self.scope.children(self.current);
            let chosen = if self.forward {
                children.into_iter().next().map(|child| (0, child))
            } else {
                children.enumerate().last()
            };
            if let Some((index, child)) = chosen {
                self.path.push((self.current, index));
                self.current = child;
                return Some(());
            }
        }
        loop {
            let (parent, index) = self.path.pop()?;
            let next = if self.forward {
                Some(index + 1)
            } else {
                index.checked_sub(1)
            };
            if let Some(index) = next
                && let Some(sibling) = self.scope.children(parent).nth(index)
            {
                self.path.push((parent, index));
                self.current = sibling;
                return Some(());
            }
        }
    }
}

impl Iterator for Leaves<'_, '_> {
    type Item = Leaf;

    fn next(&mut self) -> Option<Leaf> {
        loop {
            self.advance()?;
            self.descend = !self.scope.is_opaque(self.current);
            if let Some(leaf) = self.scope.leaf(self.current) {
                return Some(leaf);
            }
        }
    }
}

fn adjoins(first: &Leaf, second: &Leaf) -> bool {
    first.root.is_some() && first.root == second.root && first.range.end == second.range.start
}

fn is_soft_wrapped(layout: &TextLayout, line: usize) -> bool {
    layout.layout.get(line).is_some_and(|line| {
        matches!(
            line.break_reason(),
            BreakReason::Regular | BreakReason::Emergency
        )
    })
}

fn line_at(layout: &TextLayout, index: usize) -> usize {
    let (mut low, mut high) = (0, layout.layout.len());
    while low < high {
        let middle = usize::midpoint(low, high);
        if layout
            .layout
            .get(middle)
            .is_some_and(|line| line.text_range().start <= index)
        {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low.saturating_sub(1)
}

// https://drafts.csswg.org/css-text-4/#white-space-phase-2
fn visible_line(layout: &TextLayout, line: usize) -> Option<Range<usize>> {
    let range = layout.layout.get(line)?.text_range();
    let text = &layout.text;
    let mut end = range.end;
    if text[range.start..end].ends_with('\n') {
        end -= 1;
    }
    Some(range.start..layout.end_without_hanging_spaces(range.start..end))
}

fn is_hidden(layout: &TextLayout, index: usize) -> bool {
    let line = line_at(layout, index);
    !is_soft_wrapped(layout, line)
        && layout.text.as_bytes().get(index) == Some(&b' ')
        && visible_line(layout, line).is_some_and(|visible| index >= visible.end)
}

pub(crate) fn character_data(node: &Node) -> Option<&str> {
    match &node.data {
        NodeData::Text(text) => Some(text.content.as_lossy_str()),
        NodeData::CDataSection { contents }
        | NodeData::Comment { contents }
        | NodeData::ProcessingInstruction { contents, .. } => Some(contents.as_lossy_str()),
        _ => None,
    }
}

pub(crate) fn byte_offset(text: &str, utf16_offset: u32) -> usize {
    let mut remaining = utf16_offset as usize;
    for (index, character) in text.char_indices() {
        if remaining < character.len_utf16() {
            return index;
        }
        remaining -= character.len_utf16();
    }
    text.len()
}

// https://html.spec.whatwg.org/multipage/interaction.html#editing-host
fn editing_host(base: &BaseDocument, id: BlitzId) -> Option<BlitzId> {
    let mut host = None;
    let mut current = Some(id);
    while let Some(ancestor) = current {
        if let Some(value) = attr(base, ancestor, "contenteditable") {
            let value = value.trim();
            if value.is_empty()
                || value.eq_ignore_ascii_case("true")
                || value.eq_ignore_ascii_case("plaintext-only")
            {
                host = Some(ancestor);
            } else if value.eq_ignore_ascii_case("false") {
                break;
            }
        }
        current = base
            .get_node(ancestor)
            .and_then(|node| node.flat_parent(base.tree()));
    }
    host
}
