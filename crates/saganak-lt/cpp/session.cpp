#include "session.h"
#include "disk.h"
#include "watch.h"
#include "saganak-lt/src/lib.rs.h"

#include <algorithm>
#include <cstring>
#include <stdexcept>

extern "C" unsigned long long saganak_lt_layout(int which);

namespace saganak_lt
{
namespace
{
namespace flags = lt::torrent_flags;

struct Mark;

lt::client_data_t mark(std::uint32_t id) { return lt::client_data_t(reinterpret_cast<Mark*>(static_cast<std::uintptr_t>(id))); }
std::uint32_t id_of(lt::client_data_t const data)
{ return static_cast<std::uint32_t>(reinterpret_cast<std::uintptr_t>(data.get<Mark>())); }

rust::String text(std::string const& s) { return rust::String::lossy(s); }
lt::string_view view(rust::Str s) { return {s.data(), s.size()}; }

void check_layout()
{
	unsigned long long const ours[] = {sizeof(lt::settings_pack), sizeof(lt::add_torrent_params), sizeof(lt::torrent_status)
		, sizeof(lt::session_params), sizeof(lt::peer_info), LIBTORRENT_VERSION_NUM};
	for (int i = 0; i < 6; ++i)
		if (saganak_lt_layout(i) != ours[i])
			throw std::runtime_error("the bridge and libtorrent were built with different definitions (" + std::to_string(i) + ")");
}

lt::settings_pack pack(LtSettings const& s)
{
	lt::settings_pack p;
	auto const find = [](rust::String const& name, int const type)
	{
		int const n = lt::setting_by_name(lt::string_view(name.data(), name.size()));
		if (n < 0 || (n & lt::settings_pack::type_mask) != type)
			throw std::invalid_argument("no such setting: " + std::string(name));
		return n;
	};
	for (auto const& v : s.ints) p.set_int(find(v.name, lt::settings_pack::int_type_base), v.value);
	for (auto const& v : s.bools) p.set_bool(find(v.name, lt::settings_pack::bool_type_base), v.value);
	for (auto const& v : s.texts) p.set_str(find(v.name, lt::settings_pack::string_type_base), std::string(v.value));
	return p;
}

lt::address address(std::array<std::uint8_t, 16> const& ip, bool const v6)
{
	if (v6)
	{
		lt::address_v6::bytes_type b;
		std::copy(ip.begin(), ip.end(), b.begin());
		return lt::address_v6(b);
	}
	lt::address_v4::bytes_type b;
	std::copy_n(ip.begin(), 4, b.begin());
	return lt::address_v4(b);
}

LtEndpoint endpoint(lt::address const& a, int const port)
{
	LtEndpoint e{};
	e.port = static_cast<std::uint16_t>(port);
	e.v6 = a.is_v6();
	if (a.is_v6()) { auto const b = a.to_v6().to_bytes(); std::copy(b.begin(), b.end(), e.ip.begin()); }
	else { auto const b = a.to_v4().to_bytes(); std::copy(b.begin(), b.end(), e.ip.begin()); }
	return e;
}

lt::tcp::endpoint endpoint(LtEndpoint const& e) { return {address(e.ip, e.v6), e.port}; }

rust::Vec<std::uint8_t> bytes(char const* data, std::size_t const size)
{
	rust::Vec<std::uint8_t> out;
	out.reserve(size);
	std::copy_n(reinterpret_cast<std::uint8_t const*>(data), size, std::back_inserter(out));
	return out;
}

rust::Vec<std::uint8_t> bytes(lt::bitfield const& bits)
{
	if (bits.empty()) return {};
	return bytes(bits.data(), static_cast<std::size_t>(bits.num_bytes()));
}

// libtorrent trusts the length it is told.
lt::bitfield bits(rust::Vec<std::uint8_t> const& from, std::uint32_t const count)
{
	if (count > 0x7ffffff8u || from.size() != (std::size_t(count) + 7) / 8) throw std::invalid_argument("bits of the wrong length");
	return {reinterpret_cast<char const*>(from.data()), static_cast<int>(count)};
}

// Local peers are put into a class of their own by default, which no speed limit reaches.
void one_class_for_all(lt::session& s)
{
	lt::ip_filter f;
	std::uint32_t const global = 1u << static_cast<std::uint32_t>(lt::session::global_peer_class_id);
	f.add_rule(lt::make_address("0.0.0.0"), lt::make_address("255.255.255.255"), global);
	f.add_rule(lt::make_address("::"), lt::make_address("ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"), global);
	s.set_peer_class_filter(f);
}

LtEvent event(LtEventKind const kind, std::uint32_t const id)
{
	LtEvent e{};
	e.kind = kind;
	e.id = id;
	e.number = -1;
	return e;
}

LtEvent trouble(LtEventKind const kind, std::uint32_t const id, lt::error_code const& ec, int const op, std::string const& more)
{
	LtEvent e = event(kind, id);
	e.number = op;
	e.code = ec.value();
	e.text = text(ec.message());
	e.more = text(more);
	return e;
}

LtState state(lt::torrent_status const& s)
{
	LtState o{};
	o.id = id_of(s.handle.userdata());
	o.state = static_cast<std::uint8_t>(s.state);
	o.paused = bool(s.flags & flags::paused);
	o.finished = s.is_finished;
	o.has_metadata = s.has_metadata;
	o.has_incoming = s.has_incoming;
	if (s.errc) o.error = text(s.errc.message());
	o.done = s.total_done;
	o.wanted_done = s.total_wanted_done;
	o.wanted = s.total_wanted;
	o.total = s.total;
	o.uploaded = s.total_payload_upload;
	o.downloaded = s.total_payload_download;
	o.failed = s.total_failed_bytes;
	o.redundant = s.total_redundant_bytes;
	o.down_rate = s.download_payload_rate;
	o.up_rate = s.upload_payload_rate;
	o.peers = s.num_peers;
	o.connections = s.num_connections;
	o.seeds = s.num_seeds;
	o.known = s.list_peers;
	o.pieces = s.num_pieces;
	o.progress_ppm = s.progress_ppm;
	o.map = bytes(s.pieces);
	o.map_len = static_cast<std::uint32_t>(s.pieces.size());
	return o;
}

LtPeer peer(lt::peer_info const& p)
{
	using lt::peer_info;
	LtPeer o{};
	auto const ep = p.remote_endpoint();
	o.addr = endpoint(ep.address(), ep.port());
	o.client = text(p.client);
	o.connecting = bool(p.flags & (peer_info::connecting | peer_info::handshake));
	o.incoming = !(p.flags & peer_info::outgoing_connection);
	o.seed = bool(p.flags & peer_info::seed);
	o.utp = bool(p.flags & peer_info::utp_socket);
	o.rc4 = bool(p.flags & peer_info::rc4_encrypted);
	o.encrypted = bool(p.flags & (peer_info::rc4_encrypted | peer_info::plaintext_encrypted));
	o.source = static_cast<std::uint32_t>(static_cast<std::uint8_t>(p.source));
	o.down = p.total_download;
	o.up = p.total_upload;
	o.down_rate = p.payload_down_speed;
	o.up_rate = p.payload_up_speed;
	o.pieces = p.num_pieces;
	o.errors = p.num_hashfails + p.failcount;
	return o;
}

LtResume remembered(std::uint32_t const id, lt::add_torrent_params const& p)
{
	LtResume o{};
	o.id = id;
	o.have = bytes(p.have_pieces);
	o.pieces = static_cast<std::uint32_t>(p.have_pieces.size());
	for (auto const& [piece, blocks] : p.unfinished_pieces)
	{
		LtUnfinished u{};
		u.piece = static_cast<std::uint32_t>(static_cast<int>(piece));
		u.blocks = bytes(blocks);
		u.count = static_cast<std::uint32_t>(blocks.size());
		o.unfinished.push_back(std::move(u));
	}
	if (p.ti)
	{
		auto const info = p.ti->info_section();
		o.info = bytes(info.data(), static_cast<std::size_t>(info.size()));
	}
	return o;
}
}

LtSession::LtSession(LtSettings const& settings, rust::Slice<std::uint8_t const> dht, rust::Box<DiskBridge> disk, rust::Box<Waker> waker)
{
	check_layout();
	lt::session_params params;
	if (!dht.empty())
	{
		lt::error_code ec;
		lt::bdecode_node node;
		lt::span<char const> const data(reinterpret_cast<char const*>(dht.data()), static_cast<std::ptrdiff_t>(dht.size()));
		if (lt::bdecode(data.data(), data.data() + data.size(), node, ec) == 0)
			params.dht_state = lt::read_session_params(node, lt::session::save_dht_state).dht_state;
	}
	params.settings = pack(settings);
	params.flags = lt::session::paused;
	auto const bridge = std::make_shared<rust::Box<DiskBridge>>(std::move(disk));
	params.disk_io_constructor = [bridge](lt::io_context& ios, lt::settings_interface const&, lt::counters&)
		{ return make_disk(ios, bridge); };
	m_session = std::make_unique<lt::session>(std::move(params));
	one_class_for_all(*m_session);
	m_session->add_extension(&watch);
	auto const bell = std::make_shared<rust::Box<Waker>>(std::move(waker));
	m_session->set_alert_notify([bell] { (*bell)->wake(); });
}

LtSession::~LtSession() = default;

lt::session& LtSession::session() const
{
	if (!m_session) throw std::runtime_error("the session is closed");
	return *m_session;
}

lt::torrent_handle LtSession::handle(std::uint32_t const id) const
{
	std::lock_guard<std::recursive_mutex> const lock(m_mutex);
	auto const found = m_torrents.find(id);
	if (found == m_torrents.end()) throw std::out_of_range("no such torrent");
	return found->second;
}

#define SESSION std::lock_guard<std::recursive_mutex> const lock(m_mutex); auto& s = session()

void LtSession::apply(LtSettings const& settings) const { SESSION; s.apply_settings(pack(settings)); }
void LtSession::reopen_network() const { SESSION; s.reopen_network_sockets(); }
void LtSession::pause() const { SESSION; s.pause(); }
void LtSession::resume() const { SESSION; s.resume(); }
void LtSession::post_updates() const { SESSION; s.post_torrent_updates({}); }
void LtSession::post_stats() const { SESSION; s.post_session_stats(); }

void LtSession::set_filter(rust::Slice<LtRange const> const blocked) const
{
	lt::ip_filter f;
	for (auto const& r : blocked) f.add_rule(address(r.first, r.v6), address(r.last, r.v6), lt::ip_filter::blocked);
	SESSION;
	s.set_ip_filter(std::move(f));
}

void LtSession::add(LtAdd const& a) const
{
	lt::add_torrent_params p;
	if (!a.torrent.empty())
	{
		lt::load_torrent_limits limits;
		limits.max_buffer_size = static_cast<int>(std::min<std::uint64_t>(a.limits.bytes, 0x7fffffff));
		limits.max_pieces = static_cast<int>(a.limits.pieces);
		limits.max_decode_depth = static_cast<int>(a.limits.depth);
		limits.max_decode_tokens = static_cast<int>(a.limits.tokens);
		lt::span<char const> const data(reinterpret_cast<char const*>(a.torrent.data()), static_cast<std::ptrdiff_t>(a.torrent.size()));
		p = lt::load_torrent_buffer(data, limits);
	}
	else
	{
		if (a.v1.size() == 20) p.info_hashes.v1.assign(reinterpret_cast<char const*>(a.v1.data()));
		if (a.v2.size() == 32) p.info_hashes.v2.assign(reinterpret_cast<char const*>(a.v2.data()));
	}
	// Whatever the torrent names itself would be asked outside the app's network rules.
	p.trackers.clear();
	p.tracker_tiers.clear();
	p.url_seeds.clear();
	p.dht_nodes.clear();
	p.renamed_files.clear();
	p.peers.clear();
	p.save_path = "unused";
	p.userdata = mark(a.id);
	p.total_uploaded = 0;
	p.total_downloaded = 0;
	p.upload_limit = a.up;
	p.download_limit = a.down;
	p.max_connections = a.connections;
	p.flags = flags::update_subscribe | flags::apply_ip_filter | flags::duplicate_is_error;
	if (a.paused) p.flags |= flags::paused;
	if (a.sequential) p.flags |= flags::sequential_download;
	if (a.stop_when_ready) p.flags |= flags::stop_when_ready;
	if (a.listing) p.flags |= flags::default_dont_download;
	if (a.private_torrent) p.flags |= flags::disable_dht | flags::disable_lsd | flags::disable_pex;
	for (auto const v : a.priorities) p.file_priorities.push_back(lt::download_priority_t(v));
	if (!a.have.empty())
		p.have_pieces = lt::typed_bitfield<lt::piece_index_t>(bits(a.have, a.pieces));
	for (auto const& u : a.unfinished)
		p.unfinished_pieces.emplace(lt::piece_index_t(static_cast<int>(u.piece)), bits(u.blocks, u.count));
	for (auto const& e : a.peers) p.peers.push_back(endpoint(e));
	SESSION;
	s.async_add_torrent(std::move(p));
}

void LtSession::remove(std::uint32_t const id) const
{
	SESSION;
	s.remove_torrent(handle(id));
	m_torrents.erase(id);
}

void LtSession::pause_torrent(std::uint32_t const id) const { handle(id).pause(); }
void LtSession::resume_torrent(std::uint32_t const id) const { handle(id).resume(); }
void LtSession::recheck(std::uint32_t const id) const { handle(id).force_recheck(); }
void LtSession::set_connections(std::uint32_t const id, std::int32_t const most) const { handle(id).set_max_connections(most); }
void LtSession::dht_announce(std::uint32_t const id) const { handle(id).force_dht_announce(); }
void LtSession::post_map(std::uint32_t const id) const { handle(id).post_status(lt::torrent_handle::query_pieces); }
void LtSession::post_peers(std::uint32_t const id) const { handle(id).post_peer_info(); }
void LtSession::post_files(std::uint32_t const id) const { handle(id).post_file_progress(lt::torrent_handle::piece_granularity); }
void LtSession::post_parts(std::uint32_t const id) const { handle(id).post_download_queue(); }
void LtSession::post_availability(std::uint32_t const id) const { handle(id).post_piece_availability(); }

void LtSession::set_priorities(std::uint32_t const id, rust::Slice<std::uint8_t const> const files) const
{
	std::vector<lt::download_priority_t> list;
	for (auto const v : files) list.emplace_back(v);
	handle(id).prioritize_files(list);
}

void LtSession::set_piece_priorities(std::uint32_t const id, rust::Slice<std::uint32_t const> const pieces, std::uint8_t const priority) const
{
	std::vector<std::pair<lt::piece_index_t, lt::download_priority_t>> list;
	for (auto const p : pieces) list.emplace_back(lt::piece_index_t(static_cast<int>(p)), lt::download_priority_t(priority));
	handle(id).prioritize_pieces(list);
}

void LtSession::set_limits(std::uint32_t const id, std::int32_t const down, std::int32_t const up) const
{
	auto const h = handle(id);
	h.set_download_limit(down);
	h.set_upload_limit(up);
}

void LtSession::set_sequential(std::uint32_t const id, bool const on) const
{ handle(id).set_flags(on ? flags::sequential_download : lt::torrent_flags_t{}, flags::sequential_download); }

void LtSession::set_stop_when_ready(std::uint32_t const id, bool const on) const
{ handle(id).set_flags(on ? flags::stop_when_ready : lt::torrent_flags_t{}, flags::stop_when_ready); }

void LtSession::connect_peers(std::uint32_t const id, rust::Slice<LtEndpoint const> const peers
	, std::uint8_t const source) const
{
	auto const h = handle(id);
	// Without pex_encryption a peer is greeted plainly first, unless the settings allow only encrypted connections.
	auto const how = lt::pex_utp | lt::pex_holepunch;
	for (auto const& e : peers) h.connect_peer(endpoint(e), lt::peer_source_flags_t(source), how);
}

void LtSession::save_resume(std::uint32_t const id, bool const with_info, bool const only_if_changed) const
{
	lt::resume_data_flags_t f{};
	if (with_info) f |= lt::torrent_handle::save_info_dict;
	if (only_if_changed) f |= lt::torrent_handle::only_if_modified;
	handle(id).save_resume_data(f);
}

rust::Vec<std::uint8_t> LtSession::dht_state() const
{
	SESSION;
	auto const saved = lt::write_session_params_buf(s.session_state(lt::session::save_dht_state), lt::session::save_dht_state);
	return bytes(saved.data(), saved.size());
}

void LtSession::close() const
{
	std::unique_ptr<lt::session> closing;
	{
		std::lock_guard<std::recursive_mutex> const lock(m_mutex);
		m_torrents.clear();
		closing = std::move(m_session);
	}
	if (!closing) return;
	lt::session_proxy const proxy = closing->abort();
	closing.reset();
}

LtBatch LtSession::drain() const
{
	LtBatch out{};
	SESSION;
	std::vector<lt::alert*> alerts;
	s.pop_alerts(&alerts);
	for (auto* const a : alerts) read(a, out);
	return out;
}

void LtSession::read(lt::alert* const a, LtBatch& out) const
{
	using namespace lt;
	auto const id = [](torrent_alert const& t) { return id_of(t.handle.userdata()); };
	auto const plain = [&](LtEventKind const kind, torrent_alert const& t) { out.events.push_back(event(kind, id(t))); };

	if (auto const* u = alert_cast<state_update_alert>(a))
	{
		out.updated = true;
		for (auto const& s : u->status) out.states.push_back(state(s));
	}
	else if (auto const* t = alert_cast<add_torrent_alert>(a))
	{
		auto const key = id_of(t->params.userdata);
		if (!t->error) m_torrents[key] = t->handle;
		out.events.push_back(trouble(LtEventKind::Added, key, t->error, -1, {}));
	}
	else if (auto const* t = alert_cast<torrent_removed_alert>(a))
		out.events.push_back(event(LtEventKind::Removed, id_of(t->userdata)));
	else if (auto const* t = alert_cast<torrent_checked_alert>(a)) plain(LtEventKind::Checked, *t);
	else if (auto const* t = alert_cast<torrent_paused_alert>(a)) plain(LtEventKind::Paused, *t);
	else if (auto const* t = alert_cast<torrent_resumed_alert>(a)) plain(LtEventKind::Resumed, *t);
	else if (auto const* t = alert_cast<torrent_finished_alert>(a)) plain(LtEventKind::Finished, *t);
	else if (auto const* t = alert_cast<metadata_received_alert>(a)) plain(LtEventKind::Metadata, *t);
	else if (auto const* t = alert_cast<file_prio_alert>(a))
		out.events.push_back(trouble(LtEventKind::PrioritiesSet, id(*t), t->error, static_cast<int>(t->op), {}));
	else if (auto const* t = alert_cast<metadata_failed_alert>(a))
		out.events.push_back(trouble(LtEventKind::MetadataFailed, id(*t), t->error, -1, {}));
	else if (auto const* t = alert_cast<torrent_error_alert>(a))
		out.events.push_back(trouble(LtEventKind::TorrentError, id(*t), t->error, -1, t->filename()));
	else if (auto const* t = alert_cast<file_error_alert>(a))
		out.events.push_back(trouble(LtEventKind::FileError, id(*t), t->error, static_cast<int>(t->op), t->filename()));
	else if (auto const* t = alert_cast<save_resume_data_alert>(a)) out.resumes.push_back(remembered(id(*t), t->params));
	else if (auto const* t = alert_cast<save_resume_data_failed_alert>(a))
		out.events.push_back(trouble(LtEventKind::ResumeFailed, id(*t), t->error, -1, {}));
	else if (auto const* t = alert_cast<peer_info_alert>(a))
	{
		LtPeers list{};
		list.id = id(*t);
		for (auto const& p : t->peer_info) list.peers.push_back(peer(p));
		out.peers.push_back(std::move(list));
	}
	else if (auto const* t = alert_cast<file_progress_alert>(a))
	{
		LtFiles list{};
		list.id = id(*t);
		for (auto const n : t->files) list.bytes.push_back(n);
		out.files.push_back(std::move(list));
	}
	else if (auto const* t = alert_cast<piece_info_alert>(a))
	{
		LtParts list{};
		list.id = id(*t);
		for (auto const& p : t->piece_info)
		{
			LtPart part{};
			part.piece = static_cast<std::uint32_t>(static_cast<int>(p.piece_index));
			part.blocks = static_cast<std::uint32_t>(p.blocks_in_piece);
			part.finished = static_cast<std::uint32_t>(p.finished);
			part.writing = static_cast<std::uint32_t>(p.writing);
			for (int i = 0; i < p.blocks_in_piece; ++i)
				if (p.blocks[i].state >= block_info::writing) part.bytes += static_cast<std::uint32_t>(p.blocks[i].block_size);
			list.parts.push_back(part);
		}
		out.parts.push_back(std::move(list));
	}
	else if (auto const* t = alert_cast<piece_availability_alert>(a))
	{
		LtAvailability list{};
		list.id = id(*t);
		for (auto const n : t->piece_availability) list.counts.push_back(n);
		out.availability.push_back(std::move(list));
	}
	else if (auto const* t = alert_cast<session_stats_alert>(a))
	{
		out.counters.clear();
		for (auto const n : t->counters()) out.counters.push_back(n);
	}
	else if (auto const* t = alert_cast<listen_succeeded_alert>(a))
	{
		LtEvent e = event(LtEventKind::Listening, 0);
		e.endpoint = endpoint(t->address, t->port);
		e.utp = t->socket_type == socket_type_t::utp;
		out.events.push_back(std::move(e));
	}
	else if (auto const* t = alert_cast<listen_failed_alert>(a))
	{
		LtEvent e = trouble(LtEventKind::ListenFailed, 0, t->error, static_cast<int>(t->op), t->listen_interface());
		e.endpoint = endpoint(t->address, t->port);
		e.utp = t->socket_type == socket_type_t::utp;
		out.events.push_back(std::move(e));
	}
	else if (auto const* t = alert_cast<external_ip_alert>(a))
	{
		LtEvent e = event(LtEventKind::ExternalIp, 0);
		e.endpoint = endpoint(t->external_address, 0);
		out.events.push_back(std::move(e));
	}
	else if (auto const* t = alert_cast<portmap_alert>(a))
	{
		LtEvent e = event(LtEventKind::PortMapped, 0);
		e.number = t->external_port;
		e.utp = t->map_protocol == portmap_protocol::udp;
		out.events.push_back(std::move(e));
	}
	else if (auto const* t = alert_cast<portmap_error_alert>(a))
		out.events.push_back(trouble(LtEventKind::PortMapError, 0, t->error, -1, {}));
	else if (alert_cast<peer_blocked_alert>(a) != nullptr) out.events.push_back(event(LtEventKind::Blocked, 0));
	else if (alert_cast<alerts_dropped_alert>(a) != nullptr) out.events.push_back(event(LtEventKind::Dropped, 0));
	else if (auto const* t = alert_cast<socks5_alert>(a))
		out.events.push_back(trouble(LtEventKind::SocksError, 0, t->error, static_cast<int>(t->op), {}));
	else if (auto const* t = alert_cast<session_error_alert>(a))
		out.events.push_back(trouble(LtEventKind::SessionError, 0, t->error, -1, {}));
}

std::shared_ptr<LtSession> new_session(LtSettings const& settings, rust::Slice<std::uint8_t const> const dht
	, rust::Box<DiskBridge> disk, rust::Box<Waker> waker)
{ return std::make_shared<LtSession>(settings, dht, std::move(disk), std::move(waker)); }

std::int32_t metric(rust::Str const name) { return lt::find_metric_idx(view(name)); }
bool has_setting(rust::Str const name) { return lt::setting_by_name(view(name)) >= 0; }
rust::String version() { return text(lt::version()); }
}
