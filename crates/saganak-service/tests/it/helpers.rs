use saganak_net::{ClientConfig, HttpClient};
use saganak_service::HelperError;
use saganak_service::helpers::{HelperRelease, install_ytdlp};
use saganak_testkit::FileServer;

const SUMS: &[u8] = include_bytes!("../../../saganak-helpers/tests/data/SHA2-256SUMS");
const SIG: &[u8] = include_bytes!("../../../saganak-helpers/tests/data/SHA2-256SUMS.sig");

fn release(base: &str) -> HelperRelease {
    HelperRelease {
        version: "2026.12.12".into(),
        asset: "yt-dlp.exe".into(),
        asset_url: format!("{base}/yt-dlp.exe"),
        size: 5,
        sums_url: format!("{base}/sums"),
        signature_url: format!("{base}/sig"),
    }
}

#[tokio::test]
async fn refuses_a_program_that_isnt_the_signed_one() {
    let server = FileServer::start().await;
    server.put("/sums", SUMS.to_vec());
    server.put("/sig", SIG.to_vec());
    server.put("/yt-dlp.exe", b"fake!".to_vec());
    let client = HttpClient::new(&ClientConfig::default()).unwrap();
    let dir = saganak_tempdir::tempdir().unwrap();
    let res = install_ytdlp(
        &client,
        &release(&server.base()),
        saganak_helpers::YTDLP_KEY,
        dir.path(),
        |_, _| {},
    )
    .await;
    assert!(
        matches!(
            res,
            Err(HelperError::Verify(saganak_helpers::verify::VerifyError::Mismatch))
        ),
        "{res:?}"
    );
    assert!(saganak_helpers::install::current(dir.path(), saganak_helpers::Helper::YtDlp).is_none());
}

#[tokio::test]
async fn refuses_a_checksum_list_with_a_bad_signature() {
    let server = FileServer::start().await;
    let mut sums = SUMS.to_vec();
    sums[3] ^= 1;
    server.put("/sums", sums);
    server.put("/sig", SIG.to_vec());
    server.put("/yt-dlp.exe", b"fake!".to_vec());
    let client = HttpClient::new(&ClientConfig::default()).unwrap();
    let dir = saganak_tempdir::tempdir().unwrap();
    let res = install_ytdlp(
        &client,
        &release(&server.base()),
        saganak_helpers::YTDLP_KEY,
        dir.path(),
        |_, _| {},
    )
    .await;
    assert!(
        matches!(
            res,
            Err(HelperError::Verify(saganak_helpers::verify::VerifyError::BadSignature))
        ),
        "{res:?}"
    );
    assert_eq!(server.hits(), 2, "the program isn't fetched once the list fails");
}

#[tokio::test]
#[ignore = "downloads yt-dlp from GitHub"]
async fn installs_the_real_ytdlp() {
    let client = HttpClient::new(&ClientConfig::default()).unwrap();
    let dir = saganak_tempdir::tempdir().unwrap();
    let release = saganak_service::helpers::latest_ytdlp(&client, saganak_service::helpers::YTDLP_RELEASE_URL)
        .await
        .unwrap();
    let program = install_ytdlp(&client, &release, saganak_helpers::YTDLP_KEY, dir.path(), |_, _| {})
        .await
        .unwrap();
    let version = saganak_helpers::process::version(&program).await.unwrap();
    assert_eq!(version, release.version);
}

#[tokio::test]
#[ignore = "downloads Node.js from nodejs.org"]
async fn installs_the_real_node() {
    let client = HttpClient::new(&ClientConfig::default()).unwrap();
    let dir = saganak_tempdir::tempdir().unwrap();
    let release = saganak_service::helpers::latest_node(&client, saganak_service::helpers::NODE_DIST_URL)
        .await
        .unwrap();
    let program =
        saganak_service::helpers::install_node(&client, &release, saganak_helpers::NODE_KEYS, dir.path(), |_, _| {})
            .await
            .unwrap();
    let version = saganak_helpers::process::version(&program).await.unwrap();
    assert_eq!(version, format!("v{}", release.version));
}

#[tokio::test]
#[ignore = "reads yt-dlp's releases from GitHub"]
async fn every_ytdlp_channel_is_signed_with_the_same_key() {
    let client = HttpClient::new(&ClientConfig::default()).unwrap();
    for repo in [
        "yt-dlp/yt-dlp",
        "yt-dlp/yt-dlp-nightly-builds",
        "yt-dlp/yt-dlp-master-builds",
    ] {
        let api = format!("https://api.github.com/repos/{repo}/releases/latest");
        let release = saganak_service::helpers::latest_ytdlp(&client, &api).await.unwrap();
        let get = |url: String| {
            let client = client.clone();
            async move {
                let r = client
                    .send(client.get(&url, &saganak_domain::request::RequestOptions::default(), None))
                    .await
                    .unwrap();
                r.bytes().await.unwrap()
            }
        };
        let sums = get(release.sums_url.clone()).await;
        let sig = get(release.signature_url.clone()).await;
        saganak_helpers::verify::check_signature(&sums, &sig, saganak_helpers::YTDLP_KEY)
            .unwrap_or_else(|e| panic!("{repo} {}: {e}", release.version));
    }
}
