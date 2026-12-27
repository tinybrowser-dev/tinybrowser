# Rendering engine architecture

Design of the in-tree engine that replaced the Blitz fork ([#859](https://github.com/tinybrowser-dev/tinybrowser/issues/859)), built for tinybrowser's constraints: low memory per tab, fast snapshot/rehydration, headless-first demand-driven execution, `wasm32-wasip2` + native targets, `unsafe_code = "deny"`, and transport-free cores.

## Crate boundaries

Every dependency arrow is one-way:

```text
crates/dom      NodeStore (SlotMap + intrusive links), DomString, ElementRareData,
                Shadow/Slots, Forms, Ranges, Mutation Journal, html5ever/xml5ever
                (zero dependencies on stylo, taffy, parley, anyrender, or net)
                     │
                     ▼  borrows &NodeStore
crates/style    StyleTable (NodeMap<StyleSlot>), StyleNode<'a> view and Stylo's
                element traits, presentational hints, fonts, media queries,
                user-agent stylesheet
                     │
                     ▼  borrows (&NodeStore, &StyleTable)
crates/layout   BaseDocument / WebDocument, style traversal, LayoutTable
                (NodeMap<BoxSlot>), Taffy + Parley glue, immutable FragmentTree,
                hit-testing, CSSOM, CSSOM-View geometry, scrolling, HTML/XML
                parser sinks, typed ResourceRequest queue
                     │
                     ▼  reads &FragmentTree (immutable)
crates/paint    FragmentTree -> anyrender::PaintScene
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

2. **`LayoutTable` -> immutable `FragmentTree` (Blink LayoutNG / Servo Layout 2020)**
   - `LayoutTable` is long-lived and updated incrementally from the flat DOM and computed styles. It holds one `BoxSlot` per node that has a box: formatting-context structure, anonymous blocks, Taffy's layout data, and Parley inline layouts.
   - `FragmentTree` is the output that paint and hit-testing read: border-box geometry, overflow, transforms, and hoisted children. Layout and scrolling drop it, and the next read builds it. A page that is never painted or hit-tested never builds one.
   - Each box caches its layout results by constraint (`taffy::Cache`), like Blink's per-box layout cache. There is no second cache keyed by `(node, constraints)` for formatting-context roots: invalidating a node had to scan every entry, so 4,000 nested flex rows took 2.7 s to lay out instead of 0.16 s.
   - Snapshots serialize DOM, scroll offsets, and form state only; style, layout, and fragments rebuild on demand.

3. **Shared `NodeStore` per `EngineGroup` with mark-and-sweep reclamation**
   - All mutually reachable documents in a browsing-context group share one `NodeStore`. Adopting a node updates `owner_document` in place; its `NodeId` and JS wrapper stay unchanged. The store keeps a node list per document, so walking or dropping one document costs only that document's nodes.
   - Active rendering state (`StyleTable`, `LayoutTable`, `FragmentTree`) is dropped immediately when a document leaves its browsing context (for example, a removed `<iframe>`), even while JS still holds nodes from it.
   - Node reclamation hooks into the existing `NodeWrappers` QuickJS GC ring: live roots are active documents, wrapped `NodeId`s, live `Range` endpoints, and their `owner_document` links. A mark-and-sweep over `NodeStore` runs on document detach or after JS GC releases wrappers.

4. **Pointer-sized Stylo handles (`StyleNode<'a>`) with scoped `StyleView`**
   - Stylo's `StyleSharingCache` asserts `size_of::<TElement>() == size_of::<usize>()`, so `StyleNode<'a>` stays a pointer-sized `Copy` handle (`&'a Node`, 8B on 64-bit / 4B on `wasm32`) while tree and `SharedRwLock` access come from a stack-scoped `StyleView::enter` / `StyleView::enter_parallel` guard instead of storing `tree: *mut NodeTree` and `guard: Option<SharedRwLock>` on every node.
   - `StyloData` wraps `ElementDataWrapper` directly and lives in `StyleTable`, allowing safe sequential or parallel traversal without `UnsafeCell` accessors.
   - `OpaqueNode`/`OpaqueElement` stores `NodeId` directly on 64-bit targets (allowing `@scope` rehydration) and a monotonic 32-bit token map on `wasm32`.

5. **Native `DomString` and transport-free resource loading**
   - Text nodes and attributes store `DomString` (`Empty | Utf8 | Utf16`) directly, removing the `exact_text` and `exact_attrs` side tables.
   - `dom`, `style`, and `layout` never perform I/O or invoke network callbacks. They emit typed resource requests and ingest decoded resources. `resolve_until_settled` runs one pass for a batch of mutations. It runs again while a pass leaves new changes behind, such as an image that was already in the cache, up to 8 times.

## Non-goals (deliberately omitted from Chrome/Firefox)

- No GPU compositor layer tree or compositor-thread scrolling (CPU `tiny-skia` + `wasm32`).
- No custom DOM garbage collector (QuickJS + `NodeWrappers` + `NodeStore` mark-sweep).
- No mandatory parallel layout pools (sequential default for `wasm32` and small pages; Stylo view stays `Send + Sync` so parallel style remains opt-in).

## Measuring a change

Compare release builds on a small page, a page with thousands of nodes, and a page with frames: binary size, renderer RSS, and time or instruction count for load, relayout, and restyle. WPT does not catch a slower engine, because its pages are small. Repeat the large page at two sizes, so quadratic work shows.
