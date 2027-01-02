#include "deps.h"

// The sizes the library was built with; the bridge compares them with its own before it opens a session.
extern "C" unsigned long long saganak_lt_layout(int which)
{
	switch (which)
	{
		case 0: return sizeof(lt::settings_pack);
		case 1: return sizeof(lt::add_torrent_params);
		case 2: return sizeof(lt::torrent_status);
		case 3: return sizeof(lt::session_params);
		case 4: return sizeof(lt::peer_info);
		case 5: return LIBTORRENT_VERSION_NUM;
		default: return 0;
	}
}
