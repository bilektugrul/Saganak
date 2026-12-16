use aes::Aes128;
use aes::cipher::block_padding::{NoPadding, Pkcs7};
use aes::cipher::{BlockDecrypt, BlockDecryptMut, KeyInit, KeyIvInit, generic_array::GenericArray};

const TS_PACKET: usize = 188;
const SYNC: u8 = 0x47;
const SEARCH_LIMIT: usize = 256 * 1024;

type Decryptor = cbc::Decryptor<Aes128>;

/// The IV HLS uses when the playlist gives none: the segment's sequence number, big-endian.
pub fn sequence_iv(sequence: u64) -> [u8; 16] {
    let mut iv = [0u8; 16];
    iv[8..].copy_from_slice(&sequence.to_be_bytes());
    iv
}

fn decrypt_from(data: &[u8], start: usize, key: &[u8; 16], iv: &[u8; 16]) -> Option<Vec<u8>> {
    let body = data.get(start..)?;
    if body.is_empty() || body.len() % 16 != 0 {
        return None;
    }
    Decryptor::new(key.into(), iv.into())
        .decrypt_padded_vec_mut::<Pkcs7>(body)
        .ok()
        // Some servers encrypt without padding.
        .or_else(|| {
            Decryptor::new(key.into(), iv.into())
                .decrypt_padded_vec_mut::<NoPadding>(body)
                .ok()
        })
}

/// Decrypts an AES-128 segment. A fake image header may sit before the encrypted part of a TS segment; it's found
/// by looking for TS sync bytes.
pub fn decrypt(data: &[u8], key: &[u8; 16], iv: &[u8; 16], ts: bool) -> Option<Vec<u8>> {
    let direct = decrypt_from(data, 0, key, iv);
    if let Some(plain) = &direct
        && (!ts || plain.first() == Some(&SYNC))
    {
        return direct;
    }
    if ts
        && let Some(start) = find_cipher_start(data, key, iv)
        && let Some(plain) = decrypt_from(data, start, key, iv)
    {
        return Some(plain);
    }
    direct
}

/// In CBC a block decrypts with the encrypted block before it, so only a few blocks are decrypted at each
/// candidate start, looking for TS sync bytes at 0, 188 and 376.
fn find_cipher_start(data: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> Option<usize> {
    let cipher = Aes128::new(key.into());
    let plain_byte = |start: usize, offset: usize| -> Option<u8> {
        let at = start + offset / 16 * 16;
        let block = data.get(at..at + 16)?;
        let mut b = GenericArray::clone_from_slice(block);
        cipher.decrypt_block(&mut b);
        let previous = if offset < 16 {
            iv[offset % 16]
        } else {
            data[at - 16 + offset % 16]
        };
        Some(b[offset % 16] ^ previous)
    };
    let limit = data.len().checked_sub(16)?.min(SEARCH_LIMIT);
    let mut start = data.len() % 16;
    while start <= limit {
        if plain_byte(start, 0) == Some(SYNC)
            && plain_byte(start, TS_PACKET).is_none_or(|b| b == SYNC)
            && plain_byte(start, 2 * TS_PACKET).is_none_or(|b| b == SYNC)
        {
            return Some(start);
        }
        start += 16;
    }
    None
}

fn is_ts_at(data: &[u8], at: usize) -> bool {
    if data[at] != SYNC {
        return false;
    }
    let left = data.len() - at;
    let checks = ((left - 1) / TS_PACKET).min(3);
    if checks == 0 {
        return left == TS_PACKET || (left < TS_PACKET && at == 0);
    }
    (1..=checks).all(|k| data[at + k * TS_PACKET] == SYNC)
}

/// TS packets start with 0x47 every 188 bytes. In segments with a fake image header in front, the real stream's
/// start is looked for; when none is found the data stays as it is.
pub fn strip_disguise(data: Vec<u8>) -> Vec<u8> {
    if data.is_empty() || is_ts_at(&data, 0) {
        return data;
    }
    let limit = (data.len() - 1).min(SEARCH_LIMIT);
    match (1..=limit).find(|at| is_ts_at(&data, *at)) {
        Some(at) => data[at..].to_vec(),
        None => data,
    }
}

#[cfg(test)]
mod tests {
    use aes::cipher::BlockEncryptMut;

    use super::*;

    type Encryptor = cbc::Encryptor<Aes128>;

    #[allow(clippy::cast_possible_truncation)]
    fn ts(packets: usize, seed: u8) -> Vec<u8> {
        let mut out: Vec<u8> = (0..packets * TS_PACKET)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
            .collect();
        for p in 0..packets {
            out[p * TS_PACKET] = SYNC;
        }
        out
    }

    #[test]
    fn decrypts_with_and_without_a_disguise() {
        let key = [7u8; 16];
        let iv = sequence_iv(12);
        let plain = ts(20, 3);
        let encrypted = Encryptor::new(&key.into(), &iv.into()).encrypt_padded_vec_mut::<Pkcs7>(&plain);
        assert_eq!(decrypt(&encrypted, &key, &iv, true), Some(plain.clone()));
        let mut disguised = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
        disguised.extend_from_slice(&encrypted);
        assert_eq!(decrypt(&disguised, &key, &iv, true), Some(plain));
    }

    #[test]
    fn strips_image_headers_from_ts() {
        let plain = ts(5, 9);
        let mut disguised = vec![0x89, b'P', b'N', b'G', 0, 0, 0, 0x47, 1];
        disguised.extend_from_slice(&plain);
        assert_eq!(strip_disguise(disguised), plain);
        assert_eq!(strip_disguise(plain.clone()), plain);
        assert_eq!(strip_disguise(b"not ts".to_vec()), b"not ts");
    }
}
