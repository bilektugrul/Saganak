#include "disk.h"
#include "saganak-lt/src/lib.rs.h"

#include <algorithm>
#include <atomic>
#include <cstring>

namespace saganak_lt
{
namespace
{
std::atomic<std::int64_t> out{0};

lt::error_code code_of(LtProblem const& p)
{
	namespace errc = boost::system::errc;
	switch (p.kind)
	{
		case LtDiskError::None: return {};
		case LtDiskError::Aborted: return boost::asio::error::operation_aborted;
		case LtDiskError::NotFound: return errc::make_error_code(errc::no_such_file_or_directory);
		case LtDiskError::NoSpace: return errc::make_error_code(errc::no_space_on_device);
		case LtDiskError::Short: return boost::asio::error::eof;
		default: break;
	}
	if (p.code == 0) return errc::make_error_code(errc::io_error);
	return lt::error_code(p.code, boost::system::system_category());
}

lt::storage_error problem(LtProblem const& p, lt::operation_t op)
{
	if (p.kind == LtDiskError::None) return {};
	return lt::storage_error(code_of(p), lt::file_index_t(p.file), op);
}

std::uint32_t number(lt::storage_index_t s) { return static_cast<std::uint32_t>(s); }
std::uint32_t number(lt::piece_index_t p) { return static_cast<std::uint32_t>(static_cast<int>(p)); }

class Disk final : public lt::disk_interface, lt::buffer_allocator_interface
{
public:
	Disk(lt::io_context& ios, std::shared_ptr<rust::Box<DiskBridge>> bridge)
		: m_host(std::make_shared<DiskHost>(ios))
		, m_bridge(std::move(bridge))
	{
		pool().start(m_host);
	}

	~Disk() override { m_host->leave(); }

	lt::storage_holder new_torrent(lt::storage_params const& p, std::shared_ptr<void> const&) override
	{
		LtLayout layout;
		std::copy_n(reinterpret_cast<std::uint8_t const*>(p.info_hash.data()), 20, layout.hash.begin());
		layout.piece_len = static_cast<std::uint32_t>(p.files.piece_length());
		layout.total = static_cast<std::uint64_t>(p.files.total_size());
		for (auto const i : p.files.file_range())
			layout.sizes.push_back(static_cast<std::uint64_t>(p.files.file_size(i)));

		auto const free = std::find(m_used.begin(), m_used.end(), false);
		auto const at = static_cast<std::uint32_t>(free - m_used.begin());
		if (free == m_used.end()) m_used.push_back(true);
		else *free = true;
		pool().open(at, std::move(layout));
		return lt::storage_holder(lt::storage_index_t(at), *this);
	}

	void remove_torrent(lt::storage_index_t const s) override
	{
		m_used[number(s)] = false;
		pool().close(number(s));
	}

	void async_read(lt::storage_index_t const s, lt::peer_request const& r
		, std::function<void(lt::disk_buffer_holder, lt::storage_error const&)> handler, lt::disk_job_flags_t) override
	{
		auto const job = m_host->wait([this, h = std::move(handler)](LtAnswer& a)
		{
			if (a.problem.kind != LtDiskError::None)
				return h(lt::disk_buffer_holder(), problem(a.problem, lt::operation_t::file_read));
			auto* const buffer = new char[std::max<std::size_t>(a.data.size(), lt::default_block_size)];
			++out;
			std::memcpy(buffer, a.data.data(), a.data.size());
			h(lt::disk_buffer_holder(*this, buffer), lt::storage_error());
		});
		pool().read(job, number(s), number(r.piece), static_cast<std::uint32_t>(r.start), static_cast<std::uint32_t>(r.length));
	}

	bool async_write(lt::storage_index_t const s, lt::peer_request const& r, char const* buf
		, std::shared_ptr<lt::disk_observer> o, std::function<void(lt::storage_error const&)> handler
		, lt::disk_job_flags_t) override
	{
		auto const job = m_host->wait([h = std::move(handler)](LtAnswer& a)
			{ h(problem(a.problem, lt::operation_t::file_write)); });
		rust::Slice<std::uint8_t const> const data(reinterpret_cast<std::uint8_t const*>(buf), static_cast<std::size_t>(r.length));
		bool const full = pool().write(job, number(s), number(r.piece), static_cast<std::uint32_t>(r.start), data);
		if (full && o) m_host->tell_when_drained(o);
		return full;
	}

	void async_hash(lt::storage_index_t const s, lt::piece_index_t const piece, lt::span<lt::sha256_hash> v2
		, lt::disk_job_flags_t const flags
		, std::function<void(lt::piece_index_t, lt::sha1_hash const&, lt::storage_error const&)> handler) override
	{
		auto const job = m_host->wait([piece, v2, h = std::move(handler)](LtAnswer& a)
		{
			lt::sha1_hash hash;
			if (a.data.size() == 20) hash.assign(reinterpret_cast<char const*>(a.data.data()));
			auto const blocks = std::min<std::size_t>(a.more.size() / 32, static_cast<std::size_t>(v2.size()));
			for (std::size_t i = 0; i < blocks; ++i)
				v2[static_cast<std::ptrdiff_t>(i)].assign(reinterpret_cast<char const*>(a.more.data() + i * 32));
			h(piece, hash, problem(a.problem, lt::operation_t::file_read));
		});
		pool().hash(job, number(s), number(piece), bool(flags & lt::disk_interface::v1_hash), static_cast<std::uint32_t>(v2.size()));
	}

	void async_hash2(lt::storage_index_t const s, lt::piece_index_t const piece, int const offset, lt::disk_job_flags_t
		, std::function<void(lt::piece_index_t, lt::sha256_hash const&, lt::storage_error const&)> handler) override
	{
		auto const job = m_host->wait([piece, h = std::move(handler)](LtAnswer& a)
		{
			lt::sha256_hash hash;
			if (a.more.size() == 32) hash.assign(reinterpret_cast<char const*>(a.more.data()));
			h(piece, hash, problem(a.problem, lt::operation_t::file_read));
		});
		pool().hash2(job, number(s), number(piece), static_cast<std::uint32_t>(offset));
	}

	void async_check_files(lt::storage_index_t const s, lt::add_torrent_params const* resume
		, lt::aux::vector<std::string, lt::file_index_t>
		, std::function<void(lt::status_t, lt::storage_error const&)> handler) override
	{
		auto const job = m_host->wait([h = std::move(handler)](LtAnswer& a)
		{
			auto const status = a.status == 1 ? lt::disk_status::need_full_check
				: a.status == 2 ? lt::disk_status::fatal_disk_error
				: lt::status_t{};
			h(status, problem(a.problem, lt::operation_t::file_stat));
		});
		rust::Vec<std::uint8_t> have;
		if (resume != nullptr && !resume->have_pieces.empty())
		{
			auto const* const bits = reinterpret_cast<std::uint8_t const*>(resume->have_pieces.data());
			std::copy_n(bits, resume->have_pieces.num_bytes(), std::back_inserter(have));
		}
		pool().check(job, number(s), resume != nullptr, std::move(have));
	}

	void async_stop_torrent(lt::storage_index_t const s, std::function<void()> handler) override { stop(s, std::move(handler)); }
	void async_release_files(lt::storage_index_t const s, std::function<void()> handler) override { stop(s, std::move(handler)); }

	void async_clear_piece(lt::storage_index_t const s, lt::piece_index_t const piece
		, std::function<void(lt::piece_index_t)> handler) override
	{
		auto const job = m_host->wait([piece, h = std::move(handler)](LtAnswer&) { h(piece); });
		pool().clear(job, number(s), number(piece));
	}

	void async_set_file_priority(lt::storage_index_t, lt::aux::vector<lt::download_priority_t, lt::file_index_t> prio
		, std::function<void(lt::storage_error const&, lt::aux::vector<lt::download_priority_t, lt::file_index_t>)> handler) override
	{
		later([prio = std::move(prio), h = std::move(handler)](LtAnswer&) { h(lt::storage_error(), prio); });
	}

	// The app moves, renames and deletes files itself.
	void async_move_storage(lt::storage_index_t, std::string p, lt::move_flags_t
		, std::function<void(lt::status_t, std::string const&, lt::storage_error const&)> handler) override
	{
		later([p = std::move(p), h = std::move(handler)](LtAnswer&) { h(lt::disk_status::fatal_disk_error, p, refused()); });
	}
	void async_rename_file(lt::storage_index_t, lt::file_index_t const i, std::string name
		, std::function<void(std::string const&, lt::file_index_t, lt::storage_error const&)> handler) override
	{
		later([i, name = std::move(name), h = std::move(handler)](LtAnswer&) { h(name, i, refused()); });
	}
	void async_delete_files(lt::storage_index_t, lt::remove_flags_t
		, std::function<void(lt::storage_error const&)> handler) override
	{
		later([h = std::move(handler)](LtAnswer&) { h(refused()); });
	}

	void update_stats_counters(lt::counters&) const override {}
	std::vector<lt::open_file_state> get_status(lt::storage_index_t) const override { return {}; }
	void submit_jobs() override {}
	void settings_updated() override {}

	void abort(bool) override
	{
		pool().abort();
		m_host->abort();
	}

private:
	void free_disk_buffer(char* b) override
	{
		delete[] b;
		--out;
	}
	void free_multiple_buffers(lt::span<char*> buffers) override
	{
		for (auto* const b : buffers) free_disk_buffer(b);
	}

	DiskBridge const& pool() const { return **m_bridge; }

	void stop(lt::storage_index_t const s, std::function<void()> handler)
	{
		auto const job = m_host->wait([h = std::move(handler)](LtAnswer&) { if (h) h(); });
		pool().stop(job, number(s));
	}

	// Never from inside the call that asked: libtorrent isn't ready for the answer yet.
	void later(DiskHost::handler h)
	{
		rust::Vec<LtAnswer> answers;
		answers.push_back(LtAnswer{m_host->wait(std::move(h)), LtProblem{LtDiskError::None, 0, -1}, {}, {}, 0});
		m_host->done(std::move(answers));
	}

	static lt::storage_error refused()
	{
		return {boost::system::errc::make_error_code(boost::system::errc::operation_not_supported)
			, lt::file_index_t(-1), lt::operation_t::unknown};
	}

	std::shared_ptr<DiskHost> m_host;
	std::shared_ptr<rust::Box<DiskBridge>> m_bridge;
	std::vector<bool> m_used;
};
}

std::int64_t buffers_out() { return out; }

DiskHost::DiskHost(lt::io_context& ios)
	: m_ios(&ios)
	, m_guard(std::make_unique<boost::asio::executor_work_guard<lt::io_context::executor_type>>(ios.get_executor()))
{}

std::shared_ptr<DiskHost> DiskHost::self() const { return std::const_pointer_cast<DiskHost>(shared_from_this()); }

void DiskHost::done(rust::Vec<LtAnswer> answers) const
{
	auto const list = std::make_shared<rust::Vec<LtAnswer>>(std::move(answers));
	std::lock_guard<std::mutex> const lock(m_mutex);
	if (m_ios == nullptr) return;
	boost::asio::post(*m_ios, [host = self(), list] { host->run(*list); });
}

void DiskHost::drained() const
{
	std::lock_guard<std::mutex> const lock(m_mutex);
	if (m_ios == nullptr) return;
	boost::asio::post(*m_ios, [host = self()]
	{
		auto const observers = std::move(host->m_observers);
		host->m_observers.clear();
		for (auto const& o : observers)
			if (auto const peer = o.lock()) peer->on_disk();
	});
}

std::uint64_t DiskHost::wait(handler h)
{
	auto const job = m_next++;
	m_waiting.emplace(job, std::move(h));
	return job;
}

void DiskHost::tell_when_drained(std::shared_ptr<lt::disk_observer> const& observer) { m_observers.push_back(observer); }

void DiskHost::run(rust::Vec<LtAnswer>& answers)
{
	for (auto& answer : answers)
	{
		auto const found = m_waiting.find(answer.job);
		if (found == m_waiting.end()) continue;
		auto const h = std::move(found->second);
		m_waiting.erase(found);
		h(answer);
	}
	let_go();
}

void DiskHost::abort()
{
	m_aborted = true;
	let_go();
}

void DiskHost::let_go()
{
	if (m_aborted && m_waiting.empty()) m_guard.reset();
}

void DiskHost::leave()
{
	std::lock_guard<std::mutex> const lock(m_mutex);
	m_guard.reset();
	m_ios = nullptr;
}

std::unique_ptr<lt::disk_interface> make_disk(lt::io_context& ios, std::shared_ptr<rust::Box<DiskBridge>> bridge)
{
	return std::make_unique<Disk>(ios, std::move(bridge));
}
}
