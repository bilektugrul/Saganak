//! A small `BitTorrent` peer of the tests' own, so the engine is tried against code it doesn't share.

use std::collections::{BTreeSet, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use sha1::{Digest, Sha1};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::bencode::{bytes, int};
use super::content::{Content, NAME};

const BLOCK: u32 = 16 * 1024;
/// The longest message taken: a block of 1 MB and what comes before it.
const LONGEST: usize = (1 << 20) + 13;
/// The longest block sent, as most clients have it.
const LONGEST_BLOCK: u32 = 128 * 1024;
/// How far ahead of its upload limit a peer may be.
const AHEAD: f64 = 0.05;
/// What this side calls `ut_metadata` (BEP 10).
const METADATA: u8 = 3;
const HELLO: &[u8; 20] = b"\x13BitTorrent protocol";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Behaviour {
    #[default]
    Honest,
    /// Sends this piece with wrong bytes.
    Corrupt { piece: u32 },
    /// Takes the connection and never answers the handshake.
    Silent,
    /// Closes its first connections right after they were made.
    HangsUp { times: u32 },
    /// Unchokes for `open`, then chokes for `closed`, over and over; `shift` is how far into that it begins.
    Chokes {
        open: Duration,
        closed: Duration,
        shift: Duration,
    },
    /// Shows its pieces and never unchokes.
    Refuses,
    /// Hangs up on a plain greeting and never answers an encrypted one.
    HatesPlain,
}

impl Behaviour {
    /// Whether requests are answered `age` after the start, and how long that stays so.
    fn opens(self, age: Duration) -> (bool, Duration) {
        match self {
            Self::Refuses => (false, Duration::MAX),
            Self::Chokes { open, closed, shift } => {
                let round = (open + closed).as_nanos().max(1);
                let at = Duration::from_nanos(u64::try_from((age + shift).as_nanos() % round).unwrap_or(0));
                if at < open {
                    (true, open.saturating_sub(at))
                } else {
                    (false, (open + closed).saturating_sub(at))
                }
            }
            _ => (true, Duration::MAX),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PeerOptions {
    pub behaviour: Behaviour,
    /// Bytes a second over all its connections; `None` for no limit.
    pub upload_bps: Option<u32>,
    /// How long each request waits for its answer.
    pub latency: Duration,
    /// It has only so many pieces from the start; `None` for all.
    pub pieces: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub piece: u32,
    pub start: u32,
    pub len: u32,
}

impl Block {
    fn read(body: &[u8]) -> io::Result<Self> {
        let number = |at: usize| {
            body.get(at..at + 4)
                .and_then(|b| b.try_into().ok())
                .map(u32::from_be_bytes)
        };
        match (number(0), number(4), number(8)) {
            (Some(piece), Some(start), Some(len)) => Ok(Self { piece, start, len }),
            _ => Err(wrong("a request is too short")),
        }
    }
}

/// What others did with a peer, for asserting.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub connections: u32,
    /// For each greeting that came, whether it was a plain one.
    pub plain: Vec<bool>,
    /// The ids of those that finished the handshake.
    pub ids: Vec<[u8; 20]>,
    /// Every block asked for while requests were answered, in order.
    pub requests: Vec<Block>,
    pub metadata_requests: u32,
    /// Bytes of blocks sent or being sent.
    pub uploaded: u64,
    /// What was against the protocol.
    pub broken: Vec<String>,
}

/// Fills the buffer with the bytes from there on.
type Read = Box<dyn Fn(u64, &mut [u8]) + Send + Sync>;

/// A torrent and where its bytes come from.
pub struct Served {
    pub info: Vec<u8>,
    pub info_hash: [u8; 20],
    pub piece_length: u32,
    pub total: u64,
    pub hashes: Vec<[u8; 20]>,
    read: Read,
}

impl Served {
    pub fn of(content: &Content) -> Arc<Self> {
        let all: Vec<u8> = (0..content.files.len()).flat_map(|i| content.bytes_of(i)).collect();
        let key = b"4:infod";
        let at = content
            .torrent
            .windows(key.len())
            .position(|w| w == key)
            .expect("an info dictionary");
        let info = content.torrent[at + key.len() - 1..content.torrent.len() - 1].to_vec();
        let total = all.len() as u64;
        Arc::new(Self {
            info_hash: Sha1::digest(&info).into(),
            info,
            piece_length: content.piece_length,
            total,
            hashes: all
                .chunks(content.piece_length as usize)
                .map(|piece| Sha1::digest(piece).into())
                .collect(),
            read: Box::new(move |offset, out| {
                let from = size(offset);
                out.copy_from_slice(&all[from..from + out.len()]);
            }),
        })
    }

    /// A torrent of one file that is nowhere on disk; the same one for the same numbers.
    pub fn made_up(total: u64, piece_length: u32, seed: u64) -> Arc<Self> {
        let mut buffer = vec![0; piece_length as usize];
        let hashes: Vec<[u8; 20]> = (0..total.div_ceil(u64::from(piece_length)))
            .map(|piece| {
                let offset = piece * u64::from(piece_length);
                let part = &mut buffer[..size((total - offset).min(u64::from(piece_length)))];
                made_up_bytes(seed, offset, part);
                Sha1::digest(part).into()
            })
            .collect();
        let mut info = b"d".to_vec();
        bytes(&mut info, b"length");
        int(&mut info, i64::try_from(total).expect("a file size"));
        bytes(&mut info, b"name");
        bytes(&mut info, NAME.as_bytes());
        bytes(&mut info, b"piece length");
        int(&mut info, i64::from(piece_length));
        bytes(&mut info, b"pieces");
        bytes(&mut info, hashes.as_flattened());
        info.push(b'e');
        Arc::new(Self {
            info_hash: Sha1::digest(&info).into(),
            info,
            piece_length,
            total,
            hashes,
            read: Box::new(move |offset, out| made_up_bytes(seed, offset, out)),
        })
    }

    /// As a file without trackers.
    pub fn torrent(&self) -> Vec<u8> {
        [b"d4:info".as_slice(), &self.info, b"e"].concat()
    }

    /// Writes its bytes out.
    pub fn write(&self, out: &mut impl io::Write) -> io::Result<()> {
        let mut buffer = vec![0; 1 << 20];
        for at in (0..self.total).step_by(buffer.len()) {
            let part = &mut buffer[..size((self.total - at).min(1 << 20))];
            (self.read)(at, part);
            out.write_all(part)?;
        }
        Ok(())
    }

    fn piece_size(&self, piece: u32) -> u32 {
        let left = self
            .total
            .saturating_sub(u64::from(piece) * u64::from(self.piece_length));
        u32::try_from(left.min(u64::from(self.piece_length))).expect("no more than a piece")
    }
}

/// Every eight bytes come from their own place alone, so any part can be made without what is before it.
fn made_up_bytes(seed: u64, offset: u64, out: &mut [u8]) {
    let word = |at: u64| {
        let mut x = seed.wrapping_add((at / 8 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (x ^ (x >> 31)).to_le_bytes()
    };
    let mut at = offset;
    let mut rest = out;
    while !rest.is_empty() {
        let skip = size(at % 8);
        let take = (8 - skip).min(rest.len());
        let (now, later) = std::mem::take(&mut rest).split_at_mut(take);
        now.copy_from_slice(&word(at)[skip..skip + take]);
        at += take as u64;
        rest = later;
    }
}

fn size(bytes: u64) -> usize {
    usize::try_from(bytes).expect("a size that fits")
}

fn wrong(what: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.into())
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Shares the upload limit between a peer's connections.
struct Pace(Mutex<(Instant, f64)>);

impl Pace {
    /// Takes room for `len` bytes, or says how long it is until there is some.
    fn take(&self, len: u32, limit: Option<u32>) -> Result<(), Duration> {
        let Some(limit) = limit.map(|bps| f64::from(bps.max(1))) else {
            return Ok(());
        };
        let mut last = lock(&self.0);
        let now = Instant::now();
        let free = (last.1 + limit * now.duration_since(last.0).as_secs_f64()).min(limit * AHEAD);
        if free < 0.0 {
            *last = (now, free);
            return Err(Duration::from_secs_f64(-free / limit).max(Duration::from_millis(1)));
        }
        *last = (now, free - f64::from(len));
        Ok(())
    }
}

struct Inner {
    served: Arc<Served>,
    id: [u8; 20],
    born: Instant,
    options: watch::Receiver<PeerOptions>,
    pace: Pace,
    shown: Mutex<Shown>,
}

/// A peer with every piece. It ends when it is dropped.
pub struct Peer {
    pub addr: SocketAddr,
    inner: Arc<Inner>,
    options: watch::Sender<PeerOptions>,
}

impl Peer {
    /// Serves `content` at `addr`; port 0 takes a free one.
    pub async fn serve(addr: SocketAddr, content: Arc<Served>, options: PeerOptions) -> io::Result<Self> {
        let listener = TcpListener::bind(addr).await?;
        let addr = listener.local_addr()?;
        let (options, seen) = watch::channel(options);
        let inner = Arc::new(Inner {
            served: content,
            id: id_of(addr),
            born: Instant::now(),
            options: seen.clone(),
            pace: Pace(Mutex::new((Instant::now(), 0.0))),
            shown: Mutex::default(),
        });
        let own = Arc::clone(&inner);
        tokio::spawn(async move {
            let mut end = seen;
            loop {
                let stream = tokio::select! {
                    made = listener.accept() => match made {
                        Ok((stream, _)) => stream,
                        Err(_) => continue,
                    },
                    () = ended(&mut end) => return,
                };
                let (own, mut end) = (Arc::clone(&own), end.clone());
                tokio::spawn(async move {
                    tokio::select! {
                        said = own.talk(stream) => if let Err(e) = said
                            && e.kind() == io::ErrorKind::InvalidData
                        {
                            lock(&own.shown).broken.push(e.to_string());
                        },
                        () = ended(&mut end) => {}
                    }
                });
            }
        });
        Ok(Self { addr, inner, options })
    }

    /// Changes the upload limit, also of the connections there are.
    pub fn limit(&self, upload_bps: Option<u32>) {
        self.options.send_modify(|o| o.upload_bps = upload_bps);
    }

    pub fn behave(&self, behaviour: Behaviour) {
        self.options.send_modify(|o| o.behaviour = behaviour);
    }

    pub fn shown(&self) -> Shown {
        lock(&self.inner.shown).clone()
    }

    /// Ends every connection and stops listening.
    pub fn stop(self) {
        drop(self.options);
    }
}

/// Different for every address: engines drop a second connection to the same id.
fn id_of(addr: SocketAddr) -> [u8; 20] {
    let mut id = *b"-ST0001-000000000000";
    let hash = Sha1::digest(addr.to_string());
    for (place, byte) in id[8..].iter_mut().zip(hash) {
        *place = b'a' + byte % 26;
    }
    id
}

/// Returns once the [`Peer`] is gone.
async fn ended(options: &mut watch::Receiver<PeerOptions>) {
    while options.changed().await.is_ok() {}
}

/// What the other side said that needs an answer.
enum Said {
    Interested(bool),
    Asks(Block),
    Cancels(Block),
    Extended(Vec<u8>),
}

impl Inner {
    async fn talk(&self, mut stream: TcpStream) -> io::Result<()> {
        let number = {
            let mut shown = lock(&self.shown);
            shown.connections += 1;
            shown.connections
        };
        let behaviour = self.options.borrow().behaviour;
        match behaviour {
            Behaviour::HangsUp { times } if number <= times => return Ok(()),
            Behaviour::Silent => {
                tokio::io::copy(&mut stream, &mut tokio::io::sink()).await?;
                return Ok(());
            }
            _ => {}
        }
        stream.set_nodelay(true)?;
        let mut first = [0; HELLO.len()];
        stream.read_exact(&mut first).await?;
        let plain = first == *HELLO;
        lock(&self.shown).plain.push(plain);
        if behaviour == Behaviour::HatesPlain {
            if !plain {
                tokio::io::copy(&mut stream, &mut tokio::io::sink()).await?;
            }
            return Ok(());
        }
        if !plain {
            // An encrypted handshake, which this peer doesn't speak.
            return Err(io::ErrorKind::Unsupported.into());
        }
        let hello = answer_hello(&mut stream, &self.served.info_hash, &self.id).await?;
        lock(&self.shown).ids.push(hello.id);
        let (mut from, to) = stream.into_split();
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::select! {
            ended = self.hear(&mut from, &tx) => ended,
            ended = self.answer(to, rx, hello.extends) => ended,
        }
    }

    async fn hear(&self, from: &mut (impl AsyncRead + Unpin), tell: &mpsc::UnboundedSender<Said>) -> io::Result<()> {
        loop {
            let Some((kind, body)) = message(from).await? else {
                continue;
            };
            let said = match kind {
                2 | 3 => Said::Interested(kind == 2),
                6 => {
                    let block = Block::read(&body)?;
                    let end = u64::from(block.start) + u64::from(block.len);
                    if block.len == 0
                        || block.len > LONGEST_BLOCK
                        || end > u64::from(self.served.piece_size(block.piece))
                    {
                        return Err(wrong(format!("no such block: {block:?}")));
                    }
                    Said::Asks(block)
                }
                8 => Said::Cancels(Block::read(&body)?),
                20 => Said::Extended(body),
                _ => continue,
            };
            if tell.send(said).is_err() {
                return Ok(());
            }
        }
    }

    async fn answer(
        &self,
        mut to: OwnedWriteHalf,
        mut said: mpsc::UnboundedReceiver<Said>,
        extends: bool,
    ) -> io::Result<()> {
        let has = self.options.borrow().pieces.map_or(usize::MAX, |n| n as usize);
        to.write_all(&framed(5, &first_pieces(has, self.served.hashes.len())))
            .await?;
        if extends {
            let hello = format!(
                "\0d1:md11:ut_metadatai{METADATA}ee13:metadata_sizei{}ee",
                self.served.info.len()
            );
            to.write_all(&framed(20, hello.as_bytes())).await?;
        }
        let mut options = self.options.clone();
        let mut state = Waiting::default();
        loop {
            while let Ok(said) = said.try_recv() {
                self.take(&mut state, said, &mut to).await?;
            }
            let now = Instant::now();
            let current = *options.borrow_and_update();
            let (opens, mut pause) = current.behaviour.opens(now.duration_since(self.born));
            if (opens && state.interested) != state.open {
                state.open = !state.open;
                state.blocks.clear();
                to.write_all(&framed(u8::from(state.open), &[])).await?;
            }
            if let Some((asked, block)) = state.blocks.front().copied() {
                let early = current.latency.saturating_sub(now.duration_since(asked));
                let room = if early.is_zero() {
                    self.pace.take(block.len, current.upload_bps)
                } else {
                    Err(early)
                };
                match room {
                    Ok(()) => {
                        state.blocks.pop_front();
                        self.send(&mut to, block, current.behaviour).await?;
                        continue;
                    }
                    Err(wait) => pause = pause.min(wait),
                }
            }
            tokio::select! {
                next = said.recv() => match next {
                    Some(said) => self.take(&mut state, said, &mut to).await?,
                    None => return Ok(()),
                },
                _ = options.changed() => {}
                () = tokio::time::sleep(pause) => {}
            }
        }
    }

    async fn take(&self, state: &mut Waiting, said: Said, to: &mut OwnedWriteHalf) -> io::Result<()> {
        match said {
            Said::Interested(on) => state.interested = on,
            Said::Asks(block) if state.open => {
                lock(&self.shown).requests.push(block);
                state.blocks.push_back((Instant::now(), block));
            }
            // Asked for before the other side saw it was choked.
            Said::Asks(_) => {}
            Said::Cancels(block) => state.blocks.retain(|(_, b)| *b != block),
            Said::Extended(body) => match body.split_first() {
                Some((0, hello)) => state.metadata = number_after(hello, b"11:ut_metadatai"),
                Some((&METADATA, asks)) if number_after(asks, b"8:msg_typei") == Some(0) => {
                    lock(&self.shown).metadata_requests += 1;
                    let part = number_after(asks, b"5:piecei").unwrap_or(u32::MAX) as usize;
                    let Some(part_bytes) = self.served.info.chunks(BLOCK as usize).nth(part) else {
                        return Err(wrong(format!("no such part of the metadata: {part}")));
                    };
                    let name = state.metadata.and_then(|n| u8::try_from(n).ok()).unwrap_or(0);
                    let size = self.served.info.len();
                    let mut body = vec![name];
                    body.extend_from_slice(format!("d8:msg_typei1e5:piecei{part}e10:total_sizei{size}ee").as_bytes());
                    body.extend_from_slice(part_bytes);
                    to.write_all(&framed(20, &body)).await?;
                }
                _ => {}
            },
        }
        Ok(())
    }

    async fn send(&self, to: &mut OwnedWriteHalf, block: Block, behaviour: Behaviour) -> io::Result<()> {
        let mut body = [block.piece.to_be_bytes(), block.start.to_be_bytes()].concat();
        body.resize(8 + block.len as usize, 0);
        let offset = u64::from(block.piece) * u64::from(self.served.piece_length) + u64::from(block.start);
        (self.served.read)(offset, &mut body[8..]);
        if behaviour == (Behaviour::Corrupt { piece: block.piece }) {
            body[8..].iter_mut().for_each(|b| *b ^= 0xFF);
        }
        lock(&self.shown).uploaded += u64::from(block.len);
        to.write_all(&framed(7, &body)).await
    }
}

#[derive(Default)]
struct Waiting {
    interested: bool,
    /// The other side was unchoked.
    open: bool,
    blocks: VecDeque<(Instant, Block)>,
    /// What the other side calls `ut_metadata`.
    metadata: Option<u32>,
}

struct Hello {
    id: [u8; 20],
    extends: bool,
}

/// Greets the peer that was connected to.
async fn say_hello(stream: &mut TcpStream, info_hash: &[u8; 20], id: &[u8; 20]) -> io::Result<()> {
    stream.write_all(&hello_of(info_hash, id, false)).await?;
    let mut first = [0; HELLO.len()];
    stream.read_exact(&mut first).await?;
    if first != *HELLO {
        return Err(io::ErrorKind::Unsupported.into());
    }
    rest_of_hello(stream, info_hash).await.map(drop)
}

/// Answers a plain greeting whose first part was read.
async fn answer_hello(stream: &mut TcpStream, info_hash: &[u8; 20], id: &[u8; 20]) -> io::Result<Hello> {
    let theirs = rest_of_hello(stream, info_hash).await?;
    stream.write_all(&hello_of(info_hash, id, true)).await?;
    Ok(theirs)
}

fn hello_of(info_hash: &[u8; 20], id: &[u8; 20], extends: bool) -> Vec<u8> {
    let mut own = HELLO.to_vec();
    own.extend_from_slice(&[0, 0, 0, 0, 0, if extends { 0x10 } else { 0 }, 0, 0]);
    own.extend_from_slice(info_hash);
    own.extend_from_slice(id);
    own
}

async fn rest_of_hello(stream: &mut TcpStream, info_hash: &[u8; 20]) -> io::Result<Hello> {
    let mut theirs = [0; 48];
    stream.read_exact(&mut theirs).await?;
    if theirs[8..28] != *info_hash {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut id = [0; 20];
    id.copy_from_slice(&theirs[28..]);
    Ok(Hello {
        id,
        extends: theirs[5] & 0x10 != 0,
    })
}

/// The next message and its kind; `None` for a sign of life.
async fn message(from: &mut (impl AsyncRead + Unpin)) -> io::Result<Option<(u8, Vec<u8>)>> {
    let len = from.read_u32().await? as usize;
    if len == 0 {
        return Ok(None);
    }
    if len > LONGEST {
        return Err(wrong(format!("a message of {len} bytes")));
    }
    let kind = from.read_u8().await?;
    let mut body = vec![0; len - 1];
    from.read_exact(&mut body).await?;
    Ok(Some((kind, body)))
}

fn framed(kind: u8, body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len() + 1).expect("a short message");
    let mut out = Vec::with_capacity(body.len() + 5);
    out.extend_from_slice(&len.to_be_bytes());
    out.push(kind);
    out.extend_from_slice(body);
    out
}

/// The map of a peer that has the first `has` of `count` pieces.
fn first_pieces(has: usize, count: usize) -> Vec<u8> {
    let mut map = vec![0; count.div_ceil(8)];
    for piece in 0..has.min(count) {
        map[piece / 8] |= 0x80 >> (piece % 8);
    }
    map
}

fn number_after(text: &[u8], key: &[u8]) -> Option<u32> {
    let at = text.windows(key.len()).position(|w| w == key)? + key.len();
    let digits = text[at..].iter().take_while(|b| b.is_ascii_digit()).count();
    std::str::from_utf8(&text[at..at + digits]).ok()?.parse().ok()
}

/// Downloads `content` from the peer at `from` and returns how many bytes had the right hash within `most`.
pub async fn fetch(from: SocketAddr, content: &Served, most: Duration) -> u64 {
    let right = AtomicU64::new(0);
    let mut left: VecDeque<u32> = (0..u32::try_from(content.hashes.len()).expect("a piece count")).collect();
    let _ = tokio::time::timeout(most, async {
        while fetch_once(from, content, &mut left, &right).await.is_err() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    right.into_inner()
}

/// Takes the pieces off `left` that came, right or wrong.
async fn fetch_once(from: SocketAddr, content: &Served, left: &mut VecDeque<u32>, right: &AtomicU64) -> io::Result<()> {
    const AT_ONCE: usize = 5;
    let mut stream = TcpStream::connect(from).await?;
    say_hello(&mut stream, &content.info_hash, b"-ST0001-downloading0").await?;
    let (mut read, mut write) = stream.into_split();
    write.write_all(&framed(2, &[])).await?;
    let mut has = vec![false; content.hashes.len()];
    let mut open = false;
    while let Some(piece) = left.front().copied() {
        let len = content.piece_size(piece);
        let mut data = vec![0; len as usize];
        let mut missing: BTreeSet<u32> = (0..len).step_by(BLOCK as usize).collect();
        let mut asked = BTreeSet::new();
        while !missing.is_empty() {
            while open && has[piece as usize] && asked.len() < AT_ONCE {
                let Some(start) = missing.iter().copied().find(|start| !asked.contains(start)) else {
                    break;
                };
                let block = [piece, start, BLOCK.min(len - start)].map(u32::to_be_bytes).concat();
                write.write_all(&framed(6, &block)).await?;
                asked.insert(start);
            }
            let Some((kind, body)) = message(&mut read).await? else {
                continue;
            };
            match kind {
                // What was asked for and didn't come has to be asked for again.
                0 => {
                    open = false;
                    asked.clear();
                }
                1 => open = true,
                4 => {
                    if let Some(there) = number_at(&body, 0)
                        && let Some(has) = has.get_mut(there as usize)
                    {
                        *has = true;
                    }
                }
                5 => {
                    for (i, there) in has.iter_mut().enumerate() {
                        *there = body.get(i / 8).is_some_and(|b| b & (0x80 >> (i % 8)) != 0);
                    }
                }
                7 if number_at(&body, 0) == Some(piece) => {
                    let start = number_at(&body, 4).ok_or_else(|| wrong("a block is too short"))?;
                    let block = &body[8..];
                    if missing.remove(&start) {
                        asked.remove(&start);
                        data.get_mut(start as usize..start as usize + block.len())
                            .ok_or_else(|| wrong("more than was asked for"))?
                            .copy_from_slice(block);
                    }
                }
                _ => {}
            }
        }
        left.pop_front();
        if <[u8; 20]>::from(Sha1::digest(&data)) == content.hashes[piece as usize] {
            right.fetch_add(u64::from(len), Ordering::Relaxed);
        }
    }
    Ok(())
}

fn number_at(body: &[u8], at: usize) -> Option<u32> {
    body.get(at..at + 4)?.try_into().ok().map(u32::from_be_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_part_of_made_up_bytes_is_the_same() {
        let mut whole = [0; 64];
        made_up_bytes(7, 0, &mut whole);
        for (from, to) in [(0, 1), (3, 21), (8, 16), (63, 64)] {
            let mut part = vec![0; to - from];
            made_up_bytes(7, from as u64, &mut part);
            assert_eq!(part, whole[from..to], "{from}..{to}");
        }
        assert_ne!(whole[..8], whole[8..16]);
    }

    #[test]
    fn a_choking_peer_keeps_its_rounds() {
        let secs = Duration::from_secs;
        let chokes = Behaviour::Chokes {
            open: secs(3),
            closed: secs(2),
            shift: secs(1),
        };
        assert_eq!(chokes.opens(secs(0)), (true, secs(2)));
        assert_eq!(chokes.opens(secs(2)), (false, secs(2)));
        assert_eq!(chokes.opens(secs(4)), (true, secs(3)));
    }

    #[test]
    fn spare_bits_of_the_map_stay_empty() {
        assert_eq!(first_pieces(usize::MAX, 8), [0xFF]);
        assert_eq!(first_pieces(usize::MAX, 11), [0xFF, 0b1110_0000]);
        assert_eq!(first_pieces(3, 11), [0b1110_0000, 0]);
    }

    #[tokio::test(start_paused = true)]
    async fn an_upload_limit_holds_over_time() {
        let pace = Pace(Mutex::new((Instant::now(), 0.0)));
        let start = Instant::now();
        for _ in 0..100 {
            while let Err(wait) = pace.take(1000, Some(10_000)) {
                tokio::time::sleep(wait).await;
            }
        }
        let took = start.elapsed().as_secs_f64();
        assert!((9.5..10.5).contains(&took), "{took} s for 100 KB at 10 KB/s");
    }
}
