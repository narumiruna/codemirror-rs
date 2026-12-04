pub(super) const IDENTIFIER: u16 = 184;
const SPACE: u16 = 179;
const BLOCK_COMMENT_OPEN: u16 = 180;

/// Find delimiters that can complete a malformed input. Valid input does not
/// need this scan; shift context follows the actual parser branch.
pub(super) fn recovery_delimiters(data: &[u16], source: &str) -> (usize, String) {
    let mut closes = Vec::new();
    let mut comment = false;
    let mut last_end = 0;
    let mut end = 0;
    while end < source.len() {
        let start = end;
        let rest = &source[start..];
        let (term, len) =
            scan(data, rest).unwrap_or_else(|| (0, rest.chars().next().unwrap().len_utf8()));
        end = start + len;
        if term == SPACE {
            continue;
        }
        if term == BLOCK_COMMENT_OPEN {
            if let Some(close) = source[end..].find("*/") {
                end += close + 2;
            } else {
                end = source.len();
                comment = true;
            }
        }
        match &source.as_bytes()[start..end] {
            b"(" => closes.push(b')'),
            b"[" => closes.push(b']'),
            b"{" => closes.push(b'}'),
            [ch @ (b')' | b']' | b'}')] if closes.last() == Some(ch) => {
                closes.pop();
            }
            _ => {}
        }
        last_end = end;
    }
    let mut suffix = String::new();
    if comment {
        suffix.push_str("*/");
    }
    suffix.extend(closes.into_iter().rev().map(char::from));
    (last_end, suffix)
}

fn scan(data: &[u16], source: &str) -> Option<(u16, usize)> {
    const GROUPS: u16 = (1 << 1) | (1 << 2);
    let mut row = 0;
    let mut found = None;
    let mut chars = source.char_indices();
    let mut low = None;
    let mut end = 0;
    loop {
        if data[row] & GROUPS == 0 {
            break;
        }
        let accept_end = usize::from(data[row + 1]);
        let count = usize::from(data[row + 2]);
        if low.is_none()
            && let Some(&[term, _]) = data[row + 3..accept_end]
                .as_chunks::<2>()
                .0
                .iter()
                .find(|pair| pair[1] & GROUPS != 0)
        {
            found = Some((term, end));
        }
        let unit = if let Some(unit) = low.take() {
            unit
        } else if let Some((byte, ch)) = chars.next() {
            let mut units = [0; 2];
            let units = ch.encode_utf16(&mut units);
            low = units.get(1).copied();
            end = byte + ch.len_utf8();
            units[0]
        } else {
            break;
        };
        let edges = data[accept_end..accept_end + 3 * count].as_chunks::<3>().0;
        let index = edges.partition_point(|&[from, _, _]| from <= unit);
        let Some(&[from, to, next]) = index.checked_sub(1).map(|i| &edges[i]) else {
            break;
        };
        if to != 0 && unit >= to || from == u16::MAX && to == u16::MAX {
            break;
        }
        row = usize::from(next);
    }
    found.filter(|&(_, end)| end != 0)
}
