use aes::{
    Aes128,
    cipher::{Block, BlockEncrypt, KeyInit},
};

use crate::{
    crypto::aes_cbc_encrypt,
    error::{MegaError, Result},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedDownload {
    pub ciphertext: Vec<u8>,
    pub meta_mac: [u8; 8],
}

/// Decrypts and authenticates a complete MEGA file body.
pub fn decrypt_download_data(
    ciphertext: &[u8],
    file_key: &[u8],
    iv: &[u8],
    expected_meta_mac: &[u8],
) -> Result<Vec<u8>> {
    if expected_meta_mac.len() != 8 {
        return Err(MegaError::invalid_data("Invalid expectedMetaMac"));
    }
    let (plaintext, calculated_mac) = transform_download(ciphertext, file_key, iv, false)?;
    // Constant-time comparison of the eight-byte MAC.
    let mac_matches = calculated_mac
        .iter()
        .zip(expected_meta_mac)
        .fold(0_u8, |difference, (left, right)| {
            difference | (left ^ right)
        })
        == 0;
    if !ciphertext.is_empty() && !mac_matches {
        return Err(MegaError::invalid_data("Invalid file checksum"));
    }
    Ok(plaintext)
}

/// Encrypts a byte slice with MEGA's chunked AES-CTR format and computes its
/// eight-byte file MAC. This is also useful for validating interoperable data.
pub fn encrypt_download_data(
    plaintext: &[u8],
    file_key: &[u8],
    iv: &[u8],
) -> Result<EncryptedDownload> {
    let (ciphertext, meta_mac) = transform_download(plaintext, file_key, iv, true)?;
    Ok(EncryptedDownload {
        ciphertext,
        meta_mac,
    })
}

fn transform_download(
    input: &[u8],
    file_key: &[u8],
    iv: &[u8],
    encrypt: bool,
) -> Result<(Vec<u8>, [u8; 8])> {
    if file_key.len() != 16 {
        return Err(MegaError::invalid_data("Invalid fileKey"));
    }
    if iv.len() != 8 {
        return Err(MegaError::invalid_data("Invalid Iv"));
    }
    if input.is_empty() {
        return Ok((Vec::new(), [0; 8]));
    }
    let cipher = Aes128::new_from_slice(file_key)
        .map_err(|error| MegaError::new(format!("invalid AES file key: {error}")))?;
    let mut output = Vec::with_capacity(input.len());
    let mut file_mac = [0_u8; 16];
    let mut chunk_mac = [0_u8; 16];
    let mut counter = 0_u64;
    let chunk_positions = get_chunk_positions(input.len());
    let mut chunk_position_index = 0;

    for (block_index, source) in input.chunks(16).enumerate() {
        let position = block_index * 16;
        if chunk_positions.get(chunk_position_index) == Some(&position) {
            if position != 0 {
                compute_chunk(&mut file_mac, &chunk_mac, file_key)?;
            }
            chunk_mac[..8].copy_from_slice(iv);
            chunk_mac[8..].copy_from_slice(iv);
            chunk_position_index += 1;
        }
        let mut counter_block = [0_u8; 16];
        counter_block[..8].copy_from_slice(iv);
        counter_block[8..].copy_from_slice(&counter.to_be_bytes());
        counter = counter.wrapping_add(1);
        let mut counter_block = Block::<Aes128>::clone_from_slice(&counter_block);
        cipher.encrypt_block(&mut counter_block);
        let mut output_block = [0_u8; 16];
        for index in 0..source.len() {
            output_block[index] = source[index] ^ counter_block[index];
            let plaintext_byte = if encrypt {
                source[index]
            } else {
                output_block[index]
            };
            chunk_mac[index] ^= plaintext_byte;
        }
        output.extend_from_slice(&output_block[..source.len()]);
        let encrypted_mac = aes_cbc_encrypt(&chunk_mac, file_key, &[0; 16])?;
        chunk_mac.copy_from_slice(&encrypted_mac);
    }

    compute_chunk(&mut file_mac, &chunk_mac, file_key)?;
    let meta_mac = [
        file_mac[0] ^ file_mac[4],
        file_mac[1] ^ file_mac[5],
        file_mac[2] ^ file_mac[6],
        file_mac[3] ^ file_mac[7],
        file_mac[8] ^ file_mac[12],
        file_mac[9] ^ file_mac[13],
        file_mac[10] ^ file_mac[14],
        file_mac[11] ^ file_mac[15],
    ];
    Ok((output, meta_mac))
}

fn compute_chunk(file_mac: &mut [u8; 16], chunk_mac: &[u8; 16], key: &[u8]) -> Result<()> {
    for index in 0..16 {
        file_mac[index] ^= chunk_mac[index];
    }
    let encrypted = aes_cbc_encrypt(file_mac, key, &[0; 16])?;
    file_mac.copy_from_slice(&encrypted);
    Ok(())
}

fn get_chunk_positions(size: usize) -> Vec<usize> {
    let mut positions = vec![0];
    let mut chunk_start = 0_usize;
    for index in 1..=8 {
        let step = index * 131_072;
        if chunk_start >= size.saturating_sub(step) {
            break;
        }
        chunk_start += step;
        positions.push(chunk_start);
    }
    while chunk_start.saturating_add(1_048_576) < size {
        chunk_start += 1_048_576;
        positions.push(chunk_start);
    }
    positions
}
