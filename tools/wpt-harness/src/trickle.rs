use std::collections::VecDeque;
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http_body::Frame;

use crate::manual_clock::ManualClock;

#[derive(Clone, Copy, Debug)]
enum Step {
    Delay(Duration),
    Bytes(usize),
}

// https://web-platform-tests.org/writing-tests/server-pipes.html#trickle
#[derive(Clone, Debug)]
pub(crate) struct Trickle {
    steps: Vec<Step>,
    repeated: usize,
}

impl Trickle {
    pub(crate) fn parse(arguments: &str) -> Result<Self, String> {
        let invalid = |part: &str| format!("trickle({arguments}): invalid step {part:?}");
        let mut steps = Vec::new();
        let mut repeated = 0;
        for part in arguments.split(':') {
            if repeated != 0 {
                return Err(format!("trickle({arguments}): a step follows the repeat"));
            }
            if let Some(seconds) = part.strip_prefix('d') {
                let seconds: f64 = seconds.parse().map_err(|_| invalid(part))?;
                let delay = Duration::try_from_secs_f64(seconds).map_err(|_| invalid(part))?;
                steps.push(Step::Delay(delay));
            } else if let Some(count) = part.strip_prefix('r') {
                repeated = count.parse().map_err(|_| invalid(part))?;
            } else {
                steps.push(Step::Bytes(part.parse().map_err(|_| invalid(part))?));
            }
        }
        if repeated != 0 {
            let sends = steps.len().checked_sub(repeated).is_some_and(|start| {
                steps[start..]
                    .iter()
                    .any(|step| matches!(step, Step::Bytes(count) if *count > 0))
            });
            if !sends {
                return Err(format!("trickle({arguments}): the repeat sends no bytes"));
            }
        }
        Ok(Self { steps, repeated })
    }

    pub(crate) fn body(self, content: Bytes, clock: Option<Arc<ManualClock>>) -> TrickleBody {
        TrickleBody {
            repeat: self.steps[self.steps.len() - self.repeated..].to_vec(),
            steps: self.steps.into(),
            content,
            clock,
            delay: None,
        }
    }
}

type Sleep = Pin<Box<dyn Future<Output = ()> + Send>>;

pub(crate) struct TrickleBody {
    steps: VecDeque<Step>,
    repeat: Vec<Step>,
    content: Bytes,
    clock: Option<Arc<ManualClock>>,
    delay: Option<Sleep>,
}

impl TrickleBody {
    fn sleep(&self, duration: Duration) -> Sleep {
        match &self.clock {
            Some(clock) => Box::pin(Arc::clone(clock).delay(duration)),
            None => Box::pin(tokio::time::sleep(duration)),
        }
    }
}

impl http_body::Body for TrickleBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        loop {
            if let Some(delay) = self.delay.as_mut() {
                std::task::ready!(delay.as_mut().poll(context));
                self.delay = None;
            }
            if self.steps.is_empty() && !self.content.is_empty() {
                let repeat = self.repeat.clone();
                self.steps.extend(repeat);
            }
            let count = match self.steps.pop_front() {
                Some(Step::Delay(duration)) => {
                    self.delay = Some(self.sleep(duration));
                    continue;
                }
                Some(Step::Bytes(count)) => count.min(self.content.len()),
                None => self.content.len(),
            };
            if count > 0 {
                let chunk = self.content.split_to(count);
                return Poll::Ready(Some(Ok(Frame::data(chunk))));
            }
            if self.steps.is_empty() && self.content.is_empty() {
                return Poll::Ready(None);
            }
        }
    }
}
