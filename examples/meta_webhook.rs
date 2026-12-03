//! Reads a request Meta posted to a WhatsApp webhook, saved to a file: what
//! the messages sent became, and the messages people sent in.
//!
//! ```sh
//! META_APP_SECRET=… cargo run --example meta_webhook --features meta -- \
//!     body.json "sha256=<the request's X-Hub-Signature-256>"
//! ```
//!
//! The example reads the secret from the environment; the crate never does
//! — the caller hands it to the builder.

use magic_channels::meta::{MetaWebhook, SIGNATURE_HEADER};
use magic_channels::{DeliveryWebhook, InboundWebhook, WebhookRequest};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: meta_webhook <body file> <signature>";
    let body = std::fs::read(args.next().ok_or(usage)?)?;
    let signature = args.next().ok_or(usage)?;
    let secret = std::env::var("META_APP_SECRET").map_err(|_| "META_APP_SECRET is not set")?;
    let webhook = MetaWebhook::builder(secret).build()?;

    let request = WebhookRequest::new(&body).header(SIGNATURE_HEADER, &signature);
    for update in webhook.parse_status(&request)? {
        println!(
            "{} to {:?}: {:?} {}",
            update.message_id,
            update.recipient,
            update.status,
            update.reason.unwrap_or_default()
        );
    }
    for message in webhook.parse_inbound(&request)? {
        println!(
            "{} from {}: {:?}, {} attachment(s)",
            message.id,
            message.from,
            message.text,
            message.attachments.len()
        );
    }
    Ok(())
}
