#pragma once

#include <libtorrent/aux_/torrent_peer.hpp>
#include <libtorrent/extensions.hpp>
#include <libtorrent/peer_connection_handle.hpp>
#include <libtorrent/peer_info.hpp>
#include <libtorrent/torrent_handle.hpp>

#include <boost/asio/error.hpp>

#include <chrono>
#include <memory>

namespace saganak_lt
{
// What libtorrent leaves out in its dealings with one peer.
//
// A µTP peer that gives a connection up doesn't say so, and whoever only waits for its data has nothing under way
// that could time out; libtorrent itself says something after a minute. This says it after a few seconds of silence:
// a peer that is still there confirms it, and without that the connection ends.
// Everything here runs on libtorrent's network thread.
class Watch final : public lt::peer_plugin
{
public:
	explicit Watch(lt::peer_connection_handle const& peer) : m_peer(peer) {}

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

	// A peer that hangs up on a plain greeting may want an encrypted one. libtorrent tries that only after a minute,
	// this lets it do so at once. `pe_support` is set only while a plain greeting has no answer yet.
	void on_disconnect(lt::error_code const& why) override
	{
		// Which one it is depends on the system and on what was under way.
		if (why != boost::asio::error::eof && why != boost::asio::error::connection_reset
			&& why != boost::asio::error::connection_aborted && why != boost::asio::error::broken_pipe) return;
		auto const peer = m_peer.native_handle();
		if (!peer || !peer->is_outgoing() || peer->is_connecting() || !peer->in_handshake()) return;
		auto const* const known = peer->peer_info_struct();
		if (known && known->pe_support) peer->fast_reconnect(true);
	}

private:
	lt::peer_connection_handle m_peer;
	unsigned m_ticks = 0;
};

class WatchTorrent final : public lt::torrent_plugin
{
public:
	std::shared_ptr<lt::peer_plugin> new_connection(lt::peer_connection_handle const& peer) override
	{
		return std::make_shared<Watch>(peer);
	}
};

inline std::shared_ptr<lt::torrent_plugin> watch(lt::torrent_handle const&, lt::client_data_t)
{
	return std::make_shared<WatchTorrent>();
}
}
