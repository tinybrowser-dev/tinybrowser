use std::time::{Duration, Instant};

use crate::dom::tree::NodeId;
use crate::protocol::FrameId;
use crate::{InputEvent, TabError};

use super::Engine;

pub(crate) enum FrameInput {
    Event {
        event: InputEvent,
        screen: Option<[f64; 2]>,
    },
    PointerOverContainer {
        id: String,
        pointer_type: Option<String>,
        point: [f64; 2],
        screen: [f64; 2],
    },
    PointerPosition {
        id: String,
        pointer_type: Option<String>,
        point: [f64; 2],
    },
    PointerLeave {
        id: String,
        pointer_type: Option<String>,
        screen: [f64; 2],
    },
    ScrollFrom {
        container: NodeId,
        delta: [f64; 2],
    },
}

// https://w3c.github.io/pointerevents/#implicit-pointer-capture — as in Chromium, the frame a button went down in keeps the pointer until every button is up
pub(crate) struct PointerRoute {
    root: FrameId,
    id: String,
    position: [f64; 2],
    path: Vec<FrameId>,
    pressed: Vec<u32>,
}

#[derive(Clone, Copy)]
struct FrameBox {
    origin: [f64; 2],
    scale: f64,
    size: [f64; 2],
}

impl FrameBox {
    fn to_local(self, point: [f64; 2]) -> [f64; 2] {
        [
            (point[0] - self.origin[0]) / self.scale,
            (point[1] - self.origin[1]) / self.scale,
        ]
    }

    fn contains_local(self, point: [f64; 2]) -> bool {
        (0.0..self.size[0]).contains(&point[0]) && (0.0..self.size[1]).contains(&point[1])
    }
}

impl Engine {
    // https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
    pub fn dispatch_input(
        &mut self,
        frame: FrameId,
        events: &[InputEvent],
        timeout: Option<Duration>,
    ) -> Result<(), TabError> {
        self.frame_mut(frame)?;
        let deadline = Deadline {
            started: Instant::now(),
            timeout,
        };
        for event in events {
            self.route_input(frame, event, deadline)?;
            self.reconcile_frames();
        }
        Ok(())
    }

    // https://w3c.github.io/uievents/#event-flow — an event goes to the hit element of the deepest navigable under the pointer, or to the focused one for keys
    fn route_input(
        &mut self,
        root: FrameId,
        event: &InputEvent,
        deadline: Deadline,
    ) -> Result<(), TabError> {
        match event {
            InputEvent::PointerMove {
                id,
                pointer_type,
                x,
                y,
                props,
            } => {
                let target =
                    self.point_at(root, id, pointer_type.as_deref(), [*x, *y], deadline)?;
                self.deliver(
                    target.frame,
                    InputEvent::PointerMove {
                        id: id.clone(),
                        pointer_type: pointer_type.clone(),
                        x: target.point[0],
                        y: target.point[1],
                        props: props.clone(),
                    },
                    Some([*x, *y]),
                    deadline,
                )
            }
            InputEvent::PointerDown {
                id,
                pointer_type,
                button,
                at,
                ..
            }
            | InputEvent::PointerUp {
                id,
                pointer_type,
                button,
                at,
                ..
            } => {
                let position = at.unwrap_or_else(|| self.pointer_position(root, id));
                let target =
                    self.point_at(root, id, pointer_type.as_deref(), position, deadline)?;
                let pressed = &mut self.pointer_route(root, id).pressed;
                pressed.retain(|held| held != button);
                if matches!(event, InputEvent::PointerDown { .. }) {
                    pressed.push(*button);
                }
                self.deliver(
                    target.frame,
                    at_point(event, target.point),
                    Some(position),
                    deadline,
                )
            }
            InputEvent::PointerCancel { id, pointer_type } => {
                let route = self.pointer_route(root, id);
                route.pressed.clear();
                let target = route.path.last().copied().unwrap_or(root);
                let target = if self.frames.contains_key(&target) {
                    target
                } else {
                    root
                };
                self.deliver(
                    target,
                    InputEvent::PointerCancel {
                        id: id.clone(),
                        pointer_type: pointer_type.clone(),
                    },
                    None,
                    deadline,
                )
            }
            InputEvent::WheelScroll {
                x,
                y,
                delta_x,
                delta_y,
            } => self.route_wheel(root, [*x, *y], [*delta_x, *delta_y], deadline),
            InputEvent::KeyDown { .. }
            | InputEvent::KeyUp { .. }
            | InputEvent::InsertText { .. } => {
                let target = self.focused_frame_from(root)?;
                self.deliver(target, event.clone(), None, deadline)
            }
            InputEvent::ClearClickChain => {
                for frame in self.frames_from(root) {
                    self.deliver(frame, InputEvent::ClearClickChain, None, deadline)?;
                }
                Ok(())
            }
            InputEvent::ReleaseAll => self.route_release_all(root, deadline),
        }
    }

    // https://w3c.github.io/webdriver/#release-actions
    fn route_release_all(&mut self, root: FrameId, deadline: Deadline) -> Result<(), TabError> {
        let focused = self.focused_frame_from(root)?;
        let others = self.frames_from(root);
        for frame in
            std::iter::once(focused).chain(others.into_iter().filter(|frame| *frame != focused))
        {
            self.deliver(frame, InputEvent::ReleaseAll, None, deadline)?;
        }
        self.pointer_routes.retain(|route| route.root != root);
        Ok(())
    }

    fn route_wheel(
        &mut self,
        root: FrameId,
        position: [f64; 2],
        delta: [f64; 2],
        deadline: Deadline,
    ) -> Result<(), TabError> {
        let path = self.frames_at(root, position);
        let mut target = *path.last().unwrap_or(&root);
        let point = self.local_point(&path, position);
        let mut unscrolled = self.send(
            target,
            &FrameInput::Event {
                event: InputEvent::WheelScroll {
                    x: point[0],
                    y: point[1],
                    delta_x: delta[0],
                    delta_y: delta[1],
                },
                screen: Some(position),
            },
            deadline,
        )?;
        // https://drafts.csswg.org/cssom-view/#scrolling-events — as in Chromium, a scroll the frame cannot take chains to its container's scroll ancestors
        for parent in path.iter().rev().skip(1) {
            if !unscrolled {
                break;
            }
            let Some(container) = self.runtime.shared.lock().tree.container(target) else {
                break;
            };
            unscrolled = self.send(
                *parent,
                &FrameInput::ScrollFrom { container, delta },
                deadline,
            )?;
            target = *parent;
        }
        Ok(())
    }

    fn point_at(
        &mut self,
        root: FrameId,
        id: &str,
        pointer_type: Option<&str>,
        position: [f64; 2],
        deadline: Deadline,
    ) -> Result<PointerTarget, TabError> {
        let route = self.pointer_route(root, id);
        route.position = position;
        let captured = !route.pressed.is_empty();
        let previous = route.path.clone();
        let path = if captured {
            previous
                .iter()
                .copied()
                .take_while(|frame| self.frames.contains_key(frame))
                .collect()
        } else {
            self.frames_at(root, position)
        };
        for frame in previous.iter().rev() {
            if !path.contains(frame) && self.frames.contains_key(frame) {
                self.send(
                    *frame,
                    &FrameInput::PointerLeave {
                        id: id.to_owned(),
                        pointer_type: pointer_type.map(str::to_owned),
                        screen: position,
                    },
                    deadline,
                )?;
            }
        }
        for depth in 1..path.len() {
            let point = self.local_point(&path[..depth], position);
            let id = id.to_owned();
            let pointer_type = pointer_type.map(str::to_owned);
            let input = if captured {
                FrameInput::PointerPosition {
                    id,
                    pointer_type,
                    point,
                }
            } else {
                FrameInput::PointerOverContainer {
                    id,
                    pointer_type,
                    point,
                    screen: position,
                }
            };
            self.send(path[depth - 1], &input, deadline)?;
        }
        let point = self.local_point(&path, position);
        let frame = *path.last().unwrap_or(&root);
        self.pointer_route(root, id).path = path;
        Ok(PointerTarget { frame, point })
    }

    fn pointer_route(&mut self, root: FrameId, id: &str) -> &mut PointerRoute {
        let index = self
            .pointer_routes
            .iter()
            .position(|route| route.root == root && route.id == id)
            .unwrap_or_else(|| {
                self.pointer_routes.push(PointerRoute {
                    root,
                    id: id.to_owned(),
                    position: [0.0, 0.0],
                    path: Vec::new(),
                    pressed: Vec::new(),
                });
                self.pointer_routes.len() - 1
            });
        &mut self.pointer_routes[index]
    }

    fn pointer_position(&mut self, root: FrameId, id: &str) -> [f64; 2] {
        self.pointer_route(root, id).position
    }

    // https://drafts.csswg.org/cssom-view/#dom-document-elementfrompoint
    fn frames_at(&mut self, root: FrameId, position: [f64; 2]) -> Vec<FrameId> {
        self.sync_child_frame_viewports();
        let mut path = vec![root];
        let mut frame = root;
        let mut point = position;
        while let Some((child, frame_box)) = self.child_frame_at(frame, point) {
            let local = frame_box.to_local(point);
            if !frame_box.contains_local(local) {
                break;
            }
            path.push(child);
            frame = child;
            point = local;
        }
        path
    }

    fn child_frame_at(&self, frame: FrameId, point: [f64; 2]) -> Option<(FrameId, FrameBox)> {
        let world = self.frames.get(&frame)?.world();
        let hit = {
            let world = world.borrow();
            let parsed = world.main_document()?;
            let document = NodeId {
                document: parsed.id,
                node: parsed.document.base.root_node().id,
            };
            drop(parsed);
            crate::js::element_at_point(&world, document, point[0], point[1])?
        };
        let child = self.runtime.shared.lock().tree.frame_for_container(hit)?;
        if !self.frames.contains_key(&child) {
            return None;
        }
        Some((child, self.frame_box(frame, hit)?))
    }

    // https://drafts.csswg.org/css-viewport/#effective-zoom — the child viewport is the content box, scaled by the container's transform and effective zoom
    fn frame_box(&self, parent: FrameId, container: NodeId) -> Option<FrameBox> {
        let zoom = f64::from(self.frame_container_zoom(parent, container));
        let world = self.frames.get(&parent)?.world();
        let world = world.borrow();
        let rects = crate::js::element_client_rects(&world, container);
        let (left, top, width, height) = crate::js::bounding_rect(&rects)?;
        let parsed = world.document(container)?;
        let layout = parsed
            .document
            .base
            .get_node(container.node)?
            .final_layout();
        let transform = if layout.size.width > 0.0 {
            width / f64::from(layout.size.width)
        } else {
            1.0
        };
        let inset_left = f64::from(layout.border.left + layout.padding.left);
        let inset_top = f64::from(layout.border.top + layout.padding.top);
        let inset_width = inset_left + f64::from(layout.border.right + layout.padding.right);
        let inset_height = inset_top + f64::from(layout.border.bottom + layout.padding.bottom);
        let scale = transform * zoom;
        Some(FrameBox {
            origin: [left + inset_left * transform, top + inset_top * transform],
            scale,
            size: [
                (width - inset_width * transform).max(0.0) / scale,
                (height - inset_height * transform).max(0.0) / scale,
            ],
        })
    }

    fn local_point(&self, path: &[FrameId], position: [f64; 2]) -> [f64; 2] {
        path.windows(2).fold(position, |point, pair| {
            let container = self.runtime.shared.lock().tree.container(pair[1]);
            container
                .and_then(|container| self.frame_box(pair[0], container))
                .map_or(point, |frame_box| frame_box.to_local(point))
        })
    }

    fn focused_frame_from(&self, frame: FrameId) -> Result<FrameId, TabError> {
        let world = self
            .frames
            .get(&frame)
            .ok_or(TabError::UnknownFrame { frame: frame.get() })?
            .world();
        let focused = world.borrow().focused_frame_from(frame);
        Ok(if self.frames.contains_key(&focused) {
            focused
        } else {
            frame
        })
    }

    fn frames_from(&self, root: FrameId) -> Vec<FrameId> {
        let shared = self.runtime.shared.lock();
        let mut frames = vec![root];
        let mut next = 0;
        while let Some(frame) = frames.get(next).copied() {
            frames.extend(
                shared
                    .tree
                    .children(frame)
                    .iter()
                    .copied()
                    .filter(|child| self.frames.contains_key(child)),
            );
            next += 1;
        }
        frames
    }

    fn deliver(
        &mut self,
        frame: FrameId,
        event: InputEvent,
        screen: Option<[f64; 2]>,
        deadline: Deadline,
    ) -> Result<(), TabError> {
        self.send(frame, &FrameInput::Event { event, screen }, deadline)?;
        Ok(())
    }

    fn send(
        &mut self,
        frame: FrameId,
        input: &FrameInput,
        deadline: Deadline,
    ) -> Result<bool, TabError> {
        self.frame_mut(frame)?
            .dispatch_input(input, deadline.remaining())
    }
}

fn at_point(event: &InputEvent, point: [f64; 2]) -> InputEvent {
    let mut event = event.clone();
    if let InputEvent::PointerDown { at, .. } | InputEvent::PointerUp { at, .. } = &mut event {
        *at = Some(point);
    }
    event
}

struct PointerTarget {
    frame: FrameId,
    point: [f64; 2],
}

#[derive(Clone, Copy)]
struct Deadline {
    started: Instant,
    timeout: Option<Duration>,
}

impl Deadline {
    fn remaining(self) -> Option<Duration> {
        self.timeout
            .map(|timeout| timeout.saturating_sub(self.started.elapsed()))
    }
}
