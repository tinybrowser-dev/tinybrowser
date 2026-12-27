# Rendering engine architecture

Design for replacing the Blitz fork ([#859](https://github.com/tinybrowser-dev/tinybrowser/issues/859)) with an in-tree engine built for tinybrowser's constraints: low memory per tab, fast snapshot/rehydration, headless-first demand-driven execution, `wasm32-wasip2` + native targets, `unsafe_code = "deny"`, and transport-free cores.

## Crate boundaries

Every dependency arrow is one-way:

```text
crates/dom      NodeStore (SlotMap + intrusive links), DomString, ElementRareData,
                Shadow/Slots, Forms, Ranges, Mutation Journal, html5ever/xml5ever
                (zero dependencies on stylo, taffy, parley, anyrender, or net)
                     │
                     ▼  borrows &NodeStore
crates/style    DocumentStyleState, StyleTable (NodeMap<...>),
                StyleNode<'a> view, Stylo driver, animations, CSSOM,
                emits typed ResourceRequest (stylesheets, @font-face, style images)
                     │
                     ▼  borrows (&NodeStore, &StyleTable)
crates/layout   BoxTree (Block/Inline/Flex/Grid/Table/Replaced/Anonymous),
                Taffy + Parley glue, immutable FragmentTree + caching,
                hit-testing, CSSOM-View geometry, scroll clamping
                     │
                     ▼  reads &FragmentTree (immutable)
crates/paint    StackingTree / culled DisplayList -> anyrender::PaintScene
                (backgrounds, borders, shadows, filters, text, SVG, form controls)
                     │
                     ▼  driven by
crates/renderer EngineGroup (owns NodeStore, QuickJS, NodeWrappers),
                frame tree, event loop, resource loader (typed messages in/out)
```

## Core architectural decisions

1. **Separate filing cabinets via `dom::NodeMap<T>`**
   - `crates/dom` owns a single `SlotMap` of `Node` where `Node` holds only tree structure (`parent`, `first_child`, `last_child`, `prev_sibling`, `next_sibling`, `owner_document`), flags, and compact `NodeKind`.
   - Cold DOM fields (`shadow_root`, `template_contents`, `form_state`, `custom_element`, `element_internals`, `aria_refs`, `slots`) live in sparse secondary tables (`ElementRareData`), costing zero bytes on common elements.
   - `crates/style` and `crates/layout` attach their own `NodeMap<T>` tables keyed by the same `NodeId`. A `NodeMap` allocates pages of 32 slots only where a document has nodes. A flat `SecondaryMap` would span the whole shared store, so every new document would pay for the nodes of all the others. Inert documents (`DOMParser`, `<template>`, detached subtrees) allocate zero style or layout memory.

2. **Box Tree -> Immutable Fragment Tree (Blink LayoutNG / Servo Layout 2020)**
   - **Box Tree** (long-lived, incrementally updated from the flat DOM + computed styles) stores formatting-context structure and `Arc<ComputedValues>`, with no coordinates.
   - **Fragment Tree** (immutable layout output) stores border/padding/content geometry, overflow rects, `NodeId`, and Parley inline layouts. One inline DOM element naturally produces `0..N` fragments across wrapped lines.
   - Layout at formatting-context boundaries caches `(BoxId, ConstraintSpace) -> FragmentSubtree`, reusing clean subtrees without fragile in-place mutation invariants.
   - Snapshots serialize DOM, scroll offsets, and form state only; style, box, and fragment trees rebuild lazily on demand. Headless workloads that never query geometry or paint never allocate layout or paint structures.

3. **Shared `NodeStore` per `EngineGroup` with mark-and-sweep reclamation**
   - All mutually reachable documents in a browsing-context group share one `NodeStore`. Adopting a node updates `owner_document` in place; its `NodeId` and JS wrapper stay unchanged. The store keeps a node list per document, so walking or dropping one document costs only that document's nodes.
   - Active rendering state (`StyleDocument`, `BoxTree`, `FragmentTree`, `PaintState`) is dropped immediately when a document leaves its browsing context (for example, a removed `<iframe>`), even while JS still holds nodes from it.
   - Node reclamation hooks into the existing `NodeWrappers` QuickJS GC ring: live roots are active documents, wrapped `NodeId`s, live `Range` endpoints, and their `owner_document` links. A mark-and-sweep over `NodeStore` runs on document detach or after JS GC releases wrappers.

4. **Pointer-sized Stylo handles (`StyleNode<'a>`) with scoped `StyleView`**
   - Stylo's `StyleSharingCache` asserts `size_of::<TElement>() == size_of::<usize>()`, so `StyleNode<'a>` stays a pointer-sized `Copy` handle (`&'a Node`, 8B on 64-bit / 4B on `wasm32`) while tree and `SharedRwLock` access come from a stack-scoped `StyleView::enter` / `StyleView::enter_parallel` guard instead of storing `tree: *mut NodeTree` and `guard: Option<SharedRwLock>` on every node.
   - `StyloData` wraps `ElementDataWrapper` directly (moving into `StyleTable` in Step 5), allowing safe sequential or parallel traversal without `UnsafeCell` accessors.
   - `OpaqueNode`/`OpaqueElement` stores `NodeId` directly on 64-bit targets (allowing `@scope` rehydration) and a monotonic 32-bit token map on `wasm32`.

5. **Native `DomString` and transport-free resource loading**
   - Text nodes and attributes store `DomString` (`Empty | Utf8 | Utf16`) directly, removing the `exact_text` and `exact_attrs` side tables.
   - `dom`, `style`, and `layout` never perform I/O or invoke network callbacks. They emit typed resource requests and ingest decoded resources, replacing `resolve_until_settled`'s multi-pass loop.

## Non-goals (deliberately omitted from Chrome/Firefox)

- No GPU compositor layer tree or compositor-thread scrolling (CPU `tiny-skia` + `wasm32`).
- No custom DOM garbage collector (QuickJS + `NodeWrappers` + `NodeStore` mark-sweep).
- No mandatory parallel layout pools (sequential default for `wasm32` and small pages; Stylo view stays `Send + Sync` so parallel style remains opt-in).

## Migration steps

Tracked in [#859](https://github.com/tinybrowser-dev/tinybrowser/issues/859). Each step lands as its own PR with before/after measurements (release binary size, small/large page RSS, style/layout/paint times) and zero WPT regressions:

1. Move Blitz crates in, drop the submodule, delete unused code (events, iframes, custom widgets, scrollbars, accesskit, navigation, devtools), update licensing and docs.
2. Deduplicate focus/selection state and store `DomString` natively; remove replaced `SideTables`.
3. Shared `NodeStore` per `EngineGroup`, intrusive sibling links, safe `StyleNode<'a>` handle, and mark-and-sweep node reclamation.
4. Transport-free resource loading; remove `NetProvider` callbacks and `resolve_until_settled`.
5. Extract `StyleTable` out of `Node`, introduce `BoxTree` + immutable `FragmentTree`, and move `paint` and hit-testing onto `FragmentTree`.
