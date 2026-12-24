use std::error::Error;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const LINK_MODE: &str = "120000";
const SHA1_START: [u32; 5] = [
    0x6745_2301,
    0xefcd_ab89,
    0x98ba_dcfe,
    0x1032_5476,
    0xc3d2_e1f0,
];
const SHA1_BLOCK_SIZE: usize = 64;

/// Gives the mode a file would have in a commit.
pub(super) fn git_mode(path: &Path) -> Result<&'static str, Box<dyn Error>> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_symlink() {
        if fs::read_link(path)?.to_str().is_none() {
            return Err("a link target is not UTF-8".into());
        }
        Ok(LINK_MODE)
    } else if metadata.permissions().mode() & 0o100 != 0 {
        Ok("100755")
    } else {
        Ok("100644")
    }
}

/// Gives the mode and the blob ID a file would have in a commit.
pub(super) fn blob_entry(path: &Path) -> Result<(&'static str, String), Box<dyn Error>> {
    let mode = git_mode(path)?;
    let id = if mode == LINK_MODE {
        object_id("blob", fs::read_link(path)?.as_os_str().as_encoded_bytes())
    } else {
        object_id("blob", &fs::read(path)?)
    };
    Ok((mode, id))
}

/// Gives the SHA-1 ID of a git object.
pub(super) fn object_id(kind: &str, body: &[u8]) -> String {
    let mut object = format!("{kind} {}\0", body.len()).into_bytes();
    object.extend_from_slice(body);
    sha1_hex(object)
}

#[expect(
    clippy::as_conversions,
    reason = "a usize length always fits the u64 SHA-1 bit count"
)]
fn sha1_hex(mut message: Vec<u8>) -> String {
    let bit_count = (message.len() as u64).wrapping_mul(8);
    message.push(0x80);
    let padded = (message.len() + 8).next_multiple_of(SHA1_BLOCK_SIZE);
    message.resize(padded - 8, 0);
    message.extend(bit_count.to_be_bytes());

    let mut state = SHA1_START;
    for block in message.as_chunks().0 {
        add_sha1_block(&mut state, block);
    }
    state.map(|word| format!("{word:08x}")).concat()
}

fn add_sha1_block(state: &mut [u32; 5], block: &[u8; SHA1_BLOCK_SIZE]) {
    let mut schedule = [0; 80];
    for (word, bytes) in schedule.iter_mut().zip(block.as_chunks().0) {
        *word = u32::from_be_bytes(*bytes);
    }
    for index in 16..80 {
        schedule[index] = (schedule[index - 3]
            ^ schedule[index - 8]
            ^ schedule[index - 14]
            ^ schedule[index - 16])
            .rotate_left(1);
    }
    let mut working = *state;
    for (round, word) in schedule.into_iter().enumerate() {
        let [first, second, third, fourth, fifth] = working;
        let (mixed, constant) = match round {
            0..20 => ((second & third) | (!second & fourth), 0x5a82_7999),
            20..40 => (second ^ third ^ fourth, 0x6ed9_eba1),
            40..60 => (
                (second & third) | (second & fourth) | (third & fourth),
                0x8f1b_bcdc,
            ),
            _ => (second ^ third ^ fourth, 0xca62_c1d6_u32),
        };
        let next = first
            .rotate_left(5)
            .wrapping_add(mixed)
            .wrapping_add(fifth)
            .wrapping_add(constant)
            .wrapping_add(word);
        working = [next, first, second.rotate_left(30), third, fourth];
    }
    for (word, value) in state.iter_mut().zip(working) {
        *word = word.wrapping_add(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_the_examples_of_nist() {
        for (message, expected) in [
            ("abc", "a9993e364706816aba3e25717850c26c9cd0d89d"),
            (
                "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "84983e441c3bd26ebaae4aa1f95129e5e54670f1",
            ),
            ("", "da39a3ee5e6b4b0d3255bfef95601890afd80709"),
        ] {
            assert_eq!(sha1_hex(message.into()), expected);
        }
    }

    #[test]
    fn sha1_pads_messages_around_a_block() {
        for (length, expected) in [
            (55, "c1c8bbdc22796e28c0e15163d20899b65621d65a"),
            (56, "c2db330f6083854c99d4b5bfb6e8f29f201be699"),
            (63, "03f09f5b158a7a8cdad920bddc29b81c18a551f5"),
            (64, "0098ba824b5c16427bd7a1122a5a442a25ec644d"),
        ] {
            assert_eq!(sha1_hex(vec![b'a'; length]), expected, "{length}");
        }
    }
}
