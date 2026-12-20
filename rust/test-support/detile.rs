/// An odd stride gives every RGBA8 pixel a distinct word until the index wraps.
pub(super) fn fill_src(len: usize) -> Vec<u8> {
    let mut src = vec![0; len];
    let mut word = 0x1234_5678_u32;
    for pixel in src.chunks_mut(4) {
        pixel.copy_from_slice(&word.to_le_bytes()[..pixel.len()]);
        word = word.wrapping_add(0x9e37_79b1);
    }
    src
}
