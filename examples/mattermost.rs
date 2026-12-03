//! Posts one message in a Mattermost channel.
//!
//! ```sh
//! MATTERMOST_URL=https://chat.example.com MATTERMOST_TOKEN=… \
//!     cargo run --example mattermost --features mattermost -- <channel id>
//! ```
//!
//! The example reads its settings from the environment; the crate never
//! does — the caller hands them to the builder.

use magic_channels::mattermost::Mattermost;
use magic_channels::{Body, Chat, Message};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let channel = std::env::args()
        .nth(1)
        .ok_or("usage: mattermost <channel id>")?;
    let chat = Mattermost::builder(env("MATTERMOST_URL")?, env("MATTERMOST_TOKEN")?).build()?;
    let message =
        Message::new(channel, Body::text("Hello from {{crate}}")).with("crate", "magic_channels");
    chat.post(&message).await?;
    println!("posted");
    Ok(())
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} is not set"))
}
