use super::forge::clean_web;
use super::print_of;
use crate::agent;
use crate::ctx::Ctx;
use crate::remote::{self, Signer};
use crate::ui::{self, Mark};
use anyhow::Result;
use serde::{Deserialize, Serialize};

const OFFER: &str = "offer.json";
const OFFER_SIGNATURE: &str = "offer.sig";
pub(super) const OFFER_NAMESPACE: &str = "heimr-offer";
const OFFER_FRESH: u64 = 24 * 3600;
pub(super) const CODE_LENGTH: usize = 12;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub by: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<String>,
    pub issued: u64,
}

pub(super) fn code_of(print: &str) -> String {
    print
        .strip_prefix("SHA256:")
        .unwrap_or(print)
        .chars()
        .take(CODE_LENGTH)
        .collect()
}

pub(super) fn publish_offer(ctx: &Ctx, signer: &Signer, web: Option<&str>) -> Result<()> {
    let name = remote::remote_name(ctx);
    let web = web.map(clean_web).transpose()?;
    if let Some(current) = read_offer(ctx).ok().flatten() {
        let fresh = agent::now().saturating_sub(current.issued) < OFFER_FRESH;
        if fresh && current.key == signer.line && current.web == web && current.by == ctx.machine {
            return Ok(());
        }
    }
    let offer = Offer {
        by: ctx.machine.clone(),
        key: signer.line.clone(),
        web,
        issued: agent::now(),
    };
    let mut body = serde_json::to_vec_pretty(&offer)?;
    body.push(b'\n');
    let signature = remote::sign_as(ctx, signer, OFFER_NAMESPACE, &body)?;
    remote::put_files(
        ctx,
        &name,
        remote::REQUESTS,
        &[
            (OFFER.to_string(), body),
            (OFFER_SIGNATURE.to_string(), signature),
        ],
        &format!("heimr: key offered by {}", ctx.machine),
    )
}

pub fn read_offer(ctx: &Ctx) -> Result<Option<Offer>> {
    let name = remote::remote_name(ctx);
    let Some(commit) = remote::fetch_requests(ctx, &name)? else {
        return Ok(None);
    };
    let body = remote::read_blob(ctx, &commit, OFFER)?;
    let signature = remote::read_blob(ctx, &commit, OFFER_SIGNATURE)?;
    let (Some(body), Some(signature)) = (body, signature) else {
        return Ok(None);
    };
    let Ok(offer) = serde_json::from_slice::<Offer>(&body) else {
        return Ok(None);
    };
    let Ok(key) = remote::parse_key(&offer.key) else {
        return Ok(None);
    };
    if agent::now().saturating_sub(offer.issued) > remote::MAX_LIFETIME
        || offer.issued > agent::now() + remote::SKEW
        || !remote::signed_in(ctx, &key, OFFER_NAMESPACE, &body, &signature)?
    {
        return Ok(None);
    }
    Ok(Some(offer))
}

pub(super) fn accept_offer(ctx: &Ctx, offer: &Offer) -> Result<bool> {
    let by = ui::sanitize(&offer.by);
    ui::mark(Mark::Step, &format!("{by} offers a key in the repository"));
    let question = format!("First {CODE_LENGTH} characters of the fingerprint shown on {by}");
    let typed = ctx.sys.ask(&question, "")?.unwrap_or_default();
    if typed == code_of(&print_of(&offer.key)) {
        return Ok(true);
    }
    ui::warn("that is not the start of this key's fingerprint, so heimr does not take it; anyone who may push to the repository could have put a key there");
    Ok(false)
}

pub(super) fn web_offered(offer: &Offer, already_allowed: bool) -> Option<String> {
    let web = offer.web.as_ref().filter(|_| !already_allowed)?;
    clean_web(web)
        .inspect_err(|e| ui::warn(&format!("heimr leaves the offered web address out: {e:#}")))
        .ok()
}
