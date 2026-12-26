//! Verify the exact signed bytes before passing them to parse_feed.

mod download;
mod feed;
mod sign;

pub use download::download;
pub use feed::{FeedItem, Version, newest, parse_feed};
pub use rokan_https::Cancel;
pub use sign::{public_key, sign_feed, sign_file, verify_feed};

#[derive(Debug, PartialEq, Eq)]
pub enum UpdateError {
    Version,
    Feed,
    Signature,
    Length,
    Network,
    File,
    Cancelled,
}
