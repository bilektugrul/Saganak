//! Files offered to a paired device.

use std::time::Instant;

use saganak_domain::download::DownloadId;

use super::*;
use crate::ShareFile;

fn share(path: &Path) -> ShareFile {
    ShareFile {
        place: path.to_string_lossy().into_owned(),
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
    }
}

/// Offers the files to the other device and waits until it has the request.
async fn offer(from: &DownloadService, to: &DownloadService, files: Vec<ShareFile>) -> (i64, RequestId) {
    let known = waiting(to);
    let sent = from.send_files(&id(to), files).unwrap();
    let request = until("the offer", || waiting(to).into_iter().find(|r| !known.contains(r))).await;
    (sent, request)
}

/// How fast files go between two devices on one computer, which is as fast as the program can be. Run by the Bench
/// workflow.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes minutes and only measures"]
async fn speed_between_devices() {
    const SIZE: usize = 2 << 30;
    let dir = saganak_tempdir::tempdir().unwrap();
    let (a, b) = (app(dir.path(), "Desk"), app(dir.path(), "Pixel"));
    pair(&a, &b).await;
    let path = dir.path().join("large.bin");
    {
        use std::io::Write as _;
        let block: Vec<u8> = (0..1_usize << 20)
            .map(|i| u8::try_from(i * 31 % 251).unwrap())
            .collect();
        let mut file = std::fs::File::create(&path).unwrap();
        for _ in 0..SIZE / block.len() {
            file.write_all(&block).unwrap();
        }
        file.sync_all().unwrap();
    }
    for connections in [1, 2, 4] {
        let before: Vec<DownloadId> = b.downloads().iter().map(|d| d.id).collect();
        let (_, request) = offer(&a, &b, vec![share(&path)]).await;
        assert_eq!(b.accept_requests(&[request], &paused()).accepted, 1);
        let file = b
            .downloads()
            .into_iter()
            .map(|d| d.id)
            .find(|id| !before.contains(id))
            .unwrap();
        b.set_connections(file, connections);
        let started = Instant::now();
        b.resume(&[file]);
        let done = tokio::time::timeout(Duration::from_mins(5), async {
            loop {
                let d = b.download(file).unwrap();
                assert_ne!(d.status, Status::Failed, "{:?}", d.failure);
                if d.status == Status::Completed {
                    return d;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let done = done.await.unwrap();
        let took = started.elapsed().as_millis().max(1);
        println!("BENCH | {connections} | {} |", SIZE as u128 / took / 1000);
        std::fs::remove_file(done.file_ref.unwrap()).unwrap();
    }
    a.shutdown().await;
    b.shutdown().await;
}
