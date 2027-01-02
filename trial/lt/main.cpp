// libtorrent alone, without the app: downloads what a plan says and writes the same lines as the other engine, or
// seeds for the scenarios that need µTP or encrypted peers.
//
// lt get <plan> <rows> | lt seed <plan>

#include "deps.h"
#include "watch.h"
#include <libtorrent/pread_disk_io.hpp>

#include <algorithm>
#include <chrono>
#include <csignal>
#include <cstdio>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <map>
#include <sstream>
#include <stdexcept>
#include <thread>

namespace
{
using clock_type = std::chrono::steady_clock;

struct Torrent
{
	std::string file;
	std::vector<lt::tcp::endpoint> peers;
};

struct Plan
{
	std::string out;
	int seconds = 60;
	bool stays = false;
	int connections = 200;
	// How many more connections a torrent may have while addresses are only being tried.
	int room = 0;
	bool details = false;
	bool watch = false;
	// Peers are greeted without encryption first.
	bool plain = false;
	// Settings that change after so many seconds.
	int later = 0;
	lt::settings_pack changes;
	lt::settings_pack settings;
	std::vector<Torrent> torrents;
	std::vector<std::string> listen;
};

lt::tcp::endpoint endpoint(std::string const& text)
{
	auto const colon = text.rfind(':');
	return {lt::make_address(text.substr(0, colon)), static_cast<std::uint16_t>(std::stoi(text.substr(colon + 1)))};
}

int setting(std::string const& name)
{
	int const n = lt::setting_by_name(name);
	if (n < 0) throw std::runtime_error("no such setting: " + name);
	return n;
}

Plan read(char const* path)
{
	Plan plan;
	std::ifstream in(path);
	if (!in) throw std::runtime_error("no plan");
	for (std::string line; std::getline(in, line);)
	{
		std::istringstream words(line);
		std::string key, name, value;
		words >> key;
		if (key == "out") words >> plan.out;
		else if (key == "seconds") words >> plan.seconds;
		else if (key == "stays") plan.stays = true;
		else if (key == "connections") words >> plan.connections;
		else if (key == "room") words >> plan.room;
		else if (key == "details") plan.details = true;
		else if (key == "watch") plan.watch = true;
		else if (key == "plain") plan.plain = true;
		else if (key == "later") words >> plan.later;
		else if (key == "then-int") { int n; words >> name >> n; plan.changes.set_int(setting(name), n); }
		else if (key == "then-bool") { int n; words >> name >> n; plan.changes.set_bool(setting(name), n != 0); }
		else if (key == "listen") { words >> name; plan.listen.push_back(name); }
		else if (key == "int") { int n; words >> name >> n; plan.settings.set_int(setting(name), n); }
		else if (key == "bool") { int n; words >> name >> n; plan.settings.set_bool(setting(name), n != 0); }
		else if (key == "text") { words >> name >> value; plan.settings.set_str(setting(name), value); }
		else if (key == "torrent")
		{
			Torrent t;
			words >> t.file;
			while (words >> value) t.peers.push_back(endpoint(value));
			plan.torrents.push_back(std::move(t));
		}
	}
	return plan;
}

std::unique_ptr<lt::session> open(lt::settings_pack const& settings)
{
	lt::session_params params;
	params.settings = settings;
	params.disk_io_constructor = lt::pread_disk_io_constructor;
	auto session = std::make_unique<lt::session>(std::move(params));
	lt::ip_filter all;
	all.add_rule(lt::make_address("0.0.0.0"), lt::make_address("255.255.255.255")
		, 1u << static_cast<std::uint32_t>(lt::session::global_peer_class_id));
	session->set_peer_class_filter(all);
	return session;
}

lt::add_torrent_params torrent(std::string const& file, std::string const& folder)
{
	lt::add_torrent_params p = lt::load_torrent_file(file);
	p.save_path = folder;
	p.flags &= ~(lt::torrent_flags::auto_managed | lt::torrent_flags::paused);
	return p;
}

long long cpu_ms()
{
	std::ifstream in("/proc/self/stat");
	std::string stat((std::istreambuf_iterator<char>(in)), {});
	std::istringstream rest(stat.substr(stat.rfind(')') + 1));
	std::string skipped;
	for (int i = 0; i < 11; ++i) rest >> skipped;
	long long user = 0, system = 0;
	rest >> user >> system;
	return (user + system) * 10;
}

long long rss()
{
	std::ifstream in("/proc/self/statm");
	long long size = 0, resident = 0;
	in >> size >> resident;
	return resident * 4096;
}

struct Look
{
	long long piece = 0, have = 0, down = 0;
	int connected = 0, connections = 0;
	bool finished = false;
};

// Which side ended a connection, when and why; the time is the "at" of the rows.
void tell(lt::alert* const a)
{
	if (a->category() & lt::alert_category::error) std::cerr << a->message() << '\n';
	if (lt::alert_cast<lt::peer_disconnected_alert>(a) == nullptr && lt::alert_cast<lt::peer_error_alert>(a) == nullptr
		&& lt::alert_cast<lt::peer_connect_alert>(a) == nullptr) return;
	std::cerr << std::chrono::duration_cast<std::chrono::milliseconds>(
		std::chrono::system_clock::now().time_since_epoch()).count() << ' ' << a->message() << '\n';
}

// The app asks this way too: nothing waits for the network thread while it works.
void look(lt::session& session, std::map<lt::torrent_handle, Look>& looks)
{
	session.post_torrent_updates({});
	auto const until = clock_type::now() + std::chrono::milliseconds(200);
	for (bool told = false; !told && clock_type::now() < until;)
	{
		session.wait_for_alert(std::chrono::milliseconds(50));
		std::vector<lt::alert*> alerts;
		session.pop_alerts(&alerts);
		for (auto* const a : alerts)
		{
			tell(a);
			auto const* const update = lt::alert_cast<lt::state_update_alert>(a);
			if (update == nullptr) continue;
			told = true;
			for (auto const& s : update->status)
			{
				auto& l = looks[s.handle];
				l.have = std::min<long long>(s.num_pieces * l.piece, s.total);
				l.down = s.download_payload_rate;
				l.connected = s.num_peers;
				l.connections = s.num_connections;
				l.finished = s.is_finished;
			}
		}
	}
}

void complain(lt::session& session)
{
	std::vector<lt::alert*> alerts;
	session.pop_alerts(&alerts);
	for (auto* const a : alerts) tell(a);
}

int get(Plan const& plan, char const* path)
{
	auto const session = open(plan.settings);
	if (plan.watch) session->add_extension(&saganak_lt::watch);
	std::FILE* const rows = std::fopen(path, "w");
	if (rows == nullptr) throw std::runtime_error("the rows can't be written");
	auto const start = clock_type::now();
	std::map<lt::torrent_handle, Look> looks;
	for (auto const& t : plan.torrents)
	{
		auto const folder = plan.torrents.size() == 1 ? plan.out + "/data" : plan.out + "/data/" + std::to_string(looks.size());
		std::filesystem::create_directories(folder);
		auto p = torrent(t.file, folder);
		p.max_connections = plan.connections;
		auto const piece = p.ti->piece_length();
		auto const h = session->add_torrent(std::move(p));
		looks[h].piece = piece;
		auto const how = lt::pex_utp | lt::pex_holepunch | (plan.plain ? lt::pex_flags_t{} : lt::pex_encryption);
		for (auto const& peer : t.peers) h.connect_peer(peer, lt::peer_info::tracker, how);
	}
	bool changed = plan.later == 0;
	for (;;)
	{
		if (!changed && clock_type::now() - start >= std::chrono::seconds(plan.later))
		{
			session->apply_settings(plan.changes);
			changed = true;
		}
		look(*session, looks);
		long long have = 0, down = 0;
		int connected = 0, connecting = 0, encrypted = 0, utp = 0;
		bool finished = true;
		for (auto const& [h, l] : looks)
		{
			have += l.have;
			down += l.down;
			connected += l.connected;
			connecting += l.connections - l.connected;
			finished = finished && l.finished;
			if (plan.room > 0) h.set_max_connections(plan.connections + std::min(l.connections - l.connected, plan.room));
			if (!plan.details) continue;
			std::vector<lt::peer_info> peers;
			h.get_peer_info(peers);
			for (auto const& p : peers)
			{
				encrypted += bool(p.flags & lt::peer_info::rc4_encrypted);
				utp += bool(p.flags & lt::peer_info::utp_socket);
			}
		}
		auto const ms = std::chrono::duration_cast<std::chrono::milliseconds>(clock_type::now() - start).count();
		auto const at = std::chrono::duration_cast<std::chrono::milliseconds>(
			std::chrono::system_clock::now().time_since_epoch()).count();
		std::fprintf(rows, "{\"ms\": %lld, \"at\": %lld, \"have\": %lld, \"down_bps\": %lld, \"connected\": %d, \"connecting\": %d"
			", \"cpu_ms\": %lld, \"rss\": %lld, \"encrypted\": %d, \"utp\": %d}\n"
			, static_cast<long long>(ms), static_cast<long long>(at), have, down, connected, connecting
			, cpu_ms(), rss(), encrypted, utp);
		if (ms >= plan.seconds * 1000LL || (finished && !plan.stays)) break;
		std::this_thread::sleep_for(std::chrono::milliseconds(500));
	}
	std::fclose(rows);
	// Nothing after the measurement matters.
	std::_Exit(0);
}

int seed(Plan const& plan)
{
	std::vector<std::unique_ptr<lt::session>> sessions;
	for (auto const& address : plan.listen)
	{
		auto settings = plan.settings;
		settings.set_str(lt::settings_pack::listen_interfaces, address);
		settings.set_str(lt::settings_pack::outgoing_interfaces, address.substr(0, address.rfind(':')));
		sessions.push_back(open(settings));
		auto p = torrent(plan.torrents.front().file, plan.out);
		p.flags |= lt::torrent_flags::seed_mode;
		sessions.back()->add_torrent(std::move(p));
	}
	std::cout << "ready " << std::chrono::duration_cast<std::chrono::milliseconds>(
		std::chrono::system_clock::now().time_since_epoch()).count() << std::endl;
	for (;;)
	{
		std::this_thread::sleep_for(std::chrono::seconds(1));
		for (auto const& s : sessions) complain(*s);
	}
}
}

int main(int argc, char** argv)
try
{
	std::string const what = argc > 2 ? argv[1] : "";
	if (what == "get" && argc == 4) return get(read(argv[2]), argv[3]);
	if (what == "seed") return seed(read(argv[2]));
	std::cerr << "lt get <plan> <rows> | lt seed <plan>\n";
	return 2;
}
catch (std::exception const& e)
{
	std::cerr << e.what() << '\n';
	return 1;
}
