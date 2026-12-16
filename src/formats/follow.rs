//! Follow a growing file: every check reads only the bytes appended since
//! the last one. Polling (size and modification time), no file watcher.
//! A file that shrank, or whose bytes before the last offset changed
//! (checked on the last 4 KB), was replaced: the tab reloads in full.
//! New bytes are decoded in the file's character set as they arrive, and
//! lines are cut in the decoded text: in UTF-16 a 0x0A byte is no line break.

use encoding_rs::{Decoder, Encoding};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

const TAIL: usize = 4096;

#[derive(Debug, Clone, PartialEq)]
pub enum FollowStep {
    Unchanged,
    /// Complete lines, each ending in a line break.
    Appended(String),
    Reload,
}

pub struct FollowState {
    pub offset: u64,
    pub len: u64,
    pub modified: Option<SystemTime>,
    /// The last bytes before `offset`, to recognise a replaced file.
    pub tail: Vec<u8>,
    /// The file's character set.
    pub encoding: &'static Encoding,
    /// Keeps a character cut between two checks for the next one.
    decoder: Decoder,
    /// A line still being written.
    pub carry: String,
}

fn read_range(path: &Path, from: u64, len: u64) -> io::Result<Vec<u8>> {
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(from))?;
    let mut buf = Vec::with_capacity(len as usize);
    f.take(len).read_to_end(&mut buf)?;
    Ok(buf)
}

impl FollowState {
    /// Follow `path` from its end. `charset` is the set the tab was read in
    /// (a WHATWG name); `None` tells it from the file's head.
    ///
    /// ponytail: a file empty at the start is taken as UTF-8; a reload
    /// (the file replaced) starts afresh with the tab's new set.
    pub fn start(path: &Path, charset: Option<&str>) -> io::Result<Self> {
        let encoding = match charset.and_then(|c| Encoding::for_label(c.as_bytes())) {
            Some(enc) => enc,
            None => crate::data::encoding::sniff_file(path)?,
        };
        let meta = std::fs::metadata(path)?;
        let len = meta.len();
        let from = len.saturating_sub(TAIL as u64);
        Ok(Self {
            offset: len,
            len,
            modified: meta.modified().ok(),
            tail: read_range(path, from, len - from)?,
            encoding,
            decoder: encoding.new_decoder_without_bom_handling(),
            carry: String::new(),
        })
    }

    /// Read at most `max_bytes` new bytes. ponytail: one slice per check so a
    /// burst of megabytes never stalls a frame; the rest comes next second.
    pub fn step(&mut self, path: &Path, max_bytes: u64) -> io::Result<FollowStep> {
        let meta = std::fs::metadata(path)?;
        let (len, modified) = (meta.len(), meta.modified().ok());
        if len < self.offset {
            return Ok(FollowStep::Reload);
        }
        if len == self.len && modified == self.modified && len == self.offset {
            return Ok(FollowStep::Unchanged);
        }
        let from = self.offset - self.tail.len() as u64;
        if read_range(path, from, self.tail.len() as u64)? != self.tail {
            return Ok(FollowStep::Reload);
        }
        let take = (len - self.offset).min(max_bytes);
        let new = read_range(path, self.offset, take)?;
        self.offset += new.len() as u64;
        self.len = len;
        self.modified = modified;
        self.tail.extend_from_slice(&new);
        if self.tail.len() > TAIL {
            self.tail.drain(..self.tail.len() - TAIL);
        }
        let room = self
            .decoder
            .max_utf8_buffer_length(new.len())
            .unwrap_or(new.len() * 3 + 16);
        self.carry.reserve(room);
        let (result, _, _) = self.decoder.decode_to_string(&new, &mut self.carry, false);
        // The reserve above is the worst case, so the whole slice is decoded.
        debug_assert!(matches!(result, encoding_rs::CoderResult::InputEmpty));
        let Some(end) = self.carry.rfind('\n') else {
            return Ok(FollowStep::Unchanged);
        };
        let rest = self.carry.split_off(end + 1);
        Ok(FollowStep::Appended(std::mem::replace(
            &mut self.carry,
            rest,
        )))
    }
}

/// The file's first line in `encoding`, without BOM and line break: a
/// delimited file's header, put in front of appended lines so they parse
/// with the same names. Read from the first [`SNIFF_BYTES`] at most.
///
/// [`SNIFF_BYTES`]: crate::data::encoding::SNIFF_BYTES
pub fn first_line(path: &Path, encoding: &'static Encoding) -> io::Result<String> {
    let head = read_range(path, 0, crate::data::encoding::SNIFF_BYTES as u64)?;
    let (text, _) = crate::data::encoding::decode_with(&head, Some(encoding));
    let line = text.split('\n').next().unwrap_or_default();
    Ok(line
        .trim_start_matches('\u{feff}')
        .trim_end_matches('\r')
        .to_string())
}

#[cfg(test)]
#[path = "follow_tests.rs"]
mod tests;
