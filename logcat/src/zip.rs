//! 从 ZIP 中读取一个文件，用于 bugreport。

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use flate2::read::DeflateDecoder;

/// 目录结尾记录的长度，不含注释。
const END_SIZE: u64 = 22;
const MAX_COMMENT: u64 = u16::MAX as u64;

/// 读出第一个名称符合条件的文件，没有时返回 `None`。
pub fn read_entry(file: &Path, wanted: impl Fn(&str) -> bool) -> io::Result<Option<Vec<u8>>> {
    let mut input = File::open(file)?;
    let size = input.metadata()?.len();
    let tail_start = size.saturating_sub(END_SIZE + MAX_COMMENT);
    let tail = read_at(&mut input, tail_start, size - tail_start)?;
    let end = tail.windows(4).rposition(|bytes| bytes == b"PK\x05\x06").ok_or_else(invalid)?;
    let count = short(&tail, end + 10)?;
    let directory = read_at(&mut input, int(&tail, end + 16)?.into(), int(&tail, end + 12)?.into())?;
    let mut at = 0;
    for _ in 0..count {
        if directory.get(at..at + 4) != Some(b"PK\x01\x02") {
            return Err(invalid());
        }
        let name_size = usize::from(short(&directory, at + 28)?);
        let name = String::from_utf8_lossy(directory.get(at + 46..at + 46 + name_size).ok_or_else(invalid)?);
        if wanted(&name) {
            let method = short(&directory, at + 10)?;
            let compressed = u64::from(int(&directory, at + 20)?);
            let offset = u64::from(int(&directory, at + 42)?);
            // 文件自己的头部中，名称与附加信息的长度可能与目录中的不同。
            let header = read_at(&mut input, offset, 30)?;
            let start = offset + 30 + u64::from(short(&header, 26)?) + u64::from(short(&header, 28)?);
            input.seek(SeekFrom::Start(start))?;
            let mut data = Vec::new();
            match method {
                0 => input.take(compressed).read_to_end(&mut data)?,
                8 => DeflateDecoder::new(input.take(compressed)).read_to_end(&mut data)?,
                _ => return Err(io::Error::other(format!("Unsupported compression in {}", file.display()))),
            };
            return Ok(Some(data));
        }
        at += 46 + name_size + usize::from(short(&directory, at + 30)?) + usize::from(short(&directory, at + 32)?);
    }
    Ok(None)
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid ZIP file")
}

fn read_at(input: &mut File, offset: u64, size: u64) -> io::Result<Vec<u8>> {
    input.seek(SeekFrom::Start(offset))?;
    let mut data = Vec::new();
    input.take(size).read_to_end(&mut data)?;
    if data.len() as u64 == size { Ok(data) } else { Err(invalid()) }
}

fn short(data: &[u8], at: usize) -> io::Result<u16> {
    data.get(at..at + 2).and_then(|bytes| bytes.try_into().ok()).map(u16::from_le_bytes).ok_or_else(invalid)
}

fn int(data: &[u8], at: usize) -> io::Result<u32> {
    data.get(at..at + 4).and_then(|bytes| bytes.try_into().ok()).map(u32::from_le_bytes).ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_files() {
        let file = std::env::temp_dir().join(format!("logcat-zip-{}", std::process::id()));
        for data in [&b""[..], b"PK\x05\x06", b"not a zip"] {
            std::fs::write(&file, data).unwrap();
            assert!(read_entry(&file, |_| true).is_err());
        }
        std::fs::remove_file(&file).unwrap();
    }
}
