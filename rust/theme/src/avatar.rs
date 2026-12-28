use super::AVATAR_COUNT;

pub fn avatar_index(name: &str, group: Option<i64>) -> usize {
    let key = match group {
        Some(id) if id != 0 => id.unsigned_abs(),
        _ => qt_name_key(name.trim()),
    };
    (key % AVATAR_COUNT as u64) as usize
}

// Qt 6 的 64 位 qHash(QString, 0) 对不超过 8 字节的 UTF-16 文本走短串分支。
fn qt_name_key(name: &str) -> u64 {
    let bytes: Vec<_> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    if bytes.len() > 8 {
        return sip_hash_12(&bytes);
    }
    const M: u64 = 0xc6a4_a793_5bd1_e995;
    let mix = |x: u64| (x ^ (x >> 47)).wrapping_mul(M);
    let word = if let Ok(block) = bytes.as_slice().try_into() {
        mix(u64::from_le_bytes(block).wrapping_mul(M))
    } else {
        bytes.iter().fold(0, |v, &b| v << 8 | u64::from(b))
    };
    let h = mix(((bytes.len() as u64).wrapping_mul(M) ^ word).wrapping_mul(M));
    h ^ (h >> 47)
}

fn sip_hash_12(bytes: &[u8]) -> u64 {
    fn round([a, b, c, d]: &mut [u64; 4]) {
        *a = a.wrapping_add(*b);
        *b = b.rotate_left(13) ^ *a;
        *a = a.rotate_left(32);
        *c = c.wrapping_add(*d);
        *d = d.rotate_left(16) ^ *c;
        *a = a.wrapping_add(*d);
        *d = d.rotate_left(21) ^ *a;
        *c = c.wrapping_add(*b);
        *b = b.rotate_left(17) ^ *c;
        *c = c.rotate_left(32);
    }

    let len = bytes.len() as u64;
    let mut state = [
        0x736f_6d65_7073_6575,
        0x646f_7261_6e64_6f6d ^ len,
        0x6c79_6765_6e65_7261,
        0x7465_6462_7974_6573 ^ len,
    ];
    let (words, rest) = bytes.as_chunks::<8>();
    let mut last = [0; 8];
    last[..rest.len()].copy_from_slice(rest);
    last[7] = len as u8;
    for word in words.iter().chain([&last]) {
        let block = u64::from_le_bytes(*word);
        state[3] ^= block;
        round(&mut state);
        state[0] ^= block;
    }
    state[2] ^= 0xff;
    round(&mut state);
    round(&mut state);
    state[0] ^ state[1] ^ state[2] ^ state[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qt_avatar_palette() {
        for (name, index) in [
            ("", 0),
            ("a", 0),
            ("b", 4),
            ("Bob", 0),
            ("abcd", 3),
            ("abcde", 5),
            ("测试", 2),
            ("产品设计", 4),
            ("🐈🎉", 3),
            ("🎉-团队", 3),
            ("   李小明  ", 3),
            ("开发者社区管理员", 4),
            ("Alice Example", 2),
            ("abcdefghi", 0),
            ("123456789abcdef", 1),
        ] {
            assert_eq!(avatar_index(name, None), index, "{name}");
        }
        assert_eq!(avatar_index("项目", Some(8)), 2);
        assert_eq!(avatar_index("新群名", Some(8)), 2);
    }
}
