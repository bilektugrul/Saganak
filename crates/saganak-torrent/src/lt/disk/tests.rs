//! The pool without libtorrent: what it is asked and what it answers.

#![allow(clippy::cast_possible_truncation)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::{LazyLock, RwLock, Weak};

use saganak_domain::torrent::RelPath;
use saganak_lt::Disk as _;

use super::*;
use crate::storage::{FileBackend, HandleBudget, OpenMode, Parts, PathBackend, TorrentPlacement};

const PIECE: u32 = 4 * BLOCK;
const SIZES: [u64; 3] = [70_000, 0, 100_000];
const TOTAL: usize = 170_000;
const PIECES: u32 = 3;
const SOON: Duration = Duration::from_secs(20);

/// A folder whose writes can be held, or refused as on a full disk.
struct Gate {
    inner: PathBackend,
    held: Mutex<bool>,
    moved: Condvar,
    full: AtomicBool,
    gone: AtomicBool,
}

impl Gate {
    fn hold(&self, on: bool) {
        *lock(&self.held) = on;
        self.moved.notify_all();
    }
}

impl FileBackend for Gate {
    fn open(&self, rel: &RelPath, mode: OpenMode) -> io::Result<std::fs::File> {
        self.inner.open(rel, mode)
    }

    fn write(&self, file: &std::fs::File, buf: &[u8], offset: u64) -> io::Result<()> {
        let held = lock(&self.held);
        drop(self.moved.wait_while(held, |held| *held).unwrap());
        if self.full.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::StorageFull.into());
        }
        self.inner.write(file, buf, offset)
    }

    fn exists(&self, rel: &RelPath) -> bool {
        self.inner.exists(rel)
    }

    fn len_and_modified(&self, rel: &RelPath) -> io::Result<(u64, i64)> {
        self.inner.len_and_modified(rel)
    }

    fn created(&self, rel: &RelPath) -> Option<i64> {
        self.inner.created(rel)
    }

    fn rename(&self, from: &RelPath, to: &RelPath) -> io::Result<()> {
        self.inner.rename(from, to)
    }

    fn remove(&self, rel: &RelPath) -> io::Result<()> {
        self.inner.remove(rel)
    }

    fn remove_dir_if_empty(&self, rel: &str) -> io::Result<()> {
        self.inner.remove_dir_if_empty(rel)
    }

    fn free_space(&self) -> Option<u64> {
        self.inner.free_space()
    }

    fn local_root(&self) -> Option<PathBuf> {
        if self.gone.load(Ordering::SeqCst) {
            Some(PathBuf::from("Q:\\gone"))
        } else {
            self.inner.local_root()
        }
    }
}

enum Said {
    Answer(LtAnswer),
    Drained,
}

impl Answers for Mutex<std_mpsc::Sender<Said>> {
    fn done(&self, answers: Vec<LtAnswer>) {
        for answer in answers {
            let _ = lock(self).send(Said::Answer(answer));
        }
    }

    fn drained(&self) {
        let _ = lock(self).send(Said::Drained);
    }
}

struct Kit {
    disk: Served,
    said: std_mpsc::Receiver<Said>,
    left: mpsc::UnboundedReceiver<HashKey>,
    registry: Arc<StorageRegistry>,
    gates: Vec<Arc<Gate>>,
    dir: saganak_tempdir::TempDir,
}

const fn key(storage: u32) -> HashKey {
    [storage as u8 + 1; 20]
}

static CONTENT: LazyLock<Vec<u8>> = LazyLock::new(|| (0..TOTAL).map(|i| (i * 7 + i / 251) as u8).collect());

fn content() -> &'static [u8] {
    &CONTENT
}

fn blocks(piece: u32) -> Vec<(u32, usize, usize)> {
    let start = (piece * PIECE) as usize;
    let end = (start + PIECE as usize).min(TOTAL);
    (start..end)
        .step_by(BLOCK as usize)
        .map(|at| ((at - start) as u32, at, (at + BLOCK as usize).min(end)))
        .collect()
}

impl Kit {
    /// `torrents` torrents with the same content in folders of their own.
    fn new(torrents: u32, threads: usize, most: usize) -> Self {
        let dir = saganak_tempdir::tempdir().unwrap();
        let registry = StorageRegistry::new(HandleBudget::new(32));
        let (told, left) = mpsc::unbounded_channel();
        let waits = (Duration::from_millis(1), Duration::from_mins(10));
        let pool = Pool::with_waits(Arc::clone(&registry), threads, most, told, waits).unwrap();
        let (tell, said) = std_mpsc::channel();
        pool.answer_to(Box::new(Mutex::new(tell)));
        let mut kit = Self {
            disk: Served(pool),
            said,
            left,
            registry,
            gates: Vec::new(),
            dir,
        };
        for storage in 0..torrents {
            kit.register(storage);
            let layout = LtLayout {
                hash: key(storage),
                piece_len: PIECE,
                total: TOTAL as u64,
                sizes: SIZES.to_vec(),
            };
            kit.disk.open(storage, layout);
        }
        kit
    }

    fn register(&mut self, storage: u32) {
        let root = self.dir.path().join(storage.to_string());
        let gate = Arc::new(Gate {
            inner: PathBackend::new(root.join("out")),
            held: Mutex::new(false),
            moved: Condvar::new(),
            full: AtomicBool::new(false),
            gone: AtomicBool::new(false),
        });
        let path = |name| Some(RelPath::from_parts(&[name]));
        self.registry.register(
            key(storage),
            TorrentPlacement {
                backend: Arc::clone(&gate) as Arc<dyn FileBackend>,
                paths: vec![path("a.bin"), path("empty"), path("b.bin")],
                wanted: Arc::new(RwLock::new(BTreeSet::from([0, 1, 2]))),
                files: Arc::default(),
                own: BTreeSet::new(),
                parts: Parts::new(root.join("parts")),
                part_ext: true,
                use_existing: false,
                preallocate: false,
            },
        );
        self.gates.push(gate);
    }

    fn out(&self, storage: u32, name: &str) -> PathBuf {
        self.dir.path().join(storage.to_string()).join("out").join(name)
    }

    fn files_hold_the_content(&self, storage: u32) {
        let all = content();
        let read = |name| std::fs::read(self.out(storage, name)).unwrap();
        assert_eq!(read("a.bin.part"), all[..70_000]);
        assert_eq!(read("b.bin.part"), all[70_000..]);
    }

    fn write(&self, job: u64, storage: u32, piece: u32, block: (u32, usize, usize)) -> bool {
        self.disk
            .write(job, storage, piece, block.0, &content()[block.1..block.2])
    }

    fn answer(&self) -> LtAnswer {
        loop {
            match self.said.recv_timeout(SOON).expect("an answer in time") {
                Said::Answer(answer) => return answer,
                Said::Drained => {}
            }
        }
    }

    fn answers(&self, count: usize) -> Vec<LtAnswer> {
        (0..count).map(|_| self.answer()).collect()
    }

    fn no_answer(&self) {
        let said = self.said.recv_timeout(Duration::from_millis(50));
        assert!(!matches!(said, Ok(Said::Answer(_))), "nothing is answered yet");
    }

    fn fill(&self, storage: u32) {
        for piece in 0..PIECES {
            for block in blocks(piece) {
                self.write(1, storage, piece, block);
                assert!(fine(&self.answer()));
            }
        }
    }

    fn check(&self, resumed: bool, have: &[u8]) -> LtAnswer {
        self.disk.check(9, 0, resumed, have.to_vec());
        self.answer()
    }
}

fn fine(answer: &LtAnswer) -> bool {
    answer.problem.kind == LtDiskError::None
}

fn jobs(answers: &[LtAnswer]) -> Vec<u64> {
    answers.iter().map(|a| a.job).collect()
}

fn sha(piece: u32) -> Vec<u8> {
    let from = (piece * PIECE) as usize;
    Sha1::digest(&content()[from..(from + PIECE as usize).min(TOTAL)]).to_vec()
}

fn hashes() -> Vec<u8> {
    (0..PIECES).flat_map(sha).collect()
}

#[test]
fn blocks_reach_their_files_and_a_hash_waits_for_them() {
    for backwards in [false, true] {
        let kit = Kit::new(1, 3, usize::MAX);
        for piece in 0..PIECES {
            let mut blocks = blocks(piece);
            if backwards {
                blocks.reverse();
            }
            let count = blocks.len();
            for (job, block) in (1..).zip(blocks) {
                assert!(!kit.write(job, 0, piece, block));
            }
            kit.disk.hash(100, 0, piece, true, 0);
            let answers = kit.answers(count + 1);
            assert!(answers.iter().all(fine));
            let hash = answers.last().unwrap();
            assert_eq!((hash.job, &hash.data), (100, &sha(piece)), "backwards: {backwards}");
        }
        kit.files_hold_the_content(0);
    }
}

#[test]
fn a_block_written_twice_hashes_as_the_second() {
    let kit = Kit::new(1, 2, usize::MAX);
    kit.gates[0].hold(true);
    kit.disk.write(1, 0, 0, 0, &[9; BLOCK as usize]);
    for (job, block) in (2..).zip(blocks(0)) {
        kit.write(job, 0, 0, block);
    }
    kit.disk.hash(50, 0, 0, true, 0);
    kit.gates[0].hold(false);
    let answers = kit.answers(6);
    assert!(answers.iter().all(fine));
    assert_eq!(answers[5].job, 50);
    assert_eq!(answers[5].data, sha(0));
}

#[test]
fn waiting_blocks_are_read_from_memory() {
    let kit = Kit::new(1, 2, usize::MAX);
    kit.gates[0].hold(true);
    let block = blocks(0)[1];
    kit.write(1, 0, 0, block);
    kit.disk.read(2, 0, 0, block.0, BLOCK);
    let read = kit.answer();
    assert_eq!(read.job, 2);
    assert_eq!(read.data, content()[block.1..block.2]);
    kit.gates[0].hold(false);
    assert_eq!(kit.answer().job, 1);
    kit.disk.read(3, 0, 0, block.0, BLOCK);
    assert_eq!(kit.answer().data, content()[block.1..block.2], "from the disk too");
}

#[test]
fn a_full_queue_holds_peers_back_and_lets_them_go() {
    let kit = Kit::new(1, 2, 2 * BLOCK as usize);
    kit.gates[0].hold(true);
    let full: Vec<bool> = (1..).zip(blocks(0)).map(|(job, b)| kit.write(job, 0, 0, b)).collect();
    assert_eq!(full, [false, false, true, true]);
    kit.gates[0].hold(false);
    let mut drained = false;
    let mut answered = 0;
    while !drained || answered < 4 {
        match kit.said.recv_timeout(SOON).expect("in time") {
            Said::Answer(a) => answered += usize::from(fine(&a)),
            Said::Drained => drained = true,
        }
    }
}

#[test]
fn a_full_disk_waits_and_leaves_other_torrents_alone() {
    let kit = Kit::new(2, 2, usize::MAX);
    kit.gates[0].full.store(true, Ordering::SeqCst);
    for (job, block) in (1..).zip(blocks(0)) {
        kit.write(job, 0, 0, block);
    }
    kit.disk.hash(50, 0, 0, true, 0);
    kit.no_answer();
    kit.write(100, 1, 0, blocks(0)[0]);
    assert_eq!(kit.answer().job, 100);
    kit.gates[0].full.store(false, Ordering::SeqCst);
    let answers = kit.answers(5);
    assert!(answers.iter().all(fine));
    assert_eq!(answers[4].data, sha(0));
    let notes = kit.registry.notes.take();
    let told = notes.iter().filter(|(_, n)| *n == StorageNote::NoSpace);
    assert_eq!(told.count(), 1, "the app hears of it once");
}

/// libtorrent keeps the peers a write came from until it is answered, and waits for them before it ends the disk work.
#[test]
fn a_waiting_disk_lets_go_when_the_torrent_stops() {
    let kit = Kit::new(1, 2, usize::MAX);
    kit.gates[0].full.store(true, Ordering::SeqCst);
    kit.write(1, 0, 0, blocks(0)[0]);
    kit.disk.hash(2, 0, 0, true, 0);
    kit.no_answer();
    kit.disk.stop(3, 0);
    let answers = kit.answers(3);
    assert_eq!(jobs(&answers), [1, 2, 3]);
    let kinds: Vec<LtDiskError> = answers.iter().map(|a| a.problem.kind).collect();
    assert_eq!(kinds, [LtDiskError::Aborted, LtDiskError::Aborted, LtDiskError::None]);
}

#[test]
fn a_slow_disk_leaves_a_thread_for_others() {
    let kit = Kit::new(2, 3, usize::MAX);
    kit.gates[0].hold(true);
    for piece in 0..PIECES {
        kit.write(1, 0, piece, blocks(piece)[0]);
    }
    kit.write(100, 1, 0, blocks(0)[0]);
    assert_eq!(kit.answer().job, 100);
    kit.gates[0].hold(false);
    assert!(kit.answers(3).iter().all(fine));
}

#[test]
fn a_cleared_piece_starts_over() {
    let kit = Kit::new(1, 2, usize::MAX);
    kit.gates[0].hold(true);
    kit.disk.write(1, 0, 0, 0, &[9; BLOCK as usize]);
    kit.disk.hash(2, 0, 0, true, 0);
    kit.disk.clear(3, 0, 0);
    let answers = kit.answers(2);
    assert_eq!(jobs(&answers), [1, 2]);
    assert!(answers.iter().all(|a| a.problem.kind == LtDiskError::Aborted));
    kit.gates[0].hold(false);
    assert_eq!(kit.answer().job, 3, "once the worker has let go");
    for (job, block) in (10..).zip(blocks(0)) {
        kit.write(job, 0, 0, block);
    }
    kit.disk.hash(20, 0, 0, true, 0);
    let answers = kit.answers(5);
    assert!(answers.iter().all(fine));
    assert_eq!((answers[4].job, &answers[4].data), (20, &sha(0)));
}

#[test]
fn nonsense_is_answered_with_an_error() {
    let kit = Kit::new(1, 2, usize::MAX);
    let block = [1; BLOCK as usize];
    kit.disk.write(1, 7, 0, 0, &block);
    kit.disk.write(2, 0, PIECES, 0, &block);
    kit.disk.write(3, 0, PIECES - 1, PIECE - BLOCK, &block);
    kit.disk.write(4, 0, u32::MAX, u32::MAX, &block);
    kit.disk.hash(5, 0, PIECES, true, 0);
    kit.disk.hash(6, 7, 0, true, 0);
    kit.disk.read(7, 0, PIECES, 0, BLOCK);
    kit.disk.read(8, 7, 0, 0, BLOCK);
    kit.disk.hash2(9, 7, 0, 0);
    kit.disk.check(10, 7, true, Vec::new());
    let answers = kit.answers(10);
    assert!(!answers.iter().any(fine), "{answers:?}");
    kit.disk.stop(11, 7);
    kit.disk.clear(12, 7, 0);
    kit.disk.clear(13, 0, PIECES);
    assert!(kit.answers(3).iter().all(fine), "there is nothing to stop or forget");
}

#[test]
fn every_job_is_answered_once() {
    let seed = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos() as u64 | 1;
    let mut state = seed;
    let mut random = |below: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % below
    };
    let mut kit = Kit::new(2, 4, 64 * 1024);
    let count: u64 = 2000;
    for job in 1..=count {
        let (storage, piece) = (random(2) as u32, random(u64::from(PIECES)) as u32);
        let blocks = blocks(piece);
        let block = blocks[random(blocks.len() as u64) as usize];
        match random(20) {
            0..12 => drop(kit.write(job, storage, piece, block)),
            12..15 => kit.disk.read(job, storage, piece, block.0, (block.2 - block.1) as u32),
            15..17 => kit.disk.hash(job, storage, piece, true, 0),
            17 => kit.disk.hash2(job, storage, piece, block.0),
            18 => kit.disk.clear(job, storage, piece),
            _ => kit.disk.stop(job, storage),
        }
    }
    let mut all = jobs(&kit.answers(usize::try_from(count).unwrap()));
    all.sort_unstable();
    assert!(all.into_iter().eq(1..=count), "seed {seed}");
    {
        let desk = lock(&kit.disk.0.shared.desk);
        assert_eq!(desk.queued, 0, "seed {seed}");
        assert!(desk.stores.values().all(|s| s.bytes == 0), "seed {seed}");
    }
    for storage in 0..2 {
        kit.disk.close(storage);
        assert!(kit.left.blocking_recv().is_some());
    }
    let more = kit.said.try_iter().filter(|s| matches!(s, Said::Answer(_))).count();
    assert_eq!(more, 0, "seed {seed}");
}

#[test]
fn closing_answers_everything_and_ends_the_threads() {
    let mut kit = Kit::new(2, 2, usize::MAX);
    kit.gates[0].hold(true);
    for (job, block) in (1..).zip(blocks(0)) {
        kit.write(job, 0, 0, block);
        kit.write(job + 10, 0, 1, blocks(1)[0]);
    }
    kit.disk.read(50, 0, 2, 0, BLOCK);
    kit.disk.hash(51, 0, 2, true, 0);
    kit.disk.close(0);
    kit.disk.close(1);
    kit.disk.abort();
    kit.write(60, 1, 0, blocks(0)[0]);
    kit.gates[0].hold(false);
    let mut all = jobs(&kit.answers(11));
    all.sort_unstable();
    assert_eq!(all, [1, 2, 3, 4, 11, 12, 13, 14, 50, 51, 60]);
    let mut gone = [kit.left.blocking_recv().unwrap(), kit.left.blocking_recv().unwrap()];
    gone.sort_unstable();
    assert_eq!(gone, [key(0), key(1)]);

    let shared: Weak<Shared> = Arc::downgrade(&kit.disk.0.shared);
    drop(kit);
    let started = Instant::now();
    while shared.strong_count() > 0 {
        assert!(started.elapsed() < SOON, "a thread still runs");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn hybrid_pieces_get_both_hashes() {
    let kit = Kit::new(1, 2, usize::MAX);
    kit.fill(0);
    let all = content();
    let digests = |range: std::ops::Range<usize>| -> Vec<u8> {
        all[range].chunks(BLOCK as usize).flat_map(Sha256::digest).collect()
    };
    kit.disk.hash(1, 0, 0, true, 4);
    let whole = kit.answer();
    assert_eq!((&whole.data, &whole.more), (&sha(0), &digests(0..PIECE as usize)));
    kit.disk.hash(2, 0, 1, true, 4);
    let crossing = kit.answer();
    let end_of_first = PIECE as usize..70_000;
    assert_eq!((&crossing.data, &crossing.more), (&sha(1), &digests(end_of_first)));
    kit.disk.hash2(3, 0, 0, BLOCK);
    assert_eq!(kit.answer().more, digests(BLOCK as usize..2 * BLOCK as usize));
}

#[test]
fn a_check_trusts_files_that_fit() {
    let kit = Kit::new(1, 2, usize::MAX);
    let expect = || {
        let expected = Expected {
            hashes: hashes(),
            doubted_since: None,
        };
        kit.disk.0.expect(key(0), expected);
    };
    expect();
    let fresh = kit.check(true, &[]);
    assert!(fine(&fresh));
    assert_eq!(fresh.status, 0);
    assert_eq!(std::fs::metadata(kit.out(0, "a.bin.part")).unwrap().len(), 70_000);
    assert!(kit.out(0, "empty.part").exists(), "nobody else makes an empty file");
    assert_eq!(kit.check(true, &[]).status, 1, "something is there that nobody knows");

    kit.fill(0);
    assert_eq!(kit.check(true, &[0b1110_0000]).status, 0);
    assert_eq!(kit.check(false, &[0b1110_0000]).status, 1, "the user asked for it");
    kit.disk.write(1, 0, 2, 0, &[9; BLOCK as usize]);
    assert!(fine(&kit.answer()));
    assert_eq!(kit.check(true, &[0b1110_0000]).status, 1, "a piece is damaged");
    assert_eq!(
        kit.check(true, &[0b1100_0000]).status,
        0,
        "nobody said that one is here"
    );

    cut(&kit.out(0, "a.bin.part"), 60_000, &kit);
    assert_eq!(kit.check(true, &[0b1000_0000]).status, 1, "the file ends too early");
}

/// Too many pieces to compare each, and the damaged one is none of those picked.
#[test]
fn a_damaged_piece_of_an_unwanted_file_is_noticed() {
    const PICKED_OVER: usize = 7;
    let all = content();
    let mut kit = Kit::new(0, 2, usize::MAX);
    kit.register(0);
    let layout = LtLayout {
        hash: key(0),
        piece_len: BLOCK,
        total: TOTAL as u64,
        sizes: SIZES.to_vec(),
    };
    kit.disk.open(0, layout);
    let hashes = all.chunks(BLOCK as usize).flat_map(Sha1::digest).collect();
    let expected = Expected {
        hashes,
        doubted_since: None,
    };
    kit.disk.0.expect(key(0), expected);
    let p = kit.registry.get(&key(0)).unwrap();
    p.wanted.write().unwrap().remove(&2);
    std::fs::create_dir_all(kit.out(0, "")).unwrap();
    std::fs::write(kit.out(0, "a.bin.part"), &all[..70_000]).unwrap();
    std::fs::write(kit.out(0, "b.bin"), b"somebody else's").unwrap();
    p.parts.write(2, 0, &all[70_000..]).unwrap();
    let have = [0xFF, 0b1110_0000];
    assert_eq!(kit.check(true, &have).status, 0);

    let at = PICKED_OVER * BLOCK as usize + 5;
    p.parts.write(2, (at - 70_000) as u64, &[!all[at]]).unwrap();
    assert_eq!(kit.check(true, &have).status, 1);
}

fn cut(path: &Path, len: u64, kit: &Kit) {
    kit.disk.0.moved(&key(0));
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_len(len).unwrap();
}

/// libtorrent goes past a whole file by the number that comes with its error.
#[test]
fn a_missing_file_is_told_by_its_number() {
    let kit = Kit::new(1, 2, usize::MAX);
    kit.disk.hash(1, 0, 2, true, 0);
    let answer = kit.answer();
    assert_eq!((answer.problem.kind, answer.problem.file), (LtDiskError::NotFound, 2));
    kit.disk.hash(2, 0, 0, true, 0);
    let answer = kit.answer();
    assert_eq!((answer.problem.kind, answer.problem.file), (LtDiskError::NotFound, 0));
}

#[cfg(windows)]
#[test]
fn a_missing_drive_is_not_a_missing_file() {
    let kit = Kit::new(1, 2, usize::MAX);
    kit.gates[0].gone.store(true, Ordering::SeqCst);
    assert_eq!(kit.check(true, &[0b1000_0000]).status, 2);
    assert_eq!(kit.registry.notes.take(), [(key(0), StorageNote::Gone)]);
}
