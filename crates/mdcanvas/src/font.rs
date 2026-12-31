//! TrueType fonts: characters to glyphs, glyphs to outlines, advances, kerning and
//! ligatures. Outlines come out in em units with y down and the baseline at 0. No
//! hinting, and a variable font keeps its default weight and width.
//!
//! Every read is bounds-checked, so a damaged file gives an error, a missing glyph or
//! a wrong shape, never a panic.

use crate::path::Path;
use crate::vec::*;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

/// Why a font could not be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontError {
    /// Not a TrueType file.
    NotAFont,
    /// A real font of a kind this parser does not read.
    Unsupported(&'static str),
    /// Damaged: the named table is missing or does not make sense.
    Corrupt(&'static str),
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            FontError::NotAFont => write!(f, "not a TrueType font"),
            FontError::Unsupported(w) => write!(f, "font not supported: {w}"),
            FontError::Corrupt(w) => write!(f, "damaged font: {w}"),
        }
    }
}
impl std::error::Error for FontError {}

/// Up to four letters, as fonts name their tables and features.
type Tag = [u8; 4];

// ---- bounds-checked big-endian reads ----

fn u8_at(d: &[u8], at: usize) -> Option<u8> {
    d.get(at).copied()
}
fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        d.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn i16_at(d: &[u8], at: usize) -> Option<i16> {
    u16_at(d, at).map(|v| v as i16)
}
fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        d.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}
/// A fixed-point number with 14 bits after the point.
fn f2_14(d: &[u8], at: usize) -> Option<f32> {
    i16_at(d, at).map(|v| v as f32 / 16384.0)
}
/// The data from a 16-bit offset stored at `at`; None for a null offset.
fn follow(d: &[u8], at: usize) -> Option<&[u8]> {
    match u16_at(d, at)? {
        0 => None,
        o => d.get(o as usize..),
    }
}

/// A font. Cheap to clone; clones share outlines.
#[derive(Clone)]
pub struct Font {
    file: Arc<File>,
    outlines: Arc<Mutex<HashMap<u16, Arc<Path>>>>,
}

impl fmt::Debug for Font {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Font({} glyphs)", self.file.glyphs)
    }
}

struct File {
    data: Cow<'static, [u8]>,
    tables: HashMap<Tag, (usize, usize)>,
    units: f32,
    glyphs: u16,
    long_loca: bool,
    /// Glyphs with an advance of their own in `hmtx`; the rest share the last one.
    advances: u16,
    /// Offset and format of the chosen character map.
    cmap: (usize, u16),
    ascent: f32,
    descent: f32,
    line_gap: f32,
    /// Offsets into GPOS of the pair-kerning subtables, by lookup.
    kerning: Vec<Vec<usize>>,
    /// Offsets into GSUB of the ligature subtables, by lookup.
    ligatures: Vec<Vec<usize>>,
}

impl File {
    fn table(&self, t: &Tag) -> &[u8] {
        self.tables
            .get(t)
            .and_then(|(a, b)| self.data.get(*a..*b))
            .unwrap_or(&[])
    }
}

/// One glyph's outline in font units, before it becomes a [Path].
#[derive(Default)]
struct Raw {
    points: Vec<Vec2>,
    on: Vec<bool>,
    /// The index after the last point of each contour.
    ends: Vec<usize>,
    /// Where the glyph's origin falls.
    origin: f32,
}

const MAX_COMPONENTS: usize = 20_000;
const MAX_LOOKUPS: usize = 4_096;
const MAX_SUBTABLES: usize = 16_384;

/// A run of positioned glyphs: see [Font::shape].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedGlyph {
    pub glyph: u16,
    /// Byte offset in the text of the first character it stands for.
    pub at: usize,
    /// Space to the next glyph, in em, kerning included.
    pub advance: f32,
}

impl Font {
    /// Reads a TrueType (`glyf`) font. Embedded data is used in place, not copied.
    pub fn parse(data: impl Into<Cow<'static, [u8]>>) -> Result<Font, FontError> {
        let data = data.into();
        let version = u32_at(&data, 0).ok_or(FontError::NotAFont)?;
        match &version.to_be_bytes() {
            [0, 1, 0, 0] | b"true" => {}
            b"OTTO" => return Err(FontError::Unsupported("CFF outlines")),
            b"ttcf" => return Err(FontError::Unsupported("font collections")),
            b"wOFF" | b"wOF2" => return Err(FontError::Unsupported("web font wrappers")),
            _ => return Err(FontError::NotAFont),
        }
        let count = u16_at(&data, 4).ok_or(FontError::Corrupt("header"))?;
        let mut tables = HashMap::new();
        for i in 0..count as usize {
            let at = 12 + i * 16;
            let entry = || -> Option<_> {
                Some((
                    data.get(at..at + 4)?.try_into().ok()?,
                    u32_at(&data, at + 8)? as usize,
                    u32_at(&data, at + 12)? as usize,
                ))
            };
            let (t, from, len) = entry().ok_or(FontError::Corrupt("table directory"))?;
            tables.insert(t, (from, from.saturating_add(len).min(data.len())));
        }
        let mut f = File {
            data,
            tables,
            units: 0.0,
            glyphs: 0,
            long_loca: false,
            advances: 0,
            cmap: (0, 0),
            ascent: 0.0,
            descent: 0.0,
            line_gap: 0.0,
            kerning: Vec::new(),
            ligatures: Vec::new(),
        };
        let head = f.table(b"head");
        let units = u16_at(head, 18)
            .filter(|u| (16..=16384).contains(u))
            .ok_or(FontError::Corrupt("head"))?;
        f.long_loca = i16_at(head, 50).ok_or(FontError::Corrupt("head"))? != 0;
        f.units = units as f32;
        f.glyphs = u16_at(f.table(b"maxp"), 4).ok_or(FontError::Corrupt("maxp"))?;
        f.advances = u16_at(f.table(b"hhea"), 34)
            .filter(|n| *n > 0)
            .ok_or(FontError::Corrupt("hhea"))?;
        for t in [b"glyf", b"loca", b"hmtx"] {
            if f.table(t).is_empty() {
                return Err(FontError::Corrupt("a table every font needs is missing"));
            }
        }
        f.cmap = best_cmap(f.table(b"cmap"))
            .ok_or(FontError::Corrupt("cmap: no usable character map"))?;
        let metrics = |d: &[u8], at: [usize; 3]| {
            Some(at.map(|a| i16_at(d, a)).map(|v| v.unwrap_or(0) as f32)).filter(|v| v[0] != 0.0)
        };
        let os2 = f.table(b"OS/2");
        // The typographic numbers when the font says to use them, else the old ones.
        let typo = u16_at(os2, 62)
            .filter(|s| s & 0x80 != 0)
            .and_then(|_| metrics(os2, [68, 70, 72]));
        let [up, down, gap] = typo
            .or_else(|| metrics(f.table(b"hhea"), [4, 6, 8]))
            .unwrap_or([f.units * 0.8, f.units * -0.2, 0.0]);
        (f.ascent, f.descent, f.line_gap) = (up / f.units, -down / f.units, gap / f.units);
        let of = |table: &[u8], extension, feature: &[u8; 4], kind| {
            let found = lookups(table, extension).into_iter();
            found
                .filter(|(t, k, _)| t == feature && *k == kind)
                .map(|l| l.2)
                .collect()
        };
        f.kerning = of(f.table(b"GPOS"), 9, b"kern", 2);
        f.ligatures = of(f.table(b"GSUB"), 7, b"liga", 4);
        Ok(Font {
            file: Arc::new(f),
            outlines: Default::default(),
        })
    }

    /// Height of the tallest letters above the baseline, in em, by the font's own reckoning.
    pub fn ascent(&self) -> f32 {
        self.file.ascent
    }
    /// Depth of the tails below the baseline, in em (positive).
    pub fn descent(&self) -> f32 {
        self.file.descent
    }
    /// Extra space the font asks for between lines, in em.
    pub fn line_gap(&self) -> f32 {
        self.file.line_gap
    }
    /// The glyph for a character, or None when the font has none.
    pub fn glyph(&self, c: char) -> Option<u16> {
        let (at, format) = self.file.cmap;
        let d = self.file.table(b"cmap").get(at..)?;
        let c = c as u32;
        let g = match format {
            0 => u8_at(d, 6 + usize::try_from(c).ok().filter(|c| *c < 256)?)? as u16,
            4 => {
                let c = u16::try_from(c).ok()?;
                let n = u16_at(d, 6)? as usize / 2;
                // The first segment that ends at or after the character.
                let i = first_where(n, |i| u16_at(d, 14 + i * 2).is_some_and(|end| end >= c));
                let start = u16_at(d, 16 + n * 2 + i * 2)?;
                if c < start || i >= n {
                    return None;
                }
                let delta = u16_at(d, 16 + n * 4 + i * 2)?;
                let range_at = 16 + n * 6 + i * 2;
                match u16_at(d, range_at)? {
                    0 => c.wrapping_add(delta),
                    // The offset counts from where it is itself stored.
                    r => match u16_at(d, range_at + r as usize + (c - start) as usize * 2)? {
                        0 => 0,
                        g => g.wrapping_add(delta),
                    },
                }
            }
            6 => {
                let first = u16_at(d, 6)? as u32;
                let i = c
                    .checked_sub(first)
                    .filter(|i| *i < u16_at(d, 8).unwrap_or(0) as u32)?;
                u16_at(d, 10 + i as usize * 2)?
            }
            _ => {
                let length = usize::try_from(u32_at(d, 4)?).ok()?;
                let d = d.get(..length)?;
                let n = u32_at(d, 12)? as usize;
                let groups = n.min(d.len().saturating_sub(16) / 12);
                let i = first_where(groups, |i| {
                    u32_at(d, 20 + i * 12).is_some_and(|end| end >= c)
                });
                if i >= groups {
                    return None;
                }
                let start = u32_at(d, 16 + i * 12)?;
                let end = u32_at(d, 20 + i * 12)?;
                if c < start || c > end {
                    return None;
                }
                let first = u32_at(d, 24 + i * 12)?;
                u16::try_from(first.checked_add(c.checked_sub(start)?)?).ok()?
            }
        };
        (g != 0 && g < self.file.glyphs).then_some(g)
    }

    /// The outline of a glyph in em, y down, baseline at 0, origin at x 0.
    pub fn outline(&self, glyph: u16) -> Arc<Path> {
        let mut cache = self.outlines.lock().unwrap_or_else(|e| e.into_inner());
        cache
            .entry(glyph)
            .or_insert_with(|| {
                let mut budget = MAX_COMPONENTS;
                let mut active = Vec::new();
                let raw = self
                    .raw(glyph, &mut budget, &mut active)
                    .unwrap_or_default();
                Arc::new(to_path(&raw, 1.0 / self.file.units))
            })
            .clone()
    }

    /// The space a glyph takes along the line, in em, without kerning.
    pub fn advance(&self, glyph: u16) -> f32 {
        let hmtx = self.file.table(b"hmtx");
        let units = u16_at(hmtx, glyph.min(self.file.advances - 1) as usize * 4).unwrap_or(0);
        units as f32 / self.file.units
    }

    /// The change in space between two glyphs, in em.
    pub fn kern(&self, left: u16, right: u16) -> f32 {
        let gpos = self.file.table(b"GPOS");
        let units = if self.file.kerning.is_empty() {
            old_kern(self.file.table(b"kern"), left, right).unwrap_or(0.0)
        } else {
            // In each lookup the first subtable that knows the pair decides.
            self.file
                .kerning
                .iter()
                .filter_map(|subtables| {
                    subtables
                        .iter()
                        .find_map(|at| pair(gpos.get(*at..)?, left, right))
                })
                .sum()
        };
        units / self.file.units
    }

    /// Turns a line of text into glyphs, then gives them their advances with kerning if
    /// `kerning`. `ligatures` joins fi and the like. A missing character shows the font's
    /// own mark for one.
    pub fn shape(&self, text: &str, kerning: bool, ligatures: bool) -> Vec<ShapedGlyph> {
        let glyph = |c: char| {
            let plain = match c {
                '\u{a0}' | '\t' => ' ',
                '\u{2011}' => '-',
                c => c,
            };
            self.glyph(c).or_else(|| self.glyph(plain)).unwrap_or(0)
        };
        let mut out: Vec<ShapedGlyph> = text
            .char_indices()
            .filter(|(_, c)| !c.is_control() || *c == '\t')
            .map(|(at, c)| ShapedGlyph {
                glyph: glyph(c),
                at,
                advance: 0.0,
            })
            .collect();
        let gsub = self.file.table(b"GSUB");
        for subtables in self.file.ligatures.iter().filter(|_| ligatures) {
            let mut i = 0;
            while i < out.len() {
                let hit = subtables
                    .iter()
                    .find_map(|at| ligature(gsub.get(*at..)?, &out[i..]));
                if let Some((g, used)) = hit {
                    out[i].glyph = g;
                    out.drain(i + 1..i + used);
                }
                i += 1;
            }
        }
        for i in 0..out.len() {
            let k = if kerning && i + 1 < out.len() {
                self.kern(out[i].glyph, out[i + 1].glyph)
            } else {
                0.0
            };
            out[i].advance = self.advance(out[i].glyph) + k;
        }
        out
    }

    /// Reads a glyph's points, following components.
    fn raw(&self, glyph: u16, budget: &mut usize, active: &mut Vec<u16>) -> Option<Raw> {
        let f = &*self.file;
        if glyph >= f.glyphs || active.len() > 6 || active.contains(&glyph) {
            return None;
        }
        active.push(glyph);
        let result = (|| {
            let (loca, g) = (f.table(b"loca"), glyph as usize);
            let offset = |i: usize| {
                if f.long_loca {
                    u32_at(loca, i * 4).map(|v| v as usize)
                } else {
                    u16_at(loca, i * 2).map(|v| v as usize * 2)
                }
            };
            let d = f.table(b"glyf").get(offset(g)?..offset(g + 1)?)?;
            let hmtx = f.table(b"hmtx");
            let long = f.advances as usize;
            let bearing = if g < long {
                i16_at(hmtx, g * 4 + 2)
            } else {
                i16_at(hmtx, long * 4 + (g - long) * 2)
            }
            .unwrap_or(0) as f32;
            let contours = i16_at(d, 0).unwrap_or(0);
            let origin = if d.is_empty() {
                0.0
            } else {
                i16_at(d, 2)? as f32 - bearing
            };
            let mut r = Raw {
                origin,
                ..Default::default()
            };
            if contours > 0 {
                read_simple(d, contours as usize, &mut r)?;
            }
            let mut parts = Vec::new();
            if contours < 0 {
                parts = components(d)?;
            }
            if parts.len() > *budget {
                return None;
            }
            *budget -= parts.len();
            for p in parts {
                let child = self.raw(p.glyph, budget, active)?;
                let points: Vec<Vec2> =
                    child.points.iter().map(|v| p.x * v.x + p.y * v.y).collect();
                let offset = match p.anchor {
                    Some((parent, own)) => *r.points.get(parent)? - *points.get(own)?,
                    None => p.offset,
                };
                let base = r.points.len();
                if base + points.len() > 20_000 {
                    return None;
                }
                r.points.extend(points.iter().map(|v| *v + offset));
                r.on.extend_from_slice(&child.on);
                r.ends.extend(child.ends.iter().map(|e| e + base));
                if p.metrics {
                    r.origin = child.origin;
                }
            }
            Some(r)
        })();
        active.pop();
        result
    }
}

/// The first index in 0..n for which `f` holds, given that it holds from there on.
fn first_where(n: usize, f: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if f(mid) { hi = mid } else { lo = mid + 1 }
    }
    lo
}

fn best_cmap(d: &[u8]) -> Option<(usize, u16)> {
    let mut best = None;
    for i in 0..u16_at(d, 2)? as usize {
        let (platform, encoding) = (u16_at(d, 4 + i * 8)?, u16_at(d, 6 + i * 8)?);
        let at = u32_at(d, 8 + i * 8)? as usize;
        let Some(format) = u16_at(d, at) else {
            continue;
        };
        let rank = match (platform, encoding, format) {
            (3, 10, 12) | (0, _, 12) => 5,
            (3, 1, 4) => 4,
            (0, _, 4) => 3,
            (_, _, 4 | 12) => 2,
            (_, _, 0 | 6) => 1,
            _ => continue,
        };
        if best.is_none_or(|(r, _, _)| rank > r) {
            best = Some((rank, at, format));
        }
    }
    best.map(|(_, at, format)| (at, format))
}

/// The lookups of a GPOS or GSUB table that Latin text uses: feature, kind and
/// subtable offsets, in the order they apply. `extension` is the kind that only
/// points on to a subtable further off.
fn lookups(d: &[u8], extension: u16) -> Vec<(Tag, u16, Vec<usize>)> {
    let read = || -> Option<Vec<(Tag, u16, Vec<usize>)>> {
        let (scripts, features, list) = (follow(d, 4)?, follow(d, 6)?, u16_at(d, 8)? as usize);
        let find = |want: &[u8]| {
            (0..u16_at(scripts, 0)? as usize)
                .find(|i| scripts.get(2 + i * 6..6 + i * 6) == Some(want))
                .and_then(|i| follow(scripts, 6 + i * 6))
        };
        let language = find(b"latn")
            .and_then(|s| follow(s, 0))
            .or_else(|| follow(find(b"DFLT")?, 0))?;
        let mut feature_indices = Vec::new();
        for i in 0..u16_at(language, 4)? as usize {
            let f = u16_at(language, 6 + i * 2)? as usize;
            feature_indices.push(f);
        }
        feature_indices.sort_unstable();
        feature_indices.dedup();
        let mut out = Vec::new();
        for f in feature_indices {
            let Some(tag) = features
                .get(2 + f * 6..6 + f * 6)
                .and_then(|t| Tag::try_from(t).ok())
            else {
                continue;
            };
            let Some(feature) = follow(features, 6 + f * 6) else {
                continue;
            };
            let count = u16_at(feature, 2)? as usize;
            if out.len().checked_add(count)? > MAX_LOOKUPS {
                return None;
            }
            for l in 0..count {
                out.push((u16_at(feature, 4 + l * 2)? as usize, tag));
            }
        }
        out.sort();
        out.dedup();
        if out.len() > MAX_LOOKUPS {
            return None;
        }
        let mut found = Vec::new();
        let mut subtables_total = 0usize;
        for (index, tag) in out {
            let Some(at) = u16_at(d, list + 2 + index * 2).map(|o| list + o as usize) else {
                continue;
            };
            let (Some(mut kind), Some(count)) = (u16_at(d, at), u16_at(d, at + 4)) else {
                continue;
            };
            subtables_total = subtables_total.checked_add(count as usize)?;
            if subtables_total > MAX_SUBTABLES {
                return None;
            }
            let mut subtables = Vec::new();
            for s in 0..count as usize {
                let Some(mut sub) = u16_at(d, at + 6 + s * 2).map(|o| at + o as usize) else {
                    continue;
                };
                if u16_at(d, at) == Some(extension) {
                    let (Some(k), Some(o)) = (u16_at(d, sub + 2), u32_at(d, sub + 4)) else {
                        continue;
                    };
                    kind = k;
                    sub += o as usize;
                }
                subtables.push(sub);
            }
            found.push((tag, kind, subtables));
        }
        Some(found)
    };
    read().unwrap_or_default()
}

/// A glyph's place in a coverage table.
fn coverage(d: &[u8], glyph: u16) -> Option<usize> {
    let n = u16_at(d, 2)? as usize;
    if u16_at(d, 0)? == 1 {
        let i = first_where(n, |i| u16_at(d, 4 + i * 2).is_some_and(|g| g >= glyph));
        return (i < n && u16_at(d, 4 + i * 2)? == glyph).then_some(i);
    }
    let i = first_where(n, |i| u16_at(d, 6 + i * 6).is_some_and(|end| end >= glyph));
    let into = glyph.checked_sub(u16_at(d, 4 + i * 6)?)?;
    (i < n).then_some(u16_at(d, 8 + i * 6)? as usize + into as usize)
}

/// The class a class table puts a glyph in; 0 when it is not listed.
fn class_of(d: &[u8], glyph: u16) -> usize {
    let read = || -> Option<u16> {
        if u16_at(d, 0)? == 1 {
            let i = glyph.checked_sub(u16_at(d, 2)?)?;
            return (i < u16_at(d, 4)?).then(|| u16_at(d, 6 + i as usize * 2))?;
        }
        let n = u16_at(d, 2)? as usize;
        let i = first_where(n, |i| u16_at(d, 6 + i * 6).is_some_and(|end| end >= glyph));
        (i < n && u16_at(d, 4 + i * 6)? <= glyph).then(|| u16_at(d, 8 + i * 6))?
    };
    read().unwrap_or(0) as usize
}

/// The kerning a pair-adjustment subtable gives, or None when it does not know the left glyph.
fn pair(d: &[u8], left: u16, right: u16) -> Option<f32> {
    let index = coverage(follow(d, 2)?, left)?;
    let (f1, f2) = (u16_at(d, 4)?, u16_at(d, 6)?);
    let (s1, s2) = (f1.count_ones() as usize * 2, f2.count_ones() as usize * 2);
    // Where in a value record the horizontal advance is.
    let value = |base: &[u8], at: usize| -> f32 {
        if f1 & 4 == 0 {
            return 0.0;
        }
        i16_at(base, at + (f1 & 3).count_ones() as usize * 2).unwrap_or(0) as f32
    };
    if u16_at(d, 0)? == 1 {
        let set = follow(d, 10 + index * 2)?;
        let (n, size) = (u16_at(set, 0)? as usize, 2 + s1 + s2);
        let i = first_where(n, |i| u16_at(set, 2 + i * size).is_some_and(|g| g >= right));
        return (i < n && u16_at(set, 2 + i * size)? == right).then(|| value(set, 4 + i * size));
    }
    let (c1, c2) = (
        class_of(follow(d, 8)?, left),
        class_of(follow(d, 10)?, right),
    );
    let (n1, n2) = (u16_at(d, 12)? as usize, u16_at(d, 14)? as usize);
    if c1 >= n1 || c2 >= n2 {
        return Some(0.0);
    }
    Some(value(d, 16 + (c1 * n2 + c2) * (s1 + s2)))
}

/// Kerning from the old `kern` table.
fn old_kern(d: &[u8], left: u16, right: u16) -> Option<f32> {
    let mut at = 4;
    for _ in 0..u16_at(d, 2)? {
        let (length, coverage) = (u16_at(d, at + 2)? as usize, u16_at(d, at + 4)?);
        // Format 0, horizontal, not a minimum, not across the line.
        if coverage >> 8 == 0 && coverage & 7 == 1 {
            let n = u16_at(d, at + 6)? as usize;
            let key = (left as u32) << 16 | right as u32;
            let i = first_where(n, |i| u32_at(d, at + 14 + i * 6).is_some_and(|k| k >= key));
            if i < n && u32_at(d, at + 14 + i * 6)? == key {
                return Some(i16_at(d, at + 18 + i * 6)? as f32);
            }
        }
        at += length.max(6);
    }
    None
}

/// The ligature that the glyphs ahead spell, and how many of them it takes.
fn ligature(d: &[u8], ahead: &[ShapedGlyph]) -> Option<(u16, usize)> {
    let set = follow(d, 6 + coverage(follow(d, 2)?, ahead[0].glyph)? * 2)?;
    (0..u16_at(set, 0)? as usize).find_map(|i| {
        let l = follow(set, 2 + i * 2)?;
        let n = u16_at(l, 2)? as usize;
        let fits = n >= 1
            && n <= ahead.len()
            && (1..n).all(|k| u16_at(l, 2 + k * 2) == Some(ahead[k].glyph));
        fits.then_some((u16_at(l, 0)?, n))
    })
}

fn read_simple(d: &[u8], contours: usize, r: &mut Raw) -> Option<()> {
    let mut last = 0;
    for i in 0..contours {
        let end = u16_at(d, 10 + i * 2)? as usize + 1;
        if end < last {
            return None;
        }
        last = end;
        r.ends.push(end);
    }
    let n = last;
    let mut at = 10 + contours * 2;
    at += 2 + u16_at(d, at)? as usize;
    let mut flags = Vec::with_capacity(n);
    while flags.len() < n {
        let f = u8_at(d, at)?;
        at += 1;
        let repeat = if f & 8 != 0 {
            at += 1;
            u8_at(d, at - 1)? as usize
        } else {
            0
        };
        flags.resize(flags.len() + 1 + repeat, f);
    }
    flags.truncate(n);
    let mut read = |short: u8, same: u8| -> Option<Vec<f32>> {
        let mut v = 0i32;
        flags
            .iter()
            .map(|f| {
                if f & short != 0 {
                    at += 1;
                    let step = u8_at(d, at - 1)? as i32;
                    v += if f & same != 0 { step } else { -step };
                } else if f & same == 0 {
                    at += 2;
                    v += i16_at(d, at - 2)? as i32;
                }
                Some(v as f32)
            })
            .collect()
    };
    let (xs, ys) = (read(2, 16)?, read(4, 32)?);
    r.points = xs.iter().zip(&ys).map(|(x, y)| vec2(*x, *y)).collect();
    r.on = flags.iter().map(|f| f & 1 != 0).collect();
    Some(())
}

/// A glyph placed inside another.
struct Part {
    glyph: u16,
    x: Vec2,
    y: Vec2,
    offset: Vec2,
    /// Placed by laying its point `.1` on the parent's point `.0` instead of by offset.
    anchor: Option<(usize, usize)>,
    /// Its advance becomes the whole glyph's.
    metrics: bool,
}

fn components(d: &[u8]) -> Option<Vec<Part>> {
    let mut out = Vec::new();
    let mut at = 10;
    loop {
        let (flags, glyph) = (u16_at(d, at)?, u16_at(d, at + 2)?);
        at += 4;
        let (a, b) = if flags & 1 != 0 {
            at += 4;
            (i16_at(d, at - 4)? as i32, i16_at(d, at - 2)? as i32)
        } else {
            at += 2;
            (
                u8_at(d, at - 2)? as i8 as i32,
                u8_at(d, at - 1)? as i8 as i32,
            )
        };
        let (mut x, mut y) = (Vec2::X, Vec2::Y);
        let mut next = || {
            at += 2;
            f2_14(d, at - 2)
        };
        if flags & 0x08 != 0 {
            let s = next()?;
            (x.x, y.y) = (s, s);
        } else if flags & 0x40 != 0 {
            (x.x, y.y) = (next()?, next()?);
        } else if flags & 0x80 != 0 {
            (x.x, x.y, y.x, y.y) = (next()?, next()?, next()?, next()?);
        }
        let mut p = Part {
            glyph,
            x,
            y,
            offset: Vec2::ZERO,
            anchor: None,
            metrics: flags & 0x200 != 0,
        };
        if flags & 2 != 0 {
            p.offset = vec2(a as f32, b as f32);
            if flags & 0x1800 == 0x0800 {
                p.offset = vec2(p.offset.x * x.length(), p.offset.y * y.length());
            }
        } else {
            let mask = if flags & 1 != 0 { 0xFFFF } else { 0xFF };
            p.anchor = Some(((a & mask) as usize, (b & mask) as usize));
        }
        out.push(p);
        if flags & 0x20 == 0 {
            return Some(out);
        }
        if out.len() > 64 {
            return None;
        }
    }
}

/// Contours of on- and off-curve points to lines and quadratics.
fn to_path(r: &Raw, scale: f32) -> Path {
    let mut out = Path::new();
    let mut start = 0;
    for &end in &r.ends {
        let (pts, on) = (&r.points[start..end], &r.on[start..end]);
        start = end;
        let n = pts.len();
        if n < 2 {
            continue;
        }
        let p = |i: usize| vec2((pts[i % n].x - r.origin) * scale, -pts[i % n].y * scale);
        let mid = |i: usize| (p(i) + p(i + 1)) * 0.5;
        // Begin on the curve: at a point that is on it, or halfway between two that are not.
        let first = on.iter().position(|o| *o);
        let (from, begin) = first.map_or((0, mid(n - 1)), |i| (i + 1, p(i)));
        out.move_to(begin);
        let steps = if first.is_some() { n - 1 } else { n };
        let mut i = from;
        while i < from + steps {
            if on[i % n] {
                out.line_to(p(i));
            } else if i + 1 == from + steps {
                out.quad_to(p(i), begin);
            } else if on[(i + 1) % n] {
                out.quad_to(p(i), p(i + 1));
                i += 1;
            } else {
                out.quad_to(p(i), mid(i));
            }
            i += 1;
        }
        out.close();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SANS: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexSans-Regular.ttf");
    const SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexSans-SemiBold.ttf");
    const MONO: &[u8] = include_bytes!("../../../assets/fonts/IBMPlexMono-Regular.ttf");

    /// The numbers agree with harfrust and skrifa: see `tools/dep-oracles`, which
    /// compares every letter of all six faces.
    #[test]
    fn text_kerns_and_joins() {
        let widths = |data, text, kern, join| {
            let font = Font::parse(data).unwrap();
            let shaped = font.shape(text, kern, join);
            let units = |g: &ShapedGlyph| (g.at, (g.advance * 1000.0).round() as i32);
            shaped.iter().map(units).collect::<Vec<_>>()
        };
        assert_eq!(
            widths(SANS, "AVfi", true, true),
            [(0, 600), (1, 609), (2, 567)]
        );
        assert_eq!(
            widths(SANS, "AVfi", false, false),
            [(0, 641), (1, 609), (2, 324), (3, 250)]
        );
        assert_eq!(
            widths(MONO, "AVfi", true, true),
            [0, 1, 2, 3].map(|i| (i, 600))
        );
    }

    /// Damaged files give errors or odd letters, but never a crash or a hang.
    #[test]
    fn damage_does_no_harm() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        for whole in [SANS, SEMIBOLD, MONO] {
            let tables = u16::from_be_bytes([whole[4], whole[5]]) as usize;
            for round in 0..60 {
                let mut data = whole.to_vec();
                if round % 4 == 0 {
                    data.truncate(next() % data.len());
                }
                for _ in 0..1 + next() % 24 {
                    // Aim at the start of a table, where a wrong number does most.
                    let entry = 12 + next() % tables * 16;
                    let from = u32::from_be_bytes(whole[entry + 8..entry + 12].try_into().unwrap())
                        as usize;
                    let i = if next() % 3 == 0 {
                        next()
                    } else {
                        from + next() % 200
                    } % whole.len();
                    if let Some(b) = data.get_mut(i) {
                        *b = next() as u8;
                    }
                }
                let Ok(f) = Font::parse(data) else { continue };
                for g in f.shape("AVo Tyfi½&£ 1974\u{1F600}", true, true) {
                    assert!(f.outline(g.glyph).segs.len() < 100_000);
                }
            }
        }
        assert!(matches!(
            Font::parse(b"OTTO\0\0\0\0".to_vec()),
            Err(FontError::Unsupported(_))
        ));
        assert!(matches!(
            Font::parse(b"not a font at all".to_vec()),
            Err(FontError::NotAFont)
        ));
        assert!(matches!(Font::parse(Vec::new()), Err(FontError::NotAFont)));
    }

    fn composite_font(children: &[Vec<u16>]) -> Font {
        let mut glyf = Vec::new();
        let mut offsets = Vec::with_capacity(children.len() + 1);
        for parts in children {
            offsets.push(glyf.len() as u32);
            if parts.is_empty() {
                glyf.extend_from_slice(&[0; 10]);
                continue;
            }
            glyf.extend_from_slice(&(-1i16).to_be_bytes());
            glyf.extend_from_slice(&[0; 8]);
            for (i, child) in parts.iter().enumerate() {
                let flags: u16 = if i + 1 == parts.len() { 2 } else { 0x22 };
                glyf.extend_from_slice(&flags.to_be_bytes());
                glyf.extend_from_slice(&child.to_be_bytes());
                glyf.extend_from_slice(&[0, 0]);
            }
        }
        offsets.push(glyf.len() as u32);
        let mut loca = Vec::with_capacity(offsets.len() * 4);
        for offset in offsets {
            loca.extend_from_slice(&offset.to_be_bytes());
        }
        let mut hmtx = Vec::with_capacity(children.len() * 4);
        for _ in children {
            hmtx.extend_from_slice(&100u16.to_be_bytes());
            hmtx.extend_from_slice(&0i16.to_be_bytes());
        }
        let mut data = Vec::new();
        let mut tables = HashMap::new();
        for (name, bytes) in [
            (b"glyf" as &[u8], &glyf),
            (b"loca", &loca),
            (b"hmtx", &hmtx),
        ] {
            let from = data.len();
            data.extend_from_slice(bytes);
            tables.insert(name.try_into().unwrap(), (from, data.len()));
        }
        let file = File {
            data: Cow::Owned(data),
            tables,
            units: 100.0,
            glyphs: children.len() as u16,
            long_loca: true,
            advances: children.len() as u16,
            cmap: (0, 0),
            ascent: 0.8,
            descent: 0.2,
            line_gap: 0.0,
            kerning: Vec::new(),
            ligatures: Vec::new(),
        };
        Font {
            file: Arc::new(file),
            outlines: Default::default(),
        }
    }

    #[test]
    fn composite_cycles_are_rejected() {
        let f = composite_font(&[vec![0]]);
        let mut budget = MAX_COMPONENTS;
        let mut active = Vec::new();
        assert!(
            f.raw(0, &mut budget, &mut active).is_none(),
            "a cyclic composite must not produce an outline"
        );
    }

    #[test]
    fn composite_expansion_has_a_total_budget() {
        let f = composite_font(&[vec![1; 64], vec![2; 64], vec![3; 64], Vec::new()]);
        let mut budget = MAX_COMPONENTS;
        let mut active = Vec::new();
        assert!(
            f.raw(0, &mut budget, &mut active).is_none(),
            "a composite DAG must be rejected once its expansion is too large"
        );
    }

    fn cmap12_font() -> Font {
        fn put_u16(d: &mut [u8], at: usize, value: u16) {
            d[at..at + 2].copy_from_slice(&value.to_be_bytes());
        }
        fn put_u32(d: &mut [u8], at: usize, value: u32) {
            d[at..at + 4].copy_from_slice(&value.to_be_bytes());
        }
        let mut cmap = vec![0; 40];
        put_u16(&mut cmap, 0, 12);
        put_u32(&mut cmap, 4, 28);
        put_u32(&mut cmap, 12, 1);
        put_u32(&mut cmap, 16, 0x41);
        put_u32(&mut cmap, 20, 0x41);
        put_u32(&mut cmap, 24, 7);
        // Bytes after the one group stand in for the next cmap subtable.
        put_u32(&mut cmap, 28, 0);
        put_u32(&mut cmap, 36, 7);
        let mut tables = HashMap::new();
        tables.insert(*b"cmap", (0, cmap.len()));
        let file = File {
            data: Cow::Owned(cmap),
            tables,
            units: 1.0,
            glyphs: 1000,
            long_loca: true,
            advances: 1,
            cmap: (0, 12),
            ascent: 0.8,
            descent: 0.2,
            line_gap: 0.0,
            kerning: Vec::new(),
            ligatures: Vec::new(),
        };
        Font {
            file: Arc::new(file),
            outlines: Default::default(),
        }
    }

    #[test]
    fn cmap12_rejects_unmapped_codepoints() {
        assert_eq!(cmap12_font().glyph('B'), None);
    }

    fn lookup_with_subtables(count: u16) -> Vec<u8> {
        fn put_u16(d: &mut [u8], at: usize, value: u16) {
            d[at..at + 2].copy_from_slice(&value.to_be_bytes());
        }
        let scripts = 10usize;
        let features = 30usize;
        let list = 44usize;
        let lookup = 48usize;
        let mut d = vec![0; lookup + 6 + count as usize * 2];
        put_u16(&mut d, 4, scripts as u16);
        put_u16(&mut d, 6, features as u16);
        put_u16(&mut d, 8, list as u16);
        put_u16(&mut d, scripts, 1);
        d[scripts + 2..scripts + 6].copy_from_slice(b"latn");
        put_u16(&mut d, scripts + 6, 8);
        put_u16(&mut d, scripts + 8, 4);
        put_u16(&mut d, scripts + 10, 0);
        put_u16(&mut d, scripts + 12, 0);
        put_u16(&mut d, scripts + 14, 0xffff);
        put_u16(&mut d, scripts + 16, 1);
        put_u16(&mut d, scripts + 18, 0);
        put_u16(&mut d, features, 1);
        d[features + 2..features + 6].copy_from_slice(b"kern");
        put_u16(&mut d, features + 6, 8);
        put_u16(&mut d, features + 8, 0);
        put_u16(&mut d, features + 10, 1);
        put_u16(&mut d, features + 12, 0);
        put_u16(&mut d, list, 1);
        put_u16(&mut d, list + 2, 4);
        put_u16(&mut d, lookup, 2);
        put_u16(&mut d, lookup + 2, 0);
        put_u16(&mut d, lookup + 4, count);
        d
    }

    #[test]
    fn lookup_subtable_expansion_is_bounded() {
        let table = lookup_with_subtables(u16::MAX);
        assert!(
            lookups(&table, 9).is_empty(),
            "an oversized lookup must be ignored"
        );
    }
}
