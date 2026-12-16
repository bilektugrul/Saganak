//! Serves a file of the given size on a local port until stopped: `cargo run -p saganak-testkit --example serve -- <bytes>`.

use saganak_testkit::{Config, TestServer, sample_data};

#[tokio::main]
async fn main() {
    let size = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(1 << 30);
    let server = TestServer::start(sample_data(size), Config::default()).await;
    println!("{}", server.url());
    std::future::pending::<()>().await;
}
