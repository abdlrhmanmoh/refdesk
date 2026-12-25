use std::{
    io::{self, Read, Seek, SeekFrom},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

/// A ZIP of which only so much can be read until its list of files is known. The
/// library reads that list whole, however long it is.
pub struct Listing<R> {
    from: R,
    left: Left,
}

#[derive(Clone)]
pub struct Left(Arc<AtomicU64>);

impl Left {
    /// The list was not too long, so from now on all can be read.
    pub fn done(&self) {
        self.0.store(u64::MAX, Relaxed);
    }
    /// It was.
    pub fn is_none(&self) -> bool {
        self.0.load(Relaxed) == 0
    }
}

impl<R> Listing<R> {
    pub fn new(from: R, most: u64) -> (Self, Left) {
        let left = Left(Arc::new(AtomicU64::new(most)));
        let own = left.clone();
        (Self { from, left: own }, left)
    }
}

impl<R: Read> Read for Listing<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.from.read(into)?;
        let left = self.left.0.load(Relaxed);
        if left != u64::MAX {
            let left = left.saturating_sub(read as u64);
            self.left.0.store(left, Relaxed);
            if left == 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "too many files"));
            }
        }
        Ok(read)
    }
}

impl<R: Seek> Seek for Listing<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.from.seek(to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

    #[test]
    fn a_long_list_is_refused_and_long_files_are_not() {
        let mut out = ZipWriter::new(Cursor::new(Vec::new()));
        for n in 0..100 {
            let options = SimpleFileOptions::default();
            out.start_file(format!("{n:03}"), options).unwrap();
            out.write_all(&[7; 1000]).unwrap();
        }
        let bytes = out.finish().unwrap().into_inner();
        let open = |most| {
            let (source, left) = Listing::new(Cursor::new(&bytes), most);
            (ZipArchive::new(source), left)
        };
        let (zip, left) = open(4000);
        assert!(zip.is_err() && left.is_none());
        // The list is 4900 bytes, and the end of the file is searched for it.
        let (zip, left) = open(10_000);
        left.done();
        let mut zip = zip.unwrap();
        for n in 0..100 {
            let mut data = Vec::new();
            zip.by_index(n).unwrap().read_to_end(&mut data).unwrap();
            assert_eq!(data, [7; 1000]);
        }
    }
}
