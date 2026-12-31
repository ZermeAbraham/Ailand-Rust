//! Clean-room pure Rust Argon2id (RFC 9106, v0x13) backed by `crate::blake2b`.
//! All working block memory is explicitly wiped before returning.

use crate::blake2b::{h_prime, Blake2b};
use crate::secret::{wipe, SecretKey32};
use crate::VaultError;

#[derive(Clone, Copy)]
struct Block([u64; 128]);

impl Block {
    const fn zero() -> Self {
        Self([0u64; 128])
    }

    fn from_bytes(bytes: &[u8; 1024]) -> Self {
        let mut w = [0u64; 128];
        for (i, slot) in w.iter_mut().enumerate() {
            let off = i * 8;
            *slot = u64::from_le_bytes(bytes[off..off + 8].try_into().unwrap());
        }
        Self(w)
    }

    fn write_bytes(&self, out: &mut [u8; 1024]) {
        for (i, &w) in self.0.iter().enumerate() {
            out[i * 8..i * 8 + 8].copy_from_slice(&w.to_le_bytes());
        }
    }

    fn as_u8_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr().cast::<u8>(), 1024) }
    }

    #[inline(always)]
    fn xor_into(&mut self, other: &Block) {
        for (a, &b) in self.0.iter_mut().zip(other.0.iter()) {
            *a ^= b;
        }
    }
}

#[inline(always)]
fn f_bla_mka(x: u64, y: u64) -> u64 {
    let m = 0xffff_ffffu64;
    let xy = (x & m).wrapping_mul(y & m);
    x.wrapping_add(y).wrapping_add(xy.wrapping_mul(2))
}

#[inline(always)]
fn gb(v: &mut [u64; 16], a: usize, b: usize, c: usize, d: usize) {
    v[a] = f_bla_mka(v[a], v[b]);
    v[d] = (v[d] ^ v[a]).rotate_right(32);
    v[c] = f_bla_mka(v[c], v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(24);
    v[a] = f_bla_mka(v[a], v[b]);
    v[d] = (v[d] ^ v[a]).rotate_right(16);
    v[c] = f_bla_mka(v[c], v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(63);
}

fn permute_p(words: &mut [u64; 16]) {
    gb(words, 0, 4, 8, 12);
    gb(words, 1, 5, 9, 13);
    gb(words, 2, 6, 10, 14);
    gb(words, 3, 7, 11, 15);
    gb(words, 0, 5, 10, 15);
    gb(words, 1, 6, 11, 12);
    gb(words, 2, 7, 8, 13);
    gb(words, 3, 4, 9, 14);
}

/// RFC 9106 §3.5 compression function `G(X, Y)`.
fn compress_g(x: &Block, y: &Block, out: &mut Block, xor_with_old: bool) {
    let mut r = Block::zero();
    for i in 0..128 {
        r.0[i] = x.0[i] ^ y.0[i];
    }
    let mut z = r;
    for row in 0..8 {
        let mut s = [0u64; 16];
        s.copy_from_slice(&z.0[row * 16..row * 16 + 16]);
        permute_p(&mut s);
        z.0[row * 16..row * 16 + 16].copy_from_slice(&s);
    }
    for col in 0..8 {
        let mut s = [0u64; 16];
        for row in 0..8 {
            s[row * 2] = z.0[row * 16 + col * 2];
            s[row * 2 + 1] = z.0[row * 16 + col * 2 + 1];
        }
        permute_p(&mut s);
        for row in 0..8 {
            z.0[row * 16 + col * 2] = s[row * 2];
            z.0[row * 16 + col * 2 + 1] = s[row * 2 + 1];
        }
    }
    if xor_with_old {
        for i in 0..128 {
            out.0[i] ^= r.0[i] ^ z.0[i];
        }
    } else {
        for i in 0..128 {
            out.0[i] = r.0[i] ^ z.0[i];
        }
    }
}

fn fill_index_block(
    pass: u32,
    lane: u32,
    slice: u32,
    m_prime: u32,
    iterations: u32,
    counter: u64,
) -> Block {
    let mut inp = Block::zero();
    inp.0[0] = pass as u64;
    inp.0[1] = lane as u64;
    inp.0[2] = slice as u64;
    inp.0[3] = m_prime as u64;
    inp.0[4] = iterations as u64;
    inp.0[5] = 2u64; // Argon2id type = 2
    inp.0[6] = counter;
    let zero = Block::zero();
    let mut tmp = Block::zero();
    let mut out = Block::zero();
    compress_g(&zero, &inp, &mut tmp, false);
    compress_g(&zero, &tmp, &mut out, false);
    out
}

/// Computes Argon2id (RFC 9106 v0x13) with full optional parameters.
#[allow(clippy::too_many_arguments)]
pub fn argon2id_raw(
    password: &[u8],
    salt: &[u8],
    secret: &[u8],
    assoc: &[u8],
    iterations: u32,
    memory_kib: u32,
    parallelism: u32,
    out: &mut [u8],
) -> Result<(), VaultError> {
    if iterations == 0
        || parallelism == 0
        || parallelism > 64
        || memory_kib < 8 * parallelism
        || memory_kib > 2 * 1024 * 1024
        || out.len() < 4
        || out.len() > 1024
    {
        return Err(VaultError::Kdf("Invalid Argon2id parameters"));
    }

    let p = parallelism as usize;
    let seg_len = (memory_kib / (4 * parallelism)) as usize;
    let q = seg_len * 4;
    let m_prime = q * p;

    let mut h0 = [0u8; 64];
    {
        let mut hb = Blake2b::new(64);
        hb.update(&parallelism.to_le_bytes());
        hb.update(&(out.len() as u32).to_le_bytes());
        hb.update(&memory_kib.to_le_bytes());
        hb.update(&iterations.to_le_bytes());
        hb.update(&0x13u32.to_le_bytes());
        hb.update(&2u32.to_le_bytes());
        hb.update(&(password.len() as u32).to_le_bytes());
        hb.update(password);
        hb.update(&(salt.len() as u32).to_le_bytes());
        hb.update(salt);
        hb.update(&(secret.len() as u32).to_le_bytes());
        hb.update(secret);
        hb.update(&(assoc.len() as u32).to_le_bytes());
        hb.update(assoc);
        hb.finalize_into(&mut h0);
    }

    let mut mem = vec![Block::zero(); m_prime];
    let mut seed = [0u8; 72];
    seed[..64].copy_from_slice(&h0);
    wipe(&mut h0);
    let mut raw_blk = [0u8; 1024];
    for lane in 0..p {
        seed[68..72].copy_from_slice(&(lane as u32).to_le_bytes());
        seed[64..68].copy_from_slice(&0u32.to_le_bytes());
        h_prime(&seed, &mut raw_blk);
        mem[lane * q] = Block::from_bytes(&raw_blk);
        seed[64..68].copy_from_slice(&1u32.to_le_bytes());
        h_prime(&seed, &mut raw_blk);
        mem[lane * q + 1] = Block::from_bytes(&raw_blk);
    }
    wipe(&mut seed);
    wipe(&mut raw_blk);

    let mut idx_block = Block::zero();
    for pass in 0..iterations {
        for slice in 0..4u32 {
            let data_independent = pass == 0 && slice < 2;
            for lane in 0..p {
                let start_idx = if pass == 0 && slice == 0 { 2 } else { 0 };
                let mut idx_counter = 0u64;
                if data_independent {
                    idx_counter = 1;
                    idx_block = fill_index_block(
                        pass,
                        lane as u32,
                        slice,
                        m_prime as u32,
                        iterations,
                        idx_counter,
                    );
                }
                for off in start_idx..seg_len {
                    let cur_col = (slice as usize) * seg_len + off;
                    let prev_col = if cur_col == 0 { q - 1 } else { cur_col - 1 };
                    let rand_val = if data_independent {
                        let slot = off % 128;
                        if off > 0 && slot == 0 {
                            idx_counter += 1;
                            idx_block = fill_index_block(
                                pass,
                                lane as u32,
                                slice,
                                m_prime as u32,
                                iterations,
                                idx_counter,
                            );
                        }
                        idx_block.0[slot]
                    } else {
                        mem[lane * q + prev_col].0[0]
                    };
                    let j1 = rand_val as u32;
                    let j2 = (rand_val >> 32) as u32;

                    let ref_lane = if pass == 0 && slice == 0 {
                        lane
                    } else {
                        (j2 as usize) % p
                    };
                    let same_lane = ref_lane == lane;
                    let ref_area_size = if pass == 0 {
                        if slice == 0 {
                            off - 1
                        } else if same_lane {
                            (slice as usize) * seg_len + off - 1
                        } else {
                            (slice as usize) * seg_len - usize::from(off == 0)
                        }
                    } else if same_lane {
                        q - seg_len + off - 1
                    } else {
                        q - seg_len - usize::from(off == 0)
                    };

                    let mut rel_pos = j1 as u64;
                    rel_pos = (rel_pos * rel_pos) >> 32;
                    rel_pos = (ref_area_size as u64) - 1 - (((ref_area_size as u64) * rel_pos) >> 32);

                    let start_pos = if pass != 0 && slice != 3 {
                        ((slice as usize) + 1) * seg_len
                    } else {
                        0
                    };
                    let ref_col = (start_pos + rel_pos as usize) % q;
                    let prev = mem[lane * q + prev_col];
                    let ref_blk = mem[ref_lane * q + ref_col];
                    let dst = &mut mem[lane * q + cur_col];
                    compress_g(&prev, &ref_blk, dst, pass != 0);
                }
            }
        }
    }

    let mut acc = mem[q - 1];
    for lane in 1..p {
        acc.xor_into(&mem[lane * q + (q - 1)]);
    }
    let mut final_bytes = [0u8; 1024];
    acc.write_bytes(&mut final_bytes);
    h_prime(&final_bytes, out);
    wipe(&mut final_bytes);
    wipe(acc.as_u8_mut());
    for blk in &mut mem {
        for w in &mut blk.0 {
            unsafe { std::ptr::write_volatile(w, 0) };
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

/// Convenience wrapper producing a 32-byte wiped `SecretKey32` (matches Bitwarden Argon2id).
pub fn argon2id_32(
    password: &[u8],
    salt: &[u8],
    iterations: u32,
    memory_kib: u32,
    parallelism: u32,
) -> Result<SecretKey32, VaultError> {
    let mut out = [0u8; 32];
    argon2id_raw(password, salt, &[], &[], iterations, memory_kib, parallelism, &mut out)?;
    let key = SecretKey32::new(out);
    wipe(&mut out);
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            use std::fmt::Write;
            let _ = write!(&mut s, "{b:02x}");
        }
        s
    }

    #[test]
    fn argon2id_matches_rfc9106_section_5_3_vector() {
        let pwd = [0x01u8; 32];
        let salt = [0x02u8; 16];
        let secret = [0x03u8; 8];
        let assoc = [0x04u8; 12];
        let mut out = [0u8; 32];
        argon2id_raw(&pwd, &salt, &secret, &assoc, 3, 32, 4, &mut out).unwrap();
        assert_eq!(
            hex(&out),
            "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659"
        );
    }

    #[test]
    fn argon2id_bitwarden_style_deterministic_and_sensitive() {
        let k1 = argon2id_32(b"master-pass", &[0xAAu8; 32], 2, 1024, 2).unwrap();
        let k2 = argon2id_32(b"master-pass", &[0xAAu8; 32], 2, 1024, 2).unwrap();
        let k3 = argon2id_32(b"other-pass", &[0xAAu8; 32], 2, 1024, 2).unwrap();
        assert_eq!(k1.expose(), k2.expose());
        assert_ne!(k1.expose(), k3.expose());
    }
}
