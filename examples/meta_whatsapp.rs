//! Lists the templates of a WhatsApp Business Account, then sends one of them
//! through Meta's WhatsApp Cloud API.
//!
//! ```sh
//! META_TOKEN=… META_PHONE_NUMBER_ID=… META_BUSINESS_ACCOUNT_ID=… \
//!     cargo run --example meta_whatsapp --features meta -- +15550100 order_ready
//! ```
//!
//! The template is sent with the variables its body uses, each filled with
//! `example`. The example reads its settings from the environment; the crate
//! never does — the caller hands them to the builder.

use magic_channels::meta::MetaWhatsApp;
use magic_channels::{Message, TemplateCatalog, WhatsApp};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: meta_whatsapp <phone> <template>";
    let to = args.next().ok_or(usage)?;
    let name = args.next().ok_or(usage)?;
    let whatsapp = MetaWhatsApp::builder(env("META_TOKEN")?, env("META_PHONE_NUMBER_ID")?)
        .business_account(env("META_BUSINESS_ACCOUNT_ID")?)
        .build()?;

    let templates = whatsapp.list().await?;
    for t in &templates {
        println!("{} ({}): {}", t.name, t.language, t.status);
    }
    let remote = templates
        .iter()
        .find(|t| t.name == name)
        .ok_or_else(|| format!("no template {name}"))?;
    let template = remote.template();
    let mut message = Message::new(to, template.clone());
    for variable in &template.variables {
        message = message.with(variable, "example");
    }
    whatsapp.send(&message).await?;
    println!("sent");
    Ok(())
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}
