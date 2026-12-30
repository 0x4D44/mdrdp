//! Deflate encoding (RFC 1951): hash-chain matching with lazy evaluation and,
//! per block, the cheapest of stored, fixed and dynamic Huffman coding.

use crate::inflate::{CODE_LENGTH_ORDER, WINDOW};

const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const HASH_BITS: u32 = 15;
const HASH_SIZE: usize = 1 << HASH_BITS;
/// A three-byte match this far back costs more than its literals.
const FAR_SHORT_MATCH: usize = 4096;
const BLOCK_TOKENS: usize = 32 * 1024;
/// Bounds the raw bytes kept for a block, which may yet be stored.
const BLOCK_BYTES: usize = 256 * 1024;
const PENDING: usize = 64 * 1024;
const END_OF_BLOCK: usize = 256;

struct Effort {
    /// Search less once a match is this long.
    good: usize,
    /// Try the next position only while the match is shorter.
    lazy: usize,
    /// Stop searching at this length.
    nice: usize,
    chain: usize,
}

const fn effort(good: usize, lazy: usize, nice: usize, chain: usize) -> Effort {
    Effort {
        good,
        lazy,
        nice,
        chain,
    }
}

const EFFORTS: [Effort; 8] = [
    effort(4, 0, 16, 8),
    effort(4, 0, 32, 24),
    effort(4, 4, 16, 16),
    effort(8, 16, 32, 32),
    effort(8, 16, 128, 128),
    effort(8, 32, 128, 256),
    effort(32, 128, 258, 1024),
    effort(32, 258, 258, 4096),
];

#[derive(Clone, Copy)]
struct Match {
    len: usize,
    dist: usize,
}

struct BitWriter {
    out: Vec<u8>,
    bits: u64,
    count: u32,
}

impl BitWriter {
    /// `n` is at most 32 and `value` has no higher bits.
    #[inline(always)]
    fn put(&mut self, value: u32, n: u32) {
        self.bits |= u64::from(value) << self.count;
        self.count += n;
        if self.count >= 32 {
            self.out
                .extend_from_slice(&(self.bits as u32).to_le_bytes());
            self.bits >>= 32;
            self.count -= 32;
        }
    }

    fn align(&mut self) {
        let bytes = self.count.div_ceil(8) as usize;
        self.out
            .extend_from_slice(&self.bits.to_le_bytes()[..bytes]);
        self.bits = 0;
        self.count = 0;
    }
}

pub(crate) struct Deflate {
    level: u32,
    /// Match history, then the open block, then input not yet matched.
    buffer: Vec<u8>,
    position: usize,
    block_start: usize,
    /// The stream position of `buffer[0]`, biased so that zeroed tables lie
    /// outside the window, and wrapping.
    base: u32,
    head: Box<[u32; HASH_SIZE]>,
    chain: Box<[u32; WINDOW]>,
    tokens: Vec<u32>,
    litlen_counts: [u32; 286],
    dist_counts: [u32; 30],
    writer: BitWriter,
}

fn boxed_table<const N: usize>() -> Box<[u32; N]> {
    vec![0u32; N]
        .into_boxed_slice()
        .try_into()
        .unwrap_or_else(|_| unreachable!("the slice has N elements"))
}

impl Deflate {
    pub(crate) fn new(level: u32) -> Self {
        Self {
            level: level.min(9),
            buffer: Vec::new(),
            position: 0,
            block_start: 0,
            base: 2 * WINDOW as u32,
            head: boxed_table(),
            chain: boxed_table(),
            tokens: Vec::new(),
            litlen_counts: [0; 286],
            dist_counts: [0; 30],
            writer: BitWriter {
                out: Vec::new(),
                bits: 0,
                count: 0,
            },
        }
    }

    /// Finished output; the caller drains it.
    pub(crate) fn output(&mut self) -> &mut Vec<u8> {
        &mut self.writer.out
    }

    pub(crate) fn write(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            let room = (PENDING + MAX_MATCH + 1) - (self.buffer.len() - self.position);
            let (now, later) = data.split_at(room.min(data.len()));
            self.buffer.extend_from_slice(now);
            data = later;
            if now.len() == room {
                // Leave a whole lookahead so chunking never changes the output.
                self.compress(self.buffer.len() - MAX_MATCH - 1);
                self.discard();
            }
        }
    }

    /// Makes everything written so far decodable, ending on a byte boundary.
    pub(crate) fn sync(&mut self) {
        self.compress(self.buffer.len());
        self.end_block(false);
        self.discard();
        self.writer.put(0, 3);
        self.writer.align();
        self.writer.out.extend_from_slice(&[0, 0, 0xff, 0xff]);
    }

    pub(crate) fn finish(&mut self) {
        self.compress(self.buffer.len());
        self.end_block(true);
        self.writer.align();
    }

    fn discard(&mut self) {
        let unused = self.block_start.min(self.position.saturating_sub(WINDOW));
        // Moving the tail costs its length; wait until that is worth it.
        if unused >= PENDING {
            self.buffer.drain(..unused);
            self.position -= unused;
            self.block_start -= unused;
            self.base = self.base.wrapping_add(unused as u32);
        }
    }

    fn compress(&mut self, end: usize) {
        match self.level {
            0 => {
                while self.position < end {
                    let block_end = self.block_start + BLOCK_BYTES;
                    self.position = end.min(block_end);
                    if self.position == block_end {
                        self.end_block(false);
                    }
                }
            }
            1 => self.compress_fast(end),
            level => self.compress_chained(end, &EFFORTS[level as usize - 2]),
        }
    }

    fn compress_fast(&mut self, end: usize) {
        let mut misses = 0usize;
        while self.position < end {
            let at = self.position;
            let Some(&word) = self.buffer[at..].first_chunk::<4>() else {
                self.literal();
                continue;
            };
            let word = u32::from_le_bytes(word);
            let here = self.base.wrapping_add(at as u32);
            let slot = hash(word);
            let dist = here.wrapping_sub(self.head[slot]) as usize;
            self.head[slot] = here;
            // Once per 4 GiB `here` is 0, which an unused entry also reads.
            if (1..=WINDOW).contains(&dist)
                && dist <= at
                && self.buffer[at - dist..].starts_with(&word.to_le_bytes())
            {
                misses = 0;
                let len = self.match_length(at - dist, at);
                self.matched(Match { len, dist });
                // One entry inside the match keeps repeats findable.
                let inner = at + len - 2;
                if let Some(&word) = self.buffer[inner..].first_chunk::<4>() {
                    self.head[hash(u32::from_le_bytes(word))] =
                        self.base.wrapping_add(inner as u32);
                }
            } else {
                // Step faster through data that is not matching.
                let step = 1 + (misses >> 6).min(15);
                misses += 1;
                for _ in 0..step.min(end - at) {
                    self.literal();
                }
            }
        }
    }

    fn compress_chained(&mut self, end: usize, effort: &Effort) {
        while self.position < end {
            let mut best = self.search(self.position, 0, effort);
            if best.len < MIN_MATCH {
                self.literal();
                continue;
            }
            let mut searched = 1;
            while best.len < effort.lazy && self.position + 1 < end {
                let next = self.search(self.position + 1, best.len, effort);
                if next.len <= best.len {
                    searched = 2;
                    break;
                }
                self.literal();
                best = next;
            }
            for at in self.position + searched..self.position + best.len {
                self.insert(at);
            }
            self.matched(best);
        }
    }

    /// Enters `at` in the chains and returns the previous entry.
    #[inline(always)]
    fn insert(&mut self, at: usize) -> Option<u32> {
        let &[a, b, c] = self.buffer.get(at..)?.first_chunk::<3>()?;
        let slot = hash(u32::from_le_bytes([a, b, c, 0]));
        let here = self.base.wrapping_add(at as u32);
        let previous = std::mem::replace(&mut self.head[slot], here);
        self.chain[here as usize % WINDOW] = previous;
        Some(previous)
    }

    /// The longest match at `at` that beats `beat`, or a length of 0.
    fn search(&mut self, at: usize, beat: usize, effort: &Effort) -> Match {
        let mut best = Match {
            len: beat.max(MIN_MATCH - 1),
            dist: 0,
        };
        let limit = MAX_MATCH.min(self.buffer.len() - at);
        let here = self.base.wrapping_add(at as u32);
        if let Some(mut candidate) = self.insert(at) {
            let current = &self.buffer[at..at + limit];
            let mut tries = if beat >= effort.good {
                effort.chain / 4
            } else {
                effort.chain
            };
            let mut last_dist = 0;
            while tries > 0 && best.len < limit {
                tries -= 1;
                let dist = here.wrapping_sub(candidate) as usize;
                // Overwritten chain slots point forwards again.
                if dist <= last_dist || dist > WINDOW || dist > at {
                    break;
                }
                last_dist = dist;
                let earlier = &self.buffer[at - dist..at - dist + limit];
                if earlier[best.len] == current[best.len]
                    && earlier[best.len - 1] == current[best.len - 1]
                {
                    let len = common_prefix(earlier, current);
                    if len > best.len && (len > MIN_MATCH || dist <= FAR_SHORT_MATCH) {
                        best = Match { len, dist };
                        if len >= effort.nice {
                            break;
                        }
                    }
                }
                candidate = self.chain[candidate as usize % WINDOW];
            }
        }
        if best.dist == 0 {
            best.len = 0;
        }
        best
    }

    fn match_length(&self, earlier: usize, at: usize) -> usize {
        let limit = MAX_MATCH.min(self.buffer.len() - at);
        common_prefix(
            &self.buffer[earlier..earlier + limit],
            &self.buffer[at..at + limit],
        )
    }

    #[inline(always)]
    fn literal(&mut self) {
        let byte = self.buffer[self.position];
        self.litlen_counts[usize::from(byte)] += 1;
        self.token(u32::from(byte), 1);
    }

    #[inline(always)]
    fn matched(&mut self, found: Match) {
        let length = (found.len - MIN_MATCH) as u32;
        let dist = (found.dist - 1) as u32;
        self.litlen_counts[257 + usize::from(LENGTH_CODES[length as usize])] += 1;
        self.dist_counts[dist_code(dist).0 as usize] += 1;
        // Bit 31 tells a match from a literal.
        self.token(1 << 31 | length << 16 | dist, found.len);
    }

    #[inline(always)]
    fn token(&mut self, token: u32, bytes: usize) {
        self.tokens.push(token);
        self.position += bytes;
        if self.tokens.len() >= BLOCK_TOKENS || self.position - self.block_start >= BLOCK_BYTES {
            self.end_block(false);
        }
    }

    fn end_block(&mut self, last: bool) {
        let raw = self.block_start..self.position;
        if raw.is_empty() && !last {
            return;
        }
        self.block_start = self.position;
        if self.level == 0 {
            self.stored_block(raw, last);
            return;
        }
        self.litlen_counts[END_OF_BLOCK] += 1;

        let mut litlen_lengths = [0u8; 286];
        let mut dist_lengths = [0u8; 30];
        code_lengths(&self.litlen_counts, 15, &mut litlen_lengths);
        code_lengths(&self.dist_counts, 15, &mut dist_lengths);
        let header = Header::new(&litlen_lengths, &dist_lengths);

        let mut extra = 0;
        for (code, &count) in self.litlen_counts[257..].iter().enumerate() {
            extra += u64::from(count) * u64::from(LENGTH_EXTRA[code]);
        }
        for (code, &count) in self.dist_counts.iter().enumerate() {
            extra += u64::from(count) * (code as u64 / 2).saturating_sub(1);
        }
        let price = |counts: &[u32], lengths: &[u8]| -> u64 {
            counts
                .iter()
                .zip(lengths)
                .map(|(&count, &len)| u64::from(count) * u64::from(len))
                .sum()
        };
        let dynamic = header.bits()
            + price(&self.litlen_counts, &litlen_lengths)
            + price(&self.dist_counts, &dist_lengths);
        let fixed = price(&self.litlen_counts, &FIXED_LITLEN_LENGTHS[..286])
            + price(&self.dist_counts, &[5; 30]);
        let stored = (raw.len() as u64 + 5 * raw.len().div_ceil(0xffff) as u64) * 8;

        if stored <= dynamic.min(fixed) + extra && !raw.is_empty() {
            self.stored_block(raw, last);
        } else if fixed <= dynamic {
            self.writer.put(u32::from(last) | 1 << 1, 3);
            self.body(&FIXED_LITLEN_LENGTHS, &[5; 30]);
        } else {
            self.writer.put(u32::from(last) | 2 << 1, 3);
            header.write(&mut self.writer);
            self.body(&litlen_lengths, &dist_lengths);
        }
        self.tokens.clear();
        self.litlen_counts.fill(0);
        self.dist_counts.fill(0);
    }

    fn stored_block(&mut self, raw: std::ops::Range<usize>, last: bool) {
        let bytes = &self.buffer[raw];
        if bytes.is_empty() {
            self.writer.put(u32::from(last), 3);
            self.writer.align();
            self.writer.out.extend_from_slice(&[0, 0, 0xff, 0xff]);
        }
        let mut chunks = bytes.chunks(0xffff).peekable();
        while let Some(chunk) = chunks.next() {
            self.writer
                .put(u32::from(last && chunks.peek().is_none()), 3);
            self.writer.align();
            let len = chunk.len() as u16;
            self.writer.out.extend_from_slice(&len.to_le_bytes());
            self.writer.out.extend_from_slice(&(!len).to_le_bytes());
            self.writer.out.extend_from_slice(chunk);
        }
    }

    fn body(&mut self, litlen_lengths: &[u8], dist_lengths: &[u8]) {
        let mut litlen = [0u32; 288];
        let mut dists = [0u32; 30];
        assign_codes(litlen_lengths, &mut litlen);
        assign_codes(dist_lengths, &mut dists);
        let writer = &mut self.writer;
        for &token in &self.tokens {
            if token >> 31 == 0 {
                let code = litlen[token as usize & 0xff];
                writer.put(code >> 8, code & 0xff);
                continue;
            }
            let length = token as usize >> 16 & 0xff;
            let symbol = usize::from(LENGTH_CODES[length]);
            let code = litlen[257 + symbol];
            let bits = code & 0xff;
            let extra = length as u32 - LENGTH_STARTS[symbol];
            writer.put(
                code >> 8 | extra << bits,
                bits + u32::from(LENGTH_EXTRA[symbol]),
            );
            let dist = token & 0x7fff;
            let (symbol, extra_bits) = dist_code(dist);
            let code = dists[symbol as usize];
            let bits = code & 0xff;
            let extra = dist & ((1 << extra_bits) - 1);
            writer.put(code >> 8 | extra << bits, bits + extra_bits);
        }
        let code = litlen[END_OF_BLOCK];
        writer.put(code >> 8, code & 0xff);
    }
}

/// The dynamic block header: run-length coded code lengths.
struct Header {
    litlen_count: usize,
    dist_count: usize,
    /// Symbol, extra value and its width.
    symbols: Vec<(u8, u8, u8)>,
    lengths: [u8; 19],
    used: usize,
}

impl Header {
    fn new(litlen_lengths: &[u8; 286], dist_lengths: &[u8; 30]) -> Self {
        let trimmed = |lengths: &[u8], least: usize| {
            lengths
                .iter()
                .rposition(|&len| len != 0)
                .map_or(least, |last| (last + 1).max(least))
        };
        let litlen_count = trimmed(litlen_lengths, 257);
        let dist_count = trimmed(dist_lengths, 1);
        let mut all = litlen_lengths[..litlen_count].to_vec();
        all.extend_from_slice(&dist_lengths[..dist_count]);

        let mut symbols = Vec::new();
        for run in all.chunk_by(|a, b| a == b) {
            let len = run[0];
            let mut left = run.len();
            if len != 0 {
                symbols.push((len, 0, 0));
                left -= 1;
            }
            while left >= 3 {
                let (symbol, least, most, width) = match (len, left) {
                    (0, 11..) => (18, 11, 138, 7),
                    (0, _) => (17, 3, 10, 3),
                    _ => (16, 3, 6, 2),
                };
                let n = left.min(most);
                symbols.push((symbol, (n - least) as u8, width));
                left -= n;
            }
            for _ in 0..left {
                symbols.push((len, 0, 0));
            }
        }
        let mut counts = [0u32; 19];
        for &(symbol, _, _) in &symbols {
            counts[usize::from(symbol)] += 1;
        }
        let mut lengths = [0u8; 19];
        code_lengths(&counts, 7, &mut lengths);
        let used = CODE_LENGTH_ORDER
            .iter()
            .rposition(|&symbol| lengths[symbol] != 0)
            .map_or(4, |last| (last + 1).max(4));
        Self {
            litlen_count,
            dist_count,
            symbols,
            lengths,
            used,
        }
    }

    fn bits(&self) -> u64 {
        let symbols: u64 = self
            .symbols
            .iter()
            .map(|&(symbol, _, width)| {
                u64::from(self.lengths[usize::from(symbol)]) + u64::from(width)
            })
            .sum();
        14 + 3 * self.used as u64 + symbols
    }

    fn write(&self, writer: &mut BitWriter) {
        writer.put(self.litlen_count as u32 - 257, 5);
        writer.put(self.dist_count as u32 - 1, 5);
        writer.put(self.used as u32 - 4, 4);
        for &symbol in &CODE_LENGTH_ORDER[..self.used] {
            writer.put(u32::from(self.lengths[symbol]), 3);
        }
        let mut codes = [0u32; 19];
        assign_codes(&self.lengths, &mut codes);
        for &(symbol, extra, width) in &self.symbols {
            let code = codes[usize::from(symbol)];
            writer.put(code >> 8, code & 0xff);
            writer.put(u32::from(extra), u32::from(width));
        }
    }
}

#[inline(always)]
fn hash(word: u32) -> usize {
    (word.wrapping_mul(0x9e37_79b1) >> (32 - HASH_BITS)) as usize
}

fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let mut len = 0;
    for (x, y) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        let difference = u64::from_le_bytes(*x) ^ u64::from_le_bytes(*y);
        if difference != 0 {
            return len + (difference.trailing_zeros() / 8) as usize;
        }
        len += 8;
    }
    len + a[len..]
        .iter()
        .zip(&b[len..])
        .take_while(|(x, y)| x == y)
        .count()
}

const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];

/// The first `length - 3` of each length code.
const LENGTH_STARTS: [u32; 29] = {
    let mut starts = [0; 29];
    let mut i = 1;
    while i < 28 {
        starts[i] = starts[i - 1] + (1 << LENGTH_EXTRA[i - 1]);
        i += 1;
    }
    starts[28] = 255;
    starts
};

/// The length code for each `length - 3`.
static LENGTH_CODES: [u8; 256] = {
    let mut codes = [0; 256];
    let mut code = 0;
    let mut i = 0;
    while i < 256 {
        while code < 28 && LENGTH_STARTS[code + 1] <= i as u32 {
            code += 1;
        }
        codes[i] = code as u8;
        i += 1;
    }
    codes
};

const FIXED_LITLEN_LENGTHS: [u8; 288] = {
    let mut lengths = [8; 288];
    let mut i = 144;
    while i < 280 {
        lengths[i] = if i < 256 { 9 } else { 7 };
        i += 1;
    }
    lengths
};

/// The distance code of `distance - 1`, and its number of extra bits.
#[inline(always)]
fn dist_code(dist: u32) -> (u32, u32) {
    if dist < 4 {
        return (dist, 0);
    }
    let extra = 30 - dist.leading_zeros();
    (2 * extra + (dist >> extra), extra)
}

/// Canonical codes as `reversed code << 8 | length`.
fn assign_codes(lengths: &[u8], codes: &mut [u32]) {
    let mut next = [0u32; 17];
    for &len in lengths {
        next[usize::from(len) + 1] += 1;
    }
    next[1] = 0;
    for len in 1..17 {
        next[len] = (next[len] + next[len - 1]) << 1;
    }
    for (&len, code) in lengths.iter().zip(codes) {
        if len != 0 {
            let value = next[usize::from(len)];
            next[usize::from(len)] += 1;
            *code = (value.reverse_bits() >> (32 - u32::from(len))) << 8 | u32::from(len);
        }
    }
}

/// Huffman code lengths of at most `limit` bits. At least two symbols get a
/// code, because some decoders refuse the incomplete code a single one makes.
fn code_lengths(counts: &[u32], limit: usize, lengths: &mut [u8]) {
    let mut leaves: Vec<(u32, usize)> = counts
        .iter()
        .enumerate()
        .filter(|&(_, &count)| count != 0)
        .map(|(symbol, &count)| (count, symbol))
        .collect();
    for symbol in 0..2 {
        if leaves.len() < 2 && counts[symbol] == 0 {
            leaves.push((0, symbol));
        }
    }
    leaves.sort_unstable();

    // Two queues: sorted leaves, and joined nodes, which appear in order.
    let n = leaves.len();
    let mut weights: Vec<u32> = leaves.iter().map(|&(count, _)| count).collect();
    let mut parents = vec![0usize; 2 * n - 1];
    let (mut leaf, mut joined) = (0, n);
    for node in n..2 * n - 1 {
        let mut weight = 0;
        for _ in 0..2 {
            let child = if leaf < n && (joined >= node || weights[leaf] <= weights[joined]) {
                leaf += 1;
                leaf - 1
            } else {
                joined += 1;
                joined - 1
            };
            weight += weights[child];
            parents[child] = node;
        }
        weights.push(weight);
    }
    let mut depths = vec![0usize; 2 * n - 1];
    let mut per_length = [0usize; 16];
    for node in (0..2 * n - 2).rev() {
        depths[node] = depths[parents[node]] + 1;
        if node < n {
            per_length[depths[node].min(limit)] += 1;
        }
    }

    // Clamping can oversubscribe the code. Each round moves one clamped leaf
    // beside a shorter one, which gives back one slot of the longest length.
    let mut slots: usize = (1..=limit)
        .map(|len| per_length[len] << (limit - len))
        .sum();
    while slots > 1 << limit {
        let Some(shorter) = (1..limit).rev().find(|&len| per_length[len] != 0) else {
            break;
        };
        per_length[limit] -= 1;
        per_length[shorter] -= 1;
        per_length[shorter + 1] += 2;
        slots -= 1;
    }
    let mut rarest = leaves.iter();
    for len in (1..=limit).rev() {
        for &(_, symbol) in rarest.by_ref().take(per_length[len]) {
            lengths[symbol] = len as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limited_lengths_form_a_complete_code() {
        let mut fibonacci = [0u32; 40];
        let (mut a, mut b) = (1u32, 1u32);
        for slot in &mut fibonacci {
            *slot = a;
            (a, b) = (b, a.saturating_add(b).min(1 << 24));
        }
        for limit in [6usize, 7, 15] {
            let mut lengths = [0u8; 40];
            code_lengths(&fibonacci, limit, &mut lengths);
            let slots: usize = lengths.iter().map(|&len| 1 << (limit - len as usize)).sum();
            assert_eq!(slots, 1 << limit);
            assert!(lengths.is_sorted_by(|a, b| a >= b));
        }
        for counts in [[0u32; 4], [0, 9, 0, 0], [0, 0, 5, 0]] {
            let mut lengths = [0u8; 4];
            code_lengths(&counts, 7, &mut lengths);
            assert_eq!(lengths.iter().filter(|&&len| len == 1).count(), 2);
        }
    }

    /// Stream positions wrap at 4 GiB, and at the one that reads 0 an unused
    /// table entry looks like the position itself.
    #[test]
    fn wrapping_stream_positions_stay_decodable() {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i / 9 % 251) as u8).collect();
        for level in 1..=9 {
            for before in [0u32, 1, 4, 40_000, 65_536] {
                let mut deflate = Deflate::new(level);
                deflate.base = before.wrapping_neg();
                deflate.write(&data);
                deflate.finish();
                let packed = deflate.output();
                let back = crate::flate::inflate(packed, data.len()).unwrap();
                assert!(back == data, "level {level}, {before} before the wrap");
            }
        }
    }

    #[test]
    fn distance_codes_match_the_table() {
        for (dist, code, extra) in [
            (1u32, 0, 0),
            (4, 3, 0),
            (5, 4, 1),
            (24576, 28, 13),
            (24577, 29, 13),
            (32768, 29, 13),
        ] {
            assert_eq!(dist_code(dist - 1), (code, extra));
        }
        assert_eq!(LENGTH_CODES[255], 28);
        assert_eq!(LENGTH_CODES[254], 27);
        assert_eq!(LENGTH_CODES[8], 8);
    }
}
