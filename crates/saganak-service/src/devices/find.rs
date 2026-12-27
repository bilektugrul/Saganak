//! Looks for the person's other devices, once and only when asked, at the addresses next to this device's own.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;

use saganak_ipc::lan;
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, mpsc};

use super::book::DeviceKind;
use super::messages::Told;
use super::pair::PairError;
use super::tls::Identity;
use super::{HELLO, client};
use crate::service::DownloadService;

const AT_ONCE: usize = 64;
const CONNECT: Duration = Duration::from_millis(400);
const ANSWER: Duration = Duration::from_secs(2);

/// Another device with Sağanak.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub address: SocketAddrV4,
    pub id: String,
    /// Known only while its page of devices is open; it can't be paired otherwise.
    pub name: Option<String>,
    pub kind: Option<DeviceKind>,
}

fn neighbours(of: Ipv4Addr) -> impl Iterator<Item = SocketAddrV4> {
    let [a, b, c, own] = of.octets();
    (1..=254)
        .filter(move |d| *d != own)
        .map(move |d| SocketAddrV4::new(Ipv4Addr::new(a, b, c, d), lan::DEFAULT_PORT))
}

async fn look(me: &Identity, address: SocketAddrV4) -> Option<Found> {
    let probe = tokio::time::timeout(CONNECT, TcpStream::connect(address)).await;
    drop(probe.ok()?.ok()?);
    let answer = client::send(me, address, None, HELLO, None, ANSWER).await.ok()?;
    if answer.id == me.id {
        return None;
    }
    let told = Told::read(&answer).ok();
    Some(Found {
        address,
        id: answer.id,
        name: told.as_ref().and_then(|t| t.name.clone()),
        kind: told.and_then(|t| t.kind),
    })
}

/// Asks each address who is there, many at a time.
pub(super) async fn scan(
    me: &Identity,
    addresses: impl Iterator<Item = SocketAddrV4>,
    mut on_found: impl FnMut(Found) + Send,
) {
    let places = Arc::new(Semaphore::new(AT_ONCE));
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut asked = tokio::task::JoinSet::new();
    for address in addresses {
        let (me, places, tx) = (me.clone(), Arc::clone(&places), tx.clone());
        asked.spawn(async move {
            let _place = places.acquire_owned().await;
            if let Some(found) = look(&me, address).await {
                let _ = tx.send(found);
            }
        });
    }
    drop(tx);
    while let Some(found) = rx.recv().await {
        on_found(found);
    }
}

impl DownloadService {
    /// Reports the devices with Sağanak on this network as they answer. `from` is this device's address when the
    /// platform knows it better.
    pub async fn find_devices(
        &self,
        from: Option<Ipv4Addr>,
        on_found: impl FnMut(Found) + Send,
    ) -> Result<(), PairError> {
        let own = from.or_else(lan::local_address).ok_or(PairError::NoNetwork)?;
        let me = self.device_key().ok_or(PairError::Store)?;
        scan(&me, neighbours(own), on_found).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_addresses_next_to_it_are_asked() {
        let all: Vec<SocketAddrV4> = neighbours(Ipv4Addr::new(192, 168, 1, 20)).collect();
        assert_eq!(all.len(), 253);
        assert!(
            all.iter()
                .all(|a| a.ip().octets()[..3] == [192, 168, 1] && a.port() == lan::DEFAULT_PORT)
        );
        assert!(!all.iter().any(|a| a.ip().octets()[3] == 20));
    }
}
