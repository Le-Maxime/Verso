//! Seekable dictzip, using its RA extra field rather than inflating the file.
use anyhow::{Context, Result, ensure};
use flate2::{Decompress, FlushDecompress};
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

/// Decompressed blocks kept for nearby definitions.
const CACHED: usize = 8;
/// The longest gzip file name or comment read, with its NUL.
const MAX_HEADER_STRING: usize = 65536;

pub struct Definitions {
    file: File,
    zip: Option<Zip>,
    pub len: u64,
}
struct Zip {
    chunk: usize,
    offsets: Vec<u64>,
    cache: VecDeque<(usize, Vec<u8>)>,
    /// Kept between blocks: a new inflater allocates tens of KiB.
    decoder: Decompress,
    compressed: Vec<u8>,
}
fn u16le(b: &[u8]) -> usize {
    u16::from_le_bytes([b[0], b[1]]) as usize
}
impl Definitions {
    pub fn open(path: &Path, compressed: bool) -> Result<Self> {
        let mut file = File::open(path)?;
        let file_len = file.metadata()?.len();
        if !compressed {
            return Ok(Self { file, zip: None, len: file_len });
        }
        let mut header = [0; 12];
        file.read_exact(&mut header)?;
        ensure!(
            header[..3] == [31, 139, 8] && header[3] & 4 != 0 && header[3] & 0xe0 == 0,
            "Definitions are not dictzip (missing random-access header)"
        );
        let mut extra = vec![0; u16le(&header[10..])];
        file.read_exact(&mut extra)?;
        let mut pos = 0;
        let mut table = None;
        while pos < extra.len() {
            ensure!(pos + 4 <= extra.len(), "Truncated gzip extra field");
            let size = u16le(&extra[pos + 2..]);
            let data = extra.get(pos + 4..pos + 4 + size).context("Truncated dictzip table")?;
            if &extra[pos..pos + 2] == b"RA" {
                ensure!(data.len() >= 6 && u16le(data) == 1, "Unsupported dictzip version");
                let chunk = u16le(&data[2..]);
                let count = u16le(&data[4..]);
                ensure!(chunk > 0 && count > 0 && data.len() == 6 + count * 2, "Invalid dictzip table");
                table = Some((chunk, data[6..].as_chunks::<2>().0.iter().map(|b| u16le(b)).collect::<Vec<_>>()));
            }
            pos += 4 + size;
        }
        // Optional gzip filename and comment are NUL terminated and bounded.
        // Read in chunks, then back to just past the NUL.
        for flag in [8, 16] {
            if header[3] & flag != 0 {
                let mut chunk = [0; 512];
                let mut seen = 0;
                loop {
                    ensure!(seen < MAX_HEADER_STRING, "Oversized gzip header");
                    let want = chunk.len().min(MAX_HEADER_STRING - seen);
                    let n = match file.read(&mut chunk[..want]) {
                        Ok(0) => return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into()),
                        Ok(n) => n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e.into()),
                    };
                    if let Some(end) = chunk[..n].iter().position(|&b| b == 0) {
                        file.seek(SeekFrom::Current(end as i64 + 1 - n as i64))?;
                        break;
                    }
                    seen += n;
                }
            }
        }
        if header[3] & 2 != 0 {
            let mut crc = [0; 2];
            file.read_exact(&mut crc)?;
        }
        let (chunk, sizes) = table.context("Missing dictzip RA table")?;
        let mut offsets = vec![file.stream_position()?];
        for size in sizes {
            ensure!(size > 0, "Empty compressed chunk");
            offsets.push(offsets.last().unwrap() + size as u64);
        }
        // dictzip has one gzip member, whose ISIZE fits in 32 bits.
        ensure!(file_len >= 8 && *offsets.last().unwrap() <= file_len - 8, "Truncated dictzip data");
        file.seek(SeekFrom::End(-4))?;
        let mut size = [0; 4];
        file.read_exact(&mut size)?;
        let len = u32::from_le_bytes(size) as u64;
        ensure!(
            len > (offsets.len() as u64 - 2) * chunk as u64 && len <= (offsets.len() as u64 - 1) * chunk as u64,
            "Invalid dictzip uncompressed size"
        );
        let zip =
            Zip { chunk, offsets, cache: VecDeque::new(), decoder: Decompress::new(false), compressed: Vec::new() };
        Ok(Self { file, zip: Some(zip), len })
    }
    pub fn read(&mut self, offset: u64, size: u32) -> Result<Vec<u8>> {
        ensure!(size <= 1024 * 1024, "Definition exceeds the 1 MiB limit");
        let end = offset.checked_add(size as u64).context("Definition offset overflow")?;
        ensure!(end <= self.len, "Definition points outside the data file");
        let mut output = Vec::with_capacity(size as usize);
        let Some(zip) = &mut self.zip else {
            self.file.seek(SeekFrom::Start(offset))?;
            output.resize(size as usize, 0);
            self.file.read_exact(&mut output)?;
            return Ok(output);
        };
        let mut at = offset;
        while at < end {
            let number = (at / zip.chunk as u64) as usize;
            let block = if let Some(i) = zip.cache.iter().position(|(n, _)| *n == number) {
                zip.cache.remove(i).unwrap().1
            } else {
                self.file.seek(SeekFrom::Start(zip.offsets[number]))?;
                let compressed = &mut zip.compressed;
                compressed.resize((zip.offsets[number + 1] - zip.offsets[number]) as usize, 0);
                self.file.read_exact(compressed)?;
                let expected = (self.len - number as u64 * zip.chunk as u64).min(zip.chunk as u64) as usize;
                // A full cache gives up its oldest block's buffer.
                let mut block = if zip.cache.len() >= CACHED { zip.cache.pop_front().unwrap().1 } else { Vec::new() };
                block.clear();
                block.resize(expected + 1, 0);
                let decoder = &mut zip.decoder;
                decoder.reset(false);
                decoder.decompress(compressed, &mut block, FlushDecompress::Sync)?;
                ensure!(
                    decoder.total_out() == expected as u64 && decoder.total_in() == compressed.len() as u64,
                    "Corrupt dictzip block"
                );
                block.truncate(expected);
                block
            };
            let start = (at % zip.chunk as u64) as usize;
            let count = (block.len() - start).min((end - at) as usize);
            output.extend_from_slice(&block[start..start + count]);
            at += count as u64;
            zip.cache.push_back((number, block));
            if zip.cache.len() > CACHED {
                zip.cache.pop_front();
            }
        }
        Ok(output)
    }
}
