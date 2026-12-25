use browser::{DomReply, DomRequest, TabHandle};
use cdp_protocol::css as cdp;
use cdp_protocol::dom::StyleSheetId;
use cdp_protocol::page::FrameId;

use crate::core::dispatch::{DispatchError, Outcome, dom_request, engine_id, reply};
use crate::core::session::PageSession;

impl PageSession {
    pub(super) async fn css(&self, command: cdp::Command) -> Outcome {
        let tab = &self.tab;
        match command {
            cdp::Command::Enable(_) => {
                self.css_enable().await?;
                reply::<cdp::EnableParams>(cdp::EnableResult {})
            }
            cdp::Command::Disable(_) => reply::<cdp::DisableParams>(cdp::DisableResult {}),
            cdp::Command::GetComputedStyleForNode(params) => {
                reply::<cdp::GetComputedStyleForNodeParams>(computed_style(tab, params).await?)
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-enable
    async fn css_enable(&self) -> Result<(), DispatchError> {
        let reply = dom_request(&self.tab, DomRequest::GetStyleSheets).await?;
        let DomReply::StyleSheets { sheets } = reply else {
            return Err(DispatchError::BadHelperReply("CSS.enable"));
        };
        for sheet in sheets {
            let length = u32::try_from(sheet.length).map_err(|_| {
                DispatchError::Failed(format!(
                    "style sheet {} is longer than a protocol number",
                    sheet.style_sheet_id
                ))
            })?;
            let header = cdp::CssStyleSheetHeader {
                style_sheet_id: StyleSheetId(sheet.style_sheet_id),
                frame_id: FrameId(self.tab.id().to_string()),
                source_url: sheet.source_url,
                source_map_url: None,
                origin: cdp::StyleSheetOrigin::Regular,
                title: sheet.title,
                owner_node: None,
                disabled: sheet.disabled,
                has_source_url: None,
                is_inline: sheet.is_inline,
                is_mutable: true,
                is_constructed: false,
                start_line: 0.0,
                start_column: 0.0,
                length: f64::from(length),
                end_line: 0.0,
                end_column: 0.0,
                loading_failed: None,
            };
            self.state()
                .push_event(&cdp::StyleSheetAddedEvent { header });
        }
        Ok(())
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/CSS/#method-getComputedStyleForNode
async fn computed_style(
    tab: &TabHandle,
    params: cdp::GetComputedStyleForNodeParams,
) -> Result<cdp::GetComputedStyleForNodeResult, DispatchError> {
    let reply = dom_request(
        tab,
        DomRequest::GetComputedStyle {
            node: engine_id(params.node_id.0, "nodeId")?,
        },
    )
    .await?;
    let DomReply::ComputedStyle { properties } = reply else {
        return Err(DispatchError::BadHelperReply("CSS.getComputedStyleForNode"));
    };
    Ok(cdp::GetComputedStyleForNodeResult {
        computed_style: properties
            .into_iter()
            .map(|(name, value)| cdp::CssComputedStyleProperty { name, value })
            .collect(),
        extra_fields: cdp::ComputedStyleExtraFields {
            is_appearance_base: false,
        },
    })
}
