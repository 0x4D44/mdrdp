//! The five row filters of PNG section 9.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FilterType {
    NoFilter = 0,
    Sub = 1,
    Up = 2,
    Avg = 3,
    Paeth = 4,
}

impl FilterType {
    pub(super) fn from_u8(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::NoFilter,
            1 => Self::Sub,
            2 => Self::Up,
            3 => Self::Avg,
            4 => Self::Paeth,
            _ => return None,
        })
    }
}

#[inline(always)]
fn average(a: u8, b: u8) -> u8 {
    ((u16::from(a) + u16::from(b)) / 2) as u8
}

#[inline(always)]
fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let (a, b, c) = (i16::from(left), i16::from(up), i16::from(corner));
    let (pa, pb, pc) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs());
    // Written as two selects so the compiler can avoid branches.
    let (near, distance) = if pb < pa { (up, pb) } else { (left, pa) };
    if pc < distance { corner } else { near }
}

/// Undoes `filter` in `row`, given the reconstructed row above, for pixels of
/// `pixel` bytes (one for packed depths).
pub(super) fn unfilter(filter: FilterType, pixel: usize, above: &[u8], row: &mut [u8]) {
    match filter {
        FilterType::NoFilter => {}
        FilterType::Up => {
            for (byte, up) in row.iter_mut().zip(above) {
                *byte = byte.wrapping_add(*up);
            }
        }
        _ => match pixel {
            1 => unfilter_pixels::<1>(filter, above, row),
            2 => unfilter_pixels::<2>(filter, above, row),
            3 => unfilter_pixels::<3>(filter, above, row),
            4 => unfilter_pixels::<4>(filter, above, row),
            6 => unfilter_pixels::<6>(filter, above, row),
            _ => unfilter_pixels::<8>(filter, above, row),
        },
    }
}

/// Rows of these filters are whole pixels, so there is no tail.
#[inline(always)]
fn unfilter_pixels<const N: usize>(filter: FilterType, above: &[u8], row: &mut [u8]) {
    let mut left = [0u8; N];
    let mut corner = [0u8; N];
    let pixels = row.as_chunks_mut::<N>().0.iter_mut();
    let above = above.as_chunks::<N>().0;
    match filter {
        FilterType::Sub => {
            for pixel in pixels {
                for i in 0..N {
                    left[i] = left[i].wrapping_add(pixel[i]);
                }
                *pixel = left;
            }
        }
        FilterType::Avg => {
            for (pixel, up) in pixels.zip(above) {
                for i in 0..N {
                    left[i] = pixel[i].wrapping_add(average(left[i], up[i]));
                }
                *pixel = left;
            }
        }
        _ => {
            for (pixel, up) in pixels.zip(above) {
                for i in 0..N {
                    left[i] = pixel[i].wrapping_add(paeth(left[i], up[i], corner[i]));
                }
                *pixel = left;
                corner = *up;
            }
        }
    }
}

/// Writes `row` filtered into `out`, which has the same length.
pub(super) fn filter(filter: FilterType, pixel: usize, above: &[u8], row: &[u8], out: &mut [u8]) {
    let head = pixel.min(row.len());
    let (first, rest) = out.split_at_mut(head);
    let lefts = &row[..row.len() - head];
    let corners = &above[..row.len() - head];
    let (row_first, row_rest) = row.split_at(head);
    let (above_first, above_rest) = above.split_at(head);
    match filter {
        FilterType::NoFilter => out.copy_from_slice(row),
        FilterType::Sub => {
            first.copy_from_slice(row_first);
            for ((out, &byte), &left) in rest.iter_mut().zip(row_rest).zip(lefts) {
                *out = byte.wrapping_sub(left);
            }
        }
        FilterType::Up => {
            for ((out, &byte), &up) in out.iter_mut().zip(row).zip(above) {
                *out = byte.wrapping_sub(up);
            }
        }
        FilterType::Avg => {
            for ((out, &byte), &up) in first.iter_mut().zip(row_first).zip(above_first) {
                *out = byte.wrapping_sub(up / 2);
            }
            for (((out, &byte), &left), &up) in
                rest.iter_mut().zip(row_rest).zip(lefts).zip(above_rest)
            {
                *out = byte.wrapping_sub(average(left, up));
            }
        }
        FilterType::Paeth => {
            for ((out, &byte), &up) in first.iter_mut().zip(row_first).zip(above_first) {
                *out = byte.wrapping_sub(up);
            }
            for ((((out, &byte), &left), &up), &corner) in rest
                .iter_mut()
                .zip(row_rest)
                .zip(lefts)
                .zip(above_rest)
                .zip(corners)
            {
                *out = byte.wrapping_sub(paeth(left, up, corner));
            }
        }
    }
}
