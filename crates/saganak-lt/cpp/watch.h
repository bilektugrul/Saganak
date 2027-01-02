#pragma once

#include <libtorrent/aux_/torrent.hpp>
#include <libtorrent/aux_/torrent_peer.hpp>
#include <libtorrent/extensions.hpp>
#include <libtorrent/peer_connection_handle.hpp>
#include <libtorrent/peer_info.hpp>
#include <libtorrent/torrent_handle.hpp>

#include <boost/asio/error.hpp>

#include <chrono>
#include <deque>
#include <memory>
#include <utility>

namespace saganak_lt
{
// Peers a torrent was connected to. libtorrent leaves each of them alone for a while after the connection ended, also
// when the torrent was only paused or had everything it wanted; once it goes on they are to be asked at once.
using Left = std::deque<lt::tcp::endpoint>;

// What libtorrent leaves out in its dealings with one peer.
//
// A µTP peer that gives a connection up doesn't say so, and whoever only waits for its data has nothing under way
// that could time out; libtorrent itself says something after a minute. This says it after a few seconds of silence:
// a peer that is still there confirms it, and without that the connection ends.
// Everything here runs on libtorrent's network thread.
class Watch final : public lt::peer_plugin
{
public:
	Watch(lt::peer_connection_handle const& peer, std::shared_ptr<Left> left) : m_peer(peer), m_left(std::move(left)) {}

	void tick() override
	{
		if (++m_ticks % 5 != 0) return;
		if (m_peer.is_disconnecting() || m_peer.is_connecting() || m_peer.in_handshake()) return;
		lt::peer_info p;
		m_peer.get_peer_info(p);
		if (!(p.flags & lt::peer_info::utp_socket) || p.download_queue_length == 0) return;
		if (p.last_active < std::chrono::seconds(5)) return;
		static char const keep_alive[4] = {0, 0, 0, 0};
		m_peer.send_buffer(keep_alive, sizeof(keep_alive));
	}

	void on_disconnect(lt::error_code const& why) override
	{
		remember(why);
		greet_again(why);
	}

private:
	void remember(lt::error_code const& why)
	{
		auto const peer = m_peer.native_handle();
		if (!peer) return;
		auto const* const known = peer->peer_info_struct();
		bool const met = !peer->is_connecting() && !peer->in_handshake();
		if (!known || !known->connectable || !(met || why == lt::errors::torrent_paused)) return;
		m_left->push_back(known->ip());
		if (m_left->size() > 500) m_left->pop_front();
	}

	// A peer that hangs up on a plain greeting may want an encrypted one. libtorrent tries that only after a minute,
	// this lets it do so at once. `pe_support` is set only while a plain greeting has no answer yet.
	void greet_again(lt::error_code const& why)
	{
		// Which one it is depends on the system and on what was under way.
		if (why != boost::asio::error::eof && why != boost::asio::error::connection_reset
			&& why != boost::asio::error::connection_aborted && why != boost::asio::error::broken_pipe) return;
		auto const peer = m_peer.native_handle();
		if (!peer || !peer->is_outgoing() || peer->is_connecting() || !peer->in_handshake()) return;
		auto const* const known = peer->peer_info_struct();
		if (known && known->pe_support) peer->fast_reconnect(true);
	}

	lt::peer_connection_handle m_peer;
	std::shared_ptr<Left> m_left;
	unsigned m_ticks = 0;
};

class WatchTorrent final : public lt::torrent_plugin
{
public:
	explicit WatchTorrent(lt::torrent_handle torrent) : m_torrent(std::move(torrent)) {}

	std::shared_ptr<lt::peer_plugin> new_connection(lt::peer_connection_handle const& peer) override
	{
		return std::make_shared<Watch>(peer, m_left);
	}

	bool on_resume() override
	{
		ask_at_once();
		return false;
	}

	void on_state(lt::torrent_status::state_t const state) override
	{
		if (state == lt::torrent_status::downloading) ask_at_once();
	}

private:
	void ask_at_once()
	{
		auto const torrent = m_torrent.native_handle();
		if (!torrent) return;
		for (auto const& left : *m_left)
		{
			auto const found = torrent->find_peers(left.address());
			for (auto i = found.first; i != found.second; ++i)
				if ((*i)->port == left.port() && !(*i)->connection) (*i)->last_connected = 0;
		}
		m_left->clear();
	}

	lt::torrent_handle m_torrent;
	std::shared_ptr<Left> m_left = std::make_shared<Left>();
};

inline std::shared_ptr<lt::torrent_plugin> watch(lt::torrent_handle const& torrent, lt::client_data_t)
{
	return std::make_shared<WatchTorrent>(torrent);
}
}
