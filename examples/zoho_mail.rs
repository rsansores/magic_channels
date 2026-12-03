//! Sends one email through Zoho.
//!
//! ```sh
//! ZOHO_MAIL_KEY=… ZOHO_MAIL_FROM=notices@example.com \
//!     cargo run --example zoho_mail --features zoho -- ana@example.com
//! ```
//!
//! `ZOHO_MAIL_URL` points it at ZeptoMail (`https://api.zeptomail.com`) or at
//! another data center. The example reads its settings from the environment;
//! the crate never does — the caller hands them to the builder.

use magic_channels::zoho::{ZohoMail, DEFAULT_URL};
use magic_channels::{Body, Mailer, Message};
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let to = std::env::args()
        .nth(1)
        .ok_or("usage: zoho_mail <address>")?;
    let mailer = ZohoMail::builder(env("ZOHO_MAIL_KEY")?, env("ZOHO_MAIL_FROM")?)
        .from_name("magic_channels example")
        .url(std::env::var("ZOHO_MAIL_URL").unwrap_or_else(|_| DEFAULT_URL.into()))
        .timeout(Duration::from_secs(5))
        .build()?;
    let message = Message::new(
        to,
        Body::text("Hello {{name}}, this is a test.")
            .subject("A test for {{name}}")
            .html("<p>Hello <b>{{name}}</b>, this is a test.</p>"),
    )
    .with("name", "Ana");
    match mailer.send(&message).await {
        Ok(()) => println!("sent"),
        Err(e) if e.is_transient() => println!("not sent, worth trying again: {e}"),
        Err(e) => println!("not sent: {e}"),
    }
    Ok(())
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}
