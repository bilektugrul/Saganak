#pragma once

#include "deps.h"
#include "rust/cxx.h"

#include <memory>
#include <mutex>
#include <unordered_map>

namespace saganak_lt
{
struct DiskBridge;
struct Waker;
struct LtSettings;
struct LtRange;
struct LtAdd;
struct LtEndpoint;
struct LtBatch;

class LtSession
{
public:
	LtSession(LtSettings const& settings, rust::Slice<std::uint8_t const> dht, rust::Box<DiskBridge> disk, rust::Box<Waker> waker);
	~LtSession();

	void apply(LtSettings const& settings) const;
	void set_filter(rust::Slice<LtRange const> blocked) const;
	void reopen_network() const;
	void pause() const;
	void resume() const;

	void add(LtAdd const& torrent) const;
	void remove(std::uint32_t id) const;
	void pause_torrent(std::uint32_t id) const;
	void resume_torrent(std::uint32_t id) const;
	void recheck(std::uint32_t id) const;
	void set_priorities(std::uint32_t id, rust::Slice<std::uint8_t const> files) const;
	void set_piece_priorities(std::uint32_t id, rust::Slice<std::uint32_t const> pieces, std::uint8_t priority) const;
	void set_limits(std::uint32_t id, std::int32_t down, std::int32_t up) const;
	void set_connections(std::uint32_t id, std::int32_t most) const;
	void set_sequential(std::uint32_t id, bool on) const;
	void set_stop_when_ready(std::uint32_t id, bool on) const;
	void connect_peers(std::uint32_t id, rust::Slice<LtEndpoint const> peers, std::uint8_t source, bool encrypted) const;
	void dht_announce(std::uint32_t id) const;

	void post_updates() const;
	void post_stats() const;
	void post_map(std::uint32_t id) const;
	void post_peers(std::uint32_t id) const;
	void post_files(std::uint32_t id) const;
	void post_parts(std::uint32_t id) const;
	void post_availability(std::uint32_t id) const;
	void save_resume(std::uint32_t id, bool with_info, bool only_if_changed) const;
	rust::Vec<std::uint8_t> dht_state() const;
	LtBatch drain() const;
	void close() const;

private:
	lt::session& session() const;
	lt::torrent_handle handle(std::uint32_t id) const;
	void read(lt::alert* alert, LtBatch& out) const;

	mutable std::recursive_mutex m_mutex;
	mutable std::unique_ptr<lt::session> m_session;
	mutable std::unordered_map<std::uint32_t, lt::torrent_handle> m_torrents;
};

std::shared_ptr<LtSession> new_session(LtSettings const& settings, rust::Slice<std::uint8_t const> dht
	, rust::Box<DiskBridge> disk, rust::Box<Waker> waker);
std::int32_t metric(rust::Str name);
bool has_setting(rust::Str name);
rust::String version();
}
