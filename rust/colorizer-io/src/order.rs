use std::cmp::Ordering;

pub fn natural_cmp(left: &str, right: &str) -> Ordering {
    let (mut a, mut b) = (left.as_bytes(), right.as_bytes());
    while let (Some(&x), Some(&y)) = (a.first(), b.first()) {
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let (dx, rx) = a.split_at(a.iter().take_while(|c| c.is_ascii_digit()).count());
            let (dy, ry) = b.split_at(b.iter().take_while(|c| c.is_ascii_digit()).count());
            let dx = dx.trim_ascii_start_zeroes();
            let dy = dy.trim_ascii_start_zeroes();
            let comparison = dx.len().cmp(&dy.len()).then_with(|| dx.cmp(dy));
            if comparison != Ordering::Equal {
                return comparison;
            }
            (a, b) = (rx, ry);
        } else {
            let comparison = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
            if comparison != Ordering::Equal {
                return comparison;
            }
            (a, b) = (&a[1..], &b[1..]);
        }
    }
    a.len().cmp(&b.len()).then_with(|| left.cmp(right))
}

trait TrimZeroes {
    fn trim_ascii_start_zeroes(&self) -> &[u8];
}
impl TrimZeroes for [u8] {
    fn trim_ascii_start_zeroes(&self) -> &[u8] {
        &self[self.iter().take_while(|&&byte| byte == b'0').count()..]
    }
}

pub fn is_spread(width: u32, height: u32) -> bool {
    u64::from(width) * 4 > u64::from(height) * 5
}
