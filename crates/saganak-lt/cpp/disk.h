#pragma once

#include "deps.h"
#include "rust/cxx.h"

#include <cstdint>
#include <functional>
#include <memory>
#include <mutex>
#include <unordered_map>
#include <vector>

namespace saganak_lt
{
struct DiskBridge;
struct LtAnswer;

// Carries answers from the pool's threads to the network thread. It outlives the disk object, so a late answer meets
// `m_ios == nullptr` and not a dead session.
class DiskHost : public std::enable_shared_from_this<DiskHost>
{
public:
	using handler = std::function<void(LtAnswer&)>;

	explicit DiskHost(lt::io_context& ios);

	// From any thread.
	void done(rust::Vec<LtAnswer> answers) const;
	void drained() const;

	// From the network thread.
	std::uint64_t wait(handler h);
	void tell_when_drained(std::shared_ptr<lt::disk_observer> const& observer);
	void abort();
	void leave();

private:
	void run(rust::Vec<LtAnswer>& answers);
	void let_go();

	std::shared_ptr<DiskHost> self() const;

	mutable std::mutex m_mutex;
	lt::io_context* m_ios;

	std::unordered_map<std::uint64_t, handler> m_waiting;
	std::vector<std::weak_ptr<lt::disk_observer>> m_observers;
	// libtorrent lets go of its own guard while closing; without this one the last answers would never run.
	std::unique_ptr<boost::asio::executor_work_guard<lt::io_context::executor_type>> m_guard;
	std::uint64_t m_next = 1;
	bool m_aborted = false;
};

std::int64_t buffers_out();

std::unique_ptr<lt::disk_interface> make_disk(lt::io_context& ios, std::shared_ptr<rust::Box<DiskBridge>> bridge);
}
