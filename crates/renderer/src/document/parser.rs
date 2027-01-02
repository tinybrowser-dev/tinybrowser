use std::cell::RefCell;
use std::rc::{Rc, Weak};

use crate::dom::tree::NodeId;
use crate::html_parse::{DocumentHandle, HtmlParser, ParseChunk, ParserClient};
use crate::js::Script;
use crate::js::ScriptElementSource;
use crate::js::world::World;
use crate::js::{custom_elements, host};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Drive {
    Blocked,
    Idle,
    Finished,
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — the parser created the document element, so document_start scripts run before it prepares a page script.
    DocumentElement,
    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    Script,
}

// https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ParserStops {
    pub(crate) document_element: bool,
    pub(crate) script: bool,
}

// https://tc39.es/ecma262/#execution-context-stack — whether a script called the parser, as `document.write` does, or the event loop did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CallingScript {
    #[default]
    Running,
    None,
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WriteError {
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-write
    InvalidState,
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    CrossOrigin,
    Overflow,
}

struct ParserGuard<'a> {
    world: &'a Rc<RefCell<World>>,
    document: u32,
    parser: Option<HtmlParser>,
}

impl Drop for ParserGuard<'_> {
    fn drop(&mut self) {
        if let Some(parser) = self.parser.take() {
            let world_ref = self.world.borrow();
            let mut doc = world_ref.doc_mut();
            doc.state
                .html_parsers
                .entry(self.document)
                .or_insert(parser);
        }
    }
}

struct WorldParserClient(Weak<RefCell<World>>);

impl ParserClient for WorldParserClient {
    // https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token
    fn construct_custom_element(
        &self,
        document: NodeId,
        name: &markup5ever::QualName,
        attributes: &[layout::Attribute],
        registry: layout::CustomElementRegistry,
    ) -> Option<NodeId> {
        let context = self.0.upgrade()?.borrow().realm_context.clone()?;
        context.with(|ctx| {
            custom_elements::construct_for_token(&ctx, document, name, attributes, registry)
                .unwrap_or_else(|error| {
                    host::report_callback_error(&ctx, &error);
                    None
                })
        })
    }

    // https://dom.spec.whatwg.org/#concept-node-adopt
    fn finish_adoption(&self, old_document: u32, adopted: &[NodeId]) {
        let Some(world) = self.0.upgrade() else {
            return;
        };
        let registry = world.borrow().registry();
        let source = registry.borrow().document_world(old_document);
        if let Some(source) = source {
            crate::js::finish_adoption(&source, adopted);
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
    fn process_inserted(&self, document: u32, inserted: Vec<NodeId>) {
        if let Some(world) = self.0.upgrade() {
            process_inserted_by_owner(&world, document, inserted);
        }
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
pub(crate) fn start(world: &Rc<RefCell<World>>, document: u32) {
    let store = Rc::clone(&world.borrow().runtime.documents);
    // https://html.spec.whatwg.org/multipage/scripting.html#the-noscript-element
    let scripting_enabled = world.borrow().scripting_enabled_in(document);
    let client = Rc::new(WorldParserClient(Rc::downgrade(world)));
    let handle = DocumentHandle::new(store, document, client);
    let parser = HtmlParser::new(handle, scripting_enabled);
    world
        .borrow()
        .doc_mut()
        .state
        .html_parsers
        .insert(document, parser);
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#script-created-parser
fn start_script_created(world: &Rc<RefCell<World>>, document: u32) {
    let store = Rc::clone(&world.borrow().runtime.documents);
    // https://html.spec.whatwg.org/multipage/scripting.html#the-noscript-element
    let scripting_enabled = world.borrow().scripting_enabled_in(document);
    let client = Rc::new(WorldParserClient(Rc::downgrade(world)));
    let handle = DocumentHandle::new(store, document, client);
    let parser = HtmlParser::script_created(handle, scripting_enabled);
    world
        .borrow()
        .doc_mut()
        .state
        .html_parsers
        .insert(document, parser);
}

#[must_use]
pub(crate) fn has_parser(world: &Rc<RefCell<World>>, document: u32) -> bool {
    world
        .borrow()
        .doc()
        .state
        .html_parsers
        .contains_key(&document)
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#script-created-parser
#[must_use]
pub(crate) fn network_open(world: &Rc<RefCell<World>>, document: u32) -> bool {
    world
        .borrow()
        .doc()
        .state
        .html_parsers
        .get(&document)
        .is_some_and(|parser| !parser.is_script_created())
}

// https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
pub(crate) fn push_network(world: &Rc<RefCell<World>>, document: u32, text: &str) {
    let world_ref = world.borrow();
    let doc = world_ref.doc();
    if let Some(parser) = doc.state.html_parsers.get(&document) {
        parser.push_network(text);
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
pub(crate) fn scan_preloads(
    world: &Rc<RefCell<World>>,
    document: u32,
    position: layout::preload_scanner::ParserPosition,
) -> Option<layout::preload_scanner::PreloadScan> {
    let world = world.borrow();
    let doc = world.doc();
    let parser = doc.state.html_parsers.get(&document)?;
    Some(parser.scan_preloads(position))
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
pub(crate) fn write(
    world: &Rc<RefCell<World>>,
    entry: &Rc<RefCell<World>>,
    document: u32,
    text: &str,
) -> Result<(), WriteError> {
    let (has_parser, mut blocked) = {
        let world_ref = world.borrow();
        let doc = world_ref.doc();
        if doc.state.throw_on_dynamic_markup_insertion > 0 {
            return Err(WriteError::InvalidState);
        }
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#active-parser-was-aborted
        if doc.state.active_parser_aborted {
            return Ok(());
        }
        (
            doc.state.html_parsers.contains_key(&document),
            doc.state.pending_blocking_script.is_some(),
        )
    };
    if !has_parser {
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps — the insertion point is undefined, so the open steps run (unless unload or destructive-write suppression).
        let suppressed = {
            let world_ref = world.borrow();
            let doc = world_ref.doc();
            doc.state.ignore_opens_during_unload > 0
                || doc.state.ignore_destructive_writes.contains_key(&document)
        };
        if suppressed {
            return Ok(());
        }
        open(world, entry, document)?;
        blocked = false;
    }
    let accepted = {
        let world_ref = world.borrow();
        let doc = world_ref.doc();
        doc.state
            .html_parsers
            .get(&document)
            .is_some_and(|parser| parser.push_script(text))
    };
    if !accepted {
        return Err(WriteError::Overflow);
    }
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps — process the string now unless a parsing-blocking script is loading.
    if !blocked {
        drive_script(world, document);
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
pub(crate) fn open(
    world: &Rc<RefCell<World>>,
    entry: &Rc<RefCell<World>>,
    document: u32,
) -> Result<(), WriteError> {
    {
        let world_ref = world.borrow();
        let entry_ref = entry.borrow();
        let doc = world_ref.doc();
        if doc.state.throw_on_dynamic_markup_insertion > 0 {
            return Err(WriteError::InvalidState);
        }
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
        if doc.origin != entry_ref.doc().origin {
            return Err(WriteError::CrossOrigin);
        }
        let has_parser = doc.state.html_parsers.contains_key(&document);
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
        if has_parser && doc.state.script_nesting_level > 0 {
            return Ok(());
        }
        if doc.state.ignore_opens_during_unload > 0 || doc.state.active_parser_aborted {
            return Ok(());
        }
    }
    {
        let world_ref = world.borrow();
        let mut doc = world_ref.doc_mut();
        doc.state.html_parsers.remove(&document);
        doc.state.parser_end_pending.remove(&document);
        doc.state.active_parser_aborted = false;
        if doc.document == Some(document) {
            // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
            if doc.state.iframe_load == crate::js::world::IframeLoadState::InProgress {
                doc.state.iframe_load = crate::js::world::IframeLoadState::Muted;
            }
            doc.state.pending_parser_script = None;
            doc.state.pending_blocking_script = None;
            doc.state.deferred_parser_scripts.clear();
            doc.state.in_order_scripts.clear();
            doc.state.classic_script_results.clear();
            doc.state.current_script = None;
            doc.base_url = None;
            doc.parser_active = true;
            doc.stream_closed = false;
            doc.import_map.clear();
        }
    }
    if world.borrow().main_document_id() == Some(document) {
        world.borrow().clear_outbox_for_open();
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
        world
            .borrow_mut()
            .set_main_ready_state(crate::ReadyState::Loading);
        update_url_for_open(world, entry);
    }
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    world.borrow().clear_document_event_targets(document);
    world.borrow().queue_document_opened(document);
    clear_children(world, document);
    start_script_created(world, document);
    Ok(())
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
fn update_url_for_open(world: &Rc<RefCell<World>>, entry: &Rc<RefCell<World>>) {
    let world_ref = world.borrow();
    if !world_ref.has_browsing_context() {
        return;
    }
    let mut url = entry.borrow().doc().document_url.clone();
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    if !Rc::ptr_eq(world, entry) {
        url.set_fragment(None);
    }
    if !world_ref.url_matches_origin(&url) {
        return;
    }
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    let handling = crate::protocol::HistoryHandling::Replace;
    let state = {
        let mut doc = world_ref.doc_mut();
        doc.document_url = url.clone();
        let state = doc.history.state.clone();
        doc.history.apply(state.clone(), handling);
        state
    };
    world_ref.sync_base_url();
    world_ref
        .outbox
        .borrow_mut()
        .push_back(crate::js::world::RealmRequest::HistoryPush {
            url: url.into(),
            state,
            handling,
        });
}

// https://html.spec.whatwg.org/multipage/parsing.html#the-end
fn clear_children(world: &Rc<RefCell<World>>, document: u32) {
    let store = Rc::clone(&world.borrow().runtime.documents);
    let mut store = store.borrow_mut();
    let Some(mut parsed) = store.parsed_mut(document) else {
        return;
    };
    crate::dom::insertion::clear_reopened_document(&mut parsed);
    // https://html.spec.whatwg.org/multipage/parsing.html#the-initial-insertion-mode
    parsed.quirks_mode = markup5ever::interface::QuirksMode::NoQuirks;
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#closing-the-input-stream
pub(crate) fn close(world: &Rc<RefCell<World>>, document: u32) -> Result<Drive, WriteError> {
    {
        let world_ref = world.borrow();
        let mut doc = world_ref.doc_mut();
        if doc.state.throw_on_dynamic_markup_insertion > 0 {
            return Err(WriteError::InvalidState);
        }
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#closing-the-input-stream — only a script-created parser is closed; a network parser ends with its stream.
        if !doc
            .state
            .html_parsers
            .get(&document)
            .is_some_and(HtmlParser::is_script_created)
        {
            return Ok(Drive::Finished);
        }
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#closing-the-input-stream — insert the explicit EOF, but wait for a pending parsing-blocking script.
        if doc.state.pending_blocking_script.is_some() {
            // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream — the script's completion must find the stream already closed so the resumed parser can finish the document.
            if let Some(parser) = doc.state.html_parsers.get_mut(&document) {
                parser.close_network();
            }
            return Ok(Drive::Blocked);
        }
    }
    Ok(close_input(
        world,
        document,
        ParserStops::default(),
        CallingScript::Running,
    ))
}

// https://html.spec.whatwg.org/multipage/parsing.html#the-end
pub(crate) fn close_input(
    world: &Rc<RefCell<World>>,
    document: u32,
    stops: ParserStops,
    calling_script: CallingScript,
) -> Drive {
    {
        let world_ref = world.borrow();
        let mut doc = world_ref.doc_mut();
        let Some(parser) = doc.state.html_parsers.get_mut(&document) else {
            return Drive::Finished;
        };
        parser.close_network();
    }
    drive(world, document, stops, calling_script)
}

// https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
pub(crate) fn drive(
    world: &Rc<RefCell<World>>,
    document: u32,
    stops: ParserStops,
    calling_script: CallingScript,
) -> Drive {
    with_calling_script(world, calling_script, || {
        drive_input(world, document, Feed::All, stops)
    })
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
pub(crate) fn drive_script(world: &Rc<RefCell<World>>, document: u32) -> Drive {
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — document_start scripts have already run for any document a page script can call `document.write` on.
    with_calling_script(world, CallingScript::Running, || {
        drive_input(world, document, Feed::ScriptOnly, ParserStops::default())
    })
}

fn with_calling_script(
    world: &Rc<RefCell<World>>,
    calling_script: CallingScript,
    operation: impl FnOnce() -> Drive,
) -> Drive {
    let outer = std::mem::replace(
        &mut world.borrow().doc_mut().state.parser_calling_script,
        calling_script,
    );
    let outcome = operation();
    world.borrow().doc_mut().state.parser_calling_script = outer;
    outcome
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Feed {
    All,
    ScriptOnly,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputSource {
    Script,
    Network { closed: bool },
}

fn drive_input(world: &Rc<RefCell<World>>, document: u32, feed: Feed, stops: ParserStops) -> Drive {
    loop {
        // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes — handlers, base, meta and option selectedness must exist before a parser-inserted script runs.
        drain_inserted(world, document);
        if stops.script && awaits_script(world, document) {
            return Drive::Script;
        }
        if let Some((pending, started)) = take_pending_parser_script(world, document) {
            deliver_parser_mutations(world, document);
            if !prepare_at_insertion_point(world, document, pending, started) {
                return Drive::Blocked;
            }
            continue;
        }
        if world.borrow().doc().state.pending_blocking_script.is_some() {
            return Drive::Blocked;
        }
        let (chunk, source) = {
            let Some(parser) = world
                .borrow()
                .doc_mut()
                .state
                .html_parsers
                .remove(&document)
            else {
                return Drive::Idle;
            };
            let guard = ParserGuard {
                world,
                document,
                parser: Some(parser),
            };
            let parser = guard.parser.as_ref().expect("parser present");
            if !has_nodes(&world.borrow(), parser) {
                drop(guard);
                finish(world, document);
                return Drive::Finished;
            }
            if parser.script_pending() {
                (parser.feed_script(), InputSource::Script)
            } else if feed == Feed::ScriptOnly {
                return Drive::Idle;
            } else {
                let closed = parser.network_closed();
                (parser.feed_network(), InputSource::Network { closed })
            }
        };
        // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
        drain_inserted(world, document);
        match chunk {
            ParseChunk::DocumentElement => {
                // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — document_start runs as soon as the tree builder inserted the document element, before the parser reads a page script.
                if stops.document_element {
                    return Drive::DocumentElement;
                }
            }
            ParseChunk::Script(node) => {
                if stops != ParserStops::default() {
                    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream — the page script waits one drive so document_start scripts run before it.
                    world.borrow().doc_mut().state.pending_parser_script =
                        Some((document, node, false));
                    if stops.document_element {
                        return Drive::DocumentElement;
                    }
                    continue;
                }
                deliver_parser_mutations(world, document);
                if !prepare_at_insertion_point(world, document, node, false) {
                    return Drive::Blocked;
                }
            }
            // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream — the network input follows what the scripts wrote.
            ParseChunk::Idle => match source {
                InputSource::Script => {}
                InputSource::Network { closed: false } => return Drive::Idle,
                InputSource::Network { closed: true } => {
                    finish(world, document);
                    return Drive::Finished;
                }
            },
        }
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#scriptEndTag — when no script is running, a microtask checkpoint comes before the script is prepared, so observers see what the parser inserted.
fn deliver_parser_mutations(world: &Rc<RefCell<World>>, document: u32) {
    let context = {
        let world_ref = world.borrow();
        let recorded = world_ref
            .document_by_id(document)
            .is_some_and(|parsed| !parsed.document.side.journal.is_empty())
            || world_ref.runtime.documents.borrow().has_slot_signals();
        if !recorded || world_ref.doc().state.script_nesting_level > 0 {
            return;
        }
        world_ref.realm_context.clone()
    };
    if let Some(context) = context {
        context.with(|ctx| crate::js::deliver_parser_mutations(&ctx));
    }
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
fn awaits_script(world: &Rc<RefCell<World>>, document: u32) -> bool {
    let world = world.borrow();
    !world.scripting_disabled()
        && world
            .doc()
            .state
            .pending_parser_script
            .is_some_and(|(pending, _, _)| pending == document)
}

fn take_pending_parser_script(world: &Rc<RefCell<World>>, document: u32) -> Option<(NodeId, bool)> {
    let world_ref = world.borrow();
    let mut doc = world_ref.doc_mut();
    match doc.state.pending_parser_script {
        Some((pending_document, node, started)) if pending_document == document => {
            doc.state.pending_parser_script = None;
            Some((node, started))
        }
        _ => None,
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#fetch-an-inline-module-script-graph
fn inline_module_blocked(world: &Rc<RefCell<World>>, node: NodeId, source: &str) -> bool {
    let world_ref = world.borrow();
    let doc = world_ref.doc();
    let slot = doc.state.nonce_slots.get(&node).map(String::as_str);
    let (nonce, nonceable) = world_ref.document(node).map_or_else(
        || (String::new(), false),
        |parsed| crate::csp::element_nonce(parsed.base(), node, slot),
    );
    net::csp::blocks(&doc.policy.csp.check_inline(
        &doc.document_url,
        &net::csp::InlineScript {
            source,
            nonce: &nonce,
            nonceable,
            parser_inserted: true,
            kind: net::csp::InlineKind::Script,
        },
    ))
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
fn prepare_inline_classic_script(
    world: &Rc<RefCell<World>>,
    document: u32,
    node: NodeId,
    already_started_by_parser: bool,
) -> bool {
    let nesting_level = world.borrow().doc().state.script_nesting_level;
    if nesting_level <= 1 && super::script_blocking_stylesheet_pending(world) {
        let world_ref = world.borrow();
        if let Some(mut parsed) = world_ref.document_mut(node) {
            parsed.document.mark_script_started(node);
        }
        world_ref.doc_mut().state.pending_parser_script = Some((document, node, true));
        return false;
    }
    let realm_context = match World::realm(world) {
        Ok(Some(realm_context)) => realm_context,
        Ok(None) => return true,
        Err(error) => {
            logging::error!(target: "renderer::realm", "could not build the realm of a parsed script: {error}");
            return true;
        }
    };
    // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-classic-script
    realm_context.with(|ctx| {
        if already_started_by_parser {
            let _ = crate::js::prepare_parked_classic_script(&ctx, node);
        } else {
            let _ = crate::js::prepare_classic_script(&ctx, node);
        }
    });
    true
}

// https://html.spec.whatwg.org/multipage/parsing.html#scriptEndTag — the script writes ahead of the input an outer script left unread.
pub(super) fn begin_insertion_point(world: &Rc<RefCell<World>>, document: u32) {
    if let Some(parser) = world.borrow().doc().state.html_parsers.get(&document) {
        parser.begin_insertion_point();
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#scriptEndTag
pub(super) fn end_insertion_point(world: &Rc<RefCell<World>>, document: u32) {
    if let Some(parser) = world.borrow().doc().state.html_parsers.get(&document) {
        parser.end_insertion_point();
    }
}

fn prepare_at_insertion_point(
    world: &Rc<RefCell<World>>,
    document: u32,
    node: NodeId,
    already_started_by_parser: bool,
) -> bool {
    begin_insertion_point(world, document);
    let parser_continues = prepare(world, document, node, already_started_by_parser);
    end_insertion_point(world, document);
    parser_continues
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
fn prepare(
    world: &Rc<RefCell<World>>,
    document: u32,
    node: NodeId,
    already_started_by_parser: bool,
) -> bool {
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#the-document-object — inert documents never run scripts.
    if world.borrow().main_document_id() != Some(document) {
        return true;
    }
    let (kind, module_fallback) = {
        let world_ref = world.borrow();
        if world_ref.scripting_disabled() {
            return true;
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element — "If el is not connected, then return."
        let connected = world_ref
            .document(node)
            .is_some_and(|parsed| crate::dom::tree::is_connected(parsed.base(), node));
        if !connected {
            return true;
        }
        let script = crate::js::script_at(&world_ref, node);
        let module_fallback = crate::js::is_module_fallback(&world_ref, node, script.as_ref());
        (script, module_fallback)
    };
    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element — "If parser document is non-null, and parser document is not equal to el's preparation-time document, then return."
    {
        let world_ref = world.borrow();
        if world_ref.owner_document(node) != Some(document) {
            if let Some(mut parsed) = world_ref.document_mut(node) {
                parsed.document.mark_script_started(node);
            }
            if let Some(owner) = world_ref.owner_world(node) {
                owner.borrow().clear_parser_inserted(node);
            }
            return true;
        }
    }
    // https://html.spec.whatwg.org/multipage/scripting.html#parser-inserted
    world.borrow_mut().mark_parser_inserted(node);
    let Some(script) = kind else {
        return true;
    };
    if module_fallback {
        if let Some(mut parsed) = world.borrow().document_mut(node) {
            parsed.document.mark_script_started(node);
        }
        return true;
    }
    match script {
        Script::Classic(ScriptElementSource::Inline { .. }) => {
            prepare_inline_classic_script(world, document, node, already_started_by_parser)
        }
        script @ Script::Classic(ScriptElementSource::Src(..)) => {
            prepare_external_classic_script(world, node, script)
        }
        // https://html.spec.whatwg.org/multipage/webappapis.html#parse-an-import-map-string
        Script::ImportMap(ScriptElementSource::Inline { source, .. }) => {
            prepare_import_map(world, node, &source);
            true
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#set-of-scripts-that-will-execute-as-soon-as-possible
        script @ Script::Module(_)
            if crate::js::parser_script_mode(&world.borrow(), node)
                == crate::js::ParserScriptMode::AsSoonAsPossible =>
        {
            world.borrow_mut().queue_prepared_script(
                node,
                crate::js::world::ScriptRunMode::WhenReady,
                script,
            );
            true
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
        Script::Module(ScriptElementSource::Inline { source, line }) => {
            prepare_inline_module(world, node, &source, line);
            true
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element — the fetch starts now, and only the execution waits for the parser
        script @ Script::Module(ScriptElementSource::Src(..)) => {
            world
                .borrow()
                .doc_mut()
                .state
                .deferred_parser_scripts
                .push_back(node);
            world.borrow_mut().queue_prepared_script(
                node,
                crate::js::world::ScriptRunMode::WhenDocumentFinishedParsing,
                script,
            );
            true
        }
        Script::ImportMap(_) => {
            world
                .borrow()
                .doc_mut()
                .state
                .deferred_parser_scripts
                .push_back(node);
            true
        }
    }
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
fn prepare_external_classic_script(
    world: &Rc<RefCell<World>>,
    node: NodeId,
    script: Script,
) -> bool {
    let mode = crate::js::parser_script_mode(&world.borrow(), node);
    match mode {
        // https://html.spec.whatwg.org/multipage/scripting.html#pending-parsing-blocking-script
        crate::js::ParserScriptMode::Blocking => {
            world.borrow().doc_mut().state.pending_blocking_script = Some(node);
            world.borrow_mut().queue_prepared_script(
                node,
                crate::js::world::ScriptRunMode::WhenReady,
                script,
            );
            false
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
        crate::js::ParserScriptMode::Deferred => {
            {
                let world_ref = world.borrow();
                let mut doc = world_ref.doc_mut();
                doc.state.deferred_parser_scripts.push_back(node);
                doc.state
                    .classic_script_results
                    .insert(node, crate::js::world::ClassicScriptResult::Pending);
            }
            world.borrow_mut().queue_prepared_script(
                node,
                crate::js::world::ScriptRunMode::WhenDocumentFinishedParsing,
                script,
            );
            true
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#set-of-scripts-that-will-execute-as-soon-as-possible
        crate::js::ParserScriptMode::AsSoonAsPossible => {
            world.borrow_mut().queue_prepared_script(
                node,
                crate::js::world::ScriptRunMode::WhenReady,
                script,
            );
            true
        }
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#parse-an-import-map-string
fn prepare_import_map(world: &Rc<RefCell<World>>, node: NodeId, source: &str) {
    let (violations, base) = {
        let world_ref = world.borrow();
        let doc = world_ref.doc();
        let slot = doc.state.nonce_slots.get(&node).map(String::as_str);
        let (nonce, nonceable) = world_ref.document(node).map_or_else(
            || (String::new(), false),
            |parsed| crate::csp::element_nonce(parsed.base(), node, slot),
        );
        let mut violations = doc.policy.csp.check_inline(
            &doc.document_url,
            &net::csp::InlineScript {
                source,
                nonce: &nonce,
                nonceable,
                parser_inserted: true,
                kind: net::csp::InlineKind::Script,
            },
        );
        for violation in &mut violations {
            violation.element = Some(node.as_u64());
        }
        let base = doc
            .base_url
            .clone()
            .unwrap_or_else(|| doc.document_url.clone());
        (violations, base)
    };
    if !violations.is_empty() {
        world
            .borrow_mut()
            .queue_csp_violations(Some(node), violations.clone());
    }
    if !net::csp::blocks(&violations)
        && let Ok(map) = crate::js::modules::ImportMap::parse(source, &base)
    {
        world.borrow().doc_mut().import_map.merge(map);
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#fetch-an-inline-module-script-graph
fn prepare_inline_module(world: &Rc<RefCell<World>>, node: NodeId, source: &str, line: u32) {
    if !inline_module_blocked(world, node, source)
        && let Some((name, base_url)) = {
            let world_ref = world.borrow();
            let name = url::Url::parse(&format!(
                "{}#inline-module-{node:?}",
                world_ref.doc().document_url
            ))
            .ok();
            name.map(|name| (name, world_ref.main_base_url()))
        }
    {
        crate::js::modules::prefetch_inline_module(world, node, &name, source, &base_url, line);
    }
    world
        .borrow()
        .doc_mut()
        .state
        .deferred_parser_scripts
        .push_back(node);
}

// https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
pub(crate) fn drain_inserted(world: &Rc<RefCell<World>>, document: u32) {
    let nodes = {
        let world_ref = world.borrow();
        let mut doc = world_ref.doc_mut();
        doc.state
            .html_parsers
            .get_mut(&document)
            .map_or_default(|parser| parser.take_inserted_nodes())
    };
    process_inserted_by_owner(world, document, nodes);
}

// https://dom.spec.whatwg.org/#concept-node-document — a node that the parser put under an adopted element is handled by the window of its own document.
fn process_inserted_by_owner(world: &Rc<RefCell<World>>, document: u32, nodes: Vec<NodeId>) {
    if nodes.is_empty() {
        return;
    }
    let (own, moved): (Vec<NodeId>, Vec<NodeId>) = {
        let world_ref = world.borrow();
        nodes
            .into_iter()
            .partition(|node| world_ref.owner_document(*node) == Some(document))
    };
    mark_parser_inserted_nodes(world, &own);
    process_inserted(world, own);
    for node in moved {
        let owner = world.borrow().owner_world(node);
        if let Some(owner) = owner {
            process_inserted(&owner, vec![node]);
        }
    }
}

enum InsertedKind {
    Other,
    Input,
    Base,
    Meta,
    Iframe,
}

struct InsertedNode {
    id: NodeId,
    handler: bool,
    kind: InsertedKind,
}

// https://html.spec.whatwg.org/multipage/parsing.html#parser-inserted
fn parser_blocking(base: layout::DocRef<'_>, node: NodeId) -> bool {
    // https://html.spec.whatwg.org/multipage/semantics.html#contributes-a-script-blocking-style-sheet
    if !crate::dom::tree::is_connected(base, node) {
        return false;
    }
    // https://html.spec.whatwg.org/multipage/semantics.html#the-style-element
    // https://html.spec.whatwg.org/multipage/semantics.html#the-link-element
    crate::dom::tree::is_html_element(base, node, "style")
        || (crate::dom::tree::is_html_element(base, node, "link")
            && crate::dom::tree::attr(base, node, "rel").is_some_and(|rels| {
                rels.split_ascii_whitespace()
                    .any(|rel| rel.eq_ignore_ascii_case("stylesheet"))
            }))
}

// https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
fn collect_inserted(world: &Rc<RefCell<World>>, nodes: Vec<NodeId>) -> Vec<InsertedNode> {
    let world_ref = world.borrow();
    let store = world_ref.store();
    let mut inserted = Vec::new();
    for node in nodes {
        let Some(parsed) = store.parsed_of(node) else {
            continue;
        };
        let base = parsed.base();
        let Some(tree) = base.get_node(node) else {
            continue;
        };
        let Some(element) = tree.data.downcast_element() else {
            continue;
        };
        let id = node;
        let handler = element.attrs.iter().any(|attribute| {
            attribute.name.ns == markup5ever::ns!()
                && crate::dom::tree::is_handler_attribute_name(attribute.name.local.as_ref())
        });
        let kind = if !crate::dom::tree::is_connected(base, node) {
            InsertedKind::Other
        } else if crate::dom::tree::is_html_element(base, node, "input") {
            InsertedKind::Input
        } else if crate::dom::tree::is_html_element(base, node, "base") {
            InsertedKind::Base
        } else if crate::dom::tree::is_html_element(base, node, "meta") {
            InsertedKind::Meta
        } else if crate::dom::tree::is_child_navigable_container(base, node) {
            InsertedKind::Iframe
        } else {
            InsertedKind::Other
        };
        inserted.push(InsertedNode { id, handler, kind });
    }
    inserted
}

// https://html.spec.whatwg.org/multipage/semantics.html#the-link-element — a style sheet is implicitly potentially render-blocking only if the parser of its node document created it.
// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element — a script never runs if its parser document is not its node document.
fn mark_parser_inserted_nodes(world: &Rc<RefCell<World>>, nodes: &[NodeId]) {
    let blocking: Vec<NodeId> = {
        let world_ref = world.borrow();
        nodes
            .iter()
            .copied()
            .filter(|node| {
                world_ref
                    .document(*node)
                    .is_some_and(|parsed| parser_blocking(parsed.base(), *node))
            })
            .collect()
    };
    let mut world_ref = world.borrow_mut();
    for node in blocking {
        world_ref.mark_parser_inserted(node);
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
fn process_inserted(world: &Rc<RefCell<World>>, nodes: Vec<NodeId>) {
    if nodes.is_empty() {
        return;
    }
    let inserted = collect_inserted(world, nodes);
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes — an inserted body element sets its handlers also on a window that a script already gave some.
    let context = if inserted.iter().any(|node| node.handler)
        && !world.borrow().scripting_disabled()
    {
        World::realm(world).unwrap_or_else(|error| {
            logging::error!(target: "renderer::realm", "could not build the realm of a parsed handler: {error}");
            None
        })
    } else {
        world.borrow().realm_context.clone()
    };
    if let Some(context) = context {
        for node in inserted.iter().filter(|node| node.handler) {
            context.with(|ctx| {
                let _ = crate::js::install_parsed_handlers(
                    &ctx,
                    node.id,
                    crate::js::HandlerUpdate::Set,
                );
            });
        }
        context.with(|ctx| {
            if let Err(error) = custom_elements::react_to_parsed(&ctx) {
                host::report_callback_error(&ctx, &error);
            }
        });
    }
    // https://html.spec.whatwg.org/multipage/input.html#value-sanitization-algorithm
    let inputs: Vec<NodeId> = inserted
        .iter()
        .filter(|node| matches!(node.kind, InsertedKind::Input))
        .map(|node| node.id)
        .collect();
    if !inputs.is_empty() {
        let world_ref = world.borrow();
        for input in inputs {
            if let Some(mut parsed) = world_ref.document_mut(input) {
                crate::dom::input::sync_sanitized_value(&mut parsed.doc_mut(), input);
            }
        }
    }
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
    for node in inserted
        .iter()
        .filter(|node| matches!(node.kind, InsertedKind::Iframe))
    {
        world.borrow().doc_mut().parsed_frames.insert(node.id);
        crate::js::world::World::materialize_iframe(world, node.id);
    }
    // https://html.spec.whatwg.org/multipage/semantics.html#the-base-element
    // https://html.spec.whatwg.org/multipage/semantics.html#meta-referrer
    // https://w3c.github.io/webappsec-csp/#meta-element
    let mut world_ref = world.borrow_mut();
    for node in inserted {
        match node.kind {
            InsertedKind::Base => {
                world_ref.apply_base_element(node.id);
            }
            InsertedKind::Meta => {
                world_ref.apply_meta_referrer(node.id);
                world_ref.apply_meta_policy(node.id);
                if let Some(value) = world_ref.meta_refresh(node.id) {
                    world_ref.queue_declarative_refresh(value);
                }
            }
            InsertedKind::Iframe | InsertedKind::Other | InsertedKind::Input => {}
        }
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#abort-a-parser
pub(crate) fn abort(world: &Rc<RefCell<World>>, document: u32) {
    let world_ref = world.borrow();
    let mut doc = world_ref.doc_mut();
    doc.state.active_parser_aborted = true;
    doc.state.html_parsers.remove(&document);
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document — a script can move an open element into a document that is then destroyed with its nodes.
fn has_nodes(world: &World, parser: &HtmlParser) -> bool {
    let mut nodes = Vec::new();
    parser.collect_nodes(&mut nodes);
    let store = world.store();
    nodes.into_iter().all(|node| store.contains_node(node))
}

// https://html.spec.whatwg.org/multipage/parsing.html#the-end
fn finish(world: &Rc<RefCell<World>>, document: u32) {
    let inserted = {
        let world_ref = world.borrow();
        let mut doc = world_ref.doc_mut();
        let Some(parser) = doc.state.html_parsers.remove(&document) else {
            return;
        };
        if has_nodes(&world_ref, &parser) {
            parser.finish();
        }
        let inserted = parser.take_inserted_nodes();
        if doc.document == Some(document) {
            doc.state.parser_end_pending.insert(document);
            doc.stream_closed = true;
        }
        inserted
    };
    process_inserted_by_owner(world, document, inserted);
}
