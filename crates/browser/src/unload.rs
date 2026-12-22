use renderer::{TabError, UnloadCheck};

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled — every function that replaces a tab's document takes this proof, so a caller that forgets the check does not compile.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub(crate) struct UnloadPermit(());

impl UnloadPermit {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled — a renderer that is gone has no document left to cancel the unload; any other failure is a real error.
    pub(crate) fn from_renderer(
        reply: Result<UnloadCheck, TabError>,
    ) -> Result<Option<Self>, TabError> {
        match reply {
            Ok(UnloadCheck::Continue) => Ok(Some(Self(()))),
            Ok(UnloadCheck::Canceled) => Ok(None),
            Err(
                error @ (TabError::RendererCrashed
                | TabError::RendererUnavailable { .. }
                | TabError::ActorStopped),
            ) => {
                logging::debug!(target: "browser::tab", "beforeunload skipped, no renderer: {error}");
                Ok(Some(Self(())))
            }
            Err(error) => Err(error),
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled — the tab has no live document, or keeps every document it has.
    pub(crate) const fn nothing_unloads() -> Self {
        Self(())
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#pause — the document is paused inside an open prompt and cannot run beforeunload until the prompt closes.
    pub(crate) const fn document_paused() -> Self {
        Self(())
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — the page's own navigation ran the check before it fetched.
    pub(crate) const fn checked_by_page() -> Self {
        Self(())
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setDocumentContent — the client sets the tab's content; no navigation runs.
    pub(crate) const fn set_by_client() -> Self {
        Self(())
    }
}

#[cfg(test)]
mod tests {
    use super::{TabError, UnloadCheck, UnloadPermit};

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    #[test]
    fn only_a_missing_renderer_lets_the_unload_continue() {
        for gone in [
            TabError::RendererCrashed,
            TabError::RendererUnavailable {
                message: "gone".to_owned(),
            },
            TabError::ActorStopped,
        ] {
            assert_eq!(
                UnloadPermit::from_renderer(Err(gone)),
                Ok(Some(UnloadPermit(())))
            );
        }
        let mismatch = TabError::ProtocolMismatch {
            message: "reply".to_owned(),
        };
        assert_eq!(
            UnloadPermit::from_renderer(Err(mismatch.clone())),
            Err(mismatch)
        );
        assert_eq!(
            UnloadPermit::from_renderer(Ok(UnloadCheck::Canceled)),
            Ok(None)
        );
    }
}
