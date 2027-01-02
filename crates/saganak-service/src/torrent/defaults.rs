//! Defaults that changed, given once to those who still had the old ones.

use saganak_domain::settings::Settings;
use saganak_domain::torrent::PeerProtocol;
use saganak_store::{Database, Result, keys};

use super::machine::{flag, set_flag};

/// Whether anything changed.
fn renew(s: &mut Settings, mobile: bool) -> bool {
    let tcp_only = s.torrent_protocol == PeerProtocol::Tcp;
    let few_peers = !mobile && s.torrent_max_peers_per_torrent == 100;
    if tcp_only {
        s.torrent_protocol = PeerProtocol::TcpAndUtp;
    }
    if few_peers {
        s.torrent_max_peers_per_torrent = 200;
    }
    tcp_only || few_peers
}

pub(crate) fn renew_once(db: &Database, settings: &mut Settings) -> Result<()> {
    if flag(db, keys::TORRENT_DEFAULTS) {
        return Ok(());
    }
    if renew(settings, cfg!(target_os = "android")) {
        db.values().save_settings(settings)?;
    }
    set_flag(db, keys::TORRENT_DEFAULTS, true);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old() -> Settings {
        Settings {
            torrent_protocol: PeerProtocol::Tcp,
            torrent_max_peers_per_torrent: 100,
            ..Settings::default()
        }
    }

    fn of(s: &Settings) -> (PeerProtocol, u16) {
        (s.torrent_protocol, s.torrent_max_peers_per_torrent)
    }

    #[test]
    fn only_the_old_defaults_are_renewed() {
        let mut s = old();
        assert!(renew(&mut s, false));
        assert_eq!(of(&s), (PeerProtocol::TcpAndUtp, 200));
        assert!(!renew(&mut s, false));
        let mut phone = old();
        assert!(renew(&mut phone, true));
        assert_eq!(of(&phone), (PeerProtocol::TcpAndUtp, 100));
        let mut chosen = Settings {
            torrent_protocol: PeerProtocol::Utp,
            torrent_max_peers_per_torrent: 50,
            ..old()
        };
        assert!(!renew(&mut chosen, false));
        assert_eq!(of(&chosen), (PeerProtocol::Utp, 50));
    }

    #[test]
    fn what_is_chosen_afterwards_stays() {
        let db = Database::open_in_memory().unwrap();
        db.values().save_settings(&old()).unwrap();
        let mut s = old();
        renew_once(&db, &mut s).unwrap();
        assert_eq!(s.torrent_protocol, PeerProtocol::TcpAndUtp);
        assert_eq!(of(&db.values().settings().unwrap()), of(&s), "it is saved");
        let mut again = old();
        renew_once(&db, &mut again).unwrap();
        assert_eq!(of(&again), of(&old()));
    }
}
