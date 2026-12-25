//! Damaged and hostile input for the tests of all parsers, here and in other
//! crates. Everything is made from a seed, so that a failure can be repeated,
//! and runs within a bound of time and memory that is measured.
#![allow(dead_code)]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    io::Write,
    ops::Range,
    sync::{
        Mutex, MutexGuard, Once,
        atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst},
    },
    thread,
    time::{Duration, Instant},
};

/// Counts what a test program has allocated. Each program that uses
/// [`alone`] names it as its `#[global_allocator]`.
pub struct Counting;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
/// No test may take more than this from the computer it runs on.
static MOST: AtomicUsize = AtomicUsize::new(1 << 30);

fn grown(by: usize) {
    let now = NOW.fetch_add(by, SeqCst) + by;
    PEAK.fetch_max(now, SeqCst);
    if now > MOST.load(SeqCst) {
        MOST.store(usize::MAX, SeqCst);
        give_up("over 1 GB of memory");
    }
}

// SAFETY: every call goes to the system's allocator as it came.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        grown(layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        grown(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        match size.checked_sub(layout.size()) {
            Some(more) => grown(more),
            None => drop(NOW.fetch_sub(layout.size() - size, SeqCst)),
        }
        unsafe { System.realloc(at, layout, size) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), SeqCst);
        unsafe { System.dealloc(at, layout) }
    }
}

/// What is being read, for [`give_up`]: a seed and a round, or a made case.
static SEED: AtomicU64 = AtomicU64::new(0);
static ROUND: AtomicU64 = AtomicU64::new(0);
/// When it has to be done, in milliseconds since the program began; 0 for never.
static DEADLINE: AtomicU64 = AtomicU64::new(0);

fn give_up(why: &str) -> ! {
    // Not with `eprintln`, which the test harness keeps to itself.
    let (seed, round) = (SEED.load(SeqCst), ROUND.load(SeqCst));
    let _ = writeln!(
        std::io::stderr(),
        "\nhostile input: {why}, at seed {seed} round {round}"
    );
    std::process::abort()
}

fn clock() -> u64 {
    static START: Mutex<Option<Instant>> = Mutex::new(None);
    let mut start = START.lock().unwrap_or_else(|e| e.into_inner());
    start.get_or_insert_with(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Ends the program when a case never does.
fn watch() {
    static WATCH: Once = Once::new();
    WATCH.call_once(|| {
        thread::spawn(|| {
            loop {
                thread::sleep(Duration::from_millis(200));
                let deadline = DEADLINE.load(SeqCst);
                if deadline != 0 && clock() > deadline {
                    give_up("it takes too long");
                }
            }
        });
    });
}

/// The longest that one case may take, also in a debug build on a busy computer.
pub const TIME: Duration = Duration::from_secs(20);

/// The right to measure. A program runs its tests side by side, and they would
/// count each other's memory, so every test begins with [`alone`].
pub struct Alone(#[allow(unused)] MutexGuard<'static, ()>);

pub fn alone() -> Alone {
    static ONE: Mutex<()> = Mutex::new(());
    Alone(ONE.lock().unwrap_or_else(|e| e.into_inner()))
}

impl Alone {
    /// Runs `case`, which may take [`TIME`] and allocate `mib` MiB more than
    /// there is. Where [`Counting`] is not the allocator only the time counts.
    #[track_caller]
    pub fn bounded<T>(&self, what: &str, mib: usize, case: impl FnOnce() -> T) -> T {
        struct Done;
        impl Drop for Done {
            fn drop(&mut self) {
                DEADLINE.store(0, SeqCst);
            }
        }
        watch();
        let before = NOW.load(SeqCst);
        PEAK.store(before, SeqCst);
        let start = Instant::now();
        DEADLINE.store(clock() + TIME.as_millis() as u64, SeqCst);
        let done = Done;
        let out = case();
        drop(done);
        let took = start.elapsed();
        let peak = PEAK.load(SeqCst).saturating_sub(before) >> 20;
        if peak > 20 || took.as_millis() > 200 {
            println!("{what}: {peak} MiB, {took:?}");
        }
        assert!(peak <= mib, "{what}: took {peak} MiB of {mib}");
        out
    }

    /// Gives `read` `rounds` damaged versions of each of `files`, made by `damage`,
    /// for every seed. Each may allocate `mib` MiB. `read` says whether it got
    /// anything out of it. At least one in a hundred has to, or only the first check
    /// of a parser would be tested.
    pub fn survive<S>(
        &self,
        what: &str,
        mib: usize,
        files: &[S],
        rounds: usize,
        damage: impl Fn(&S, &mut Random) -> Vec<u8>,
        mut read: impl FnMut(usize, &[u8]) -> bool,
    ) {
        struct Say;
        impl Drop for Say {
            fn drop(&mut self) {
                if thread::panicking() {
                    let (seed, round) = (SEED.load(SeqCst), ROUND.load(SeqCst));
                    eprintln!("at seed {seed}, round {round}");
                }
            }
        }
        let _say = Say;
        let (mut opened, mut tried) = (vec![0; files.len()], 0);
        let mut slowest = Duration::ZERO;
        for seed in seeds() {
            let mut random = Random::new(seed);
            SEED.store(seed, SeqCst);
            for round in 0..rounds {
                ROUND.store(round as u64, SeqCst);
                tried += 1;
                for (n, file) in files.iter().enumerate() {
                    let bytes = damage(file, &mut random);
                    let start = Instant::now();
                    let got = self.bounded(what, mib, || read(n, &bytes));
                    slowest = slowest.max(start.elapsed());
                    opened[n] += usize::from(got);
                }
            }
        }
        println!("{what}: {tried} of each, read {opened:?}, slowest {slowest:?}");
        assert!(
            opened.iter().all(|&n| n * 100 >= tried),
            "{what}: too few get past the first check: {opened:?} of {tried}"
        );
    }
}

/// One of everything a document can hold.
pub const EVERYTHING: &str = r##"{"format":"refdesk/2","items":[
{"id":1,"kind":"image","asset":"a.png","name":"A","source":"R/A.png","pixels":[40,30],"turns":1,"mirror":true,"crop":[0.1,0.1,0.5,0.5],"cut":"b.png","bounds":[0,0,40,30],"color":"#ffe4a1","size":1,"rot":30,"opacity":0.5,"gray":true,"group":7},
{"id":2,"kind":"note","text":"# Head\n- [x] done","bounds":[5,5,200,90],"size":18,"min_height":50,"color":"#ffe4a1","plain":true},
{"id":3,"kind":"stroke","points":[[0,0],[5,5],[10,3.5]],"pressure":[1,0.5,2],"bounds":[0,0,10,5],"size":3,"color":"#ff855e"},
{"id":4,"kind":"arrow","points":[[0,0],[50,60]],"bounds":[0,0,50,60],"size":4,"color":"#ff855e"},
{"id":5,"kind":"rect","bounds":[1,2,3,4],"size":2,"color":"#ff855e","locked":true,"hidden":true},
{"id":6,"kind":"video","asset":"v.mp4","name":"V","bounds":[0,0,16,9],"color":"#ffe4a1","size":1,"paused":true},
{"id":7,"kind":"model","asset":"m.glb","name":"M","bounds":[0,0,16,9],"color":"#ffe4a1","size":1,"camera":{"yaw":1,"fov":20},"light":{"power":2},"look":"clay","pose":{"joints":{"arm":[1,2,3]},"lift":0.5},"ink":[{"color":"#ff855e","size":0.1,"at":[0,1,0.5,0.5]}],"clip":1,"time":2,"shadow":false},
{"id":8,"kind":"sticker","asset":"a.png","of":{"deep":[1,[2,{"x":"b.png"}]]}}],
"navigation":{"views":{"Detail":{"center":[220,120],"zoom":2}},"groups":{"A/B":[1,2],"C":[3]}},
"comments":[{"id":9,"at":[1,2],"on":1,"uv":[0.5,0.5],"done":true,"thread":[{"by":"","text":"hello","time":5}]}],
"background":"#202020","next":10,"view":{"center":[0,0],"zoom":1},"revision":3,"later":{"a":[1,2]}}"##;

/// Xorshift.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        Self((seed + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15))
    }
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
    pub fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

/// The seeds to try: one, or those that `REFDESK_FUZZ` names, such as `50` for
/// the first fifty and `50..100` for the next.
fn seeds() -> Range<u64> {
    let Ok(text) = std::env::var("REFDESK_FUZZ") else {
        return 0..1;
    };
    let number = |s: &str| s.trim().parse().expect("REFDESK_FUZZ is a number or A..B");
    match text.split_once("..") {
        Some((from, to)) => number(from)..number(to),
        None => 0..number(&text),
    }
}

/// Bytes with a few of them changed. Every third change is at one of `fields`,
/// where a file keeps its lengths and offsets.
pub fn damage(file: &[u8], fields: &[usize], random: &mut Random) -> Vec<u8> {
    let mut out = file.to_vec();
    for _ in 0..1 + random.below(5) {
        if out.len() < 16 {
            break;
        }
        let len = out.len();
        let place = |random: &mut Random| match random.below(3) {
            0 if !fields.is_empty() => (*random.pick(fields)).min(len - 1),
            1 => random.below(len.min(200)),
            _ => random.below(len),
        };
        let at = place(random);
        match random.below(12) {
            0 => out.truncate(at.max(1)),
            1 => drop(out.drain(at..(at + 1 + random.below(64)).min(len))),
            2 => {
                let part = out[at..(at + 1 + random.below(300)).min(len)].to_vec();
                let to = place(random);
                out.splice(to..to, part);
            }
            3 => {
                // Two lengths or offsets trade places.
                let (a, b) = (at.min(len - 4), place(random).min(len - 4));
                for n in 0..4 {
                    out.swap(a + n, b + n);
                }
            }
            4 | 5 => out[at] ^= 1 << random.below(8),
            6 => out[at] = random.below(256) as u8,
            _ => {
                let edges = [
                    0,
                    1,
                    0x7f,
                    0xff,
                    0x7fff,
                    0xffff,
                    0x7fff_ffff,
                    0xffff_ffff,
                    u64::MAX,
                    len as u64,
                    len as u64 - 1,
                    0x7ff0_0000_0000_0000,
                    0x7fef_ffff_ffff_ffff,
                    random.below(100_000) as u64,
                ];
                let value = *random.pick(&edges);
                let width = *random.pick(&[2, 4, 8]);
                let bytes = match random.below(2) {
                    0 => value.to_le_bytes(),
                    _ => (value << (64 - 8 * width)).to_be_bytes(),
                };
                let end = (at + width).min(len);
                out[at..end].copy_from_slice(&bytes[..end - at]);
            }
        }
    }
    out
}

/// The numbers in the headers of a ZIP.
pub fn zip_fields(zip: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    for at in 0..zip.len().saturating_sub(4) {
        let numbers: &[usize] = match &zip[at..at + 4] {
            b"PK\x03\x04" => &[6, 8, 14, 18, 22, 26, 28],
            b"PK\x01\x02" => &[8, 10, 16, 20, 24, 28, 30, 32, 34, 38, 42],
            b"PK\x05\x06" => &[4, 6, 8, 10, 12, 16, 20],
            _ => continue,
        };
        out.extend(numbers.iter().map(|n| at + n));
    }
    out
}

/// The checksum of ZIP and PNG.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// Give every part of a damaged PNG the checksum of what is in it now.
pub fn mend_png(png: &mut [u8]) {
    let mut at = 8;
    while let Some(length) = png.get(at..at + 4) {
        let length = u32::from_be_bytes(length.try_into().unwrap()) as usize;
        let end = at + 8 + length;
        if png.len() < end + 4 {
            break;
        }
        let crc = crc32(&png[at + 4..end]);
        png[end..end + 4].copy_from_slice(&crc.to_be_bytes());
        at = end + 4;
    }
}

/// Where the entries of a ZIP are listed, and the end of that list.
pub fn directory(zip: &[u8]) -> (Vec<usize>, usize) {
    let end = zip.windows(4).rposition(|w| w == b"PK\x05\x06").unwrap();
    let mut at = u32::from_le_bytes(zip[end + 16..end + 20].try_into().unwrap()) as usize;
    let mut entries = Vec::new();
    while zip[at..].starts_with(b"PK\x01\x02") {
        entries.push(at);
        let long = |n: usize| usize::from(u16::from_le_bytes([zip[at + n], zip[at + n + 1]]));
        at += 46 + long(28) + long(30) + long(32);
    }
    (entries, end)
}

/// `zip` with one more entry for each of `names`. All have the data of the
/// `nth` that was there, so they cost next to nothing.
pub fn with_twins(zip: &[u8], nth: usize, names: impl Iterator<Item = String>) -> Vec<u8> {
    let (entries, end) = directory(zip);
    let mut out = zip[..end].to_vec();
    let mut count = entries.len();
    for name in names {
        let mut entry = zip[entries[nth]..entries[nth] + 46].to_vec();
        entry[28..34].fill(0);
        entry[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend(entry);
        out.extend(name.as_bytes());
        count += 1;
    }
    let start = zip[end + 16..end + 20].to_vec();
    let at = u32::from_le_bytes(start.clone().try_into().unwrap()) as usize;
    let size = (out.len() - at) as u64;
    if count >= 0xffff {
        // Too many for the usual end of the list, so a ZIP64 one is before it.
        let more = out.len() as u64;
        out.extend(b"PK\x06\x06\x2c\0\0\0\0\0\0\0\x2d\0\x2d\0\0\0\0\0\0\0\0\0");
        for value in [count as u64, count as u64, size, at as u64] {
            out.extend(value.to_le_bytes());
        }
        out.extend(b"PK\x06\x07\0\0\0\0");
        out.extend(more.to_le_bytes());
        out.extend([1, 0, 0, 0]);
    }
    let count = (count.min(0xffff) as u16).to_le_bytes();
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend([count, count].concat());
    out.extend((size as u32).to_le_bytes());
    out.extend(start);
    out.extend([0, 0]);
    out
}

/// JSON with a few of its values, names and brackets changed. Most of it can
/// still be parsed.
pub fn damage_json(text: &str, random: &mut Random) -> String {
    const ODD: [&str; 30] = [
        "0",
        "-1",
        "1",
        "2",
        "0.5",
        "1e999",
        "-1e308",
        "1e308",
        "5e-324",
        "1e-300",
        "20000",
        "1000000",
        "4294967295",
        "9007199254740993",
        "18446744073709551615",
        "-9223372036854775808",
        "NaN",
        "null",
        "true",
        "false",
        "\"\"",
        "\"x\"",
        "\"../a.png\"",
        "\"\\u0000\"",
        "[]",
        "{}",
        "[[[[[[]]]]]]",
        "[1]",
        "{\"a\":{\"b\":[1]}}",
        "\"model\"",
    ];
    let mut parts: Vec<&str> = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        at += 1;
        if bytes[start] == b'"' {
            while at < bytes.len() && bytes[at] != b'"' {
                at += if bytes[at] == b'\\' { 2 } else { 1 };
            }
            at = (at + 1).min(bytes.len());
        } else if !b"[]{},:".contains(&bytes[start]) {
            while at < bytes.len() && !b"[]{},:\"".contains(&bytes[at]) {
                at += 1;
            }
        }
        parts.push(&text[start..at]);
    }
    let is_value = |p: &str| !"[]{},:".contains(p);
    for _ in 0..1 + random.below(4) {
        let value = |parts: &[&str], random: &mut Random| {
            let from = random.below(parts.len());
            (from..parts.len()).find(|&n| is_value(parts[n]))
        };
        if parts.len() < 8 {
            break;
        }
        let Some(at) = value(&parts, random) else {
            continue;
        };
        match random.below(12) {
            0 => {
                let end = (at + 1 + random.below(40)).min(parts.len());
                let part = parts[at..end].to_vec();
                parts.splice(at..at, part);
            }
            1 => drop(parts.drain(at..(at + 1 + random.below(4)).min(parts.len()))),
            2..=4 => {
                if let Some(other) = value(&parts, random) {
                    parts.swap(at, other);
                }
            }
            _ => parts[at] = random.pick(&ODD),
        }
    }
    parts.concat()
}
