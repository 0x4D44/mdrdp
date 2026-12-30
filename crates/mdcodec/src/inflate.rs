//! Deflate decoding (RFC 1951): one resumable core over a `BufRead`.
//!
//! The core writes into a caller's slice whose filled part is the match
//! history. A one-shot decode hands it the whole output; a stream hands it a
//! window and slides it.

use std::io::{self, BufRead, ErrorKind};

pub(crate) const WINDOW: usize = 32 * 1024;
const LITLEN_BITS: u32 = 11;
const DIST_BITS: u32 = 8;
const LITLEN_TABLE: usize = 4096;
const DIST_TABLE: usize = 1024;
const MAX_CODE: u32 = 15;

// Entry layout: bits 0..5 are the bits to consume (0 marks an unused code),
// 5..8 the kind, 8..16 the extra bits or the subtable's index bits, 16..32 the
// literal, base value or subtable offset.
const CODE_BITS: u32 = 0x1f;
const END: u32 = 1 << 5;
const SUBTABLE: u32 = 1 << 6;
const LITERAL: u32 = 1 << 7;

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
pub(crate) const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

#[derive(Debug)]
pub(crate) enum Error {
    Io(io::Error),
    Corrupt(&'static str),
}

impl From<Error> for io::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Io(error) => error,
            Error::Corrupt(what) => io::Error::new(
                ErrorKind::InvalidData,
                format!("corrupt deflate data: {what}"),
            ),
        }
    }
}

fn truncated() -> Error {
    Error::Io(io::Error::new(
        ErrorKind::UnexpectedEof,
        "deflate data ends early",
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    /// The output is full and at least one more byte is due.
    Full,
    Done,
}

#[derive(Clone, Copy, Debug)]
enum State {
    BlockHeader,
    Stored(usize),
    Codes,
    Match { len: usize, dist: usize },
    Done,
}

pub(crate) struct Inflate {
    state: State,
    last_block: bool,
    bits: u64,
    count: u32,
    litlen: Box<[u32; LITLEN_TABLE]>,
    dist: Box<[u32; DIST_TABLE]>,
}

impl Inflate {
    pub(crate) fn new() -> Self {
        Self {
            state: State::BlockHeader,
            last_block: false,
            bits: 0,
            count: 0,
            litlen: Box::new([0; LITLEN_TABLE]),
            dist: Box::new([0; DIST_TABLE]),
        }
    }

    /// Decodes into `out[*pos..]`, with `out[..*pos]` as history. On `Done`
    /// the source stands at the first byte after the deflate data.
    pub(crate) fn run<S: BufRead>(
        &mut self,
        source: &mut S,
        out: &mut [u8],
        pos: &mut usize,
    ) -> Result<Status, Error> {
        loop {
            match self.state {
                State::Done => return Ok(Status::Done),
                State::BlockHeader => {
                    if self.last_block {
                        self.state = State::Done;
                        continue;
                    }
                    self.last_block = self.take(source, 1)? == 1;
                    self.state = match self.take(source, 2)? {
                        0 => {
                            // Fewer than eight bits are ever held here.
                            self.bits = 0;
                            self.count = 0;
                            let len = self.take(source, 16)?;
                            let check = self.take(source, 16)?;
                            if len ^ check != 0xffff {
                                return Err(Error::Corrupt("stored block length"));
                            }
                            State::Stored(len as usize)
                        }
                        1 => {
                            self.fixed_tables()?;
                            State::Codes
                        }
                        2 => {
                            self.dynamic_tables(source)?;
                            State::Codes
                        }
                        _ => return Err(Error::Corrupt("block type 3")),
                    };
                }
                State::Stored(0) => self.state = State::BlockHeader,
                State::Stored(left) => {
                    let space = out.get_mut(*pos..).unwrap_or_default();
                    if space.is_empty() {
                        return Ok(Status::Full);
                    }
                    let input = fill(source)?;
                    if input.is_empty() {
                        return Err(truncated());
                    }
                    let n = left.min(space.len()).min(input.len());
                    space[..n].copy_from_slice(&input[..n]);
                    source.consume(n);
                    *pos += n;
                    self.state = State::Stored(left - n);
                }
                State::Match { len, dist } => {
                    let n = len.min(out.len() - *pos);
                    copy_match(out, *pos, dist, n);
                    *pos += n;
                    if n < len {
                        self.state = State::Match { len: len - n, dist };
                        return Ok(Status::Full);
                    }
                    self.state = State::Codes;
                }
                State::Codes => {
                    let input = fill(source)?;
                    if input.len() >= FAST_INPUT && out.len() - *pos >= FAST_OUTPUT {
                        let used = self.fast(input, out, pos)?;
                        source.consume(used);
                    } else if self.symbol(source, out, pos)? {
                        return Ok(Status::Full);
                    }
                }
            }
        }
    }

    /// Decodes one symbol without reading past it. True when the output is full.
    fn symbol<S: BufRead>(
        &mut self,
        source: &mut S,
        out: &mut [u8],
        pos: &mut usize,
    ) -> Result<bool, Error> {
        let entry = self.lookup(source, false)?;
        if entry & LITERAL != 0 {
            let Some(slot) = out.get_mut(*pos) else {
                return Ok(true);
            };
            *slot = (entry >> 16) as u8;
            *pos += 1;
            self.drop_bits(entry & CODE_BITS);
            return Ok(false);
        }
        self.drop_bits(entry & CODE_BITS);
        if entry & END != 0 {
            self.state = State::BlockHeader;
            return Ok(false);
        }
        let len = (entry >> 16) + self.take(source, entry >> 8 & 0xff)?;
        let entry = self.lookup(source, true)?;
        self.drop_bits(entry & CODE_BITS);
        let dist = (entry >> 16) as usize + self.take(source, entry >> 8 & 0xff)? as usize;
        if dist > *pos {
            return Err(Error::Corrupt("match distance before the start"));
        }
        self.state = State::Match {
            len: len as usize,
            dist,
        };
        Ok(false)
    }

    /// Finds the next code's entry, pulling only the bytes that code needs.
    fn lookup<S: BufRead>(&mut self, source: &mut S, dist: bool) -> Result<u32, Error> {
        loop {
            let entry = if dist {
                find(&self.dist, self.bits, DIST_BITS)
            } else {
                find(&self.litlen, self.bits, LITLEN_BITS)
            };
            let len = entry & CODE_BITS;
            if len != 0 && len <= self.count {
                return Ok(entry);
            }
            if len == 0 && self.count >= MAX_CODE {
                return Err(Error::Corrupt("unassigned code"));
            }
            self.pull(source)?;
        }
    }

    fn fast(&mut self, input: &[u8], out: &mut [u8], pos: &mut usize) -> Result<usize, Error> {
        let last_input = input.len() - FAST_INPUT;
        let last_output = out.len() - FAST_OUTPUT;
        let mut bits = self.bits;
        let mut count = self.count;
        let mut read = 0usize;
        let mut at = *pos;
        let litlen = &*self.litlen;
        let dists = &*self.dist;

        // Tops `bits` up to at least 56. The bits above `count` may already
        // hold the next input; OR-ing the same input again is harmless.
        macro_rules! refill {
            () => {
                if let Some(word) = input.get(read..).and_then(|rest| rest.first_chunk::<8>()) {
                    bits |= u64::from_le_bytes(*word) << count;
                    read += (63 - count as usize) >> 3;
                    count |= 56;
                }
            };
        }
        macro_rules! consume {
            ($n:expr) => {{
                let n = $n;
                bits >>= n;
                count -= n;
            }};
        }

        while read <= last_input && at <= last_output {
            refill!();
            let mut entry = litlen[bits as usize & ((1 << LITLEN_BITS) - 1)];
            if entry & LITERAL != 0 {
                consume!(entry & CODE_BITS);
                out[at] = (entry >> 16) as u8;
                at += 1;
                entry = litlen[bits as usize & ((1 << LITLEN_BITS) - 1)];
                if entry & LITERAL != 0 {
                    consume!(entry & CODE_BITS);
                    out[at] = (entry >> 16) as u8;
                    at += 1;
                    entry = litlen[bits as usize & ((1 << LITLEN_BITS) - 1)];
                    if entry & LITERAL != 0 {
                        consume!(entry & CODE_BITS);
                        out[at] = (entry >> 16) as u8;
                        at += 1;
                        continue;
                    }
                }
                // A length and distance pair needs up to 48 bits.
                refill!();
            }
            if entry & SUBTABLE != 0 {
                entry = find(litlen, bits, LITLEN_BITS);
            }
            let code = entry & CODE_BITS;
            if code == 0 {
                return Err(Error::Corrupt("unassigned code"));
            }
            consume!(code);
            if entry & LITERAL != 0 {
                out[at] = (entry >> 16) as u8;
                at += 1;
                continue;
            }
            if entry & END != 0 {
                self.state = State::BlockHeader;
                break;
            }
            let extra = entry >> 8 & 0xff;
            let len = (entry >> 16) as usize + (bits as usize & ((1 << extra) - 1));
            consume!(extra);

            let entry = find(dists, bits, DIST_BITS);
            let code = entry & CODE_BITS;
            if code == 0 {
                return Err(Error::Corrupt("unassigned distance code"));
            }
            consume!(code);
            let extra = entry >> 8 & 0xff;
            let dist = (entry >> 16) as usize + (bits as usize & ((1 << extra) - 1));
            consume!(extra);
            if dist > at {
                return Err(Error::Corrupt("match distance before the start"));
            }
            copy_match_loose(out, at, dist, len);
            at += len;
        }

        // Hand whole unused bytes back so the slow path and any trailer see them.
        read -= (count >> 3) as usize;
        count &= 7;
        self.bits = bits & ((1 << count) - 1);
        self.count = count;
        *pos = at;
        Ok(read)
    }

    fn pull<S: BufRead>(&mut self, source: &mut S) -> Result<(), Error> {
        let byte = *fill(source)?.first().ok_or_else(truncated)?;
        source.consume(1);
        self.bits |= u64::from(byte) << self.count;
        self.count += 8;
        Ok(())
    }

    fn take<S: BufRead>(&mut self, source: &mut S, n: u32) -> Result<u32, Error> {
        while self.count < n {
            self.pull(source)?;
        }
        let value = self.bits & ((1 << n) - 1);
        self.drop_bits(n);
        Ok(value as u32)
    }

    fn drop_bits(&mut self, n: u32) {
        self.bits >>= n;
        self.count -= n;
    }

    fn fixed_tables(&mut self) -> Result<(), Error> {
        let mut lengths = [8u8; 288];
        lengths[144..256].fill(9);
        lengths[256..280].fill(7);
        build(&lengths, LITLEN_BITS, &mut self.litlen[..], litlen_entry)?;
        build(&[5; 32], DIST_BITS, &mut self.dist[..], dist_entry)
    }

    fn dynamic_tables<S: BufRead>(&mut self, source: &mut S) -> Result<(), Error> {
        let litlen_count = self.take(source, 5)? as usize + 257;
        let dist_count = self.take(source, 5)? as usize + 1;
        let code_count = self.take(source, 4)? as usize + 4;
        if litlen_count > 286 || dist_count > 30 {
            return Err(Error::Corrupt("too many codes"));
        }
        let mut code_lengths = [0u8; 19];
        for &symbol in &CODE_LENGTH_ORDER[..code_count] {
            code_lengths[symbol] = self.take(source, 3)? as u8;
        }
        // The code-length code lives in the litlen table until it is replaced.
        build(
            &code_lengths,
            LITLEN_BITS,
            &mut self.litlen[..],
            code_length_entry,
        )?;

        let mut lengths = [0u8; 286 + 30];
        let total = litlen_count + dist_count;
        let mut at = 0;
        while at < total {
            let entry = self.lookup(source, false)?;
            self.drop_bits(entry & CODE_BITS);
            let (value, repeat) = match entry >> 16 {
                16 => {
                    let previous = at
                        .checked_sub(1)
                        .map(|i| lengths[i])
                        .ok_or(Error::Corrupt("repeat without a code length"))?;
                    (previous, 3 + self.take(source, 2)?)
                }
                17 => (0, 3 + self.take(source, 3)?),
                18 => (0, 11 + self.take(source, 7)?),
                length => (length as u8, 1),
            };
            lengths[..total]
                .get_mut(at..at + repeat as usize)
                .ok_or(Error::Corrupt("too many code lengths"))?
                .fill(value);
            at += repeat as usize;
        }
        if lengths[256] == 0 {
            return Err(Error::Corrupt("no end-of-block code"));
        }
        let (litlen, dist) = lengths[..total].split_at(litlen_count);
        build(litlen, LITLEN_BITS, &mut self.litlen[..], litlen_entry)?;
        build(dist, DIST_BITS, &mut self.dist[..], dist_entry)
    }
}

/// The fast loop refills twice per symbol, eight bytes each.
const FAST_INPUT: usize = 16;
/// Two literals, the longest match and one 16-byte copy of overshoot.
const FAST_OUTPUT: usize = 280;

fn fill<S: BufRead>(source: &mut S) -> Result<&[u8], Error> {
    loop {
        match source.fill_buf() {
            Ok(_) => break,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(Error::Io(error)),
        }
    }
    source.fill_buf().map_err(Error::Io)
}

#[inline(always)]
fn find<const N: usize>(table: &[u32; N], bits: u64, primary: u32) -> u32 {
    let entry = table[bits as usize & ((1 << primary) - 1) & (N - 1)];
    if entry & SUBTABLE == 0 {
        return entry;
    }
    let index = (bits >> primary) as usize & ((1 << (entry >> 8 & 0xff)) - 1);
    table[((entry >> 16) as usize + index) & (N - 1)]
}

fn copy_match(out: &mut [u8], at: usize, dist: usize, len: usize) {
    let start = at - dist;
    if dist >= len {
        out.copy_within(start..start + len, at);
    } else if dist == 1 {
        let byte = out[start];
        out[at..at + len].fill(byte);
    } else {
        // Every pass doubles the span that already repeats.
        let mut done = 0;
        while done < len {
            let n = (dist + done).min(len - done);
            out.copy_within(start..start + n, at + done);
            done += n;
        }
    }
}

/// `copy_match` that may write up to 16 bytes past the match.
#[inline(always)]
fn copy_match_loose(out: &mut [u8], at: usize, dist: usize, len: usize) {
    // Long copies are worth a call to the memory routines.
    if len > 64 {
        copy_match(out, at, dist, len);
        return;
    }
    let start = at - dist;
    if dist >= 16 {
        let mut done = 0;
        while done < len {
            let Some(chunk) = out[start + done..].first_chunk::<16>().copied() else {
                return;
            };
            out[at + done..at + done + 16].copy_from_slice(&chunk);
            done += 16;
        }
    } else {
        let mut pattern = [0u8; 16];
        for (i, slot) in pattern.iter_mut().enumerate() {
            *slot = if i < dist { out[start + i] } else { 0 };
        }
        for i in dist..16 {
            pattern[i] = pattern[i - dist];
        }
        let step = usize::from(STEP[dist & 15]);
        let mut done = 0;
        while done < len {
            out[at + done..at + done + 16].copy_from_slice(&pattern);
            done += step;
        }
    }
}

/// The largest multiple of each distance that fits a 16-byte pattern.
const STEP: [u8; 16] = [
    16, 16, 16, 15, 16, 15, 12, 14, 16, 9, 10, 11, 12, 13, 14, 15,
];

fn litlen_entry(symbol: usize) -> Option<u32> {
    match symbol {
        0..=255 => Some(LITERAL | (symbol as u32) << 16),
        256 => Some(END),
        _ => {
            let base = *LENGTH_BASE.get(symbol - 257)?;
            Some(u32::from(base) << 16 | u32::from(LENGTH_EXTRA[symbol - 257]) << 8)
        }
    }
}

fn dist_entry(symbol: usize) -> Option<u32> {
    let extra = (symbol as u32 / 2).saturating_sub(1);
    Some(u32::from(*DIST_BASE.get(symbol)?) << 16 | extra << 8)
}

fn code_length_entry(symbol: usize) -> Option<u32> {
    Some((symbol as u32) << 16)
}

/// Fills `table` for the canonical code with these lengths. Symbols
/// without an `entry` have a code but may not be used.
fn build(
    lengths: &[u8],
    primary: u32,
    table: &mut [u32],
    entry: fn(usize) -> Option<u32>,
) -> Result<(), Error> {
    let mut counts = [0u16; MAX_CODE as usize + 1];
    for &len in lengths {
        counts[usize::from(len)] += 1;
    }
    counts[0] = 0;
    let longest = (1..=MAX_CODE as usize)
        .rev()
        .find(|&len| counts[len] != 0)
        .unwrap_or(0) as u32;
    let mut left = 1i32;
    let mut next = [0u32; MAX_CODE as usize + 2];
    for len in 1..=MAX_CODE as usize {
        left = (left << 1) - i32::from(counts[len]);
        if left < 0 {
            return Err(Error::Corrupt("oversubscribed code"));
        }
        next[len + 1] = (next[len] + u32::from(counts[len])) << 1;
    }
    // One code of one bit, or none, is how an encoder says "no distances".
    if left > 0 && longest > 1 {
        return Err(Error::Corrupt("incomplete code"));
    }

    let primary_size = 1usize << primary;
    table[..primary_size].fill(0);
    let mut used = primary_size;
    // Subtables need their codes grouped by prefix, which canonical order gives.
    for len in 1..=longest {
        for (symbol, _) in lengths
            .iter()
            .enumerate()
            .filter(|&(_, &l)| u32::from(l) == len)
        {
            let code = next[len as usize];
            next[len as usize] += 1;
            let reversed = (code.reverse_bits() >> (32 - len)) as usize;
            let value = entry(symbol).map_or(0, |value| value | len);
            if len <= primary {
                for slot in table[..primary_size]
                    .iter_mut()
                    .skip(reversed)
                    .step_by(1 << len)
                {
                    *slot = value;
                }
                continue;
            }
            // From here `counts` is what is still to be placed.
            let prefix = reversed & (primary_size - 1);
            if table[prefix] == 0 {
                // Size the subtable by the codes that can still share the prefix.
                let mut bits = len - primary;
                let mut room = (1i32 << bits) - i32::from(counts[len as usize]);
                while bits + primary < longest && room > 0 {
                    bits += 1;
                    room = (room << 1) - i32::from(counts[(bits + primary) as usize]);
                }
                let size = 1usize << bits;
                let fresh = table
                    .get_mut(used..used + size)
                    .ok_or(Error::Corrupt("code table overflow"))?;
                fresh.fill(0);
                table[prefix] = SUBTABLE | (used as u32) << 16 | bits << 8 | primary;
                used += size;
            }
            let link = table[prefix];
            let size = 1usize << (link >> 8 & 0xff);
            let base = (link >> 16) as usize;
            for slot in table[base..base + size]
                .iter_mut()
                .skip(reversed >> primary)
                .step_by(1 << (len - primary))
            {
                *slot = value;
            }
            counts[len as usize] -= 1;
        }
    }
    Ok(())
}
