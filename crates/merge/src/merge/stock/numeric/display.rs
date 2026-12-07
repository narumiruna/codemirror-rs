use super::{Change, DiffOptions, Error, diff, max, truthy};

fn slice(s: &[u16], from: f64, to: f64) -> &[u16] {
    let index = |p: f64| {
        let p = p.trunc();
        let n = if p < 0. { s.len() as f64 + p } else { p };
        (n as usize).min(s.len())
    };
    let start = index(from);
    &s[start..index(to).max(start)]
}

// charCodeAt uses ToIntegerOrInfinity. Unlike String.slice, a negative
// integer does not count from the end. NaN and (-1,0) read unit zero.
fn unit(s: &[u16], pos: f64) -> Option<u16> {
    if pos <= -1. {
        None
    } else {
        s.get(pos as usize).copied()
    }
}
fn word_width(s: &[u16], pos: f64, after: bool) -> f64 {
    let len = s.len() as f64;
    if (after && pos == len) || (!after && !truthy(pos)) {
        return 0.;
    }
    let Some(u) = unit(s, if after { pos } else { pos - 1. }) else {
        return 0.;
    };
    let pair = if after {
        (0xd800..=0xdbff).contains(&u) && pos != len - 1.
    } else {
        (0xdc00..=0xdfff).contains(&u) && pos != 1.
    };
    if pair {
        let units = if after {
            slice(s, pos, pos + 2.)
        } else {
            slice(s, pos - 2., pos)
        };
        if char::decode_utf16(units.iter().copied()).any(|c| c.is_ok_and(char::is_alphanumeric)) {
            2.
        } else {
            0.
        }
    } else {
        f64::from(char::from_u32(u.into()).is_some_and(crate::merge::diff::word))
    }
}
fn boundary(s: &[u16], pos: f64, distance: f64, after: bool) -> f64 {
    if (after && pos == s.len() as f64)
        || (!after && !truthy(pos))
        || word_width(s, pos, !after) == 0.
    {
        return pos;
    }
    let sign = if after { 1. } else { -1. };
    let end = pos + sign * distance;
    let mut cur = pos;
    for _ in 0..8 {
        let width = word_width(s, cur, after);
        let next = cur + sign * width;
        if width == 0. || (if after { next > end } else { next < end }) {
            return cur;
        }
        cur = next;
    }
    pos
}

// Outside the string, skip exact runs of unit steps. Stay inside the
// current binade when walking away from zero: the first step across its
// boundary can round off a fractional bit. Above 2^53, test the actual step.
fn line_break(s: &[u16], mut pos: f64, stop: f64, forward: bool) -> Result<f64, Error> {
    let step = if forward { 1. } else { -1. };
    while pos != stop {
        if unit(s, if forward { pos } else { pos - 1. }) == Some(10) {
            return Ok(pos);
        }
        let mut skip = 1.;
        let hi = s.len() as f64 + 2.;
        if (pos < -2. || pos > hi) && pos.abs() < (1u64 << 53) as f64 {
            let mag = pos.abs();
            let power = f64::from_bits(mag.to_bits() & !((1u64 << 52) - 1));
            let approaching = pos * step < 0.;
            let room = if approaching {
                (mag - if forward { 2. } else { hi }).max(1.)
            } else {
                2. * power - mag - 1.
            };
            let distance = (stop - pos) * step;
            if !approaching && (distance < 0. || stop.is_nan()) {
                return Err(Error::NonTerminatingScan);
            }
            skip = if distance > 0. {
                room.min(distance)
            } else {
                room
            }
            .floor()
            .max(1.);
        }
        let next = pos + step * skip;
        if next == pos || next.is_nan() {
            return Err(Error::NonTerminatingScan);
        }
        pos = next;
    }
    Ok(-1.)
}

fn align(
    s: &[u16],
    from: f64,
    to: f64,
    before: f64,
    after: f64,
    c: Change,
) -> Result<Change, Error> {
    let first = line_break(s, from, to, true)?;
    let last = if first < 0. {
        -1.
    } else {
        line_break(s, to, from, false)?
    };
    let head = first - from;
    let tail = to - last;
    Ok(
        if first > -1. && head <= after && slice(s, from, first) == slice(s, to, to + head) {
            c.offset(head, None)
        } else if last > -1. && tail <= before && slice(s, from - tail, from) == slice(s, last, to)
        {
            c.offset(-tail, None)
        } else {
            c
        },
    )
}

pub fn presentable_diff(
    a: &[u16],
    b: &[u16],
    options: &DiffOptions<'_>,
) -> Result<Vec<Change>, Error> {
    let mut changes = diff(a, b, options);
    let mut prev = 0.;
    for i in 0..changes.len() {
        let next = changes.get(i + 1).map_or(a.len() as f64, |c| c.from_a);
        let c = &mut changes[i];
        let (la, lb) = (c.to_a - c.from_a, c.to_b - c.from_b);
        if truthy(la) && truthy(lb) || la > 3. || lb > 3. {
            let before = c.from_a - prev;
            let after = next - c.to_a;
            let mut left = boundary(a, c.from_a, before, false);
            let mut right = boundary(a, c.to_a, after, true);
            let (l, r) = (c.from_a - left, right - c.to_a);
            let (s, from, to) = if truthy(la) {
                (a, c.from_a, c.to_a)
            } else {
                (b, c.from_b, c.to_b)
            };
            if (!truthy(la) || !truthy(lb)) && truthy(l) && truthy(r) {
                if max(la, lb) > l && slice(a, left, c.from_a) == slice(s, to - l, to) {
                    *c = Change::new(left, left + la, c.from_b - l, c.to_b - l);
                    right = boundary(a, c.to_a, next - c.to_a, true);
                } else if max(la, lb) > r && slice(a, c.to_a, right) == slice(s, from, from + r) {
                    *c = Change::new(right - la, right, c.from_b + r, c.to_b + r);
                    left = boundary(a, c.from_a, c.from_a - prev, false);
                }
            }
            let (l, r) = (c.from_a - left, right - c.to_a);
            if truthy(l) || truthy(r) {
                *c = Change::new(c.from_a - l, c.to_a + r, c.from_b - l, c.to_b + r);
            } else if !truthy(la) {
                *c = align(b, c.from_b, c.to_b, before, after, *c)?;
            } else if !truthy(lb) {
                *c = align(a, c.from_a, c.to_a, before, after, *c)?;
            }
        }
        prev = c.to_a;
    }
    changes.dedup_by(|next, prev| {
        if prev.to_a > next.from_a - 3. && prev.to_b > next.from_b - 3. {
            prev.to_a = next.to_a;
            prev.to_b = next.to_b;
            true
        } else {
            false
        }
    });
    Ok(changes)
}
