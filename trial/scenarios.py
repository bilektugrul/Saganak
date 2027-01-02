#!/usr/bin/env python3
"""Writes what the trial runs: scenarios.py <folder> [names]. The same numbers come out every time.

<folder>/<scenario>/net.tsv      for net.sh
<folder>/<scenario>/peers.txt    for "trial peers", or seeds.txt for "lt seed"
<folder>/<scenario>/<engine>.txt what each engine does
<folder>/<scenario>/make.txt     the torrents to make: bytes, piece, seed, torrent, and a data file when one is needed
<folder>/<scenario>/runs.txt     the engines in the order they run, and under which name the result is kept
"""
import random
import sys
from pathlib import Path

SEED = 20270102
MB = 1 << 20
ROUNDS = 5

# What the app is going to give libtorrent on a computer.
DESKTOP = {
    "connections_limit": 560, "peer_connect_timeout": 4, "connection_speed": 30, "torrent_connect_boost": 60,
    "choking_algorithm": 0, "unchoke_slots_limit": 8, "request_queue_time": 3, "max_out_request_queue": 1500,
    "max_queued_disk_bytes": 64 * MB, "hashing_threads": 4, "checking_mem_usage": 1024,
}
QUIET = ["enable_dht", "enable_lsd", "enable_upnp", "enable_natpmp", "enable_ip_notifier"]
TCP_ONLY = ["enable_outgoing_utp", "enable_incoming_utp"]
UTP_ONLY = ["enable_outgoing_tcp", "enable_incoming_tcp"]
# Errors, peers, connections and states.
TELLING = 1 | 2 | 32 | 64
# One µTP attempt, given up after a second; otherwise TCP only has its turn after "peer_connect_timeout".
QUICK = {"utp_connect_timeout": 1000, "utp_syn_resends": 1}


def lt(off=(), **changes):
    return ([f"int {name} {value}" for name, value in {**DESKTOP, **changes}.items()]
            + [f"bool {name} 0" for name in [*QUIET, *off]] + ["bool no_connect_privileged_ports 1"])


def address(n):
    return f"10.77.{1 + n // 250}.{1 + n % 250}"


class Scenario:
    def __init__(self, folder, name, seconds):
        self.folder = folder / name
        self.folder.mkdir(parents=True, exist_ok=True)
        self.seconds, self.net, self.peers, self.made, self.runs = seconds, [], [], [], []

    def write(self, name, lines):
        (self.folder / name).write_text("".join(f"{line}\n" for line in lines), "utf-8")

    def make(self, total, piece, seed=SEED, name="main.torrent", data=""):
        self.made.append(f"{total} {piece} {seed} {self.folder / name} {data}".rstrip())
        return self.folder / name

    def peer(self, n, total, piece, kbit=0, delay=0, loss=0, shift="", seed=SEED, port=6881):
        line = (address(n), str(kbit), str(delay), str(loss))
        if line not in self.net:
            self.net.append(line)
        if kbit != "drop" and total:
            self.peers.append(f"{address(n)}:{port} {total} {piece} {seed} {shift}".rstrip())
        return f"{address(n)}:{port}"

    def engine(self, name, torrents, lines=()):
        self.write(f"{name}.txt", [f"seconds {self.seconds}", *lines, *(" ".join(map(str, t)) for t in torrents)])

    def done(self, engines, twice=(), rounds=ROUNDS):
        """Engines take turns, and who goes first too, so that a slower hour of the machine meets all of them."""
        for turn in range(rounds * (2 if twice else 1)):
            for engine in engines[::-1] if turn % 2 else engines:
                if turn < rounds or engine in twice:
                    self.runs.append(f"{engine} {engine}-{turn + 1}")
        self.write("net.tsv", ["\t".join(n) for n in self.net])
        self.write("make.txt", self.made)
        self.write("runs.txt", self.runs)
        if self.peers:
            self.write("peers.txt", self.peers)


def a(folder):
    s = Scenario(folder, "A", 180)
    torrent = ("torrent", s.make(2048 * MB, MB), s.peer(0, 2048 * MB, MB))
    s.engine("rqbit", [torrent])
    s.engine("lt", [torrent], lt(TCP_ONLY))
    s.done(["rqbit", "lt"])


def b(folder, name="B", only=None):
    s, dice = Scenario(folder, name, 240), random.Random(SEED)
    peers = [s.peer(n, 1024 * MB, MB, dice.randint(1000, 5000), dice.randint(20, 150)) for n in range(45)]
    peers += [s.peer(n, 0, 0, "drop") for n in range(45, 300)]
    dice.shuffle(peers)
    torrent = ("torrent", s.make(1024 * MB, MB), *peers)
    s.engine("rqbit", [torrent])
    s.engine("lt-1", [torrent], lt())
    s.engine("lt-2", [torrent], [*lt(), "room 60"])
    s.engine("lt-3", [torrent], lt(connection_speed=15))
    # None of the peers speaks µTP, which libtorrent tries first; in a real swarm most do.
    s.engine("lt-tcp", [torrent], [*lt(TCP_ONLY), "room 60"])
    s.engine("lt-quick", [torrent], [*lt(**QUICK), "room 60"])
    if only:
        s.done(only)
    else:
        s.done(["rqbit", "lt-1", "lt-2", "lt-3", "lt-tcp"], twice=["rqbit"])


def start(folder, name, modern):
    """How soon a crowd is at work. The modern one speaks µTP and encrypts as most clients do, the other neither."""
    s, dice = Scenario(folder, name, 240), random.Random(SEED)
    size = 0 if modern else 1024 * MB
    living = [s.peer(n, size, MB, dice.randint(1000, 5000), dice.randint(20, 150)) for n in range(45)]
    peers = living + [s.peer(n, 0, 0, "drop") for n in range(45, 300)]
    dice.shuffle(peers)
    if modern:
        main = s.make(1024 * MB, MB, data=folder / name / "data" / "content")
        s.write("seeds.txt", [f"out {folder / name / 'data'}", *(f"listen {p}" for p in living), f"torrent {main}",
                              *(f"bool {n} 0" for n in QUIET)])
    else:
        main = s.make(1024 * MB, MB)
    torrent = ("torrent", main, *peers)
    # Everybody is tried within two seconds; once the crowd is at work, new addresses are tried as slowly as before.
    fast = ["connections 350", "plain", "later 10", "then-int connection_speed 30"]
    s.engine("rqbit", [torrent])
    s.engine("lt-quick", [torrent], [*lt(**QUICK), "room 60"])
    s.engine("lt-fast", [torrent], [*lt(connection_speed=200, **QUICK), *fast])
    # TCP has the first try, and µTP those who didn't answer.
    s.engine("lt-late", [torrent],
             [*lt(["enable_outgoing_utp"], connection_speed=200, **QUICK), *fast, "then-bool enable_outgoing_utp 1"])
    s.engine("lt-fast-tcp", [torrent], [*lt(TCP_ONLY, connection_speed=200), *fast])
    s.done(["rqbit", "lt-quick", "lt-fast", "lt-late", "lt-fast-tcp"])


def w(folder):
    start(folder, "W", modern=False)


def x(folder):
    start(folder, "X", modern=True)


def c(folder):
    s, dice = Scenario(folder, "C", 300), random.Random(SEED)
    peers = [s.peer(n, 1024 * MB, MB, 4000, 40, shift=dice.randrange(60000)) for n in range(30)]
    torrent = ("torrent", s.make(1024 * MB, MB), *peers)
    s.engine("rqbit", [torrent])
    s.engine("lt", [torrent], [*lt(), "room 60"])
    s.engine("lt-tcp", [torrent], [*lt(TCP_ONLY), "room 60"])
    s.done(["rqbit", "lt", "lt-tcp"], twice=["rqbit"])


def d(folder):
    s = Scenario(folder, "D", 90)
    peer = s.peer(0, 0, 0, 200_000, 50, 1)
    main = s.make(512 * MB, MB, data=folder / "D" / "data" / "content")
    s.write("seeds.txt", [f"out {folder / 'D' / 'data'}", f"listen {peer}", f"torrent {main}", *(f"bool {n} 0" for n in QUIET)])
    for name, off in (("tcp", TCP_ONLY), ("utp", UTP_ONLY), ("both", ())):
        s.engine(f"lt-{name}", [("torrent", main, peer)], [*lt(off), "details"])
    s.done(["lt-tcp", "lt-utp", "lt-both"])


def silent(folder, name, seconds, loss, engines, rounds, resends=3):
    """One µTP peer behind a line that loses packets: how often the connection dies, and how long nobody notices."""
    s = Scenario(folder, name, seconds)
    peer = s.peer(0, 0, 0, 200_000, 50, loss)
    main = s.make(512 * MB, MB, data=folder / name / "data" / "content")
    s.write("seeds.txt", [f"out {folder / name / 'data'}", f"listen {peer}", f"torrent {main}",
                          f"int alert_mask {TELLING}", f"int utp_num_resends {resends}", *(f"bool {n} 0" for n in QUIET)])
    s.engine("lt", [("torrent", main, peer)], [*lt(UTP_ONLY, alert_mask=TELLING), "details"])
    s.engine("lt-watch", [("torrent", main, peer)],
             [*lt(UTP_ONLY, alert_mask=TELLING, utp_num_resends=4, min_reconnect_time=30), "details", "watch"])
    s.done(engines, rounds=rounds)


def u(folder):
    silent(folder, "U", 90, 1, ["lt"], 20)


def v(folder):
    silent(folder, "V-lossy", 180, 5, ["lt", "lt-watch"], 6)
    silent(folder, "V-patient", 180, 5, ["lt-watch"], 6, resends=4)


def e(folder):
    """The handshake's cost is what 50 encrypted peers take more than 50 plain ones."""
    main_size = 64 * MB
    for name, policy in (("E-encrypted", 0), ("E-plain", 2)):
        s = Scenario(folder, name, 60)
        peers = [s.peer(n, 0, 0, 20_000, 20) for n in range(50)]
        main = s.make(main_size, MB, data=folder / name / "data" / "content")
        s.write("seeds.txt", [f"out {folder / name / 'data'}", *(f"listen {p}" for p in peers), f"torrent {main}",
                              f"int in_enc_policy {policy}", f"int out_enc_policy {policy}", "int allowed_enc_level 2",
                              *(f"bool {n} 0" for n in [*QUIET, *TCP_ONLY])])
        s.engine("lt", [("torrent", main, *peers)],
                 [*lt(TCP_ONLY, in_enc_policy=policy, out_enc_policy=policy, allowed_enc_level=3), "details"])
        s.done(["lt"])


def g(folder):
    for name, piece in (("G-small", 256 << 10), ("G-big", 8 * MB)):
        s = Scenario(folder, name, 300)
        s.net.append((address(0), "0", "0", "0"))
        torrent = ("torrent", s.make(4096 * MB, piece, data=folder / name / "data" / "content"))
        s.engine("rqbit", [torrent], ["present"])
        s.engine("lt", [torrent], lt())
        s.done(["rqbit", "lt"])


def h(folder, name="H", engines=("rqbit", "lt")):
    s = Scenario(folder, name, 90)
    torrents = [("torrent", s.make(MB, 256 << 10, SEED + n, f"idle-{n}.torrent")) for n in range(1, 1001)]
    for n in range(5):
        size, seed, name = 1024 * MB, SEED + 2000 + n, f"active-{n}.torrent"
        torrents.append(("torrent", s.make(size, MB, seed, name), s.peer(n, size, MB, 8000, 20, seed=seed)))
    s.engine("rqbit", torrents, ["stays"])
    s.engine("lt", torrents, [*lt(), "stays"])
    s.engine("lt-quick", torrents, [*lt(**QUICK), "stays"])
    s.done(list(engines))


def q(folder):
    """What a short wait for µTP gains."""
    b(folder, "Q-crowded", ["lt-2", "lt-quick", "lt-tcp"])
    h(folder, "Q-many", ("lt", "lt-quick"))


if __name__ == "__main__":
    target = Path(sys.argv[1]).resolve()
    wanted = sys.argv[2:] or list("ABCDEGH")
    for letter in wanted:
        {"A": a, "B": b, "C": c, "D": d, "E": e, "G": g, "H": h, "Q": q, "U": u, "V": v, "W": w, "X": x}[letter](target)
