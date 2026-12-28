use std::range::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Affinity {
    Upstream,
    Downstream,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UnitKind {
    Identity = 0,
    Variable = 1,
    KeptSpace = 2,
    CollapsibleText = 3,
}

impl UnitKind {
    fn is_identity(self) -> bool {
        matches!(self, UnitKind::Identity | UnitKind::CollapsibleText)
    }
}

const KIND_SHIFT: u32 = 29;
const OFFSET_MASK: u32 = (1 << KIND_SHIFT) - 1;

#[derive(Clone, Copy)]
struct Unit {
    source: u32,
    layout: u32,
}

impl Unit {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn new(kind: UnitKind, source: usize, layout: usize) -> Self {
        debug_assert!(source <= OFFSET_MASK as usize);
        Self {
            source: source as u32 | ((kind as u32) << KIND_SHIFT),
            layout: layout as u32,
        }
    }

    fn kind(self) -> UnitKind {
        match self.source >> KIND_SHIFT {
            0 => UnitKind::Identity,
            1 => UnitKind::Variable,
            2 => UnitKind::KeptSpace,
            _ => UnitKind::CollapsibleText,
        }
    }

    fn source(self) -> usize {
        (self.source & OFFSET_MASK) as usize
    }

    fn layout(self) -> usize {
        self.layout as usize
    }
}

#[derive(Clone, Default)]
pub struct TextOffsetMap {
    nodes: Vec<(u64, u32)>,
    by_id: Vec<u32>,
    units: Vec<Unit>,
}

impl TextOffsetMap {
    #[must_use]
    pub fn layout_offset(&self, node: u64, source: usize) -> Option<usize> {
        let units = &self.units[self.node_units(node)?];
        let (last, rest) = units.split_last()?;
        if source > last.source() {
            return None;
        }
        let index = units.partition_point(|unit| unit.source() <= source) - 1;
        let Some(unit) = rest.get(index) else {
            return Some(last.layout());
        };
        let next = units[index + 1];
        Some(if source == unit.source() {
            unit.layout()
        } else if unit.kind().is_identity() {
            unit.layout() + (source - unit.source())
        } else {
            next.layout()
        })
    }

    #[must_use]
    pub fn source_position(&self, layout: usize, affinity: Affinity) -> Option<(u64, usize)> {
        let downstream = self.units.partition_point(|unit| unit.layout() <= layout);
        let index = match affinity {
            Affinity::Upstream => match self.units.partition_point(|unit| unit.layout() < layout) {
                0 => downstream,
                index => index,
            },
            Affinity::Downstream => downstream,
        }
        .checked_sub(1)?;
        let node = self
            .nodes
            .partition_point(|&(_, first)| first as usize <= index)
            - 1;
        let end = self.node_end(node);
        let unit = self.units[index];
        if index + 1 == end {
            return Some((self.nodes[node].0, unit.source()));
        }
        let next = self.units[index + 1];
        let source = if unit.kind().is_identity() {
            unit.source()
                + layout
                    .saturating_sub(unit.layout())
                    .min(next.source() - unit.source())
        } else if layout <= unit.layout() {
            unit.source()
        } else if layout >= next.layout() || affinity == Affinity::Downstream {
            next.source()
        } else {
            unit.source()
        };
        Some((self.nodes[node].0, source))
    }

    #[must_use]
    pub fn layout_range(&self, node: u64) -> Option<Range<usize>> {
        let units = &self.units[self.node_units(node)?];
        Some(Range::from(units.first()?.layout()..units.last()?.layout()))
    }

    #[must_use]
    pub fn is_collapsible_space(&self, layout: usize, c: char) -> bool {
        match self.kind_at(layout) {
            Some(UnitKind::KeptSpace) => true,
            Some(UnitKind::CollapsibleText) => c == ' ',
            _ => false,
        }
    }

    fn kind_at(&self, layout: usize) -> Option<UnitKind> {
        let index = self.units.partition_point(|unit| unit.layout() <= layout);
        Some(self.units[index.checked_sub(1)?].kind())
    }

    fn node_units(&self, node: u64) -> Option<Range<usize>> {
        let index = self
            .by_id
            .binary_search_by_key(&node, |&index| self.nodes[index as usize].0)
            .ok()?;
        let index = self.by_id[index] as usize;
        Some(Range::from(
            self.nodes[index].1 as usize..self.node_end(index),
        ))
    }

    fn node_end(&self, node: usize) -> usize {
        self.nodes
            .get(node + 1)
            .map_or(self.units.len(), |&(_, first)| first as usize)
    }
}

impl std::fmt::Debug for TextOffsetMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut list = f.debug_list();
        for (index, (node, _)) in self.nodes.iter().enumerate() {
            let units = &self.units[self.nodes[index].1 as usize..self.node_end(index)];
            let units: Vec<_> = units
                .iter()
                .map(|unit| (unit.kind(), unit.source(), unit.layout()))
                .collect();
            list.entry(&(node, units));
        }
        list.finish()
    }
}

#[derive(Default)]
pub(super) struct TextOffsetMapBuilder {
    map: TextOffsetMap,
}

impl TextOffsetMapBuilder {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    pub(super) fn begin_node(&mut self, node: u64) {
        self.map.nodes.push((node, self.map.units.len() as u32));
    }

    pub(super) fn push(&mut self, kind: UnitKind, source: usize, layout: usize) -> usize {
        let units = &mut self.map.units;
        let node_start = self
            .map
            .nodes
            .last()
            .map_or(0, |&(_, first)| first as usize);
        if kind.is_identity()
            && units.len() > node_start
            && let Some(last) = units.last()
            && last.kind() == kind
            && source - last.source() == layout - last.layout()
        {
            return units.len() - 1;
        }
        debug_assert!(units.last().is_none_or(|last| last.layout() <= layout));
        units.push(Unit::new(kind, source, layout));
        units.len() - 1
    }

    pub(super) fn end_node(&mut self, source_len: usize, layout: usize) {
        self.map
            .units
            .push(Unit::new(UnitKind::Identity, source_len, layout));
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    pub(super) fn shift(&mut self, first: usize, delta: usize) {
        for unit in &mut self.map.units[first..] {
            unit.layout += delta as u32;
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "an offset into the text fits in the same type as before"
    )]
    pub(super) fn move_layout_offsets(&mut self, moved: impl Fn(usize) -> usize) {
        for unit in &mut self.map.units {
            unit.layout = moved(unit.layout()) as u32;
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    pub(super) fn finish(mut self) -> TextOffsetMap {
        let map = &mut self.map;
        map.nodes.shrink_to_fit();
        map.units.shrink_to_fit();
        map.by_id = (0..map.nodes.len() as u32).collect();
        map.by_id
            .sort_unstable_by_key(|&index| map.nodes[index as usize].0);
        self.map
    }
}
